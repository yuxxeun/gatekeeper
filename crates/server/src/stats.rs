//! Statistik runtime untuk dashboard.

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const RECENT_LIMIT: usize = 100;
const TOP_LIMIT: usize = 10;
const MAP_SOFT_LIMIT: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Blocked,
    Allowed,
    Cached,
    Error,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Blocked => "blocked",
            Action::Allowed => "allowed",
            Action::Cached => "cached",
            Action::Error => "error",
        }
    }
}

#[derive(Default)]
struct Inner {
    qtypes: HashMap<String, u64>,
    top_blocked: HashMap<String, u64>,
    top_clients: HashMap<String, u64>,
    recent: VecDeque<RecentQuery>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecentQuery {
    pub ts_ms: u64,
    pub name: String,
    pub qtype: String,
    pub client: String,
    pub action: &'static str,
}

pub struct Stats {
    started: Instant,
    rules: usize,
    total: AtomicU64,
    blocked: AtomicU64,
    allowed: AtomicU64,
    cached: AtomicU64,
    errors: AtomicU64,
    inner: Mutex<Inner>,
}

impl Stats {
    pub fn new(rules: usize) -> Self {
        Self {
            started: Instant::now(),
            rules,
            total: AtomicU64::new(0),
            blocked: AtomicU64::new(0),
            allowed: AtomicU64::new(0),
            cached: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            inner: Mutex::new(Inner::default()),
        }
    }

    pub fn record(&self, name: &str, qtype: String, client: IpAddr, action: Action) {
        self.total.fetch_add(1, Ordering::Relaxed);
        match action {
            Action::Blocked => self.blocked.fetch_add(1, Ordering::Relaxed),
            Action::Allowed => self.allowed.fetch_add(1, Ordering::Relaxed),
            Action::Cached => self.cached.fetch_add(1, Ordering::Relaxed),
            Action::Error => self.errors.fetch_add(1, Ordering::Relaxed),
        };

        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *inner.qtypes.entry(qtype.clone()).or_default() += 1;
        *inner.top_clients.entry(client.to_string()).or_default() += 1;
        if action == Action::Blocked {
            *inner.top_blocked.entry(name.to_string()).or_default() += 1;
        }
        if inner.qtypes.len() > MAP_SOFT_LIMIT {
            prune(&mut inner.qtypes);
        }
        if inner.top_blocked.len() > MAP_SOFT_LIMIT {
            prune(&mut inner.top_blocked);
        }
        inner.recent.push_front(RecentQuery {
            ts_ms: now_ms(),
            name: name.to_string(),
            qtype,
            client: client.to_string(),
            action: action.as_str(),
        });
        while inner.recent.len() > RECENT_LIMIT {
            inner.recent.pop_back();
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let total = self.total.load(Ordering::Relaxed);
        let blocked = self.blocked.load(Ordering::Relaxed);
        Snapshot {
            uptime_secs: self.started.elapsed().as_secs(),
            rules: self.rules,
            total,
            blocked,
            allowed: self.allowed.load(Ordering::Relaxed),
            cached: self.cached.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            blocked_pct: if total == 0 {
                0.0
            } else {
                (blocked as f64 * 1000.0 / total as f64).round() / 10.0
            },
            qtypes: top_map(&inner.qtypes, TOP_LIMIT),
            top_blocked: top_map(&inner.top_blocked, TOP_LIMIT),
            top_clients: top_map(&inner.top_clients, TOP_LIMIT),
            recent: inner.recent.iter().take(RECENT_LIMIT).cloned().collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub uptime_secs: u64,
    pub rules: usize,
    pub total: u64,
    pub blocked: u64,
    pub allowed: u64,
    pub cached: u64,
    pub errors: u64,
    pub blocked_pct: f64,
    pub qtypes: Vec<CountItem>,
    pub top_blocked: Vec<CountItem>,
    pub top_clients: Vec<CountItem>,
    pub recent: Vec<RecentQuery>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CountItem {
    pub name: String,
    pub count: u64,
}

fn top_map(map: &HashMap<String, u64>, limit: usize) -> Vec<CountItem> {
    let mut items: Vec<_> = map
        .iter()
        .map(|(name, count)| CountItem {
            name: name.clone(),
            count: *count,
        })
        .collect();
    items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    items.truncate(limit);
    items
}

/// Buang separuh entri paling jarang agar map tidak tumbuh tanpa batas.
fn prune(map: &mut HashMap<String, u64>) {
    let mut items: Vec<_> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();
    items.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
    items.truncate(MAP_SOFT_LIMIT / 2);
    map.clear();
    map.extend(items);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_snapshot() {
        let s = Stats::new(10);
        let c: IpAddr = "127.0.0.1".parse().unwrap();
        s.record("ads.example", "A".into(), c, Action::Blocked);
        s.record("ok.example", "AAAA".into(), c, Action::Cached);
        let snap = s.snapshot();
        assert_eq!(snap.total, 2);
        assert_eq!(snap.blocked, 1);
        assert_eq!(snap.cached, 1);
        assert_eq!(snap.rules, 10);
        assert_eq!(snap.top_blocked[0].name, "ads.example");
        assert_eq!(snap.recent.len(), 2);
    }
}
