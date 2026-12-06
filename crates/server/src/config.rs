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

impl BlockMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BlockMode::NxDomain => "nxdomain",
            BlockMode::Null => "null",
        }
    }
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
    /// Folder build dashboard ReScript. Kalau tidak ada, dashboard HTML bawaan dipakai.
    pub web: PathBuf,
    /// File aturan kustom dari dashboard. `None`: hanya di memori.
    pub custom: Option<PathBuf>,
    /// Jumlah maksimum jawaban di cache; 0 mematikan cache.
    pub cache_size: usize,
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
    --web <dir>           build dashboard ReScript       [default: web/dist]
    --custom <file>       simpan aturan kustom dari dashboard ke file
    --cache-size <n>      jumlah jawaban di cache, 0=mati [default: 10000]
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
        let mut web = PathBuf::from("web/dist");
        let mut custom = None;
        let mut cache_size = 10_000;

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
                "--web" => web = PathBuf::from(value("--web")?),
                "--custom" => custom = Some(PathBuf::from(value("--custom")?)),
                "--cache-size" => {
                    cache_size = value("--cache-size")?
                        .parse()
                        .context("--cache-size tidak valid")?
                }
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
            web,
            custom,
            cache_size,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &str) -> Result<Option<Config>> {
        Config::from_args(args.split_whitespace().map(String::from))
    }

    #[test]
    fn defaults() {
        let c = parse("--list a.txt").unwrap().unwrap();
        assert_eq!(c.listen.to_string(), "127.0.0.1:5353");
        assert_eq!(c.dashboard.unwrap().to_string(), "127.0.0.1:8080");
        assert!(c.tcp.is_none() && !c.needs_tls());
        assert_eq!(c.block_mode, BlockMode::NxDomain);
        assert_eq!(c.web, PathBuf::from("web/dist"));
        assert_eq!(c.cache_size, 10_000);
        assert!(c.custom.is_none());
    }

    #[test]
    fn flags() {
        let c = parse(
            "--list a --list b --block-mode null --no-dashboard --tcp 127.0.0.1:53              --dot 127.0.0.1:853 --cache-size 0 --custom c.txt --web ui",
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.lists.len(), 2);
        assert_eq!(c.block_mode, BlockMode::Null);
        assert!(c.dashboard.is_none());
        assert_eq!(c.tcp.unwrap().port(), 53);
        assert!(c.needs_tls());
        assert_eq!(c.cache_size, 0);
        assert_eq!(c.custom.unwrap(), PathBuf::from("c.txt"));
        assert_eq!(c.web, PathBuf::from("ui"));
    }

    #[test]
    fn errors() {
        assert!(parse("").is_err());
        assert!(parse("--list a --bogus").is_err());
        assert!(parse("--list").is_err());
        assert!(parse("--list a --cache-size banyak").is_err());
        assert!(parse("--list a --tls-cert x.pem").is_err());
        assert!(parse("-h").unwrap().is_none());
    }
}
