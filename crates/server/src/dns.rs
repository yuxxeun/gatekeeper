//! Logika inti: terima query, cek filter, blokir atau teruskan ke upstream.
//! Melayani klien lewat UDP dan TCP; jawaban UDP yang terpotong (bit TC)
//! diteruskan apa adanya supaya klien mengulang lewat TCP.

use crate::cache::{Cache, Key};
use crate::config::BlockMode;
use crate::lists::{self, Action, Custom, Filter};
use crate::stats::{now_ms, Entry, Outcome, Stats};
use anyhow::Result;
use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::{RData, Record, RecordType};
use hickory_proto::serialize::binary::BinDecodable;
use sinkhole_filter::{DomainMatcher, Verdict};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;
use tracing::{debug, error, warn};

const BLOCKED_TTL: u32 = 60;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(3);
const TCP_IDLE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Udp,
    Tcp,
}

pub struct Handler {
    pub filter: RwLock<Filter>,
    pub lists: Vec<PathBuf>,
    pub listen: SocketAddr,
    pub upstream: SocketAddr,
    pub block_mode: BlockMode,
    pub stats: Stats,
    pub cache: Cache,
    pub custom: Mutex<Custom>,
}

impl Handler {
    pub fn matcher(&self) -> Arc<dyn DomainMatcher> {
        self.filter
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .matcher
            .clone()
    }

    /// Baca ulang semua daftar dari disk. Filter lama tetap dipakai kalau gagal.
    pub fn reload(&self) -> Result<()> {
        let custom = self.custom.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = lists::load(&self.lists, &custom)?;
        drop(custom);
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

    /// Proses satu paket DNS mentah dan kembalikan paket jawabannya.
    /// `None` berarti tidak ada jawaban yang dikirim (paket rusak / timeout).
    pub async fn handle(&self, packet: &[u8], client: IpAddr, via: Transport) -> Option<Vec<u8>> {
        let started = Instant::now();
        let request = match Message::from_bytes(packet) {
            Ok(m) => m,
            Err(e) => {
                debug!("paket tidak valid: {e}");
                return None;
            }
        };

        // Hanya tangani query standar dengan tepat satu pertanyaan.
        if request.message_type() != MessageType::Query || request.queries().len() != 1 {
            return self.forward(packet, via).await;
        }

        let query = &request.queries()[0];
        let name = query.name().to_ascii();
        let qtype = query.query_type();

        let mut cached = false;
        let (reply, outcome) = match self.matcher().check(&name) {
            Verdict::Blocked => {
                debug!(%name, %qtype, "BLOCKED");
                match self.blocked_response(&request) {
                    Ok(bytes) => (Some(bytes), Outcome::Blocked),
                    Err(e) => {
                        warn!("gagal membuat respons blokir: {e}");
                        (None, Outcome::Failed)
                    }
                }
            }
            verdict => {
                let key = Key::of(query);
                let reply = match self.cache.get(&key, request.id()) {
                    Some(hit) => {
                        debug!(%name, %qtype, "CACHE");
                        cached = true;
                        Some(hit)
                    }
                    None => {
                        debug!(%name, %qtype, "FORWARD");
                        let reply = self.forward(packet, via).await;
                        if let Some(r) = &reply {
                            self.cache.put(key, r);
                        }
                        reply
                    }
                };
                let outcome = match (&reply, verdict) {
                    (None, _) => Outcome::Failed,
                    (_, Verdict::Exception) => Outcome::Exception,
                    _ => Outcome::Allowed,
                };
                (reply, outcome)
            }
        };

        self.stats.record(Entry {
            ts: now_ms(),
            domain: name.trim_end_matches('.').to_ascii_lowercase(),
            qtype: qtype.to_string(),
            client,
            outcome,
            micros: started.elapsed().as_micros() as u64,
            cached,
        });
        reply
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

    /// Teruskan paket apa adanya ke upstream lewat transport yang sama
    /// dengan yang dipakai klien.
    async fn forward(&self, packet: &[u8], via: Transport) -> Option<Vec<u8>> {
        let result = match via {
            Transport::Udp => timeout(UPSTREAM_TIMEOUT, self.forward_udp(packet)).await,
            Transport::Tcp => timeout(UPSTREAM_TIMEOUT, self.forward_tcp(packet)).await,
        };
        match result {
            Ok(Ok(bytes)) => Some(bytes),
            Ok(Err(e)) => {
                warn!("upstream gagal: {e}");
                None
            }
            Err(_) => {
                warn!("upstream timeout ({via:?})");
                None
            }
        }
    }

    async fn forward_udp(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let bind: SocketAddr = if self.upstream.is_ipv6() {
            "[::]:0".parse()?
        } else {
            "0.0.0.0:0".parse()?
        };
        let sock = UdpSocket::bind(bind).await?;
        sock.send_to(packet, self.upstream).await?;
        let mut buf = vec![0u8; 4096];
        let (n, _) = sock.recv_from(&mut buf).await?;
        buf.truncate(n);
        Ok(buf)
    }

    async fn forward_tcp(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let mut stream = TcpStream::connect(self.upstream).await?;
        write_frame(&mut stream, packet).await?;
        Ok(read_frame(&mut stream).await?)
    }
}

async fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len).await?;
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    stream.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_frame(stream: &mut TcpStream, msg: &[u8]) -> Result<()> {
    let len = u16::try_from(msg.len())?;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(msg).await?;
    Ok(())
}

pub async fn serve_udp(socket: UdpSocket, handler: Arc<Handler>) {
    let socket = Arc::new(socket);
    let mut buf = [0u8; 4096];
    loop {
        let (n, peer) = match socket.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(e) => {
                error!("recv_from gagal: {e}");
                continue;
            }
        };
        let packet = buf[..n].to_vec();
        let handler = handler.clone();
        let socket = socket.clone();
        tokio::spawn(async move {
            if let Some(reply) = handler.handle(&packet, peer.ip(), Transport::Udp).await {
                if let Err(e) = socket.send_to(&reply, peer).await {
                    error!("send_to {peer} gagal: {e}");
                }
            }
        });
    }
}

pub async fn serve_tcp(listener: TcpListener, handler: Arc<Handler>) {
    loop {
        let (mut stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                error!("accept gagal: {e}");
                continue;
            }
        };
        let handler = handler.clone();
        tokio::spawn(async move {
            // Satu koneksi boleh membawa beberapa query berurutan.
            while let Ok(Ok(packet)) = timeout(TCP_IDLE, read_frame(&mut stream)).await {
                let Some(reply) = handler.handle(&packet, peer.ip(), Transport::Tcp).await else {
                    break;
                };
                if let Err(e) = write_frame(&mut stream, &reply).await {
                    debug!("tulis TCP ke {peer} gagal: {e}");
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::Query;
    use hickory_proto::rr::Name;
    use sinkhole_filter::{parse_list, HashSetMatcher};
    use std::str::FromStr;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const LIST: &str = "||ads.test^\n||tracker.test^\n@@||ok.tracker.test^\n";
    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// Upstream palsu: menjawab setiap query dengan A 10.0.0.1, TTL 300,
    /// dan menghitung berapa kali ia dihubungi.
    async fn fake_upstream() -> (SocketAddr, Arc<AtomicUsize>) {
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

    fn handler(upstream: SocketAddr, mode: BlockMode) -> Arc<Handler> {
        let matcher = HashSetMatcher::from_rules(parse_list(LIST));
        Arc::new(Handler {
            filter: RwLock::new(Filter {
                matcher: Arc::new(matcher),
                lists: vec![],
                loaded_at: 0,
                load_ms: 0,
            }),
            lists: vec![],
            listen: "127.0.0.1:0".parse().unwrap(),
            upstream,
            block_mode: mode,
            stats: Stats::default(),
            cache: Cache::new(100),
            custom: Mutex::new(Custom::default()),
        })
    }

    fn query(name: &str, qtype: RecordType) -> Vec<u8> {
        let mut m = Message::new();
        m.set_id(7)
            .set_recursion_desired(true)
            .add_query(Query::query(Name::from_str(name).unwrap(), qtype));
        m.to_vec().unwrap()
    }

    async fn ask(h: &Handler, name: &str, qtype: RecordType) -> Message {
        let reply = h
            .handle(&query(name, qtype), LOCAL, Transport::Udp)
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

    #[tokio::test]
    async fn blocked_names_get_nxdomain_without_upstream() {
        let (up, hits) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);

        let m = ask(&h, "cdn.ads.test.", RecordType::A).await;
        assert_eq!(m.id(), 7);
        assert_eq!(m.response_code(), ResponseCode::NXDomain);
        assert!(m.answers().is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        let c = h.stats.counters();
        assert_eq!((c.total, c.blocked), (1, 1));
        assert_eq!(h.stats.recent(1, None, None)[0].domain, "cdn.ads.test");
    }

    #[tokio::test]
    async fn null_mode_answers_unspecified_addresses() {
        let (up, _) = fake_upstream().await;
        let h = handler(up, BlockMode::Null);

        let a = ask(&h, "ads.test.", RecordType::A).await;
        assert_eq!(a.response_code(), ResponseCode::NoError);
        assert_eq!(first_a(&a), Some(Ipv4Addr::UNSPECIFIED));

        let aaaa = ask(&h, "ads.test.", RecordType::AAAA).await;
        assert!(
            matches!(aaaa.answers()[0].data(), Some(RData::AAAA(x)) if x.0 == Ipv6Addr::UNSPECIFIED)
        );

        let mx = ask(&h, "ads.test.", RecordType::MX).await;
        assert_eq!(mx.response_code(), ResponseCode::NXDomain);
    }

    #[tokio::test]
    async fn allowed_names_are_forwarded_then_cached() {
        let (up, hits) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);

        let first = ask(&h, "example.com.", RecordType::A).await;
        assert_eq!(first_a(&first), Some(Ipv4Addr::new(10, 0, 0, 1)));
        let second = ask(&h, "EXAMPLE.com.", RecordType::A).await;
        assert_eq!(first_a(&second), Some(Ipv4Addr::new(10, 0, 0, 1)));
        assert_eq!(second.id(), 7);

        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "query kedua dijawab dari cache"
        );
        let c = h.stats.counters();
        assert_eq!((c.total, c.allowed, c.cached), (2, 2, 1));
        assert!(h.stats.recent(1, None, None)[0].cached);
    }

    #[tokio::test]
    async fn exceptions_are_forwarded_and_counted() {
        let (up, hits) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);

        let m = ask(&h, "api.ok.tracker.test.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NoError);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(h.stats.counters().exception, 1);
        assert_eq!(h.stats.recent(1, None, None)[0].outcome, Outcome::Exception);
    }

    #[tokio::test]
    async fn custom_rules_apply_immediately() {
        let (up, _) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);

        h.set_custom("Example.com", Some(Action::Block)).unwrap();
        let m = ask(&h, "www.example.com.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NXDomain);

        h.set_custom("example.com", None).unwrap();
        let m = ask(&h, "www.example.com.", RecordType::A).await;
        assert_eq!(m.response_code(), ResponseCode::NoError);

        h.set_custom("cdn.ads.test", Some(Action::Allow)).unwrap();
        let m = ask(&h, "cdn.ads.test.", RecordType::A).await;
        assert_eq!(
            m.response_code(),
            ResponseCode::NoError,
            "pengecualian kustom menang"
        );
        assert!(h.set_custom("bukan domain", Some(Action::Block)).is_err());
    }

    #[tokio::test]
    async fn garbage_is_dropped() {
        let (up, _) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);
        assert!(h
            .handle(b"\x01\x02\x03", LOCAL, Transport::Udp)
            .await
            .is_none());
        assert_eq!(h.stats.counters().total, 0);
    }

    #[tokio::test]
    async fn silent_upstream_counts_as_failed() {
        // Socket yang tidak pernah menjawab.
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let h = handler(silent.local_addr().unwrap(), BlockMode::NxDomain);
        assert!(h
            .handle(&query("example.com.", RecordType::A), LOCAL, Transport::Udp)
            .await
            .is_none());
        let c = h.stats.counters();
        assert_eq!((c.total, c.failed), (1, 1));
    }

    #[tokio::test]
    async fn tcp_clients_can_pipeline_queries() {
        let (up, _) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve_tcp(listener, h.clone()));

        let mut stream = TcpStream::connect(addr).await.unwrap();
        for name in ["ads.test.", "tracker.test."] {
            write_frame(&mut stream, &query(name, RecordType::A))
                .await
                .unwrap();
            let reply = Message::from_bytes(&read_frame(&mut stream).await.unwrap()).unwrap();
            assert_eq!(reply.response_code(), ResponseCode::NXDomain);
        }
        assert_eq!(h.stats.counters().blocked, 2);
    }

    #[tokio::test]
    async fn udp_server_round_trip() {
        let (up, _) = fake_upstream().await;
        let h = handler(up, BlockMode::NxDomain);
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = server.local_addr().unwrap();
        tokio::spawn(serve_udp(server, h));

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
