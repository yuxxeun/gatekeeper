//! Matcher berbasis trie label-terbalik.
//!
//! Domain disimpan dari TLD ke kiri (`ads.example.com` -> `com` -> `example`
//! -> `ads`), sehingga pencocokan sufiks hanya butuh satu kali jalan dan
//! tidak perlu mengiterasi semua sufiks lalu hashing berkali-kali.
//!
//! Memori per node kecil dan lookup O(jumlah label), cocok untuk daftar
//! berisi jutaan domain.

use crate::domain::{normalize, suffixes};
use crate::matcher::{DomainMatcher, Verdict};
use crate::parser::Rule;
use std::collections::HashMap;

#[derive(Default)]
struct Node {
    children: HashMap<Box<str>, Node>,
    /// Ada aturan blokir yang berakhir tepat di node ini.
    block: bool,
    /// Ada aturan pengecualian yang berakhir tepat di node ini.
    allow: bool,
}

/// Trie domain dengan dua penanda: blokir dan pengecualian.
///
/// Semantik sama dengan [`crate::HashSetMatcher`]: aturan pengecualian
/// menang atas aturan blokir pada level mana pun, dan memblokir
/// `example.com` ikut memblokir `a.b.example.com`.
#[derive(Default)]
pub struct TrieMatcher {
    root: Node,
    block_count: usize,
    allow_count: usize,
}

impl TrieMatcher {
    pub fn from_rules(rules: impl IntoIterator<Item = Rule>) -> Self {
        let mut m = Self::default();
        for rule in rules {
            m.insert(rule);
        }
        m
    }

    pub fn insert(&mut self, rule: Rule) {
        let (domain, allow) = match rule {
            Rule::Block(d) => (d, false),
            Rule::Allow(d) => (d, true),
        };
        let Some(domain) = normalize(&domain) else {
            return;
        };
        let mut node = &mut self.root;
        for label in domain.rsplit('.') {
            node = node.children.entry(label.into()).or_default();
        }
        if allow {
            if !node.allow {
                node.allow = true;
                self.allow_count += 1;
            }
        } else if !node.block {
            node.block = true;
            self.block_count += 1;
        }
    }

    /// Pencarian tanpa normalisasi ulang. Mengembalikan putusan beserta
    /// sufiks paling spesifik yang memicunya (sama dengan `HashSetMatcher`).
    fn lookup<'a>(&self, domain: &'a str) -> (Verdict, Option<&'a str>) {
        let mut node = &self.root;
        let mut blocked = None;
        let mut allowed = None;
        // Panjang sufiks yang sudah dilewati, dihitung dari kanan.
        let mut consumed = 0;
        for label in domain.rsplit('.') {
            let Some(child) = node.children.get(label) else {
                break;
            };
            node = child;
            consumed += label.len() + usize::from(consumed > 0);
            let suffix = &domain[domain.len() - consumed..];
            if node.allow {
                allowed = Some(suffix);
            }
            if node.block {
                blocked = Some(suffix);
            }
        }
        match (allowed, blocked) {
            (Some(a), _) => (Verdict::Exception, Some(a)),
            (None, Some(b)) => (Verdict::Blocked, Some(b)),
            (None, None) => (Verdict::Allowed, None),
        }
    }
}

impl DomainMatcher for TrieMatcher {
    fn explain(&self, domain: &str) -> (Verdict, Option<String>) {
        match normalize(domain) {
            Some(d) => {
                let (verdict, rule) = self.lookup(&d);
                (verdict, rule.map(str::to_owned))
            }
            None => (Verdict::Allowed, None),
        }
    }

    fn rule_count(&self) -> usize {
        self.block_count + self.allow_count
    }
}

/// Cek cepat keberadaan satu domain persis di dalam trie, tanpa aturan
/// sufiks. Berguna untuk debugging dan optimasi.
pub fn exact_match(matcher: &TrieMatcher, domain: &str) -> bool {
    let Some(d) = normalize(domain) else {
        return false;
    };
    let mut node = &matcher.root;
    for label in d.rsplit('.') {
        let Some(child) = node.children.get(label) else {
            return false;
        };
        node = child;
    }
    node.block || node.allow
}

/// Menghitung jumlah sufiks dari sebuah domain (untuk estimasi beban).
pub fn suffix_count(domain: &str) -> usize {
    suffixes(domain).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_list;

    fn matcher() -> TrieMatcher {
        TrieMatcher::from_rules(parse_list(
            "0.0.0.0 ads.example.com\n||tracker.net^\n@@||ok.tracker.net^\n||example.org^\n",
        ))
    }

    #[test]
    fn matches_exact_and_subdomains() {
        let m = matcher();
        assert_eq!(m.check("ads.example.com"), Verdict::Blocked);
        assert_eq!(m.check("x.y.ads.example.com"), Verdict::Blocked);
        assert_eq!(m.check("example.com"), Verdict::Allowed);
        assert_eq!(m.check("notads.example.com"), Verdict::Allowed);
    }

    #[test]
    fn exception_wins_at_any_depth() {
        let m = matcher();
        assert_eq!(m.check("tracker.net"), Verdict::Blocked);
        assert_eq!(m.check("ok.tracker.net"), Verdict::Exception);
        assert_eq!(m.check("a.b.ok.tracker.net"), Verdict::Exception);
        assert_eq!(m.check("other.tracker.net"), Verdict::Blocked);
    }

    #[test]
    fn normalizes_input() {
        let m = matcher();
        assert_eq!(m.check("ADS.Example.COM."), Verdict::Blocked);
        assert_eq!(m.check(""), Verdict::Allowed);
    }

    #[test]
    fn duplicates_are_not_double_counted() {
        let m = TrieMatcher::from_rules(parse_list(
            "||a.example^\n||a.example^\n0.0.0.0 a.example\n@@||a.example^\n",
        ));
        assert_eq!(m.rule_count(), 2);
    }

    #[test]
    fn parity_with_hashset() {
        use crate::matcher::HashSetMatcher;
        let rules = parse_list(
            "||ads.example.com^\n@@||ok.example.com^\n||example.net^\n0.0.0.0 tracker.io\n",
        );
        let a = TrieMatcher::from_rules(rules.clone());
        let b = HashSetMatcher::from_rules(rules);
        for d in [
            "ads.example.com",
            "x.ads.example.com",
            "ok.example.com",
            "x.ok.example.com",
            "example.com",
            "example.net",
            "a.example.net",
            "tracker.io",
            "nope.dev",
            "x.api.example.net",
            "Deep.X.Ads.Example.COM.",
        ] {
            assert_eq!(a.explain(d), b.explain(d), "{d}");
        }
    }

    #[test]
    fn explain_reports_most_specific_rule() {
        let m = TrieMatcher::from_rules(parse_list(
            "||example.com^
||ads.example.com^
",
        ));
        assert_eq!(
            m.explain("x.ads.example.com"),
            (Verdict::Blocked, Some("ads.example.com".into()))
        );
        assert_eq!(
            m.explain("www.example.com"),
            (Verdict::Blocked, Some("example.com".into()))
        );
        assert_eq!(m.explain("example.org"), (Verdict::Allowed, None));
        assert_eq!(m.explain("bukan domain"), (Verdict::Allowed, None));
    }

    #[test]
    fn exact_match_helper() {
        let m = matcher();
        assert!(exact_match(&m, "tracker.net"));
        assert!(!exact_match(&m, "a.tracker.net"));
        assert_eq!(suffix_count("a.b.c"), 3);
    }
}
