//! Logika inti: parse query, cek filter, cache, blokir, atau teruskan upstream.
//!
//! Semua transport (UDP, TCP, DoH, DoT, DoQ) memanggil [`Resolver::resolve`].
//! Filter bisa diganti saat berjalan (muat ulang daftar, aturan kustom)
//! tanpa menghentikan query yang sedang diproses.

use crate::cache::{Cache, Key};
use crate::config::BlockMode;
use crate::lists::{self, Action, Custom, Filter};
use crate::stats::{now_ms, Entry, Outcome, Stats};
use anyhow::{Context, Result};
use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::{RData, Record, RecordType};
use hickory_proto::serialize::binary::BinDecodable;
use sinkhole_filter::{DomainMatcher, Verdict};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;
use tracing::{debug, warn};

const BLOCKED_TTL: u32 = 60;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Resolver {
    filter: RwLock<Filter>,
    lists: Vec<PathBuf>,
    custom: Mutex<Custom>,
    pub upstream: SocketAddr,
    pub block_mode: BlockMode,
    pub stats: Arc<Stats>,
    pub cache: Cache,
}

impl Resolver {
    pub fn new(
        filter: Filter,
        lists: Vec<PathBuf>,
        custom: Custom,
        upstream: SocketAddr,
        block_mode: BlockMode,
        stats: Arc<Stats>,
        cache: Cache,
    ) -> Self {
        Self {
            filter: RwLock::new(filter),
            lists,
            custom: Mutex::new(custom),
            upstream,
            block_mode,
            stats,
            cache,
        }
    }

    pub fn matcher(&self) -> Arc<dyn DomainMatcher> {
        self.filter
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .matcher
            .clone()
    }

    /// Jalankan `f` dengan filter aktif (daftar, waktu muat, dsb.).
    pub fn with_filter<T>(&self, f: impl FnOnce(&Filter) -> T) -> T {
        f(&self.filter.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Jalankan `f` dengan aturan kustom.
    pub fn with_custom<T>(&self, f: impl FnOnce(&Custom) -> T) -> T {
        f(&self.custom.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Baca ulang semua daftar dari disk. Filter lama tetap dipakai kalau gagal.
    pub fn reload(&self) -> Result<()> {
        let fresh = self.with_custom(|custom| lists::load(&self.lists, custom))?;
        *self.filter.write().unwrap_or_else(PoisonError::into_inner) = fresh;
        Ok(())
    }

    /// Pasang atau hapus aturan kustom, lalu bangun ulang filter.
    pub fn set_custom(&self, domain: &str, action: Option<Action>) -> Result<String> {
        let domain = self
            .custom
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set(domain, action)?;
        self.reload()?;
        Ok(domain)
    }

    /// Proses satu paket DNS mentah; `None` berarti tidak ada jawaban.
    pub async fn resolve(&self, packet: &[u8], client: IpAddr) -> Option<Vec<u8>> {
        let started = Instant::now();
        let record = |name: &str, qtype: String, outcome, cached| {
            self.stats.record(Entry {
                ts: now_ms(),
                domain: name.trim_end_matches('.').to_ascii_lowercase(),
                qtype,
                client,
                outcome,
                micros: started.elapsed().as_micros() as u64,
                cached,
            })
        };

        let request = match Message::from_bytes(packet) {
            Ok(m) => m,
            Err(e) => {
                debug!("paket tidak valid: {e}");
                record("-", "-".into(), Outcome::Failed, false);
                return None;
            }
        };

        // Bukan query standar dengan tepat satu pertanyaan: teruskan apa adanya.
        if request.message_type() != MessageType::Query || request.queries().len() != 1 {
            let first = request.queries().first();
            let name = first
                .map(|q| q.name().to_ascii())
                .unwrap_or_else(|| "-".into());
            let qtype = first
                .map(|q| q.query_type().to_string())
                .unwrap_or_else(|| "-".into());
            let reply = self.forward(packet).await;
            let outcome = if reply.is_some() {
                Outcome::Allowed
            } else {
                Outcome::Failed
            };
            record(&name, qtype, outcome, false);
            return reply;
        }

        let query = &request.queries()[0];
        let name = query.name().to_ascii();
        let qtype = query.query_type();

        match self.matcher().check(&name) {
            Verdict::Blocked => {
                debug!(%name, %qtype, %client, "BLOCKED");
                record(&name, qtype.to_string(), Outcome::Blocked, false);
                match self.blocked_response(&request) {
                    Ok(bytes) => Some(bytes),
                    Err(e) => {
                        warn!("gagal membuat respons blokir: {e}");
                        None
                    }
                }
            }
            verdict => {
                let passed = if verdict == Verdict::Exception {
                    Outcome::Exception
                } else {
                    Outcome::Allowed
                };
                let key = Key::of(query);
                if let Some(bytes) = self.cache.get(&key, request.id()) {
                    debug!(%name, %qtype, %client, "CACHED");
                    record(&name, qtype.to_string(), passed, true);
                    return Some(bytes);
                }
                let reply = self.forward(packet).await;
                match &reply {
                    Some(bytes) => {
                        debug!(%name, %qtype, %client, "FORWARD");
                        self.cache.put(key, bytes);
                        record(&name, qtype.to_string(), passed, false);
                    }
                    None => record(&name, qtype.to_string(), Outcome::Failed, false),
                }
                reply
            }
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
pub mod tests {
    use super::*;
    use hickory_proto::op::Query;
    use hickory_proto::rr::Name;
    use sinkhole_filter::{parse_list, TrieMatcher};
    use std::str::FromStr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    const LIST: &str = "||ads.test^\n||tracker.test^\n@@||ok.tracker.test^\n";
    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// Upstream palsu: menjawab setiap query dengan A 10.0.0.1, TTL 300,
    /// dan menghitung berapa kali ia dihubungi.
    pub async fn fake_upstream() -> (SocketAddr, Arc<AtomicUsize>) {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok((n, peer)) = sock.recv_from(&mut buf).await {
                counter.fetch_add(1, Ordering::SeqCst);
                let req = Message::from_bytes(&buf[..n]).unwrap();
                let q = req.queries()[0].clone();
                let mut resp = Message::new();
                resp.set_id(req.id())
                    .set_message_type(MessageType::Response)
                    .set_recursion_available(true);
                resp.add_answer(Record::from_rdata(
                    q.name().clone(),
                    300,
                    RData::A(Ipv4Addr::new(10, 0, 0, 1).into()),
                ));
                resp.add_query(q);
                let _ = sock.send_to(&resp.to_vec().unwrap(), peer).await;
            }
        });
        (addr, hits)
    }

    pub fn resolver(upstream: SocketAddr, mode: BlockMode) -> Arc<Resolver> {
        let matcher = TrieMatcher::from_rules(parse_list(LIST));
        let filter = Filter {
            matcher: Arc::new(matcher),
            lists: vec![],
            loaded_at: 0,
            load_ms: 0,
        };
        Arc::new(Resolver::new(
            filter,
            vec![],
            Custom::default(),
            upstream,
            mode,
            Arc::new(Stats::default()),
            Cache::new(100),
        ))
    }

    pub fn query(name: &str, qtype: RecordType) -> Vec<u8> {
        let mut m = Message::new();
        m.set_id(7)
            .set_recursion_desired(true)
            .add_query(Query::query(Name::from_str(name).unwrap(), qtype));
        m.to_vec().unwrap()
    }

    async fn ask(r: &Resolver, name: &str, qtype: RecordType) -> Message {
        let reply = r
            .resolve(&query(name, qtype), LOCAL)
            .await
            .expect("ada jawaban");
        Message::from_bytes(&reply).unwrap()
    }

    fn first_a(m: &Message) -> Option<Ipv4Addr> {
        m.answers().iter().find_map(|r| match r.data() {
            Some(RData::A(a)) => Some(a.0),
            _ => None,
        })
    }

    #[test]
    fn truncated_flag() {
        assert!(is_truncated(&[0, 0, 0x02]));
        assert!(!is_truncated(&[0, 0, 0x00]));
        assert!(!is_truncated(&[0]));
    }

    #[tokio::test]
    async fn blocked_names_get_nxdomain_without_upstream() {
        let (up, hits) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);

        let m = ask(&r, "cdn.ads.test.", RecordType::A).await;
        assert_eq!(m.id(), 7);
        assert_eq!(m.response_code(), ResponseCode::NXDomain);
        assert!(m.answers().is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        let c = r.stats.counters();
        assert_eq!((c.total, c.blocked), (1, 1));
        assert_eq!(r.stats.recent(1, None, None)[0].domain, "cdn.ads.test");
    }

    #[tokio::test]
    async fn null_mode_answers_unspecified_addresses() {
        let (up, _) = fake_upstream().await;
        let r = resolver(up, BlockMode::Null);

        let a = ask(&r, "ads.test.", RecordType::A).await;
        assert_eq!(a.response_code(), ResponseCode::NoError);
        assert_eq!(first_a(&a), Some(Ipv4Addr::UNSPECIFIED));

        let aaaa = ask(&r, "ads.test.", RecordType::AAAA).await;
        assert!(
            matches!(aaaa.answers()[0].data(), Some(RData::AAAA(x)) if x.0 == Ipv6Addr::UNSPECIFIED)
        );

        let mx = ask(&r, "ads.test.", RecordType::MX).await;
        assert_eq!(mx.response_code(), ResponseCode::NXDomain);
    }

    #[tokio::test]
    async fn allowed_names_are_forwarded_then_cached() {
        let (up, hits) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);

        let first = ask(&r, "example.com.", RecordType::A).await;
        assert_eq!(first_a(&first), Some(Ipv4Addr::new(10, 0, 0, 1)));
        let second = ask(&r, "EXAMPLE.com.", RecordType::A).await;
        assert_eq!(first_a(&second), Some(Ipv4Addr::new(10, 0, 0, 1)));
        assert_eq!(second.id(), 7);

        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "query kedua dijawab dari cache"
        );
        let c = r.stats.counters();
        assert_eq!((c.total, c.allowed, c.cached), (2, 2, 1));
        assert!(r.stats.recent(1, None, None)[0].cached);
    }

    #[tokio::test]
    async fn exceptions_are_forwarded_and_counted() {
        let (up, hits) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);

        let m = ask(&r, "api.ok.tracker.test.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NoError);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(r.stats.counters().exception, 1);
        assert_eq!(r.stats.recent(1, None, None)[0].outcome, Outcome::Exception);
    }

    #[tokio::test]
    async fn custom_rules_apply_immediately() {
        let (up, _) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);

        r.set_custom("Example.com", Some(Action::Block)).unwrap();
        let m = ask(&r, "www.example.com.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NXDomain);

        r.set_custom("example.com", None).unwrap();
        let m = ask(&r, "www.example.com.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NoError);

        // Pengecualian kustom menang atas blokir kustom di domain induk.
        r.set_custom("ads.test", Some(Action::Block)).unwrap();
        r.set_custom("cdn.ads.test", Some(Action::Allow)).unwrap();
        let m = ask(&r, "x.ads.test.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NXDomain);
        let m = ask(&r, "img.cdn.ads.test.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NoError);
        assert!(r.set_custom("bukan domain", Some(Action::Block)).is_err());
    }

    #[tokio::test]
    async fn garbage_is_counted_as_failed() {
        let (up, _) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);
        assert!(r.resolve(b"\x01\x02\x03", LOCAL).await.is_none());
        assert_eq!(r.stats.counters().failed, 1);
    }

    #[tokio::test]
    async fn silent_upstream_counts_as_failed() {
        // Socket yang tidak pernah menjawab.
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let r = resolver(silent.local_addr().unwrap(), BlockMode::NxDomain);
        assert!(r
            .resolve(&query("example.com.", RecordType::A), LOCAL)
            .await
            .is_none());
        let c = r.stats.counters();
        assert_eq!((c.total, c.failed), (1, 1));
    }

    #[tokio::test]
    async fn tcp_clients_can_pipeline_queries() {
        let (up, _) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(crate::stream::serve_tcp(listener, r.clone()));

        let mut stream = TcpStream::connect(addr).await.unwrap();
        for name in ["ads.test.", "tracker.test."] {
            let q = query(name, RecordType::A);
            stream
                .write_all(&(q.len() as u16).to_be_bytes())
                .await
                .unwrap();
            stream.write_all(&q).await.unwrap();
            let mut len = [0u8; 2];
            stream.read_exact(&mut len).await.unwrap();
            let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
            stream.read_exact(&mut buf).await.unwrap();
            let reply = Message::from_bytes(&buf).unwrap();
            assert_eq!(reply.response_code(), ResponseCode::NXDomain);
        }
        assert_eq!(r.stats.counters().blocked, 2);
    }

    #[tokio::test]
    async fn udp_server_round_trip() {
        let (up, _) = fake_upstream().await;
        let r = resolver(up, BlockMode::NxDomain);
        let server = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let addr = server.local_addr().unwrap();
        tokio::spawn(crate::udp::serve(server, r));

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client
            .send_to(&query("example.com.", RecordType::A), addr)
            .await
            .unwrap();
        let mut buf = [0u8; 512];
        let (n, _) = timeout(Duration::from_secs(2), client.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let m = Message::from_bytes(&buf[..n]).unwrap();
        assert_eq!(first_a(&m), Some(Ipv4Addr::new(10, 0, 0, 1)));
    }
}
