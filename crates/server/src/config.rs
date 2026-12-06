//! Konfigurasi dari argumen CLI (sengaja tanpa dependensi tambahan).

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
    pub upstream: SocketAddr,
    pub lists: Vec<PathBuf>,
    pub block_mode: BlockMode,
    /// Alamat dashboard + API. `None` kalau dimatikan dengan `--no-http`.
    pub http: Option<SocketAddr>,
    pub web: PathBuf,
    /// File aturan kustom dari dashboard. `None`: hanya di memori.
    pub custom: Option<PathBuf>,
    /// Jumlah maksimum jawaban di cache; 0 mematikan cache.
    pub cache_size: usize,
}

pub const USAGE: &str = "\
sinkhole - DNS sinkhole pemblokir iklan dan pelacak

PENGGUNAAN:
    sinkhole --list <file> [--list <file> ...] [opsi]

OPSI:
    --list <file>         daftar blokir (hosts/adblock/plain), boleh diulang
    --listen <addr:port>  alamat yang didengarkan   [default: 127.0.0.1:5353]
    --upstream <ip:port>  DNS upstream (UDP)        [default: 1.1.1.1:53]
    --block-mode <mode>   nxdomain | null           [default: nxdomain]
    --custom <file>       simpan aturan kustom dari dashboard ke file
    --cache-size <n>      jumlah jawaban di cache, 0 = mati [default: 10000]
    --http <addr:port>    dashboard dan API         [default: 127.0.0.1:8080]
    --web <dir>           folder build dashboard    [default: web/dist]
    --no-http             matikan dashboard dan API
    -h, --help            tampilkan bantuan
";

impl Config {
    pub fn from_args(args: impl Iterator<Item = String>) -> Result<Option<Config>> {
        let mut listen = "127.0.0.1:5353".parse()?;
        let mut upstream = "1.1.1.1:53".parse()?;
        let mut lists = Vec::new();
        let mut block_mode = BlockMode::NxDomain;
        let mut http = Some("127.0.0.1:8080".parse()?);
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
                "--listen" => {
                    listen = value("--listen")?.parse().context("--listen tidak valid")?
                }
                "--upstream" => {
                    upstream = value("--upstream")?
                        .parse()
                        .context("--upstream tidak valid")?
                }
                "--block-mode" => {
                    block_mode = match value("--block-mode")?.as_str() {
                        "nxdomain" => BlockMode::NxDomain,
                        "null" => BlockMode::Null,
                        other => bail!("block-mode tidak dikenal: {other}"),
                    }
                }
                "--http" => http = Some(value("--http")?.parse().context("--http tidak valid")?),
                "--web" => web = PathBuf::from(value("--web")?),
                "--custom" => custom = Some(PathBuf::from(value("--custom")?)),
                "--cache-size" => {
                    cache_size = value("--cache-size")?
                        .parse()
                        .context("--cache-size tidak valid")?
                }
                "--no-http" => http = None,
                other => bail!("argumen tidak dikenal: {other}\n\n{USAGE}"),
            }
        }
        if lists.is_empty() {
            bail!("minimal satu --list diperlukan\n\n{USAGE}");
        }
        Ok(Some(Config {
            listen,
            upstream,
            lists,
            block_mode,
            http,
            web,
            custom,
            cache_size,
        }))
    }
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
        assert_eq!(c.http.unwrap().to_string(), "127.0.0.1:8080");
        assert_eq!(c.block_mode, BlockMode::NxDomain);
        assert_eq!(c.cache_size, 10_000);
        assert!(c.custom.is_none());
    }

    #[test]
    fn flags() {
        let c =
            parse("--list a --list b --block-mode null --no-http --cache-size 0 --custom c.txt")
                .unwrap()
                .unwrap();
        assert_eq!(c.lists.len(), 2);
        assert_eq!(c.block_mode, BlockMode::Null);
        assert!(c.http.is_none());
        assert_eq!(c.cache_size, 0);
        assert_eq!(c.custom.unwrap(), PathBuf::from("c.txt"));
    }

    #[test]
    fn errors() {
        assert!(parse("").is_err());
        assert!(parse("--list a --bogus").is_err());
        assert!(parse("--list").is_err());
        assert!(parse("--list a --cache-size banyak").is_err());
        assert!(parse("-h").unwrap().is_none());
    }
}
