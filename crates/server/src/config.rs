//! Konfigurasi dari argumen CLI (sengaja tanpa dependensi tambahan).
//! Fase 3 akan menggantinya dengan file TOML.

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
    pub upstream: SocketAddr,
    pub lists: Vec<PathBuf>,
    pub block_mode: BlockMode,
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
    -h, --help            tampilkan bantuan
";

impl Config {
    pub fn from_args(args: impl Iterator<Item = String>) -> Result<Option<Config>> {
        let mut listen = "127.0.0.1:5353".parse()?;
        let mut upstream = "1.1.1.1:53".parse()?;
        let mut lists = Vec::new();
        let mut block_mode = BlockMode::NxDomain;

        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = |name: &str| {
                args.next()
                    .with_context(|| format!("{name} membutuhkan nilai"))
            };
            match arg.as_str() {
                "-h" | "--help" => return Ok(None),
                "--list" => lists.push(PathBuf::from(value("--list")?)),
                "--listen" => listen = value("--listen")?.parse().context("--listen tidak valid")?,
                "--upstream" => {
                    upstream = value("--upstream")?.parse().context("--upstream tidak valid")?
                }
                "--block-mode" => {
                    block_mode = match value("--block-mode")?.as_str() {
                        "nxdomain" => BlockMode::NxDomain,
                        "null" => BlockMode::Null,
                        other => bail!("block-mode tidak dikenal: {other}"),
                    }
                }
                other => bail!("argumen tidak dikenal: {other}\n\n{USAGE}"),
            }
        }
        if lists.is_empty() {
            bail!("minimal satu --list diperlukan\n\n{USAGE}");
        }
        Ok(Some(Config { listen, upstream, lists, block_mode }))
    }
}
