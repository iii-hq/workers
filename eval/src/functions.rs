//! Bus registration: every `eval::*` function is `JSON -> JSON` over `App`.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::{IIIClient, RegisterFunction};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::gh;
use crate::store::{ApiError, App, R};
use crate::types::*;
use crate::{fix, ingest, opportunities};

fn arg<T: DeserializeOwned>(v: Value) -> R<T> {
    let v = if v.is_null() { json!({}) } else { v };
    serde_json::from_value(v).map_err(|e| ApiError::invalid(e.to_string()))
}

fn out(v: impl serde::Serialize) -> R<Value> {
    Ok(serde_json::to_value(v)?)
}

fn health(r: R<String>) -> Value {
    match r {
        Ok(detail) => json!({"ok": true, "detail": detail.trim()}),
        Err(e) => json!({"ok": false, "detail": e.message}),
    }
}

/// `gh api user` spends the account's shared API quota and the page polls
/// `eval::config`, so the answer is kept for ten minutes (a failure for one).
async fn gh_health(app: &App) -> Value {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref() {
        let ttl = if v["ok"] == true { 600 } else { 60 };
        if at.elapsed() < Duration::from_secs(ttl) {
            return v.clone();
        }
    }
    let v = health(
        gh::gh(&app.gh_bin, &["api", "user", "--jq", ".login"])
            .await
            .map(|l| format!("logged in as {}", l.trim())),
    );
    *CACHE.lock().unwrap() = Some((Instant::now(), v.clone()));
    v
}

async fn config(app: Arc<App>, _: Value) -> R<Value> {
    let cfg = app.cfg();
    let repo = std::path::PathBuf::from(&cfg.repo_path);
    let (g, c, r) = tokio::join!(
        gh_health(&app),
        async { gh::exec(&cfg.fix.claude_bin, None, &["--version"]).await },
        async {
            gh::git(&repo, &["rev-parse", "--verify", "-q", "origin/main"]).await?;
            Ok(format!(
                "{}; fixes start from origin/main (fetched when a fix starts)",
                cfg.repo_path
            ))
        }
    );
    let ingest = ingest::view(&app);
    Ok(json!({
        "config": cfg,
        "data_dir": app.dir.to_string_lossy(),
        "health": {"gh": g, "claude": health(c), "repo": health(r)},
        "ingest": ingest,
    }))
}

fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, p) => *b = p.clone(),
    }
}

async fn configure(app: Arc<App>, v: Value) -> R<Value> {
    if !v.is_null() && !v.is_object() {
        return Err(ApiError::invalid(
            "the partial configuration must be an object",
        ));
    }
    // The engine adds `_`-prefixed routing fields (e.g. `_caller_worker_id`) to payloads.
    let mut v = v;
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| !k.starts_with('_'));
    }
    let mut merged = serde_json::to_value(app.cfg())?;
    merge(&mut merged, &v);
    let cfg: Config =
        serde_json::from_value(merged).map_err(|e| ApiError::invalid(e.to_string()))?;
    cfg.validate().map_err(ApiError::invalid)?;
    app.set_config(cfg.clone())?;
    Ok(json!({"config": cfg}))
}

async fn ingest_now(app: Arc<App>, _: Value) -> R<Value> {
    Ok(match ingest::start(&app) {
        Ok(()) => json!({"started": true, "reason": null}),
        Err(reason) => json!({"started": false, "reason": reason}),
    })
}

#[derive(Deserialize)]
struct RunsList {
    limit: Option<usize>,
    offset: Option<usize>,
    source: Option<RunSource>,
}

async fn runs_list(app: Arc<App>, v: Value) -> R<Value> {
    let a: RunsList = arg(v)?;
    let mut runs: Vec<Run> = app
        .st()
        .runs
        .values()
        .map(|r| r.run.clone())
        .filter(|r| a.source.is_none_or(|s| r.source == s))
        .collect();
    runs.sort_by(|x, y| {
        y.created_at
            .cmp(&x.created_at)
            .then(y.gh_run_id.cmp(&x.gh_run_id))
    });
    let total = runs.len();
    let runs: Vec<Run> = runs
        .into_iter()
        .skip(a.offset.unwrap_or(0))
        .take(a.limit.unwrap_or(50))
        .collect();
    Ok(json!({"runs": runs, "total": total}))
}

#[derive(Deserialize)]
struct KeyArg {
    key: String,
}

async fn runs_case(app: Arc<App>, v: Value) -> R<Value> {
    let k: KeyArg = arg(v)?;
    let st = app.st();
    let found = k
        .key
        .split('/')
        .next()
        .and_then(|id| id.parse::<u64>().ok())
        .and_then(|id| st.runs.get(&id))
        .and_then(|rf| {
            rf.cases
                .iter()
                .find(|c| c.case.key == k.key)
                .map(|c| (c.case.clone(), rf.run.clone()))
        });
    let (case, run) = found.ok_or_else(|| ApiError::not_found(format!("case {}", k.key)))?;
    Ok(json!({"case": case, "run": run}))
}

#[derive(Deserialize)]
struct StatusArg {
    status: Option<OppStatus>,
}

async fn opps_list(app: Arc<App>, v: Value) -> R<Value> {
    let a: StatusArg = arg(v)?;
    let mut c = opportunities::current(&app);
    c.opportunities
        .retain(|o| a.status.is_none_or(|s| o.status == s));
    out(c)
}

#[derive(Deserialize)]
struct IdArg {
    id: String,
    reason: Option<String>,
}

fn find_opp(app: &App, id: &str) -> R<Opportunity> {
    opportunities::current(app)
        .opportunities
        .into_iter()
        .find(|o| o.id == id)
        .ok_or_else(|| ApiError::not_found(format!("opportunity {id}")))
}

async fn opps_get(app: Arc<App>, v: Value) -> R<Value> {
    let a: IdArg = arg(v)?;
    let mut o = find_opp(&app, &a.id)?;
    o.scenario_rates = crate::proof::scenario_rates(&app, &o);
    o.targeted = crate::spec::get(&app, &o.id);
    Ok(json!({ "opportunity": o }))
}

#[derive(Deserialize)]
struct ScenarioArg {
    opportunity_id: String,
    notes: Option<String>,
}

async fn scenarios_write(app: Arc<App>, v: Value) -> R<Value> {
    let a: ScenarioArg = arg(v)?;
    let t = crate::spec::write(&app, &a.opportunity_id, a.notes)?;
    Ok(json!({ "scenario": t }))
}

async fn scenarios_probe(app: Arc<App>, v: Value) -> R<Value> {
    let a: ScenarioArg = arg(v)?;
    let t = crate::spec::reprobe(&app, &a.opportunity_id)?;
    Ok(json!({ "scenario": t }))
}

async fn opps_dismiss(app: Arc<App>, v: Value) -> R<Value> {
    let a: IdArg = arg(v)?;
    find_opp(&app, &a.id)?;
    app.set_dismissed(
        &a.id,
        Some(
            a.reason
                .filter(|r| !r.trim().is_empty())
                .unwrap_or_else(|| "Dismissed.".into()),
        ),
    )?;
    Ok(json!({"opportunity": find_opp(&app, &a.id)?}))
}

async fn opps_restore(app: Arc<App>, v: Value) -> R<Value> {
    let a: IdArg = arg(v)?;
    find_opp(&app, &a.id)?;
    app.set_dismissed(&a.id, None)?;
    Ok(json!({"opportunity": find_opp(&app, &a.id)?}))
}

#[derive(Deserialize)]
struct StartArg {
    opportunity_id: Option<String>,
    objective: Option<String>,
    notes: Option<String>,
    origin: Option<String>,
    /// Scenarios the proof must use ([] or absent = let Claude Code or eval pick).
    #[serde(default)]
    scenarios: Vec<String>,
}

async fn fixes_start(app: Arc<App>, v: Value) -> R<Value> {
    let a: StartArg = arg(v)?;
    let f = fix::start(
        &app,
        fix::StartReq {
            opportunity_id: a.opportunity_id,
            objective: a.objective,
            notes: a.notes,
            origin: a.origin,
            scenarios: a.scenarios,
        },
    )?;
    Ok(json!({"fix": f}))
}

async fn fixes_list(app: Arc<App>, _: Value) -> R<Value> {
    Ok(json!({"fixes": fix::list(&app)}))
}

#[derive(Deserialize)]
struct FixId {
    id: String,
}

async fn fixes_get(app: Arc<App>, v: Value) -> R<Value> {
    let a: FixId = arg(v)?;
    Ok(json!({"fix": fix::view(&app, &a.id)?}))
}

async fn fixes_cancel(app: Arc<App>, v: Value) -> R<Value> {
    let a: FixId = arg(v)?;
    Ok(json!({"fix": fix::cancel(&app, &a.id)?}))
}

#[derive(Deserialize)]
struct RetryArg {
    id: String,
    from: String,
    notes: Option<String>,
    /// Run the next proof on these scenarios ([] = let Claude Code or eval pick).
    scenarios: Option<Vec<String>>,
}

async fn fixes_retry(app: Arc<App>, v: Value) -> R<Value> {
    let a: RetryArg = arg(v)?;
    Ok(json!({"fix": fix::retry(&app, &a.id, &a.from, a.notes, a.scenarios)?}))
}

async fn fixes_open_pr(app: Arc<App>, v: Value) -> R<Value> {
    let a: FixId = arg(v)?;
    Ok(json!({"fix": fix::open_pr(&app, &a.id)?}))
}

fn reg<F, Fut>(iii: &Arc<IIIClient>, app: &Arc<App>, id: &str, description: &str, f: F)
where
    F: Fn(Arc<App>, Value) -> Fut + Send + Sync + Copy + 'static,
    Fut: Future<Output = R<Value>> + Send + 'static,
{
    let (req, res) = schemas(id);
    let app = app.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |input: Value| {
            let app = app.clone();
            async move { f(app, input).await.map_err(iii_sdk::errors::Error::from) }
        })
        .description(description)
        .request_format(req)
        .response_format(res),
    );
}

/// The request and response schemas of each function: the top-level shape;
/// the records inside are `src/types.rs` (and `ui/src/types.ts`).
fn schemas(id: &str) -> (Value, Value) {
    let obj = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required});
    let text = json!({"type": "string"});
    let list = json!({"type": "array", "items": {"type": "string"}});
    let record = |what: &str| json!({"type": "object", "description": what});
    let id_only = obj(json!({"id": text}), &["id"]);
    let fix = obj(json!({"fix": record("Fix")}), &["fix"]);
    let opp = obj(
        json!({"opportunity": record("Opportunity")}),
        &["opportunity"],
    );
    match id {
        "eval::config" => (
            obj(json!({}), &[]),
            obj(
                json!({"config": record("Config"), "data_dir": text, "health": record("gh, claude and repo health"), "ingest": record("IngestState")}),
                &["config", "data_dir", "health", "ingest"],
            ),
        ),
        "eval::configure" => (
            json!({"type": "object", "description": "A partial Config, deep-merged and validated"}),
            obj(json!({"config": record("Config")}), &["config"]),
        ),
        "eval::ingest" => (
            obj(json!({}), &[]),
            obj(
                json!({"started": {"type": "boolean"}, "reason": {"type": ["string", "null"]}}),
                &["started"],
            ),
        ),
        "eval::runs::list" => (
            obj(
                json!({"limit": {"type": "integer"}, "offset": {"type": "integer"}, "source": {"enum": ["ci", "proof"]}}),
                &[],
            ),
            obj(
                json!({"runs": {"type": "array", "items": record("Run")}, "total": {"type": "integer"}}),
                &["runs", "total"],
            ),
        ),
        "eval::runs::case" => (
            obj(json!({"key": text}), &["key"]),
            obj(
                json!({"case": record("Case"), "run": record("Run")}),
                &["case", "run"],
            ),
        ),
        "eval::opportunities::list" => (
            obj(
                json!({"status": {"enum": ["open", "fixing", "fixed", "dismissed"]}}),
                &[],
            ),
            obj(
                json!({"window": record("Window"), "opportunities": {"type": "array", "items": record("Opportunity")}}),
                &["opportunities"],
            ),
        ),
        "eval::opportunities::dismiss" => (obj(json!({"id": text, "reason": text}), &["id"]), opp),
        "eval::opportunities::get" | "eval::opportunities::restore" => (id_only, opp),
        "eval::fixes::start" => (
            obj(
                json!({"opportunity_id": text, "objective": text, "notes": text, "origin": text, "scenarios": list}),
                &[],
            ),
            fix,
        ),
        "eval::fixes::list" => (
            obj(json!({}), &[]),
            obj(
                json!({"fixes": {"type": "array", "items": record("Fix")}}),
                &["fixes"],
            ),
        ),
        "eval::fixes::retry" => (
            obj(
                json!({"id": text, "from": {"enum": ["coding", "proving", "pull_request"]}, "notes": text, "scenarios": list}),
                &["id", "from"],
            ),
            fix,
        ),
        "eval::scenarios::probe" => (
            obj(json!({"opportunity_id": text}), &["opportunity_id"]),
            obj(
                json!({"scenario": record("TargetedScenario")}),
                &["scenario"],
            ),
        ),
        "eval::scenarios::write" => (
            obj(
                json!({"opportunity_id": text, "notes": text}),
                &["opportunity_id"],
            ),
            obj(
                json!({"scenario": record("TargetedScenario")}),
                &["scenario"],
            ),
        ),
        // get, cancel, open-pr
        _ => (id_only, fix),
    }
}

pub fn register_all(iii: &Arc<IIIClient>, app: &Arc<App>) {
    reg(
        iii,
        app,
        "eval::config",
        "Read the configuration, the data dir, the health of gh, claude and the repo, and the ingest state.",
        config,
    );
    reg(
        iii,
        app,
        "eval::configure",
        "Merge a partial configuration (validated, persisted) and return the result.",
        configure,
    );
    reg(
        iii,
        app,
        "eval::ingest",
        "Read new E2E campaigns now. Returns {started}; the read runs in the background.",
        ingest_now,
    );
    reg(
        iii,
        app,
        "eval::runs::list",
        "List the campaigns read, newest first: {limit?, offset?, source?: ci|proof}.",
        runs_list,
    );
    reg(
        iii,
        app,
        "eval::runs::case",
        "One case with its metrics and criteria, and its campaign: {key}.",
        runs_case,
    );
    reg(
        iii,
        app,
        "eval::opportunities::list",
        "Opportunities found in the baseline window, ranked: {status?}.",
        opps_list,
    );
    reg(
        iii,
        app,
        "eval::opportunities::get",
        "One opportunity with its evidence: {id}.",
        opps_get,
    );
    reg(
        iii,
        app,
        "eval::opportunities::dismiss",
        "Dismiss an opportunity: {id, reason?}.",
        opps_dismiss,
    );
    reg(
        iii,
        app,
        "eval::opportunities::restore",
        "Bring a dismissed opportunity back: {id}.",
        opps_restore,
    );
    reg(
        iii,
        app,
        "eval::fixes::start",
        "Start a fix with Claude Code from an opportunity or a free objective: {opportunity_id?, objective?, notes?, scenarios?}.",
        fixes_start,
    );
    reg(
        iii,
        app,
        "eval::fixes::list",
        "List the fixes, newest first, without the full Claude Code log.",
        fixes_list,
    );
    reg(
        iii,
        app,
        "eval::fixes::get",
        "One fix with its log, commits and proof: {id}.",
        fixes_get,
    );
    reg(
        iii,
        app,
        "eval::fixes::cancel",
        "Cancel a running fix: {id}.",
        fixes_cancel,
    );
    reg(
        iii,
        app,
        "eval::fixes::retry",
        "Reopen a fix from coding, proving or pull_request: {id, from, notes?, scenarios?}.",
        fixes_retry,
    );
    reg(
        iii,
        app,
        "eval::fixes::open-pr",
        "Open the PR whatever the verdict: {id}.",
        fixes_open_pr,
    );
    reg(
        iii,
        app,
        "eval::scenarios::write",
        "Write a targeted harness-e2e scenario for an opportunity with a separate Claude Code session, then probe it on the control: {opportunity_id, notes?}. Read it back with opportunities::get.",
        scenarios_write,
    );
    reg(
        iii,
        app,
        "eval::scenarios::probe",
        "Probe an opportunity's written targeted scenario again, as written, when its last probe never ran its cases: {opportunity_id}.",
        scenarios_probe,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_has_typed_schemas() {
        // what CI's interface smoke checks: a schema-defining keyword
        let typed = |v: &Value| {
            ["type", "properties", "$ref", "enum"]
                .iter()
                .any(|k| v.get(*k).is_some())
        };
        for id in [
            "eval::config",
            "eval::configure",
            "eval::ingest",
            "eval::runs::list",
            "eval::runs::case",
            "eval::opportunities::list",
            "eval::opportunities::get",
            "eval::opportunities::dismiss",
            "eval::opportunities::restore",
            "eval::fixes::start",
            "eval::fixes::list",
            "eval::fixes::get",
            "eval::fixes::cancel",
            "eval::fixes::retry",
            "eval::fixes::open-pr",
            "eval::scenarios::write",
            "eval::scenarios::probe",
        ] {
            let (req, res) = schemas(id);
            assert!(typed(&req) && typed(&res), "{id}");
        }
    }

    #[tokio::test]
    async fn configure_deep_merges_partials_and_validates() {
        let dir = std::env::temp_dir().join(format!("eval-cfg-{}", crate::store::short_id()));
        let app = App::open(dir.clone(), "gh".into(), std::time::Duration::ZERO).unwrap();
        configure(
            app.clone(),
            json!({"fix": {"model": "opus"}, "ingest": {"suites": ["pr"]}}),
        )
        .await
        .unwrap();
        let r = configure(
            app.clone(),
            json!({"ingest": {"days": 14}, "fix": {"model": null}}),
        )
        .await
        .unwrap();
        assert_eq!(r["config"]["ingest"]["days"], 14);
        assert_eq!(r["config"]["ingest"]["every_minutes"], 30, "siblings stay");
        assert_eq!(
            r["config"]["ingest"]["suites"],
            json!(["pr"]),
            "untouched arrays stay"
        );
        assert_eq!(r["config"]["fix"]["model"], Value::Null);
        let r = configure(app.clone(), json!({"ingest": {"suites": []}}))
            .await
            .unwrap();
        assert_eq!(
            r["config"]["ingest"]["suites"],
            json!([]),
            "arrays are replaced whole"
        );
        assert!(
            configure(app.clone(), json!({"ingest": {"days": "x"}}))
                .await
                .is_err()
        );
        assert!(
            configure(app.clone(), json!({"ingest": {"days": 0}}))
                .await
                .is_err()
        );
        assert_eq!(
            app.cfg().ingest.days,
            14,
            "a rejected patch changes nothing"
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
