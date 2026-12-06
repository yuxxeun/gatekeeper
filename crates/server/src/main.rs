mod api;
mod cache;
mod config;
mod dns;
mod doq;
mod framed;
mod http;
mod lists;
mod stats;
mod stream;
mod tls;
mod udp;

use anyhow::{Context, Result};
use api::App;
use cache::Cache;
use config::{Config, USAGE};
use dns::Resolver;
use lists::Custom;
use stats::Stats;
use std::sync::Arc;
use tokio::net::{TcpListener, UdpSocket};
use tokio::task::JoinSet;
use tracing::{info, warn};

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

    // Muat semua daftar blokir plus aturan kustom.
    let custom = Custom::open(cfg.custom.clone())?;
    let filter = lists::load(&cfg.lists, &custom)?;
    let resolver = Arc::new(Resolver::new(
        filter,
        cfg.lists.clone(),
        custom,
        cfg.upstream,
        cfg.block_mode,
        Arc::new(Stats::default()),
        Cache::new(cfg.cache_size),
    ));

    // Dashboard ReScript kalau sudah di-build, selain itu HTML bawaan.
    let web = cfg
        .web
        .join("index.html")
        .is_file()
        .then(|| cfg.web.clone());
    match &web {
        Some(dir) => info!(web = %dir.display(), "dashboard ReScript"),
        None => info!(
            web = %cfg.web.display(),
            "build dashboard tidak ditemukan; memakai dashboard bawaan"
        ),
    }
    let app = Arc::new(App {
        resolver: resolver.clone(),
        listen: cfg.listen,
        web,
    });

    // Siapkan TLS sekali, dipakai bersama oleh DoH, DoT, dan DoQ.
    let tls = if cfg.needs_tls() {
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
        let material =
            tls::CertKey::load_or_generate(cfg.tls_cert.as_deref(), cfg.tls_key.as_deref())?;
        if material.generated {
            warn!(
                "sertifikat self-signed dibuat otomatis; klien harus mempercayainya \
                 atau gunakan --tls-cert/--tls-key"
            );
        } else {
            info!("sertifikat TLS dimuat dari file");
        }
        Some(material)
    } else {
        None
    };

    let mut tasks: JoinSet<Result<()>> = JoinSet::new();

    // DNS UDP (wajib).
    let udp_socket = Arc::new(
        UdpSocket::bind(cfg.listen)
            .await
            .with_context(|| format!("gagal bind UDP {}", cfg.listen))?,
    );
    {
        let resolver = resolver.clone();
        tasks.spawn(udp::serve(udp_socket, resolver));
    }

    // DNS TCP.
    if let Some(addr) = cfg.tcp {
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("gagal bind TCP {addr}"))?;
        let resolver = resolver.clone();
        tasks.spawn(stream::serve_tcp(listener, resolver));
    }

    // Dashboard + DoH polos.
    if let Some(addr) = cfg.dashboard {
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("gagal bind dashboard {addr}"))?;
        tasks.spawn(http::serve(listener, None, app.clone()));
        info!(url = %format!("http://{addr}/"), "dashboard");
    }

    // DoH (HTTPS).
    if let Some(addr) = cfg.doh {
        let material = tls.as_ref().expect("TLS sudah disiapkan");
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("gagal bind DoH {addr}"))?;
        let acceptor = tokio_rustls::TlsAcceptor::from(material.server_config(&[b"http/1.1"])?);
        tasks.spawn(http::serve(listener, Some(acceptor), app.clone()));
        info!(url = %format!("https://{addr}/dns-query"), "DoH");
    }

    // DoT.
    if let Some(addr) = cfg.dot {
        let material = tls.as_ref().expect("TLS sudah disiapkan");
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("gagal bind DoT {addr}"))?;
        let acceptor = tokio_rustls::TlsAcceptor::from(material.server_config(&[b"dot"])?);
        let resolver = resolver.clone();
        tasks.spawn(stream::serve_dot(listener, acceptor, resolver));
    }

    // DoQ.
    if let Some(addr) = cfg.doq {
        let material = tls.as_ref().expect("TLS sudah disiapkan");
        let tls_config = material.server_config(&[b"doq"])?.as_ref().clone();
        let endpoint = doq::endpoint(addr, tls_config)?;
        let resolver = resolver.clone();
        tasks.spawn(doq::serve(endpoint, resolver));
    }

    info!(
        listen = %cfg.listen,
        upstream = %cfg.upstream,
        "gatekeeper berjalan"
    );

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("sinyal berhenti diterima");
        }
        Some(res) = tasks.join_next() => {
            match res {
                Ok(Ok(())) => warn!("salah satu listener berhenti"),
                Ok(Err(e)) => warn!("listener gagal: {e:#}"),
                Err(e) => warn!("task listener panik: {e}"),
            }
        }
    }
    tasks.abort_all();
    Ok(())
}
