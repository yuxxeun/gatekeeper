//! HTTP API (JSON) untuk dashboard, plus penyaji file statis hasil build web.

use crate::dns::Handler;
use crate::lists::{Action, CustomRule, ListInfo};
use crate::stats::{now_ms, Counters, Entry, Outcome, Timeline, Top};
use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use sinkhole_filter::domain::normalize;
use sinkhole_filter::{parse_list, DomainMatcher, HashSetMatcher, Rule};
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use tokio::net::TcpListener;
use tower_http::services::{ServeDir, ServeFile};

type App = State<Arc<Handler>>;

const TIMELINE_MINUTES: u64 = 60;
const TEST_MAX_DOMAINS: usize = 500;

pub fn router(handler: Arc<Handler>) -> Router {
    Router::new()
        .route("/summary", get(summary))
        .route("/queries", get(queries))
        .route("/timeline", get(timeline))
        .route("/top", get(top))
        .route("/check", get(check))
        .route("/reload", post(reload))
        .route("/rules", get(rules).post(set_rule).delete(delete_rule))
        .route("/test", post(test_rules))
        .route("/cache/clear", post(clear_cache))
        .with_state(handler)
}

pub async fn serve(listener: TcpListener, handler: Arc<Handler>, web: PathBuf) -> Result<()> {
    let index = web.join("index.html");
    let app = Router::new()
        .nest("/api", router(handler))
        .fallback_service(ServeDir::new(web).fallback(ServeFile::new(index)));
    axum::serve(listener, app).await?;
    Ok(())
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

pub fn build_summary(h: &Handler) -> Summary {
    let custom = h.custom.lock().unwrap_or_else(PoisonError::into_inner);
    let (custom_rules, custom_path) =
        (custom.len(), custom.path().map(|p| p.display().to_string()));
    drop(custom);
    let f = h.filter.read().unwrap_or_else(PoisonError::into_inner);
    Summary {
        version: env!("CARGO_PKG_VERSION"),
        started_at: h.stats.started_at,
        now: now_ms(),
        listen: h.listen.to_string(),
        upstream: h.upstream.to_string(),
        block_mode: h.block_mode.as_str(),
        rules: f.matcher.rule_count(),
        lists: f.lists.clone(),
        loaded_at: f.loaded_at,
        load_ms: f.load_ms,
        counters: h.stats.counters(),
        cache_size: h.cache.capacity(),
        cache_entries: h.cache.len(),
        custom_rules,
        custom_path,
    }
}

async fn summary(State(h): App) -> Json<Summary> {
    Json(build_summary(&h))
}

// --- statistik ----------------------------------------------------------------

#[derive(Deserialize)]
struct QueriesParams {
    limit: Option<usize>,
    outcome: Option<Outcome>,
    q: Option<String>,
}

async fn queries(State(h): App, Query(p): Query<QueriesParams>) -> Json<Vec<Entry>> {
    let limit = p.limit.unwrap_or(100).min(1_000);
    let search = p.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    Json(h.stats.recent(limit, p.outcome, search))
}

async fn timeline(State(h): App) -> Json<Timeline> {
    Json(h.stats.timeline(now_ms(), TIMELINE_MINUTES))
}

#[derive(Deserialize)]
struct TopParams {
    n: Option<usize>,
}

async fn top(State(h): App, Query(p): Query<TopParams>) -> Json<Top> {
    Json(h.stats.top(p.n.unwrap_or(10).min(100)))
}

// --- filter -------------------------------------------------------------------

#[derive(Deserialize)]
struct CheckParams {
    domain: String,
}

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

async fn check(State(h): App, Query(p): Query<CheckParams>) -> Json<Explained> {
    Json(explain(h.matcher().as_ref(), &p.domain))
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

/// Uji sekumpulan aturan terhadap daftar domain, tanpa mengubah filter aktif.
/// Memakai parser dan matcher yang sama persis dengan jalur DNS.
fn run_test(req: &TestRequest) -> TestResult {
    let rules = parse_list(&req.rules);
    let allow_rules = rules.iter().filter(|r| matches!(r, Rule::Allow(_))).count();
    let block_rules = rules.len() - allow_rules;
    let matcher = HashSetMatcher::from_rules(rules);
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

async fn test_rules(Json(req): Json<TestRequest>) -> Json<TestResult> {
    Json(run_test(&req))
}

// --- perubahan ----------------------------------------------------------------

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await?
}

async fn reload(State(h): App) -> Response {
    let worker = h.clone();
    match blocking(move || worker.reload()).await {
        Ok(()) => Json(build_summary(&h)).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Serialize)]
struct RulesView {
    path: Option<String>,
    rules: Vec<CustomRule>,
}

fn rules_view(h: &Handler) -> RulesView {
    let c = h.custom.lock().unwrap_or_else(PoisonError::into_inner);
    RulesView {
        path: c.path().map(|p| p.display().to_string()),
        rules: c.list(),
    }
}

async fn rules(State(h): App) -> Json<RulesView> {
    Json(rules_view(&h))
}

#[derive(Deserialize)]
struct SetRule {
    domain: String,
    action: Action,
}

async fn set_rule(State(h): App, Json(body): Json<SetRule>) -> Response {
    change_rule(h, body.domain, Some(body.action)).await
}

async fn delete_rule(State(h): App, Query(p): Query<CheckParams>) -> Response {
    change_rule(h, p.domain, None).await
}

async fn change_rule(h: Arc<Handler>, domain: String, action: Option<Action>) -> Response {
    if normalize(&domain).is_none() {
        return error(
            StatusCode::BAD_REQUEST,
            anyhow::anyhow!("bukan nama domain yang valid: {domain}"),
        );
    }
    let worker = h.clone();
    match blocking(move || worker.set_custom(&domain, action)).await {
        Ok(_) => Json(rules_view(&h)).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Serialize)]
struct Cleared {
    cleared: usize,
}

async fn clear_cache(State(h): App) -> Json<Cleared> {
    let cleared = h.cache.len();
    h.cache.clear();
    Json(Cleared { cleared })
}

fn error(status: StatusCode, e: anyhow::Error) -> Response {
    #[derive(Serialize)]
    struct Body {
        error: String,
    }
    (
        status,
        Json(Body {
            error: format!("{e:#}"),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_endpoint_matches_dns_semantics() {
        let req = TestRequest {
            rules: "0.0.0.0 ads.example.com\n||tracker.test^\n@@||ok.tracker.test^\nexample.com##.banner\n".into(),
            domains: vec![
                "cdn.ads.example.com".into(),
                "api.ok.tracker.test".into(),
                "example.com".into(),
                "bukan domain".into(),
                "  ".into(),
            ],
        };
        let r = run_test(&req);
        assert_eq!((r.block_rules, r.allow_rules, r.unique_rules), (2, 1, 3));
        let verdicts: Vec<_> = r.results.iter().map(|e| e.verdict).collect();
        assert_eq!(verdicts, ["blocked", "exception", "allowed", "invalid"]);
        assert_eq!(r.results[0].rule.as_deref(), Some("ads.example.com"));
        assert_eq!(r.results[1].rule.as_deref(), Some("ok.tracker.test"));
    }
}
