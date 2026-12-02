//! Listener DNS over TCP (plain) dan DNS over TLS.

use crate::dns::Resolver;
use crate::framed;
use anyhow::Result;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::time::{timeout, Duration};
use tokio_rustls::TlsAcceptor;
use tracing::{debug, error, info};

pub async fn serve_tcp(listener: TcpListener, resolver: Arc<Resolver>) -> Result<()> {
    info!(addr = %listener.local_addr()?, "DNS TCP siap");
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                error!("accept TCP gagal: {e}");
                continue;
            }
        };
        stream.set_nodelay(true).ok();
        let resolver = resolver.clone();
        tokio::spawn(async move {
            framed::serve_conn(stream, resolver, peer.ip()).await;
        });
    }
}

pub async fn serve_dot(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    resolver: Arc<Resolver>,
) -> Result<()> {
    info!(addr = %listener.local_addr()?, "DoT siap");
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                error!("accept DoT gagal: {e}");
                continue;
            }
        };
        stream.set_nodelay(true).ok();
        let acceptor = acceptor.clone();
        let resolver = resolver.clone();
        tokio::spawn(async move {
            let stream = match timeout(Duration::from_secs(10), acceptor.accept(stream)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    debug!("handshake TLS {peer} gagal: {e}");
                    return;
                }
                Err(_) => {
                    debug!("handshake TLS {peer} timeout");
                    return;
                }
            };
            framed::serve_conn(stream, resolver, peer.ip()).await;
        });
    }
}
