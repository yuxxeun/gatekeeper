//! Normalisasi nama domain.

/// Normalisasi: trim spasi, hapus titik di akhir, huruf kecil.
/// Mengembalikan `None` kalau bentuknya bukan nama domain yang valid.
///
/// TODO: dukungan IDN (punycode). Untuk sekarang hanya ASCII.
pub fn normalize(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('.').to_ascii_lowercase();
    if s.is_empty() || s.len() > 253 {
        return None;
    }
    for label in s.split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        let ok = label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !ok {
            return None;
        }
    }
    Some(s)
}

/// Iterator dari domain lengkap sampai TLD:
/// `a.b.example.com` -> `a.b.example.com`, `b.example.com`, `example.com`, `com`.
/// Tidak mengalokasikan memori.
pub fn suffixes(domain: &str) -> impl Iterator<Item = &str> {
    let mut next = Some(domain);
    std::iter::from_fn(move || {
        let cur = next?;
        next = cur.find('.').map(|i| &cur[i + 1..]);
        Some(cur)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize("Example.COM."), Some("example.com".into()));
        assert_eq!(
            normalize("  ads.example.com "),
            Some("ads.example.com".into())
        );
    }

    #[test]
    fn rejects_invalid() {
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("a..b"), None);
        assert_eq!(normalize("exa mple.com"), None);
        assert_eq!(normalize("*.example.com"), None);
    }

    #[test]
    fn suffix_iteration() {
        let v: Vec<_> = suffixes("a.b.example.com").collect();
        assert_eq!(
            v,
            ["a.b.example.com", "b.example.com", "example.com", "com"]
        );
    }
}
