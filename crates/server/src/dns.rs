//! Logika inti: terima query, cek filter, blokir atau teruskan ke upstream.

use crate::config::BlockMode;
use anyhow::Result;
use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::{RData, Record, RecordType};
use hickory_proto::serialize::binary::BinDecodable;
use sinkhole_filter::{DomainMatcher, Verdict};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::time::timeout;
use tracing::{debug, warn};

const BLOCKED_TTL: u32 = 60;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Handler {
    pub matcher: Arc<dyn DomainMatcher>,
    pub upstream: SocketAddr,
    pub block_mode: BlockMode,
}

impl Handler {
    /// Proses satu paket DNS mentah dan kembalikan paket jawabannya.
    /// `None` berarti tidak ada jawaban yang dikirim (paket rusak / timeout).
    pub async fn handle(&self, packet: &[u8]) -> Option<Vec<u8>> {
        let request = match Message::from_bytes(packet) {
            Ok(m) => m,
            Err(e) => {
                debug!("paket tidak valid: {e}");
                return None;
            }
        };

        // Hanya tangani query standar dengan tepat satu pertanyaan.
        if request.message_type() != MessageType::Query || request.queries().len() != 1 {
            return self.forward(packet).await;
        }

        let query = &request.queries()[0];
        let name = query.name().to_ascii();

        match self.matcher.check(&name) {
            Verdict::Blocked => {
                debug!(%name, qtype = %query.query_type(), "BLOCKED");
                match self.blocked_response(&request) {
                    Ok(bytes) => Some(bytes),
                    Err(e) => {
                        warn!("gagal membuat respons blokir: {e}");
                        None
                    }
                }
            }
            Verdict::Allowed | Verdict::Exception => {
                debug!(%name, qtype = %query.query_type(), "FORWARD");
                self.forward(packet).await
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

    /// Teruskan paket apa adanya ke upstream lewat UDP.
    /// TODO fase 2: fallback TCP kalau jawaban terpotong (TC bit).
    async fn forward(&self, packet: &[u8]) -> Option<Vec<u8>> {
        let result: Result<Vec<u8>> = async {
            let bind: SocketAddr = if self.upstream.is_ipv6() {
                "[::]:0".parse()?
            } else {
                "0.0.0.0:0".parse()?
            };
            let sock = UdpSocket::bind(bind).await?;
            sock.send_to(packet, self.upstream).await?;
            let mut buf = vec![0u8; 4096];
            let (n, _) = timeout(UPSTREAM_TIMEOUT, sock.recv_from(&mut buf)).await??;
            buf.truncate(n);
            Ok(buf)
        }
        .await;

        match result {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                warn!("upstream gagal: {e}");
                None
            }
        }
    }
}
