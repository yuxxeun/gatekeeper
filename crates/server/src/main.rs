mod api;
mod cache;
mod config;
mod dns;
mod lists;
mod stats;

use anyhow::{Context, Result};
use config::{Config, USAGE};
use dns::Handler;
use std::sync::{Arc, RwLock};
use tokio::net::{TcpListener, UdpSocket};
use tracing::{error, info, warn};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let Some(cfg) = Config::from_args(std::env::args().skip(1))? else {
        print!("{USAGE}");
        return Ok(());
    };

    let custom = lists::Custom::open(cfg.custom.clone())?;
    let filter = lists::load(&cfg.lists, &custom)?;
    let handler = Arc::new(Handler {
        filter: RwLock::new(filter),
        lists: cfg.lists.clone(),
        listen: cfg.listen,
        upstream: cfg.upstream,
        block_mode: cfg.block_mode,
        stats: stats::Stats::default(),
        cache: cache::Cache::new(cfg.cache_size),
        custom: std::sync::Mutex::new(custom),
    });

    let udp = UdpSocket::bind(cfg.listen)
        .await
        .with_context(|| format!("gagal bind UDP {}", cfg.listen))?;
    let tcp = TcpListener::bind(cfg.listen)
        .await
        .with_context(|| format!("gagal bind TCP {}", cfg.listen))?;
    info!(listen = %cfg.listen, upstream = %cfg.upstream, "sinkhole berjalan (UDP + TCP)");
    tokio::spawn(dns::serve_tcp(tcp, handler.clone()));

    if let Some(addr) = cfg.http {
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("gagal bind HTTP {addr}"))?;
        info!("dashboard: http://{addr}");
        if !cfg.web.join("index.html").exists() {
            warn!(web = %cfg.web.display(), "build dashboard tidak ditemukan; API tetap jalan");
        }
        let (handler, web) = (handler.clone(), cfg.web.clone());
        tokio::spawn(async move {
            if let Err(e) = api::serve(listener, handler, web).await {
                error!("server HTTP berhenti: {e:#}");
            }
        });
    }

    dns::serve_udp(udp, handler).await;
    Ok(())
}
