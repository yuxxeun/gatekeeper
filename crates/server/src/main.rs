mod config;
mod dns;

use anyhow::{Context, Result};
use config::{Config, USAGE};
use dns::Handler;
use sinkhole_filter::{parse_list, DomainMatcher, HashSetMatcher};
use std::sync::Arc;
use std::time::Instant;
use tokio::net::UdpSocket;
use tracing::{error, info};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let Some(cfg) = Config::from_args(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };

    // Muat semua daftar blokir.
    let started = Instant::now();
    let mut rules = Vec::new();
    for path in &cfg.lists {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("gagal membaca {}", path.display()))?;
        let parsed = parse_list(&text);
        info!(file = %path.display(), rules = parsed.len(), "daftar dimuat");
        rules.extend(parsed);
    }
    let matcher = HashSetMatcher::from_rules(rules);
    info!(
        unique_rules = matcher.rule_count(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "filter siap"
    );

    let handler = Arc::new(Handler {
        matcher: Arc::new(matcher),
        upstream: cfg.upstream,
        block_mode: cfg.block_mode,
    });

    let socket = Arc::new(
        UdpSocket::bind(cfg.listen)
            .await
            .with_context(|| format!("gagal bind {}", cfg.listen))?,
    );
    info!(listen = %cfg.listen, upstream = %cfg.upstream, "sinkhole berjalan");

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
            if let Some(reply) = handler.handle(&packet).await {
                if let Err(e) = socket.send_to(&reply, peer).await {
                    error!("send_to {peer} gagal: {e}");
                }
            }
        });
    }
}
