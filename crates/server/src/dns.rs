//! Logika inti: parse query, cek filter, cache, blokir, atau teruskan upstream.

use crate::config::BlockMode;
use crate::stats::{Action, Stats};
use anyhow::{Context, Result};
use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::{DNSClass, RData, Record, RecordType};
use hickory_proto::serialize::binary::BinDecodable;
use sinkhole_filter::{DomainMatcher, Verdict};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;
use tracing::{debug, warn};

const BLOCKED_TTL: u32 = 60;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(3);
const CACHE_MAX_ENTRIES: usize = 20_000;

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    name: String,
    qtype: RecordType,
    qclass: DNSClass,
}

struct CacheEntry {
    packet: Vec<u8>,
    expires: Instant,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<CacheKey, CacheEntry>,
}

impl Cache {
    fn get(&mut self, key: &CacheKey) -> Option<Vec<u8>> {
        let entry = self.entries.get(key)?;
        if entry.expires <= Instant::now() {
            self.entries.remove(key);
            return None;
        }
        Some(entry.packet.clone())
    }

    fn put(&mut self, key: CacheKey, packet: Vec<u8>, ttl: u32) {
        if self.entries.len() >= CACHE_MAX_ENTRIES {
            let now = Instant::now();
            self.entries.retain(|_, e| e.expires > now);
            if self.entries.len() >= CACHE_MAX_ENTRIES {
                self.entries.clear();
            }
        }
        let ttl = ttl.clamp(5, 86_400);
        self.entries.insert(
            key,
            CacheEntry {
                packet,
                expires: Instant::now() + Duration::from_secs(ttl as u64),
            },
        );
    }
}

pub struct Resolver {
    pub matcher: Arc<dyn DomainMatcher>,
    pub upstream: SocketAddr,
    pub block_mode: BlockMode,
    pub stats: Arc<Stats>,
    cache: Mutex<Cache>,
}

impl Resolver {
    pub fn new(
        matcher: Arc<dyn DomainMatcher>,
        upstream: SocketAddr,
        block_mode: BlockMode,
        stats: Arc<Stats>,
    ) -> Self {
        Self {
            matcher,
            upstream,
            block_mode,
            stats,
            cache: Mutex::new(Cache::default()),
        }
    }

    /// Proses satu paket DNS mentah; `None` berarti tidak ada jawaban.
    pub async fn resolve(&self, packet: &[u8], client: IpAddr) -> Option<Vec<u8>> {
        let request = match Message::from_bytes(packet) {
            Ok(m) => m,
            Err(e) => {
                debug!("paket tidak valid: {e}");
                self.stats.record("-", "-".into(), client, Action::Error);
                return None;
            }
        };

        if request.message_type() != MessageType::Query || request.queries().len() != 1 {
            let name = request
                .queries()
                .first()
                .map(|q| q.name().to_ascii())
                .unwrap_or_else(|| "-".into());
            let qtype = request
                .queries()
                .first()
                .map(|q| q.query_type().to_string())
                .unwrap_or_else(|| "-".into());
            let reply = self.forward(packet).await;
            if reply.is_some() {
                self.stats.record(&name, qtype, client, Action::Allowed);
            }
            return reply;
        }

        let query = &request.queries()[0];
        let name = query.name().to_ascii();
        let qtype = query.query_type();
        let key = CacheKey {
            name: name.trim_end_matches('.').to_ascii_lowercase(),
            qtype,
            qclass: query.query_class(),
        };

        match self.matcher.check(&name) {
            Verdict::Blocked => {
                debug!(%name, %qtype, %client, "BLOCKED");
                self.stats
                    .record(&key.name, qtype.to_string(), client, Action::Blocked);
                match self.blocked_response(&request) {
                    Ok(bytes) => Some(bytes),
                    Err(e) => {
                        warn!("gagal membuat respons blokir: {e}");
                        None
                    }
                }
            }
            Verdict::Allowed | Verdict::Exception => {
                let cached = self.cache.lock().ok().and_then(|mut cache| cache.get(&key));
                if let Some(mut bytes) = cached {
                    debug!(%name, %qtype, %client, "CACHED");
                    patch_id(&mut bytes, request.id());
                    self.stats
                        .record(&key.name, qtype.to_string(), client, Action::Cached);
                    return Some(bytes);
                }

                match self.forward(packet).await {
                    Some(bytes) => {
                        self.store_cache(&key, &bytes);
                        self.stats
                            .record(&key.name, qtype.to_string(), client, Action::Allowed);
                        Some(bytes)
                    }
                    None => {
                        self.stats
                            .record(&key.name, qtype.to_string(), client, Action::Error);
                        None
                    }
                }
            }
        }
    }

    fn store_cache(&self, key: &CacheKey, packet: &[u8]) {
        let Ok(msg) = Message::from_bytes(packet) else {
            return;
        };
        if msg.response_code() != ResponseCode::NoError {
            return;
        }
        let ttl = msg.answers().iter().map(|r| r.ttl()).min().unwrap_or(0);
        if ttl == 0 {
            return;
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.put(
                CacheKey {
                    name: key.name.clone(),
                    qtype: key.qtype,
                    qclass: key.qclass,
                },
                packet.to_vec(),
                ttl,
            );
        }
    }

    fn blocked_response(&self, request: &Message) -> Result<Vec<u8>> {
        let query = &request.queries()[0];

        let mut resp = Message::new();
        resp.set_id(request.id())
            .set_message_type(MessageType::Response)
            .set_op_code(request.op_code())
            .set_recursion_desired(request.recursion_desired())
            .set_recursion_available(true)
            .add_query(query.clone());

        match (self.block_mode, query.query_type()) {
            (BlockMode::Null, RecordType::A) => {
                resp.set_response_code(ResponseCode::NoError);
                resp.add_answer(Record::from_rdata(
                    query.name().clone(),
                    BLOCKED_TTL,
                    RData::A(Ipv4Addr::UNSPECIFIED.into()),
                ));
            }
            (BlockMode::Null, RecordType::AAAA) => {
                resp.set_response_code(ResponseCode::NoError);
                resp.add_answer(Record::from_rdata(
                    query.name().clone(),
                    BLOCKED_TTL,
                    RData::AAAA(Ipv6Addr::UNSPECIFIED.into()),
                ));
            }
            _ => {
                resp.set_response_code(ResponseCode::NXDomain);
            }
        }
        Ok(resp.to_vec()?)
    }

    /// Kirim ke upstream via UDP; ulangi lewat TCP jika jawaban terpotong.
    async fn forward(&self, packet: &[u8]) -> Option<Vec<u8>> {
        match udp_query(self.upstream, packet).await {
            Ok(bytes) => {
                if is_truncated(&bytes) {
                    debug!(upstream = %self.upstream, "jawaban terpotong, fallback TCP");
                    match tcp_query(self.upstream, packet).await {
                        Ok(tcp) => Some(tcp),
                        Err(e) => {
                            warn!("fallback TCP gagal: {e}");
                            Some(bytes)
                        }
                    }
                } else {
                    Some(bytes)
                }
            }
            Err(e) => {
                warn!("upstream UDP gagal: {e}");
                None
            }
        }
    }
}

fn patch_id(packet: &mut [u8], id: u16) {
    if packet.len() >= 2 {
        packet[..2].copy_from_slice(&id.to_be_bytes());
    }
}

fn is_truncated(packet: &[u8]) -> bool {
    packet.len() >= 3 && packet[2] & 0x02 != 0
}

fn bind_any(upstream: SocketAddr) -> Result<SocketAddr> {
    if upstream.is_ipv6() {
        Ok("[::]:0".parse()?)
    } else {
        Ok("0.0.0.0:0".parse()?)
    }
}

async fn udp_query(upstream: SocketAddr, packet: &[u8]) -> Result<Vec<u8>> {
    let sock = UdpSocket::bind(bind_any(upstream)?).await?;
    sock.send_to(packet, upstream).await?;
    let mut buf = vec![0u8; 65_535];
    let (n, _) = timeout(UPSTREAM_TIMEOUT, sock.recv_from(&mut buf)).await??;
    buf.truncate(n);
    Ok(buf)
}

async fn tcp_query(upstream: SocketAddr, packet: &[u8]) -> Result<Vec<u8>> {
    let mut stream = timeout(UPSTREAM_TIMEOUT, TcpStream::connect(upstream))
        .await
        .context("timeout koneksi TCP")??;
    let len = u16::try_from(packet.len()).context("query terlalu besar")?;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(packet).await?;
    let mut len_buf = [0u8; 2];
    timeout(UPSTREAM_TIMEOUT, stream.read_exact(&mut len_buf))
        .await
        .context("timeout baca panjang TCP")??;
    let resp_len = u16::from_be_bytes(len_buf) as usize;
    let mut resp = vec![0u8; resp_len];
    timeout(UPSTREAM_TIMEOUT, stream.read_exact(&mut resp))
        .await
        .context("timeout baca respons TCP")??;
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sinkhole_filter::parse_list;

    #[test]
    fn truncated_flag() {
        assert!(is_truncated(&[0, 0, 0x02]));
        assert!(!is_truncated(&[0, 0, 0x00]));
        assert!(!is_truncated(&[0]));
    }

    #[test]
    fn patches_id() {
        let mut p = vec![0x12, 0x34, 0];
        patch_id(&mut p, 0xabcd);
        assert_eq!(&p[..2], &[0xab, 0xcd]);
    }

    #[tokio::test]
    async fn blocked_returns_nxdomain() {
        let matcher = sinkhole_filter::TrieMatcher::from_rules(parse_list("||ads.example^\n"));
        let stats = Arc::new(Stats::new(1));
        let resolver = Resolver::new(
            Arc::new(matcher),
            "127.0.0.1:9".parse().unwrap(),
            BlockMode::NxDomain,
            stats,
        );
        let mut req = Message::new();
        req.set_id(7)
            .set_message_type(MessageType::Query)
            .set_recursion_desired(true)
            .add_query(hickory_proto::op::Query::query(
                hickory_proto::rr::Name::from_ascii("ads.example.").unwrap(),
                RecordType::A,
            ));
        let resp = resolver
            .resolve(&req.to_vec().unwrap(), "127.0.0.1".parse().unwrap())
            .await;
        let resp = Message::from_bytes(&resp.unwrap()).unwrap();
        assert_eq!(resp.response_code(), ResponseCode::NXDomain);
        assert_eq!(resp.id(), 7);
    }
}
