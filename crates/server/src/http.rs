//! HTTP/1.1 minimal: dashboard, JSON API, dan DoH (RFC 8484).
//! Bisa jalan polos (di belakang reverse proxy) atau langsung dengan TLS.
//!
//! Dashboard: build ReScript dari `--web` kalau ada, selain itu dashboard
//! HTML bawaan yang tertanam di binary.

use crate::api::{self, App};
use crate::dns::Resolver;
use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use std::net::IpAddr;
use std::path::Path;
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
/// CORS hanya untuk endpoint publik yang aman: DoH dan statistik baca-saja.
const CORS: [(&str, &str); 3] = [
    ("Access-Control-Allow-Origin", "*"),
    ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
    ("Access-Control-Allow-Headers", "Content-Type"),
];

pub async fn serve(listener: TcpListener, tls: Option<TlsAcceptor>, app: Arc<App>) -> Result<()> {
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
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_conn(stream, tls, app, peer.ip()).await {
                debug!("HTTP {peer} selesai: {e}");
            }
        });
    }
}

async fn handle_conn(
    stream: TcpStream,
    tls: Option<TlsAcceptor>,
    app: Arc<App>,
    peer: IpAddr,
) -> Result<()> {
    stream.set_nodelay(true).ok();
    match tls {
        Some(acceptor) => {
            let mut stream = timeout(Duration::from_secs(10), acceptor.accept(stream))
                .await
                .context("timeout handshake TLS")??;
            handle_io(&mut stream, &app, peer).await
        }
        None => {
            let mut stream = stream;
            handle_io(&mut stream, &app, peer).await
        }
    }
}

async fn handle_io<S>(stream: &mut S, app: &App, peer: IpAddr) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let req = read_request(stream).await?;
    let resp = route(req, app, peer).await;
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
    content_type: String,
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
    let mut content_type = String::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("content-type") {
                content_type = v.trim().to_ascii_lowercase();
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
        content_type,
        body,
    })
}

async fn route(req: Request, app: &App, peer: IpAddr) -> Vec<u8> {
    let resolver = &app.resolver;
    if req.method == "OPTIONS" {
        // Preflight hanya dijawab untuk DoH; API dashboard sengaja tidak.
        let extra: &[(&str, &str)] = if req.path == "/dns-query" { &CORS } else { &[] };
        return response("204 No Content", "text/plain", extra, b"");
    }

    if req.path.starts_with("/api/") {
        let json_body = req.content_type.starts_with("application/json");
        let reply = api::route(
            app,
            &req.method,
            &req.path,
            &req.query,
            &req.body,
            json_body,
        )
        .await;
        let cors: &[(&str, &str)] = if req.path == "/api/stats" { &CORS } else { &[] };
        let mut extra = vec![("Cache-Control", "no-store")];
        extra.extend_from_slice(cors);
        return response(reply.status, "application/json", &extra, &reply.body);
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/healthz") => response("200 OK", "text/plain", &[], b"ok"),
        ("GET", "/dns-query") => {
            let Some(encoded) = req.query.split('&').find_map(|p| p.strip_prefix("dns=")) else {
                return response(
                    "400 Bad Request",
                    "text/plain",
                    &CORS,
                    b"parameter dns wajib",
                );
            };
            let encoded = encoded.trim_end_matches('=').replace("%3D", "");
            let Ok(packet) = URL_SAFE_NO_PAD.decode(encoded.as_bytes()) else {
                return response(
                    "400 Bad Request",
                    "text/plain",
                    &CORS,
                    b"base64url tidak valid",
                );
            };
            doh(resolver, &packet, peer).await
        }
        ("POST", "/dns-query") => doh(resolver, &req.body, peer).await,
        ("GET", path) => match &app.web {
            Some(web) => static_file(web, path).await,
            None => builtin(path),
        },
        _ => response("404 Not Found", "text/plain", &[], b"tidak ditemukan"),
    }
}

/// Dashboard HTML bawaan, dipakai kalau build ReScript tidak tersedia.
fn builtin(path: &str) -> Vec<u8> {
    match path {
        "/" | "/index.html" => response(
            "200 OK",
            "text/html; charset=utf-8",
            &[],
            DASHBOARD.as_bytes(),
        ),
        "/favicon.ico" => response("204 No Content", "text/plain", &[], b""),
        _ => response("404 Not Found", "text/plain", &[], b"tidak ditemukan"),
    }
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Sajikan file dari folder build. Path tanpa ekstensi jatuh ke `index.html`
/// (aplikasi satu halaman). Path yang mencoba keluar folder ditolak.
async fn static_file(web: &Path, path: &str) -> Vec<u8> {
    let rel = path.trim_start_matches('/');
    let unsafe_path = rel
        .split('/')
        .any(|seg| seg == ".." || seg.contains('\\') || seg.contains(':'));
    if unsafe_path {
        return response("400 Bad Request", "text/plain", &[], b"path tidak valid");
    }
    let index = web.join("index.html");
    let target = if rel.is_empty() {
        index.clone()
    } else {
        web.join(rel)
    };
    let file = if tokio::fs::metadata(&target)
        .await
        .is_ok_and(|m| m.is_file())
    {
        target
    } else if !rel.contains('.') {
        index
    } else {
        return response("404 Not Found", "text/plain", &[], b"tidak ditemukan");
    };
    match tokio::fs::read(&file).await {
        Ok(body) => {
            // Aset ber-hash dari Vite aman di-cache selamanya.
            let cache = if rel.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            response("200 OK", mime(&file), &[("Cache-Control", cache)], &body)
        }
        Err(_) => response("404 Not Found", "text/plain", &[], b"tidak ditemukan"),
    }
}

async fn doh(resolver: &Resolver, packet: &[u8], peer: IpAddr) -> Vec<u8> {
    if packet.len() < 12 || packet.len() > 65_535 {
        return response(
            "400 Bad Request",
            "text/plain",
            &CORS,
            b"paket DNS tidak valid",
        );
    }
    match resolver.resolve(packet, peer).await {
        Some(reply) => {
            let mut extra = vec![("Cache-Control", "max-age=60")];
            extra.extend_from_slice(&CORS);
            response("200 OK", "application/dns-message", &extra, &reply)
        }
        None => response("502 Bad Gateway", "text/plain", &CORS, b"upstream gagal"),
    }
}

fn response(status: &str, content_type: &str, extra: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\n\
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BlockMode;
    use crate::dns::tests::{fake_upstream, resolver};

    async fn app(web: Option<std::path::PathBuf>) -> App {
        let (up, _) = fake_upstream().await;
        App {
            resolver: resolver(up, BlockMode::NxDomain),
            listen: "127.0.0.1:5353".parse().unwrap(),
            web,
        }
    }

    fn req(method: &str, target: &str, content_type: &str) -> Request {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Request {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            content_type: content_type.into(),
            body: Vec::new(),
        }
    }

    fn text(resp: &[u8]) -> String {
        String::from_utf8_lossy(resp).into_owned()
    }

    #[tokio::test]
    async fn cors_only_on_public_endpoints() {
        let app = app(None).await;
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let stats = text(&route(req("GET", "/api/stats", ""), &app, peer).await);
        assert!(stats.contains("Access-Control-Allow-Origin: *"));
        let summary = text(&route(req("GET", "/api/summary", ""), &app, peer).await);
        assert!(summary.starts_with("HTTP/1.1 200 OK"));
        assert!(!summary.contains("Access-Control-Allow-Origin"));
        let preflight = text(&route(req("OPTIONS", "/api/rules", ""), &app, peer).await);
        assert!(!preflight.contains("Access-Control-Allow-Origin"));
        let doh = text(&route(req("OPTIONS", "/dns-query", ""), &app, peer).await);
        assert!(doh.contains("Access-Control-Allow-Origin: *"));
    }

    #[tokio::test]
    async fn builtin_dashboard_without_web_build() {
        let app = app(None).await;
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let page = text(&route(req("GET", "/", ""), &app, peer).await);
        assert!(page.contains("text/html") && page.contains("/api/stats"));
        let missing = text(&route(req("GET", "/apa", ""), &app, peer).await);
        assert!(missing.starts_with("HTTP/1.1 404"));
    }

    #[tokio::test]
    async fn serves_web_build_with_spa_fallback() {
        let dir = std::env::temp_dir().join(format!("gatekeeper-web-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("index.html"), "<div id=root>").unwrap();
        std::fs::write(dir.join("assets/app.js"), "1").unwrap();
        let app = app(Some(dir)).await;
        let peer: IpAddr = "127.0.0.1".parse().unwrap();

        let index = text(&route(req("GET", "/", ""), &app, peer).await);
        assert!(index.contains("<div id=root>") && index.contains("no-cache"));
        let js = text(&route(req("GET", "/assets/app.js", ""), &app, peer).await);
        assert!(js.contains("text/javascript") && js.contains("immutable"));
        let spa = text(&route(req("GET", "/log", ""), &app, peer).await);
        assert!(spa.contains("<div id=root>"));
        let gone = text(&route(req("GET", "/assets/nope.js", ""), &app, peer).await);
        assert!(gone.starts_with("HTTP/1.1 404"));
        let escape = text(&route(req("GET", "/../Cargo.toml", ""), &app, peer).await);
        assert!(escape.starts_with("HTTP/1.1 400"));
    }

    #[tokio::test]
    async fn api_mutations_need_json() {
        let app = app(None).await;
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let plain = text(&route(req("POST", "/api/reload", "text/plain"), &app, peer).await);
        assert!(plain.starts_with("HTTP/1.1 415"));
        let json = text(&route(req("POST", "/api/reload", "application/json"), &app, peer).await);
        assert!(json.starts_with("HTTP/1.1 200"), "{json}");
    }
}
