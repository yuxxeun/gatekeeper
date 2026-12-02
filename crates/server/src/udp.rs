//! Listener DNS over UDP.

use crate::dns::Resolver;
use anyhow::Result;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tracing::{error, info};

pub async fn serve(socket: Arc<UdpSocket>, resolver: Arc<Resolver>) -> Result<()> {
    info!(addr = %socket.local_addr()?, "DNS UDP siap");
    let mut buf = vec![0u8; 65_535];
    loop {
        let (n, peer) = match socket.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(e) => {
                error!("recv_from UDP gagal: {e}");
                continue;
            }
        };
        let packet = buf[..n].to_vec();
        let resolver = resolver.clone();
        let socket = socket.clone();
        tokio::spawn(async move {
            if let Some(reply) = resolver.resolve(&packet, peer.ip()).await {
                if let Err(e) = socket.send_to(&reply, peer).await {
                    error!("send_to {peer} gagal: {e}");
                }
            }
        });
    }
}
