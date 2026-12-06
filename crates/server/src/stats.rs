//! Statistik query di memori: penghitung, log terbaru, timeline per menit,
//! peringkat domain/klien, dan distribusi tipe query. Semua di balik satu
//! `Mutex`, cukup untuk ribuan query per detik.
//!
//! Dua bentuk keluaran: API rinci untuk dashboard ReScript (`recent`,
//! `timeline`, `top`) dan [`Snapshot`] ringkas untuk `/api/stats`.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_CAP: usize = 1_000;
const TIMELINE_CAP: usize = 60;
/// Batas entri peringkat; kalau penuh, domain yang baru terlihat sekali dibuang.
const RANK_CAP: usize = 20_000;
/// Panjang `recent` dan daftar peringkat di [`Snapshot`].
const SNAPSHOT_RECENT: usize = 100;
const SNAPSHOT_TOP: usize = 10;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Blocked,
    Allowed,
    Exception,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub ts: u64,
    pub domain: String,
    pub qtype: String,
    pub client: IpAddr,
    pub outcome: Outcome,
    pub micros: u64,
    /// Dijawab dari cache, upstream tidak dihubungi.
    pub cached: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Counters {
    pub total: u64,
    pub blocked: u64,
    pub allowed: u64,
    pub exception: u64,
    pub failed: u64,
    pub cached: u64,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Bucket {
    pub minute: u64,
    pub total: u64,
    pub blocked: u64,
}

#[derive(Debug, Serialize)]
pub struct Timeline {
    pub buckets: Vec<Bucket>,
    pub peak: u64,
    pub sum: u64,
    pub axis_max: u64,
}

/// Batas atas sumbu yang "bulat": 1, 2, atau 5 × 10^n, minimal 4.
pub fn nice_max(v: u64) -> u64 {
    if v <= 4 {
        return 4;
    }
    let p = 10u64.pow(v.ilog10());
    match v.div_ceil(p) {
        0..=2 => 2 * p,
        3..=5 => 5 * p,
        _ => 10 * p,
    }
}

#[derive(Debug, Serialize)]
pub struct Ranked {
    pub name: String,
    pub count: u64,
}

#[derive(Debug, Serialize)]
pub struct Top {
    pub blocked: Vec<Ranked>,
    pub allowed: Vec<Ranked>,
    pub clients: Vec<Ranked>,
}

#[derive(Default)]
struct Inner {
    counters: Counters,
    log: VecDeque<Entry>,
    timeline: VecDeque<Bucket>,
    blocked: HashMap<String, u64>,
    allowed: HashMap<String, u64>,
    clients: HashMap<String, u64>,
    qtypes: HashMap<String, u64>,
}

pub struct Stats {
    pub started_at: u64,
    inner: Mutex<Inner>,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            started_at: now_ms(),
            inner: Mutex::default(),
        }
    }
}

impl Stats {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn record(&self, entry: Entry) {
        let mut s = self.lock();
        let s = &mut *s;

        let c = &mut s.counters;
        c.total += 1;
        let blocked = entry.outcome == Outcome::Blocked;
        match entry.outcome {
            Outcome::Blocked => c.blocked += 1,
            Outcome::Allowed => c.allowed += 1,
            Outcome::Exception => c.exception += 1,
            Outcome::Failed => c.failed += 1,
        }
        c.cached += entry.cached as u64;

        let minute = entry.ts / 60_000;
        match s.timeline.back_mut() {
            Some(b) if b.minute == minute => {
                b.total += 1;
                b.blocked += blocked as u64;
            }
            _ => {
                s.timeline.push_back(Bucket {
                    minute,
                    total: 1,
                    blocked: blocked as u64,
                });
                if s.timeline.len() > TIMELINE_CAP {
                    s.timeline.pop_front();
                }
            }
        }

        let rank = if blocked {
            &mut s.blocked
        } else {
            &mut s.allowed
        };
        bump(rank, &entry.domain);
        bump(&mut s.clients, &entry.client.to_string());
        bump(&mut s.qtypes, &entry.qtype);

        s.log.push_back(entry);
        if s.log.len() > LOG_CAP {
            s.log.pop_front();
        }
    }

    pub fn counters(&self) -> Counters {
        self.lock().counters
    }

    /// Entri terbaru lebih dulu.
    pub fn recent(
        &self,
        limit: usize,
        outcome: Option<Outcome>,
        search: Option<&str>,
    ) -> Vec<Entry> {
        let s = self.lock();
        s.log
            .iter()
            .rev()
            .filter(|e| outcome.is_none_or(|o| e.outcome == o))
            .filter(|e| search.is_none_or(|q| e.domain.contains(q)))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Jendela `minutes` menit terakhir sampai `now`, menit kosong diisi nol,
    /// lengkap dengan batas sumbu yang siap digambar.
    pub fn timeline(&self, now: u64, minutes: u64) -> Timeline {
        let s = self.lock();
        let last = now / 60_000;
        let first = last.saturating_sub(minutes.saturating_sub(1));
        let buckets: Vec<Bucket> = (first..=last)
            .map(|minute| {
                s.timeline
                    .iter()
                    .find(|b| b.minute == minute)
                    .copied()
                    .unwrap_or(Bucket {
                        minute,
                        total: 0,
                        blocked: 0,
                    })
            })
            .collect();
        let peak = buckets.iter().map(|b| b.total).max().unwrap_or(0);
        let sum = buckets.iter().map(|b| b.total).sum();
        Timeline {
            buckets,
            peak,
            sum,
            axis_max: nice_max(peak),
        }
    }

    pub fn top(&self, n: usize) -> Top {
        let s = self.lock();
        Top {
            blocked: ranked(&s.blocked, n),
            allowed: ranked(&s.allowed, n),
            clients: ranked(&s.clients, n),
        }
    }
}

/// Ringkasan untuk `/api/stats` (format dashboard HTML bawaan).
#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub uptime_secs: u64,
    pub rules: usize,
    pub total: u64,
    pub blocked: u64,
    pub allowed: u64,
    pub cached: u64,
    pub errors: u64,
    pub blocked_pct: f64,
    pub qtypes: Vec<Ranked>,
    pub top_blocked: Vec<Ranked>,
    pub top_clients: Vec<Ranked>,
    pub recent: Vec<RecentQuery>,
}

#[derive(Debug, Serialize)]
pub struct RecentQuery {
    pub ts_ms: u64,
    pub name: String,
    pub qtype: String,
    pub client: String,
    /// `blocked`, `allowed`, `cached`, atau `error`.
    pub action: &'static str,
}

impl Stats {
    pub fn snapshot(&self, rules: usize) -> Snapshot {
        let s = self.lock();
        let c = s.counters;
        // Di sini `allowed` berarti diteruskan ke upstream; jawaban cache dihitung terpisah.
        let forwarded = (c.allowed + c.exception).saturating_sub(c.cached);
        Snapshot {
            uptime_secs: now_ms().saturating_sub(self.started_at) / 1000,
            rules,
            total: c.total,
            blocked: c.blocked,
            allowed: forwarded,
            cached: c.cached,
            errors: c.failed,
            blocked_pct: if c.total == 0 {
                0.0
            } else {
                (c.blocked as f64 * 1000.0 / c.total as f64).round() / 10.0
            },
            qtypes: ranked(&s.qtypes, SNAPSHOT_TOP),
            top_blocked: ranked(&s.blocked, SNAPSHOT_TOP),
            top_clients: ranked(&s.clients, SNAPSHOT_TOP),
            recent: s
                .log
                .iter()
                .rev()
                .take(SNAPSHOT_RECENT)
                .map(|e| RecentQuery {
                    ts_ms: e.ts,
                    name: e.domain.clone(),
                    qtype: e.qtype.clone(),
                    client: e.client.to_string(),
                    action: match (e.outcome, e.cached) {
                        (Outcome::Blocked, _) => "blocked",
                        (Outcome::Failed, _) => "error",
                        (_, true) => "cached",
                        _ => "allowed",
                    },
                })
                .collect(),
        }
    }
}

fn bump(map: &mut HashMap<String, u64>, key: &str) {
    if let Some(c) = map.get_mut(key) {
        *c += 1;
        return;
    }
    if map.len() >= RANK_CAP {
        map.retain(|_, c| *c > 1);
    }
    map.insert(key.to_owned(), 1);
}

fn ranked(map: &HashMap<String, u64>, n: usize) -> Vec<Ranked> {
    let mut v: Vec<_> = map.iter().collect();
    v.sort_unstable_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter()
        .take(n)
        .map(|(name, &count)| Ranked {
            name: name.clone(),
            count,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_matches_legacy_shape() {
        let s = Stats::default();
        s.record(entry("ads.example", Outcome::Blocked, 1));
        let mut hit = entry("ok.example", Outcome::Allowed, 2);
        hit.cached = true;
        hit.qtype = "AAAA".into();
        s.record(hit);
        s.record(entry("ok.example", Outcome::Allowed, 3));
        s.record(entry("down.example", Outcome::Failed, 4));

        let snap = s.snapshot(10);
        assert_eq!(
            (
                snap.total,
                snap.blocked,
                snap.allowed,
                snap.cached,
                snap.errors
            ),
            (4, 1, 1, 1, 1)
        );
        assert_eq!(snap.rules, 10);
        assert_eq!(snap.blocked_pct, 25.0);
        assert_eq!(snap.top_blocked[0].name, "ads.example");
        assert_eq!(snap.qtypes[0].name, "A");
        assert_eq!(snap.qtypes[0].count, 3);
        let actions: Vec<_> = snap.recent.iter().map(|r| r.action).collect();
        assert_eq!(
            actions,
            ["error", "allowed", "cached", "blocked"],
            "terbaru lebih dulu"
        );
    }

    #[test]
    fn nice_axis() {
        assert_eq!(nice_max(0), 4);
        assert_eq!(nice_max(7), 10);
        assert_eq!(nice_max(20), 20);
        assert_eq!(nice_max(21), 50);
        assert_eq!(nice_max(61), 100);
        assert_eq!(nice_max(1_200), 2_000);
    }

    #[test]
    fn timeline_fills_gaps() {
        let s = Stats::default();
        let base = 1_000 * 60_000;
        s.record(entry("a.test", Outcome::Allowed, base));
        s.record(entry("b.test", Outcome::Blocked, base + 5 * 60_000));
        let t = s.timeline(base + 59 * 60_000, 60);
        assert_eq!(t.buckets.len(), 60);
        assert_eq!(t.buckets[0].total, 1);
        assert_eq!(t.buckets[5].blocked, 1);
        assert_eq!(t.buckets[59].total, 0);
        assert_eq!(t.sum, 2);
    }

    #[test]
    fn log_is_capped_and_cache_counted() {
        let s = Stats::default();
        for i in 0..(LOG_CAP as u64 + 10) {
            let mut e = entry("a.test", Outcome::Allowed, i);
            e.cached = i % 2 == 0;
            s.record(e);
        }
        assert_eq!(s.recent(usize::MAX, None, None).len(), LOG_CAP);
        assert_eq!(s.counters().cached, (LOG_CAP as u64 + 10) / 2);
        assert_eq!(
            s.recent(1, None, None)[0].ts,
            LOG_CAP as u64 + 9,
            "terbaru lebih dulu"
        );
    }

    fn entry(domain: &str, outcome: Outcome, ts: u64) -> Entry {
        Entry {
            ts,
            domain: domain.into(),
            qtype: "A".into(),
            client: "127.0.0.1".parse().unwrap(),
            outcome,
            micros: 10,
            cached: false,
        }
    }

    #[test]
    fn counts_ranks_and_buckets() {
        let s = Stats::default();
        s.record(entry("ads.test", Outcome::Blocked, 0));
        s.record(entry("ads.test", Outcome::Blocked, 1_000));
        s.record(entry("ok.test", Outcome::Allowed, 61_000));

        let c = s.counters();
        assert_eq!((c.total, c.blocked, c.allowed), (3, 2, 1));

        let t = s.timeline(61_000, 60);
        assert_eq!(t.buckets.len(), 2, "jendela dipotong di menit nol");
        assert_eq!((t.buckets[0].total, t.buckets[0].blocked), (2, 2));
        assert_eq!((t.peak, t.sum, t.axis_max), (2, 3, 4));

        let top = s.top(5);
        assert_eq!(top.blocked[0].name, "ads.test");
        assert_eq!(top.blocked[0].count, 2);
        assert_eq!(top.clients[0].count, 3);

        let recent = s.recent(10, Some(Outcome::Blocked), None);
        assert_eq!(recent.len(), 2);
        assert_eq!(s.recent(10, None, Some("ok"))[0].domain, "ok.test");
    }
}
