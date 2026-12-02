//! Framing DNS klasik: panjang 2 byte big-endian sebelum setiap pesan.
//! Dipakai oleh DNS-over-TCP dan DNS-over-TLS.

use crate::dns::Resolver;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

const IDLE: Duration = Duration::from_secs(30);
const MAX_MSG: usize = 65_535;

pub async fn serve_conn<S>(mut stream: S, resolver: Arc<Resolver>, peer: IpAddr)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let mut len_buf = [0u8; 2];
        match timeout(IDLE, stream.read_exact(&mut len_buf)).await {
            Ok(Ok(_)) => {}
            _ => break,
        }
        let len = u16::from_be_bytes(len_buf) as usize;
        if len == 0 || len > MAX_MSG {
            break;
        }
        let mut packet = vec![0u8; len];
        if timeout(IDLE, stream.read_exact(&mut packet)).await.is_err() {
            break;
        }
        let Some(reply) = resolver.resolve(&packet, peer).await else {
            continue;
        };
        if reply.len() > MAX_MSG {
            break;
        }
        let reply_len = (reply.len() as u16).to_be_bytes();
        let write = async {
            stream.write_all(&reply_len).await?;
            stream.write_all(&reply).await?;
            stream.flush().await
        };
        if timeout(IDLE, write).await.is_err() {
            break;
        }
    }
}
