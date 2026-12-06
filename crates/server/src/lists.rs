//! Memuat daftar blokir dari disk menjadi satu matcher, plus aturan kustom
//! yang bisa diubah dari dashboard.

use crate::stats::now_ms;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sinkhole_filter::domain::normalize;
use sinkhole_filter::{parse_list, DomainMatcher, HashSetMatcher, Rule};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tracing::info;

#[derive(Debug, Clone, Serialize)]
pub struct ListInfo {
    pub path: String,
    pub rules: usize,
}

pub struct Filter {
    pub matcher: Arc<dyn DomainMatcher>,
    pub lists: Vec<ListInfo>,
    pub loaded_at: u64,
    pub load_ms: u64,
}

/// Bangun filter dari semua daftar di disk ditambah aturan kustom.
pub fn load(paths: &[PathBuf], custom: &Custom) -> Result<Filter> {
    let started = Instant::now();
    let mut rules = Vec::new();
    let mut lists = Vec::with_capacity(paths.len());
    for path in paths {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("gagal membaca {}", path.display()))?;
        let parsed = parse_list(&text);
        info!(file = %path.display(), rules = parsed.len(), "daftar dimuat");
        lists.push(ListInfo {
            path: path.display().to_string(),
            rules: parsed.len(),
        });
        rules.extend(parsed);
    }
    // Aturan kustom dimasukkan terakhir; matcher tidak peduli urutan, tapi
    // pengecualian kustom tetap menang atas blokir dari daftar mana pun.
    rules.extend(custom.rules());
    let matcher = HashSetMatcher::from_rules(rules);
    let load_ms = started.elapsed().as_millis() as u64;
    info!(
        unique_rules = matcher.rule_count(),
        custom = custom.len(),
        elapsed_ms = load_ms,
        "filter siap"
    );
    Ok(Filter {
        matcher: Arc::new(matcher),
        lists,
        loaded_at: now_ms(),
        load_ms,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Block,
    Allow,
}

#[derive(Debug, Serialize)]
pub struct CustomRule {
    pub domain: String,
    pub action: Action,
}

/// Aturan tambahan dari dashboard. Disimpan ke file kalau `path` diisi,
/// dalam format adblock biasa supaya bisa diedit tangan juga.
#[derive(Debug, Default)]
pub struct Custom {
    path: Option<PathBuf>,
    rules: BTreeMap<String, Action>,
}

impl Custom {
    /// Buka file aturan kustom. File yang belum ada dianggap kosong.
    pub fn open(path: Option<PathBuf>) -> Result<Self> {
        let mut custom = Custom {
            path,
            rules: BTreeMap::new(),
        };
        if let Some(p) = custom.path.as_deref().filter(|p| p.exists()) {
            let text = std::fs::read_to_string(p)
                .with_context(|| format!("gagal membaca {}", p.display()))?;
            for rule in parse_list(&text) {
                let (domain, action) = match rule {
                    Rule::Block(d) => (d, Action::Block),
                    Rule::Allow(d) => (d, Action::Allow),
                };
                custom.rules.insert(domain, action);
            }
        }
        Ok(custom)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn list(&self) -> Vec<CustomRule> {
        self.rules
            .iter()
            .map(|(domain, &action)| CustomRule {
                domain: domain.clone(),
                action,
            })
            .collect()
    }

    pub fn rules(&self) -> impl Iterator<Item = Rule> + '_ {
        self.rules.iter().map(|(d, a)| match a {
            Action::Block => Rule::Block(d.clone()),
            Action::Allow => Rule::Allow(d.clone()),
        })
    }

    /// Pasang (`Some`) atau hapus (`None`) aturan untuk satu domain, lalu
    /// simpan. Perubahan dibatalkan kalau penyimpanan gagal.
    pub fn set(&mut self, domain: &str, action: Option<Action>) -> Result<String> {
        let Some(domain) = normalize(domain) else {
            bail!("bukan nama domain yang valid: {domain}");
        };
        let previous = match action {
            Some(a) => self.rules.insert(domain.clone(), a),
            None => self.rules.remove(&domain),
        };
        if let Err(e) = self.save() {
            match previous {
                Some(a) => self.rules.insert(domain.clone(), a),
                None => self.rules.remove(&domain),
            };
            return Err(e);
        }
        Ok(domain)
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("! Aturan kustom Gatekeeper. Dikelola dari dashboard.\n");
        for (domain, action) in &self.rules {
            let prefix = if *action == Action::Allow { "@@" } else { "" };
            out.push_str(&format!("{prefix}||{domain}^\n"));
        }
        out
    }

    /// Tulis ke file sementara lalu rename, supaya file tidak pernah setengah jadi.
    fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.to_text())
            .with_context(|| format!("gagal menulis {}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .with_context(|| format!("gagal menyimpan {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gatekeeper-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("custom.txt")
    }

    #[test]
    fn set_normalizes_and_roundtrips() {
        let path = temp_file("roundtrip");
        let _ = std::fs::remove_file(&path);

        let mut c = Custom::open(Some(path.clone())).unwrap();
        assert_eq!(
            c.set("Ads.Example.COM.", Some(Action::Block)).unwrap(),
            "ads.example.com"
        );
        c.set("ok.example.com", Some(Action::Allow)).unwrap();
        assert!(c.set("bukan domain", Some(Action::Block)).is_err());

        let reopened = Custom::open(Some(path.clone())).unwrap();
        let list = reopened.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].domain, "ads.example.com");
        assert_eq!(list[0].action, Action::Block);
        assert_eq!(list[1].action, Action::Allow);

        let mut c = reopened;
        c.set("ads.example.com", None).unwrap();
        assert_eq!(Custom::open(Some(path)).unwrap().len(), 1);
    }

    #[test]
    fn in_memory_without_path() {
        let mut c = Custom::open(None).unwrap();
        c.set("x.test", Some(Action::Block)).unwrap();
        assert_eq!(
            c.rules().collect::<Vec<_>>(),
            [Rule::Block("x.test".into())]
        );
    }

    #[test]
    fn custom_allow_beats_list_block() {
        let list = temp_file("merge").with_file_name("list.txt");
        std::fs::write(&list, "||tracker.test^\n").unwrap();
        let mut c = Custom::open(None).unwrap();
        c.set("cdn.tracker.test", Some(Action::Allow)).unwrap();
        c.set("extra.test", Some(Action::Block)).unwrap();

        let f = load(&[list], &c).unwrap();
        assert_eq!(
            f.matcher.check("a.tracker.test"),
            sinkhole_filter::Verdict::Blocked
        );
        assert_eq!(
            f.matcher.check("cdn.tracker.test"),
            sinkhole_filter::Verdict::Exception
        );
        assert_eq!(
            f.matcher.check("extra.test"),
            sinkhole_filter::Verdict::Blocked
        );
        assert_eq!(f.lists[0].rules, 1);
    }

    #[test]
    fn missing_list_is_an_error() {
        let err = load(&[PathBuf::from("tidak/ada.txt")], &Custom::default())
            .err()
            .unwrap();
        assert!(err.to_string().contains("gagal membaca"));
    }
}
