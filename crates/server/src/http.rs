//! HTTP/1.1 minimal: dashboard statistik, JSON API, dan DoH (RFC 8484).
//! Bisa jalan polos (di belakang reverse proxy) atau langsung dengan TLS.

use crate::dns::Resolver;
use crate::stats::Stats;
use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tracing::{debug, error, info};

const MAX_HEADER: usize = 64 * 1024;
const MAX_BODY: usize = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const DASHBOARD: &str = include_str!("../assets/dashboard.html");

pub async fn serve(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    resolver: Arc<Resolver>,
    stats: Arc<Stats>,
) -> Result<()> {
    let scheme = if tls.is_some() { "https" } else { "http" };
    info!(addr = %listener.local_addr()?, scheme, "HTTP/dashboard siap");
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                error!("accept HTTP gagal: {e}");
                continue;
            }
        };
        let tls = tls.clone();
        let resolver = resolver.clone();
        let stats = stats.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_conn(stream, tls, resolver, stats, peer.ip()).await {
                debug!("HTTP {peer} selesai: {e}");
            }
        });
    }
}

async fn handle_conn(
    stream: TcpStream,
    tls: Option<TlsAcceptor>,
    resolver: Arc<Resolver>,
    stats: Arc<Stats>,
    peer: IpAddr,
) -> Result<()> {
    stream.set_nodelay(true).ok();
    match tls {
        Some(acceptor) => {
            let mut stream = timeout(Duration::from_secs(10), acceptor.accept(stream))
                .await
                .context("timeout handshake TLS")??;
            handle_io(&mut stream, resolver, stats, peer).await
        }
        None => {
            let mut stream = stream;
            handle_io(&mut stream, resolver, stats, peer).await
        }
    }
}

async fn handle_io<S>(
    stream: &mut S,
    resolver: Arc<Resolver>,
    stats: Arc<Stats>,
    peer: IpAddr,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let req = read_request(stream).await?;
    let resp = route(req, resolver, stats, peer).await;
    timeout(IO_TIMEOUT, stream.write_all(&resp))
        .await
        .context("timeout tulis HTTP")??;
    stream.flush().await?;
    Ok(())
}

struct Request {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

async fn read_request<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Request> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = timeout(IO_TIMEOUT, stream.read(&mut chunk))
            .await
            .context("timeout baca HTTP")??;
        if n == 0 {
            bail!("koneksi ditutup sebelum request lengkap");
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > MAX_HEADER {
            bail!("header HTTP terlalu besar");
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().context("request line kosong")?.to_string();
    let target = parts.next().context("target HTTP kosong")?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut content_length = 0usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    if content_length > MAX_BODY {
        bail!("body HTTP terlalu besar");
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = timeout(IO_TIMEOUT, stream.read(&mut chunk))
            .await
            .context("timeout baca body")??;
        if n == 0 {
            bail!("body terpotong");
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    Ok(Request {
        method,
        path,
        query,
        body,
    })
}

async fn route(req: Request, resolver: Arc<Resolver>, stats: Arc<Stats>, peer: IpAddr) -> Vec<u8> {
    if req.method == "OPTIONS" {
        return response("204 No Content", "text/plain", &[], b"");
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => response(
            "200 OK",
            "text/html; charset=utf-8",
            &[],
            DASHBOARD.as_bytes(),
        ),
        ("GET", "/api/stats") => {
            let body = serde_json::to_vec(&stats.snapshot()).unwrap_or_else(|_| b"{}".to_vec());
            response(
                "200 OK",
                "application/json",
                &[("Cache-Control", "no-store")],
                &body,
            )
        }
        ("GET", "/healthz") => response("200 OK", "text/plain", &[], b"ok"),
        ("GET", "/favicon.ico") => response("204 No Content", "text/plain", &[], b""),
        ("GET", "/dns-query") => {
            let Some(encoded) = req.query.split('&').find_map(|p| p.strip_prefix("dns=")) else {
                return response("400 Bad Request", "text/plain", &[], b"parameter dns wajib");
            };
            let encoded = encoded.trim_end_matches('=').replace("%3D", "");
            let Ok(packet) = URL_SAFE_NO_PAD.decode(encoded.as_bytes()) else {
                return response(
                    "400 Bad Request",
                    "text/plain",
                    &[],
                    b"base64url tidak valid",
                );
            };
            doh(&resolver, &packet, peer).await
        }
        ("POST", "/dns-query") => doh(&resolver, &req.body, peer).await,
        _ => response("404 Not Found", "text/plain", &[], b"tidak ditemukan"),
    }
}

async fn doh(resolver: &Resolver, packet: &[u8], peer: IpAddr) -> Vec<u8> {
    if packet.len() < 12 || packet.len() > 65_535 {
        return response(
            "400 Bad Request",
            "text/plain",
            &[],
            b"paket DNS tidak valid",
        );
    }
    match resolver.resolve(packet, peer).await {
        Some(reply) => response(
            "200 OK",
            "application/dns-message",
            &[("Cache-Control", "max-age=60")],
            &reply,
        ),
        None => response("502 Bad Gateway", "text/plain", &[], b"upstream gagal"),
    }
}

fn response(status: &str, content_type: &str, extra: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
