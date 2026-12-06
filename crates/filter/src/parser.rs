//! Parser untuk format daftar blokir yang umum dipakai.
//!
//! Format yang didukung (terdeteksi otomatis per baris):
//! - hosts:   `0.0.0.0 ads.example.com tracker.example.net`
//! - adblock: `||example.com^`, `||example.com^$important`, `@@||example.com^`
//! - plain:   `example.com`
//!
//! Aturan yang tidak relevan di level DNS (element hiding `##`, regex,
//! wildcard, path) dilewati begitu saja.

use crate::domain::normalize;
use std::net::IpAddr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// Blokir domain beserta seluruh subdomainnya.
    Block(String),
    /// Pengecualian: domain beserta subdomainnya tidak boleh diblokir.
    Allow(String),
}

const IGNORED_HOSTS: &[&str] = &[
    "localhost",
    "localhost.localdomain",
    "local",
    "broadcasthost",
    "ip6-localhost",
    "ip6-loopback",
    "ip6-localnet",
    "ip6-mcastprefix",
    "ip6-allnodes",
    "ip6-allrouters",
    "ip6-allhosts",
    "0.0.0.0",
];

/// Parse seluruh isi sebuah daftar.
pub fn parse_list(input: &str) -> Vec<Rule> {
    let mut out = Vec::new();
    for line in input.lines() {
        parse_line(line, &mut out);
    }
    out
}

/// Parse satu baris. Hasilnya ditambahkan ke `out` (satu baris hosts bisa
/// berisi beberapa domain).
pub fn parse_line(line: &str, out: &mut Vec<Rule>) {
    let line = line.trim();
    if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
        return;
    }
    // Buang komentar gaya hosts.
    let line = match line.find('#') {
        Some(0) => return,
        Some(i) if !line.contains("##") => line[..i].trim(),
        _ => line,
    };
    if line.is_empty() {
        return;
    }

    if parse_adblock(line, out) {
        return;
    }
    if line.contains("##") || line.contains("#@#") || line.contains("#?#") {
        return; // element hiding, tidak berlaku di DNS
    }
    parse_hosts_or_plain(line, out);
}

fn parse_adblock(line: &str, out: &mut Vec<Rule>) -> bool {
    let (allow, rest) = match line.strip_prefix("@@") {
        Some(r) => (true, r),
        None => (false, line),
    };
    let Some(rest) = rest.strip_prefix("||") else {
        return false;
    };
    // Domain berakhir di '^' atau '$'.
    let end = rest.find(['^', '$']).unwrap_or(rest.len());
    let candidate = &rest[..end];
    // Hanya terima domain murni; wildcard, path, dan regex dilewati.
    if let Some(d) = normalize(candidate) {
        out.push(if allow {
            Rule::Allow(d)
        } else {
            Rule::Block(d)
        });
    }
    true
}

fn parse_hosts_or_plain(line: &str, out: &mut Vec<Rule>) {
    let mut tokens = line.split_whitespace();
    let Some(first) = tokens.next() else { return };

    if first.parse::<IpAddr>().is_ok() {
        // Format hosts: IP lalu satu atau lebih domain.
        for host in tokens {
            if IGNORED_HOSTS.contains(&host) {
                continue;
            }
            if let Some(d) = normalize(host) {
                out.push(Rule::Block(d));
            }
        }
    } else if tokens.next().is_none() {
        // Plain domain list: tepat satu token.
        if let Some(d) = normalize(first) {
            out.push(Rule::Block(d));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Rule {
        Rule::Block(s.into())
    }
    fn a(s: &str) -> Rule {
        Rule::Allow(s.into())
    }

    #[test]
    fn hosts_format() {
        let r = parse_list(
            "# komentar\n127.0.0.1 localhost\n0.0.0.0 ads.example.com tracker.example.net # inline\n:: ipv6.example.org\n",
        );
        assert_eq!(
            r,
            [
                b("ads.example.com"),
                b("tracker.example.net"),
                b("ipv6.example.org")
            ]
        );
    }

    #[test]
    fn adblock_format() {
        let r = parse_list("! komentar\n[Adblock Plus 2.0]\n||ads.example.com^\n||t.example.net^$important\n@@||ok.example.com^\n");
        assert_eq!(
            r,
            [
                b("ads.example.com"),
                b("t.example.net"),
                a("ok.example.com")
            ]
        );
    }

    #[test]
    fn plain_format() {
        assert_eq!(parse_list("Example.com\n\n"), [b("example.com")]);
    }

    #[test]
    fn unsupported_rules_are_skipped() {
        let r = parse_list(
            "example.com##.banner\n||ex*mple.com^\n||example.com/path^\n/regex/\n*.foo.com\n",
        );
        assert!(r.is_empty(), "{r:?}");
    }

    #[test]
    fn garbage_does_not_panic() {
        for s in ["||", "@@", "||^", "0.0.0.0", "#", "\u{0}", "||\u{ff}^"] {
            let _ = parse_list(s);
        }
    }
}
