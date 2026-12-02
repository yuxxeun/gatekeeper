//! Konfigurasi dari argumen CLI.

use anyhow::{bail, Context, Result};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockMode {
    /// Jawab NXDOMAIN.
    NxDomain,
    /// Jawab 0.0.0.0 untuk A dan :: untuk AAAA.
    Null,
}

#[derive(Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub tcp: Option<SocketAddr>,
    pub dashboard: Option<SocketAddr>,
    pub doh: Option<SocketAddr>,
    pub dot: Option<SocketAddr>,
    pub doq: Option<SocketAddr>,
    pub upstream: SocketAddr,
    pub lists: Vec<PathBuf>,
    pub block_mode: BlockMode,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
}

pub const USAGE: &str = "\
gatekeeper - DNS sinkhole pemblokir iklan dan pelacak

PENGGUNAAN:
    gatekeeper --list <file> [--list <file> ...] [opsi]

OPSI:
    --list <file>         daftar blokir (hosts/adblock/plain), boleh diulang
    --listen <addr:port>  DNS UDP                        [default: 127.0.0.1:5353]
    --tcp <addr:port>     DNS TCP (opsional)
    --dashboard <addr>    dashboard + DoH polos (HTTP)    [default: 127.0.0.1:8080]
    --doh <addr:port>     DoH lewat HTTPS                 [default: nonaktif]
    --dot <addr:port>     DNS over TLS                    [default: nonaktif]
    --doq <addr:port>     DNS over QUIC (UDP)             [default: nonaktif]
    --upstream <ip:port>  DNS upstream                    [default: 1.1.1.1:53]
    --block-mode <mode>   nxdomain | null                 [default: nxdomain]
    --tls-cert <file>     sertifikat PEM (cert + chain)
    --tls-key <file>      private key PEM
    --no-dashboard        matikan dashboard/HTTP polos
    -h, --help            tampilkan bantuan

Jika --doh/--dot/--doq dipakai tanpa --tls-cert/--tls-key, sertifikat
self-signed dibuat otomatis saat start.
";

impl Config {
    pub fn from_args(args: impl Iterator<Item = String>) -> Result<Option<Config>> {
        let mut listen = "127.0.0.1:5353".parse()?;
        let mut tcp = None;
        let mut dashboard = Some("127.0.0.1:8080".parse()?);
        let mut doh = None;
        let mut dot = None;
        let mut doq = None;
        let mut upstream = "1.1.1.1:53".parse()?;
        let mut lists = Vec::new();
        let mut block_mode = BlockMode::NxDomain;
        let mut tls_cert = None;
        let mut tls_key = None;

        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = |name: &str| {
                args.next()
                    .with_context(|| format!("{name} membutuhkan nilai"))
            };
            match arg.as_str() {
                "-h" | "--help" => return Ok(None),
                "--list" => lists.push(PathBuf::from(value("--list")?)),
                "--listen" => listen = parse_addr(&value("--listen")?, "--listen")?,
                "--tcp" => tcp = Some(parse_addr(&value("--tcp")?, "--tcp")?),
                "--dashboard" => {
                    dashboard = Some(parse_addr(&value("--dashboard")?, "--dashboard")?)
                }
                "--no-dashboard" => dashboard = None,
                "--doh" => doh = Some(parse_addr(&value("--doh")?, "--doh")?),
                "--dot" => dot = Some(parse_addr(&value("--dot")?, "--dot")?),
                "--doq" => doq = Some(parse_addr(&value("--doq")?, "--doq")?),
                "--upstream" => upstream = parse_addr(&value("--upstream")?, "--upstream")?,
                "--block-mode" => {
                    block_mode = match value("--block-mode")?.as_str() {
                        "nxdomain" => BlockMode::NxDomain,
                        "null" => BlockMode::Null,
                        other => bail!("block-mode tidak dikenal: {other}"),
                    }
                }
                "--tls-cert" => tls_cert = Some(PathBuf::from(value("--tls-cert")?)),
                "--tls-key" => tls_key = Some(PathBuf::from(value("--tls-key")?)),
                other => bail!("argumen tidak dikenal: {other}\n\n{USAGE}"),
            }
        }
        if lists.is_empty() {
            bail!("minimal satu --list diperlukan\n\n{USAGE}");
        }
        if tls_cert.is_some() != tls_key.is_some() {
            bail!("--tls-cert dan --tls-key harus dipakai bersamaan");
        }
        Ok(Some(Config {
            listen,
            tcp,
            dashboard,
            doh,
            dot,
            doq,
            upstream,
            lists,
            block_mode,
            tls_cert,
            tls_key,
        }))
    }

    /// True jika ada listener yang butuh TLS.
    pub fn needs_tls(&self) -> bool {
        self.doh.is_some() || self.dot.is_some() || self.doq.is_some()
    }
}

fn parse_addr(value: &str, name: &str) -> Result<SocketAddr> {
    value
        .parse()
        .with_context(|| format!("{name} tidak valid: {value}"))
}
