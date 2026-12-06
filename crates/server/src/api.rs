//! JSON API untuk dashboard. Tidak tahu soal socket: menerima request yang
//! sudah diurai oleh `http.rs` dan mengembalikan [`Reply`], jadi mudah dites.

use crate::dns::Resolver;
use crate::lists::{Action, CustomRule, ListInfo};
use crate::stats::{now_ms, Counters, Outcome};
use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use sinkhole_filter::domain::normalize;
use sinkhole_filter::{parse_list, DomainMatcher, Rule, TrieMatcher};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

const TIMELINE_MINUTES: u64 = 60;
const TEST_MAX_DOMAINS: usize = 500;

/// Semua yang dibutuhkan lapisan HTTP.
pub struct App {
    pub resolver: Arc<Resolver>,
    pub listen: SocketAddr,
    /// Folder build dashboard ReScript, kalau ada.
    pub web: Option<PathBuf>,
}

pub struct Reply {
    pub status: &'static str,
    pub body: Vec<u8>,
}

fn json<T: Serialize>(status: &'static str, value: &T) -> Reply {
    Reply {
        status,
        body: serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec()),
    }
}

fn ok<T: Serialize>(value: &T) -> Reply {
    json("200 OK", value)
}

fn error(status: &'static str, e: impl std::fmt::Display) -> Reply {
    #[derive(Serialize)]
    struct Body {
        error: String,
    }
    json(
        status,
        &Body {
            error: e.to_string(),
        },
    )
}

/// Ambil satu parameter query string, sudah di-decode.
pub fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Tangani satu request `/api/...`. `json_body` menandai `Content-Type:
/// application/json`; perubahan wajib memakainya supaya request lintas situs
/// selalu butuh preflight CORS (yang tidak kami izinkan).
pub async fn route(
    app: &App,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    json_body: bool,
) -> Reply {
    let r = &app.resolver;
    let mutating = matches!(method, "POST" | "PUT" | "DELETE");
    if mutating && !json_body {
        return error(
            "415 Unsupported Media Type",
            "gunakan Content-Type: application/json",
        );
    }
    match (method, path) {
        ("GET", "/api/stats") => ok(&r.stats.snapshot(r.matcher().rule_count())),
        ("GET", "/api/summary") => ok(&summary(app)),
        ("GET", "/api/queries") => {
            let limit = param(query, "limit")
                .and_then(|l| l.parse().ok())
                .unwrap_or(100)
                .min(1_000);
            let outcome = param(query, "outcome").and_then(|o| parse_outcome(&o));
            let search = param(query, "q")
                .map(|q| q.trim().to_ascii_lowercase())
                .filter(|q| !q.is_empty());
            ok(&r.stats.recent(limit, outcome, search.as_deref()))
        }
        ("GET", "/api/timeline") => ok(&r.stats.timeline(now_ms(), TIMELINE_MINUTES)),
        ("GET", "/api/top") => {
            let n = param(query, "n")
                .and_then(|n| n.parse().ok())
                .unwrap_or(10)
                .min(100);
            ok(&r.stats.top(n))
        }
        ("GET", "/api/check") => match param(query, "domain") {
            Some(d) => ok(&explain(r.matcher().as_ref(), &d)),
            None => error("400 Bad Request", "parameter domain wajib"),
        },
        ("POST", "/api/test") => match serde_json::from_slice::<TestRequest>(body) {
            Ok(req) => ok(&run_test(&req)),
            Err(e) => error("400 Bad Request", e),
        },
        ("POST", "/api/reload") => {
            let worker = r.clone();
            match tokio::task::spawn_blocking(move || worker.reload()).await {
                Ok(Ok(())) => ok(&summary(app)),
                Ok(Err(e)) => error("500 Internal Server Error", format!("{e:#}")),
                Err(e) => error("500 Internal Server Error", e),
            }
        }
        ("GET", "/api/rules") => ok(&rules_view(r)),
        ("POST", "/api/rules") => match serde_json::from_slice::<SetRule>(body) {
            Ok(req) => change_rule(r, req.domain, Some(req.action)).await,
            Err(e) => error("400 Bad Request", e),
        },
        ("DELETE", "/api/rules") => match param(query, "domain") {
            Some(d) => change_rule(r, d, None).await,
            None => error("400 Bad Request", "parameter domain wajib"),
        },
        ("POST", "/api/cache/clear") => {
            #[derive(Serialize)]
            struct Cleared {
                cleared: usize,
            }
            let cleared = r.cache.len();
            r.cache.clear();
            ok(&Cleared { cleared })
        }
        _ => error("404 Not Found", "endpoint tidak ditemukan"),
    }
}

fn parse_outcome(s: &str) -> Option<Outcome> {
    match s {
        "blocked" => Some(Outcome::Blocked),
        "allowed" => Some(Outcome::Allowed),
        "exception" => Some(Outcome::Exception),
        "failed" => Some(Outcome::Failed),
        _ => None,
    }
}

// --- ringkasan ----------------------------------------------------------------

#[derive(Serialize)]
pub struct Summary {
    pub version: &'static str,
    pub started_at: u64,
    pub now: u64,
    pub listen: String,
    pub upstream: String,
    pub block_mode: &'static str,
    pub rules: usize,
    pub lists: Vec<ListInfo>,
    pub loaded_at: u64,
    pub load_ms: u64,
    pub counters: Counters,
    pub cache_size: usize,
    pub cache_entries: usize,
    pub custom_rules: usize,
    pub custom_path: Option<String>,
}

pub fn summary(app: &App) -> Summary {
    let r = &app.resolver;
    let (custom_rules, custom_path) =
        r.with_custom(|c| (c.len(), c.path().map(|p| p.display().to_string())));
    let (rules, lists, loaded_at, load_ms) = r.with_filter(|f| {
        (
            f.matcher.rule_count(),
            f.lists.clone(),
            f.loaded_at,
            f.load_ms,
        )
    });
    Summary {
        version: env!("CARGO_PKG_VERSION"),
        started_at: r.stats.started_at,
        now: now_ms(),
        listen: app.listen.to_string(),
        upstream: r.upstream.to_string(),
        block_mode: r.block_mode.as_str(),
        rules,
        lists,
        loaded_at,
        load_ms,
        counters: r.stats.counters(),
        cache_size: r.cache.capacity(),
        cache_entries: r.cache.len(),
        custom_rules,
        custom_path,
    }
}

// --- filter -------------------------------------------------------------------

#[derive(Serialize)]
struct Explained {
    input: String,
    domain: Option<String>,
    /// `blocked`, `allowed`, `exception`, atau `invalid`.
    verdict: &'static str,
    rule: Option<String>,
}

fn explain(matcher: &dyn DomainMatcher, input: &str) -> Explained {
    let domain = normalize(input);
    let (verdict, rule) = match &domain {
        Some(d) => {
            let (v, rule) = matcher.explain(d);
            (v.as_str(), rule)
        }
        None => ("invalid", None),
    };
    Explained {
        input: input.trim().to_owned(),
        domain,
        verdict,
        rule,
    }
}

#[derive(Deserialize)]
struct TestRequest {
    rules: String,
    domains: Vec<String>,
}

#[derive(Serialize)]
struct TestResult {
    block_rules: usize,
    allow_rules: usize,
    unique_rules: usize,
    results: Vec<Explained>,
}

/// Uji sekumpulan aturan tanpa mengubah filter aktif, memakai parser dan
/// matcher yang sama persis dengan jalur DNS.
fn run_test(req: &TestRequest) -> TestResult {
    let rules = parse_list(&req.rules);
    let allow_rules = rules.iter().filter(|r| matches!(r, Rule::Allow(_))).count();
    let block_rules = rules.len() - allow_rules;
    let matcher = TrieMatcher::from_rules(rules);
    let results = req
        .domains
        .iter()
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .take(TEST_MAX_DOMAINS)
        .map(|d| explain(&matcher, d))
        .collect();
    TestResult {
        block_rules,
        allow_rules,
        unique_rules: matcher.rule_count(),
        results,
    }
}

// --- aturan kustom ------------------------------------------------------------

#[derive(Serialize)]
struct RulesView {
    path: Option<String>,
    rules: Vec<CustomRule>,
}

fn rules_view(r: &Resolver) -> RulesView {
    r.with_custom(|c| RulesView {
        path: c.path().map(|p| p.display().to_string()),
        rules: c.list(),
    })
}

#[derive(Deserialize)]
struct SetRule {
    domain: String,
    action: Action,
}

async fn change_rule(r: &Arc<Resolver>, domain: String, action: Option<Action>) -> Reply {
    if normalize(&domain).is_none() {
        return error(
            "400 Bad Request",
            anyhow!("bukan nama domain yang valid: {domain}"),
        );
    }
    let worker = r.clone();
    match tokio::task::spawn_blocking(move || worker.set_custom(&domain, action)).await {
        Ok(Ok(_)) => ok(&rules_view(r)),
        Ok(Err(e)) => error("500 Internal Server Error", format!("{e:#}")),
        Err(e) => error("500 Internal Server Error", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BlockMode;
    use crate::dns::tests::{fake_upstream, query, resolver};
    use hickory_proto::rr::RecordType;
    use serde_json::Value;

    async fn app() -> App {
        let (up, _) = fake_upstream().await;
        App {
            resolver: resolver(up, BlockMode::NxDomain),
            listen: "127.0.0.1:5353".parse().unwrap(),
            web: None,
        }
    }

    async fn call(app: &App, method: &str, target: &str, body: &str) -> (String, Value) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let reply = route(app, method, path, query, body.as_bytes(), true).await;
        (
            reply.status.to_owned(),
            serde_json::from_slice(&reply.body).unwrap(),
        )
    }

    #[test]
    fn query_params_are_decoded() {
        assert_eq!(
            param("domain=a%2Eb.test&x=1", "domain").as_deref(),
            Some("a.b.test")
        );
        assert_eq!(param("q=hello+world", "q").as_deref(), Some("hello world"));
        assert_eq!(param("q=%zz%", "q").as_deref(), Some("%zz%"));
        assert_eq!(param("q=%E2%9C%93%", "q").as_deref(), Some("✓%"));
        assert_eq!(
            param("q=%é", "q").as_deref(),
            Some("%é"),
            "tidak panik di non-ASCII"
        );
        assert_eq!(param("flag", "flag").as_deref(), Some(""));
        assert_eq!(param("a=1", "b"), None);
    }

    #[tokio::test]
    async fn summary_and_stats_reflect_traffic() {
        let app = app().await;
        app.resolver
            .resolve(
                &query("ads.test.", RecordType::A),
                "127.0.0.1".parse().unwrap(),
            )
            .await;

        let (status, s) = call(&app, "GET", "/api/summary", "").await;
        assert_eq!(status, "200 OK");
        assert_eq!(s["counters"]["blocked"], 1);
        assert_eq!(s["listen"], "127.0.0.1:5353");
        assert_eq!(s["block_mode"], "nxdomain");
        assert_eq!(s["rules"], 3);

        let (_, legacy) = call(&app, "GET", "/api/stats", "").await;
        assert_eq!(legacy["blocked"], 1);
        assert_eq!(legacy["recent"][0]["action"], "blocked");

        let (_, q) = call(&app, "GET", "/api/queries?outcome=blocked&q=ADS", "").await;
        assert_eq!(q.as_array().unwrap().len(), 1);
        let (_, t) = call(&app, "GET", "/api/timeline", "").await;
        assert_eq!(t["buckets"].as_array().unwrap().len(), 60);
    }

    #[tokio::test]
    async fn check_and_test_explain_verdicts() {
        let app = app().await;
        let (_, c) = call(&app, "GET", "/api/check?domain=X.OK.tracker.test.", "").await;
        assert_eq!(c["verdict"], "exception");
        assert_eq!(c["rule"], "ok.tracker.test");
        let (_, bad) = call(&app, "GET", "/api/check?domain=bukan%20domain", "").await;
        assert_eq!(bad["verdict"], "invalid");

        let body = r#"{"rules":"0.0.0.0 ads.example.com\n@@||ok.ads.example.com^\nexample.com##.x","domains":["cdn.ads.example.com","a.ok.ads.example.com","example.com"," "]}"#;
        let (status, t) = call(&app, "POST", "/api/test", body).await;
        assert_eq!(status, "200 OK");
        assert_eq!(
            (t["block_rules"].as_u64(), t["allow_rules"].as_u64()),
            (Some(1), Some(1))
        );
        let verdicts: Vec<_> = t["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["verdict"].clone())
            .collect();
        assert_eq!(verdicts, ["blocked", "exception", "allowed"]);
    }

    #[tokio::test]
    async fn rules_can_be_added_and_removed() {
        let app = app().await;
        let (status, v) = call(
            &app,
            "POST",
            "/api/rules",
            r#"{"domain":"Example.COM","action":"block"}"#,
        )
        .await;
        assert_eq!(status, "200 OK");
        assert_eq!(v["rules"][0]["domain"], "example.com");
        let (_, c) = call(&app, "GET", "/api/check?domain=www.example.com", "").await;
        assert_eq!(c["verdict"], "blocked");

        let (status, v) = call(&app, "DELETE", "/api/rules?domain=example.com", "").await;
        assert_eq!(status, "200 OK");
        assert_eq!(v["rules"].as_array().unwrap().len(), 0);

        let (status, _) = call(
            &app,
            "POST",
            "/api/rules",
            r#"{"domain":"bukan domain","action":"block"}"#,
        )
        .await;
        assert_eq!(status, "400 Bad Request");
        let (status, _) = call(
            &app,
            "POST",
            "/api/rules",
            r#"{"domain":"a.test","action":"hapus"}"#,
        )
        .await;
        assert_eq!(status, "400 Bad Request");
    }

    #[tokio::test]
    async fn mutations_require_json_content_type() {
        let app = app().await;
        let reply = route(&app, "POST", "/api/reload", "", b"", false).await;
        assert_eq!(reply.status, "415 Unsupported Media Type");
        let reply = route(&app, "DELETE", "/api/rules", "domain=a.test", b"", false).await;
        assert_eq!(reply.status, "415 Unsupported Media Type");
        // Baca tetap boleh tanpa JSON.
        let reply = route(&app, "GET", "/api/summary", "", b"", false).await;
        assert_eq!(reply.status, "200 OK");
    }

    #[tokio::test]
    async fn unknown_endpoints_are_404() {
        let app = app().await;
        let (status, v) = call(&app, "GET", "/api/nope", "").await;
        assert_eq!(status, "404 Not Found");
        assert!(v["error"].is_string());
    }
}
