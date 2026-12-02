//! DNS over QUIC (RFC 9250), ALPN `doq`, satu query per stream.

use crate::dns::Resolver;
use anyhow::{Context, Result};
use quinn::crypto::rustls::QuicServerConfig;
use std::sync::Arc;
use tracing::{debug, info};

const MAX_MSG: usize = 65_535;

pub async fn serve(endpoint: quinn::Endpoint, resolver: Arc<Resolver>) -> Result<()> {
    info!(addr = %endpoint.local_addr()?, "DoQ siap");
    while let Some(incoming) = endpoint.accept().await {
        let resolver = resolver.clone();
        tokio::spawn(async move {
            let conn = match incoming.await {
                Ok(c) => c,
                Err(e) => {
                    debug!("handshake QUIC gagal: {e}");
                    return;
                }
            };
            let peer = conn.remote_address().ip();
            loop {
                let (mut send, mut recv) = match conn.accept_bi().await {
                    Ok(s) => s,
                    Err(_) => break,
                };
                let resolver = resolver.clone();
                tokio::spawn(async move {
                    let mut len_buf = [0u8; 2];
                    if recv.read_exact(&mut len_buf).await.is_err() {
                        return;
                    }
                    let len = u16::from_be_bytes(len_buf) as usize;
                    if len == 0 || len > MAX_MSG {
                        return;
                    }
                    let mut packet = vec![0u8; len];
                    if recv.read_exact(&mut packet).await.is_err() {
                        return;
                    }
                    if let Some(reply) = resolver.resolve(&packet, peer).await {
                        if reply.len() <= MAX_MSG {
                            let _ = send.write_all(&(reply.len() as u16).to_be_bytes()).await;
                            let _ = send.write_all(&reply).await;
                        }
                    }
                    let _ = send.finish();
                });
            }
        });
    }
    Ok(())
}

/// Bangun endpoint QUIC dari `rustls::ServerConfig` yang sudah ber-ALPN `doq`.
pub fn endpoint(addr: std::net::SocketAddr, tls: rustls::ServerConfig) -> Result<quinn::Endpoint> {
    let crypto = QuicServerConfig::try_from(tls).context("konfigurasi TLS QUIC tidak valid")?;
    let server_config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    quinn::Endpoint::server(server_config, addr)
        .with_context(|| format!("gagal bind DoQ di {addr}"))
}
