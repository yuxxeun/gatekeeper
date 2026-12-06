//! Pencocokan domain terhadap kumpulan aturan.

use crate::domain::{normalize, suffixes};
use crate::parser::Rule;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Tidak ada aturan yang cocok.
    Allowed,
    /// Cocok dengan aturan blokir.
    Blocked,
    /// Cocok dengan aturan blokir, tapi dikecualikan (`@@||...`).
    Exception,
}

impl Verdict {
    pub fn is_blocked(self) -> bool {
        self == Verdict::Blocked
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Allowed => "allowed",
            Verdict::Blocked => "blocked",
            Verdict::Exception => "exception",
        }
    }
}

/// Abstraksi supaya implementasi (HashSet, trie, FST) bisa ditukar
/// dan dibenchmark berdampingan.
pub trait DomainMatcher: Send + Sync {
    /// Putusan beserta aturan (suffix domain) yang membuatnya cocok.
    fn explain(&self, domain: &str) -> (Verdict, Option<String>);

    fn check(&self, domain: &str) -> Verdict {
        self.explain(domain).0
    }

    fn rule_count(&self) -> usize;
}

/// Implementasi paling sederhana: dua `HashSet`.
/// Memblokir `example.com` otomatis memblokir `a.b.example.com`.
/// Pengecualian selalu menang atas blokir.
#[derive(Default)]
pub struct HashSetMatcher {
    block: HashSet<String>,
    allow: HashSet<String>,
}

impl HashSetMatcher {
    pub fn from_rules(rules: impl IntoIterator<Item = Rule>) -> Self {
        let mut m = Self::default();
        for rule in rules {
            match rule {
                Rule::Block(d) => {
                    m.block.insert(d);
                }
                Rule::Allow(d) => {
                    m.allow.insert(d);
                }
            }
        }
        m
    }
}

impl DomainMatcher for HashSetMatcher {
    fn explain(&self, domain: &str) -> (Verdict, Option<String>) {
        let Some(d) = normalize(domain) else {
            return (Verdict::Allowed, None);
        };
        if let Some(s) = suffixes(&d).find(|s| self.allow.contains(*s)) {
            return (Verdict::Exception, Some(s.to_owned()));
        }
        if let Some(s) = suffixes(&d).find(|s| self.block.contains(*s)) {
            return (Verdict::Blocked, Some(s.to_owned()));
        }
        (Verdict::Allowed, None)
    }

    fn rule_count(&self) -> usize {
        self.block.len() + self.allow.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_list;

    fn matcher() -> HashSetMatcher {
        HashSetMatcher::from_rules(parse_list(
            "0.0.0.0 ads.example.com\n||tracker.net^\n@@||ok.tracker.net^\n",
        ))
    }

    #[test]
    fn exact_and_subdomain() {
        let m = matcher();
        assert_eq!(m.check("ads.example.com"), Verdict::Blocked);
        assert_eq!(m.check("x.y.ads.example.com"), Verdict::Blocked);
        assert_eq!(m.check("example.com"), Verdict::Allowed);
        assert_eq!(m.check("notads.example.com"), Verdict::Allowed);
    }

    #[test]
    fn case_and_trailing_dot() {
        assert_eq!(matcher().check("ADS.Example.COM."), Verdict::Blocked);
    }

    #[test]
    fn exceptions_win() {
        let m = matcher();
        assert_eq!(m.check("tracker.net"), Verdict::Blocked);
        assert_eq!(m.check("ok.tracker.net"), Verdict::Exception);
        assert_eq!(m.check("a.ok.tracker.net"), Verdict::Exception);
    }

    #[test]
    fn explain_names_the_rule() {
        let m = matcher();
        assert_eq!(
            m.explain("x.ads.example.com"),
            (Verdict::Blocked, Some("ads.example.com".into()))
        );
        assert_eq!(
            m.explain("a.ok.tracker.net"),
            (Verdict::Exception, Some("ok.tracker.net".into()))
        );
        assert_eq!(m.explain("example.org"), (Verdict::Allowed, None));
    }

    #[test]
    fn invalid_names_are_allowed() {
        assert_eq!(matcher().check(""), Verdict::Allowed);
    }
}
