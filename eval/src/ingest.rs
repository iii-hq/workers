//! Read E2E campaigns with `gh`: list, download the case artifacts, measure.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::gh;
use crate::measure::{mean, measure};
use crate::store::{ApiError, App, CaseRec, R, RunFile, iso, now_iso, now_secs, write_atomic};
use crate::types::*;

pub struct Title {
    pub suite: String,
    pub model: String,
    pub request: Option<String>,
}

/// `E2E run · <suite> · <provider/model>[ · <request>]`
pub fn parse_title(title: &str) -> Option<Title> {
    let rest = title.strip_prefix("E2E run · ")?;
    let mut parts = rest.split(" · ");
    let suite = parts.next()?.trim().to_string();
    let model = parts.next()?.trim().to_string();
    let request = parts.collect::<Vec<_>>().join(" · ");
    (!suite.is_empty() && !model.is_empty()).then(|| Title {
        suite,
        model,
        request: (!request.trim().is_empty()).then(|| request.trim().to_string()),
    })
}

/// `eval-<fix id>[-a<attempt>]-control|candidate` marks a proof run.
pub fn proof_tag(request: &str) -> Option<ProofTag> {
    let rest = request.strip_prefix("eval-")?;
    let side = if rest.ends_with("-control") {
        Side::Control
    } else if rest.ends_with("-candidate") {
        Side::Candidate
    } else {
        return None;
    };
    let id: String = rest.chars().take(11).collect();
    (id.starts_with("fx_") && id.len() == 11).then_some(ProofTag { fix_id: id, side })
}

/// `...-pr-r01-case-x-gh-1` -> 1
pub fn repetition_of(artifact: &str) -> Option<u64> {
    let head = artifact.split("-case-").next()?;
    let last = head.rsplit('-').next()?;
    last.strip_prefix('r')?.parse().ok()
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GhRun {
    pub database_id: u64,
    pub display_title: String,
    pub conclusion: Option<String>,
    pub status: Option<String>,
    pub created_at: String,
    /// The harness-e2e commit the run's workflow ran at.
    #[serde(default)]
    pub head_sha: Option<String>,
}

pub async fn list_runs(app: &App, cfg: &Config, extra: &[&str]) -> R<Vec<GhRun>> {
    let mut args = vec![
        "run",
        "list",
        "-R",
        &cfg.e2e_repo,
        "--workflow",
        &cfg.e2e_workflow,
        "--json",
        "databaseId,displayTitle,conclusion,status,createdAt,headSha",
    ];
    args.extend_from_slice(extra);
    Ok(serde_json::from_str(&gh::gh(&app.gh_bin, &args).await?)?)
}

fn find_file(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0
                && let Some(f) = find_file(&p, name, depth - 1)
            {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
}

/// What one round may still spend: artifact downloads.
pub struct Budget {
    pub max: u64,
    pub used: AtomicU64,
}

/// Download one case artifact with ONE api call (the zip), keep results.json
/// + transcript.json, drop the rest.
async fn read_case(
    app: &App,
    repo: &str,
    run_id: u64,
    artifact_id: u64,
    artifact: &str,
) -> R<Option<CaseRec>> {
    let tmp = app.dir.join("tmp").join(format!("{run_id}-{artifact_id}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    let result = async {
        let zip = tmp.join("artifact.zip");
        gh::gh_to_file(
            &app.gh_bin,
            &[
                "api",
                &format!("repos/{repo}/actions/artifacts/{artifact_id}/zip"),
            ],
            &zip,
        )
        .await?;
        let out = tokio::process::Command::new("unzip")
            .args(["-o", "-q"])
            .arg(&zip)
            .args(["results.json", "*/transcript.json", "-d"])
            .arg(tmp.join("x"))
            .stdin(std::process::Stdio::null())
            .output()
            .await
            .map_err(|e| ApiError::new("command_failed", format!("unzip: {e}")))?;
        // 1 = warnings, 11 = a pattern matched nothing (a case may have no transcript)
        if !matches!(out.status.code(), Some(0 | 1 | 11)) {
            return Err(ApiError::new(
                "command_failed",
                format!("unzip: {}", String::from_utf8_lossy(&out.stderr).trim()),
            ));
        }
        let dir = tmp.join("x");
        // A case that died before it ran leaves only failure.json: nothing to measure.
        let Ok(results_raw) = std::fs::read(dir.join("results.json")) else {
            return Ok(None);
        };
        let results: Value = serde_json::from_slice(&results_raw)?;
        let transcript_raw = find_file(&dir, "transcript.json", 8)
            .map(std::fs::read)
            .transpose()?;
        let transcript: Value = match &transcript_raw {
            Some(raw) => serde_json::from_slice(raw)?,
            None => Value::Null, // a case that died before the Harness spoke measures as empty
        };
        let keep = app
            .dir
            .join("cases")
            .join(run_id.to_string())
            .join(artifact);
        write_atomic(&keep.join("results.json"), &results_raw)?;
        if let Some(raw) = &transcript_raw {
            write_atomic(&keep.join("transcript.json"), raw)?;
        }
        let (case, hits) = measure(
            &results,
            &transcript,
            run_id,
            artifact,
            repetition_of(artifact),
        );
        Ok(Some(CaseRec { case, hits }))
    }
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
    result.map_err(|e: ApiError| ApiError::new(e.code, format!("{artifact}: {}", e.message)))
}

async fn read_cases(
    app: &Arc<App>,
    repo: &str,
    run_id: u64,
    budget: Option<&Budget>,
) -> R<Vec<CaseRec>> {
    let pages = gh::api_json(
        &app.gh_bin,
        &format!("repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100"),
        &["--paginate", "--slurp"],
    )
    .await?;
    let prefix = format!("e2e-observation-{run_id}-");
    let mut found: Vec<(u64, String)> = pages
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["artifacts"].as_array().cloned().unwrap_or_default())
        .filter(|a| a["expired"] != true)
        .filter_map(|a| Some((a["id"].as_u64()?, a["name"].as_str()?.to_string())))
        .filter(|(_, n)| n.starts_with(&prefix) && n.contains("case-"))
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    if let Some(b) = budget {
        let used = b.used.load(Ordering::SeqCst);
        // a campaign is read whole or not at all; the first one always fits
        if used > 0 && used + found.len() as u64 > b.max {
            return Err(ApiError::new(
                "budget",
                format!(
                    "Download cap of {} reached for this round; the next round continues.",
                    b.max
                ),
            ));
        }
        b.used.fetch_add(found.len() as u64, Ordering::SeqCst);
    }
    let mut cases = vec![];
    for chunk in found.chunks(4) {
        let mut set = tokio::task::JoinSet::new();
        for (id, name) in chunk {
            let (app, repo, id, name) = (app.clone(), repo.to_string(), *id, name.clone());
            set.spawn(async move { read_case(&app, &repo, run_id, id, &name).await });
        }
        while let Some(joined) = set.join_next().await {
            cases.extend(joined.map_err(|e| ApiError::new("internal", e.to_string()))??);
        }
    }
    cases.sort_by(|a, b| a.case.artifact.cmp(&b.case.artifact));
    Ok(cases)
}

/// GitHub core quota. Free to ask.
pub struct Quota {
    pub remaining: u64,
    pub limit: u64,
    pub reset: i64,
}

pub async fn quota(app: &App) -> R<Quota> {
    let v = gh::api_json(&app.gh_bin, "rate_limit", &[]).await?;
    let core = &v["resources"]["core"];
    Ok(Quota {
        remaining: core["remaining"].as_u64().unwrap_or(0),
        limit: core["limit"].as_u64().unwrap_or(5000),
        reset: core["reset"].as_i64().unwrap_or(0),
    })
}

/// Read one campaign. Never fails: an error becomes `ingest_error`, and the
/// campaign is tried again on the next round.
pub async fn read_run(
    app: &Arc<App>,
    cfg: &Config,
    g: &GhRun,
    tag: Option<ProofTag>,
    budget: Option<&Budget>,
) -> R<RunFile> {
    let title = parse_title(&g.display_title);
    let (cases, error) = match read_cases(app, &cfg.e2e_repo, g.database_id, budget).await {
        Ok(c) => (c, None),
        Err(e) if e.code == "budget" => return Err(e),
        Err(e) => (vec![], Some(e.message)),
    };
    let tokens: Vec<f64> = cases.iter().map(|c| c.case.metrics.tokens as f64).collect();
    let errors: Vec<f64> = cases
        .iter()
        .map(|c| c.case.metrics.call_errors as f64)
        .collect();
    let run = Run {
        gh_run_id: g.database_id,
        url: format!(
            "https://github.com/{}/actions/runs/{}",
            cfg.e2e_repo, g.database_id
        ),
        title: g.display_title.clone(),
        suite: title.as_ref().map(|t| t.suite.clone()).unwrap_or_default(),
        model: title.as_ref().map(|t| t.model.clone()).unwrap_or_default(),
        request: title.and_then(|t| t.request),
        created_at: g.created_at.clone(),
        conclusion: if g.conclusion.as_deref() == Some("success") {
            "success"
        } else {
            "failure"
        }
        .into(),
        source: if tag.is_some() {
            RunSource::Proof
        } else {
            RunSource::Ci
        },
        proof: tag,
        harness_build: cases.iter().find_map(|c| c.case.harness_build.clone()),
        case_keys: cases.iter().map(|c| c.case.key.clone()).collect(),
        cases_passed: cases.iter().filter(|c| c.case.passed).count() as u64,
        cases_total: cases.len() as u64,
        tokens_per_case: mean(&tokens),
        errors_per_case: mean(&errors),
        ingest_error: error,
    };
    Ok(RunFile { run, cases })
}

/// What one round did.
struct Round {
    new_runs: u64,
    /// stopped by the download cap: more remain
    partial: bool,
    /// stopped by the quota reserve
    pause: Option<Quota>,
    failed: Vec<String>,
}

async fn round_inner(app: &Arc<App>) -> R<Round> {
    let cfg = app.cfg();
    let mut round = Round {
        new_runs: 0,
        partial: false,
        pause: None,
        failed: vec![],
    };
    let cutoff = iso(now_secs() - cfg.ingest.days as i64 * 86_400);
    let day = &cutoff[..10];
    let created = format!(">={day}");
    if let Some(q) = quota_stop(app, &cfg).await? {
        round.pause = Some(q);
        return Ok(round);
    }
    let mut listed = list_runs(
        app,
        &cfg,
        &[
            "--status",
            "completed",
            "--limit",
            "300",
            "--created",
            &created,
        ],
    )
    .await?;
    listed.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let todo: Vec<GhRun> = {
        let st = app.st();
        listed
            .into_iter()
            .filter(|g| {
                matches!(g.conclusion.as_deref(), Some("success" | "failure"))
                    && g.created_at >= cutoff
            })
            .filter(|g| {
                st.runs
                    .get(&g.database_id)
                    .is_none_or(|r| r.run.ingest_error.is_some())
            })
            .filter(|g| {
                parse_title(&g.display_title).is_some_and(|t| {
                    t.request.as_deref().is_none_or(|r| !r.starts_with("eval-"))
                        && (cfg.ingest.suites.is_empty() || cfg.ingest.suites.contains(&t.suite))
                })
            })
            .take(cfg.ingest.max_runs as usize)
            .collect()
    };
    let budget = Budget {
        max: cfg.ingest.max_downloads,
        used: AtomicU64::new(0),
    };
    for g in todo {
        if let Some(q) = quota_stop(app, &cfg).await? {
            round.pause = Some(q);
            break;
        }
        let rf = match read_run(app, &cfg, &g, None, Some(&budget)).await {
            Ok(rf) => rf,
            Err(e) if e.code == "budget" => {
                round.partial = true;
                break;
            }
            Err(e) => return Err(e),
        };
        let limited = rf
            .run
            .ingest_error
            .as_deref()
            .is_some_and(|e| e.contains("rate limit"));
        match &rf.run.ingest_error {
            Some(e) => round.failed.push(format!(
                "run {}: {}",
                g.database_id,
                crate::measure::truncate(e, 160)
            )),
            None => round.new_runs += 1,
        }
        app.save_run(rf)?;
        if limited {
            break;
        }
    }
    Ok(round)
}

/// Record the quota seen; `Some(quota)` when it is below the configured reserve.
async fn quota_stop(app: &App, cfg: &Config) -> R<Option<Quota>> {
    let q = quota(app).await?;
    app.st().ingest.quota = Some(QuotaInfo {
        remaining: q.remaining,
        limit: q.limit,
        reserve: cfg.ingest.api_reserve,
        reset_at: iso(q.reset),
    });
    Ok((q.remaining < cfg.ingest.api_reserve).then_some(q))
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn hhmm(secs: i64) -> String {
    iso(secs)[11..16].to_string()
}

fn campaigns(n: u64) -> String {
    format!("{n} new campaign{}", if n == 1 { "" } else { "s" })
}

/// Start a read unless one is running or the quota pause has not ended.
/// `Err` carries the sentence that says why not.
pub fn start(app: &Arc<App>) -> Result<(), String> {
    {
        let mut st = app.st();
        let now = now_secs();
        if st.ingest.running {
            return Err("A read is already running.".into());
        }
        if st.ingest.state == "paused" && st.ingest.paused_secs > now {
            return Err(st.ingest.message.clone());
        }
        st.ingest.running = true;
        st.ingest.last_started_at = Some(now_iso());
        st.ingest.started_secs = now;
    }
    let app = app.clone();
    tokio::spawn(async move {
        let result = round_inner(&app).await;
        let cfg = app.cfg();
        let now = now_secs();
        let next = hhmm(now + cfg.ingest.every_minutes as i64 * 60);
        let mut st = app.st();
        let i = &mut st.ingest;
        i.running = false;
        i.last_finished_at = Some(now_iso());
        i.paused_until = None;
        i.paused_secs = 0;
        match result {
            Err(e) => {
                tracing::warn!(error = %e, "ingest round failed");
                i.state = "failed".into();
                i.message = format!(
                    "The last read failed: {}. Next attempt at {next} UTC.",
                    crate::measure::truncate(&e.message, 200)
                );
                i.last_error = Some(e.message);
            }
            Ok(r) => {
                i.last_new_runs = r.new_runs;
                if let Some(q) = r.pause {
                    i.state = "paused".into();
                    i.last_error = None;
                    i.paused_secs = q.reset;
                    i.paused_until = Some(iso(q.reset));
                    i.message = format!(
                        "Paused until {} UTC: {} GitHub API calls left this hour, below the {} kept for other tools.",
                        hhmm(q.reset),
                        thousands(q.remaining),
                        thousands(cfg.ingest.api_reserve)
                    );
                } else if !r.failed.is_empty() {
                    tracing::warn!(failed = ?r.failed, "some campaigns could not be read");
                    i.state = "failed".into();
                    i.message = format!(
                        "{} campaign(s) could not be read and will be retried. Next read at {next} UTC.",
                        r.failed.len()
                    );
                    i.last_error = Some(r.failed.join("; "));
                } else {
                    i.state = "idle".into();
                    i.last_error = None;
                    i.last_success_at = Some(now_iso());
                    i.message = if r.partial {
                        format!(
                            "Read {}; more remain and the next read continues at {next} UTC.",
                            campaigns(r.new_runs)
                        )
                    } else if r.new_runs > 0 {
                        format!("Read {}. Next read at {next} UTC.", campaigns(r.new_runs))
                    } else {
                        format!("Up to date. Next read at {next} UTC.")
                    };
                }
            }
        }
    });
    Ok(())
}

/// The ingest state the page sees: derived fields filled in.
pub fn view(app: &App) -> IngestState {
    let st = app.st();
    let now = now_secs();
    let mut i = st.ingest.clone();
    i.runs = st.runs.len() as u64;
    i.cases = st.runs.values().map(|r| r.cases.len() as u64).sum();
    if i.running {
        i.state = "reading".into();
        i.message = "Reading GitHub campaigns now.".into();
    } else if i.state.is_empty() {
        i.state = "idle".into();
        i.message = "Not read yet.".into();
    } else if i.state == "paused" && i.paused_secs <= now {
        i.state = "idle".into();
        i.paused_until = None;
        i.message = "The quota pause is over; the next read is due.".into();
    }
    i.next_at = st
        .cfg
        .ingest
        .enabled
        .then(|| iso(next_due(&st.cfg, &st.ingest, now)));
    i
}

fn next_due(cfg: &Config, i: &IngestState, now: i64) -> i64 {
    let scheduled = if i.started_secs == 0 {
        now
    } else {
        i.started_secs + cfg.ingest.every_minutes as i64 * 60
    };
    scheduled.max(i.paused_secs)
}

/// Every `ingest.every_minutes` while `ingest.enabled`, never inside a quota pause.
pub fn spawn_loop(app: Arc<App>) {
    tokio::spawn(async move {
        let mut prs_checked = 0;
        loop {
            if now_secs() - prs_checked >= PR_CHECK_SECS {
                prs_checked = now_secs();
                refresh_prs(&app).await;
            }
            let due = {
                let st = app.st();
                let now = now_secs();
                st.cfg.ingest.enabled && next_due(&st.cfg, &st.ingest, now) <= now
            };
            if due {
                let _ = start(&app);
            }
            tokio::time::sleep(Duration::from_secs(20)).await;
        }
    });
}

const PR_CHECK_SECS: i64 = 600;

/// What became of the pull requests eval opened, so the console lists only the
/// open ones to review. One `gh pr view` per open PR every ten minutes.
async fn refresh_prs(app: &App) {
    let (repo, open): (String, Vec<(String, PullRequest)>) = {
        let st = app.st();
        let open = st
            .fixes
            .values()
            .filter_map(|r| {
                let pr = r.fix.pull_request.as_ref()?;
                pr.state
                    .as_deref()
                    .is_none_or(|s| s == "open")
                    .then(|| (r.fix.id.clone(), pr.clone()))
            })
            .collect();
        (st.cfg.workers_repo.clone(), open)
    };
    for (id, pr) in open {
        let number = pr.number.to_string();
        let args = [
            "pr",
            "view",
            &number,
            "-R",
            &repo,
            "--json",
            "state,isDraft",
        ];
        let Ok(out) = gh::gh(&app.gh_bin, &args).await else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&out) else {
            continue;
        };
        let state = v["state"].as_str().map(str::to_lowercase);
        let draft = v["isDraft"].as_bool().unwrap_or(pr.draft);
        if state.is_some() && (state != pr.state || draft != pr.draft) {
            let _ = app.update_fix(&id, |r| {
                if let Some(p) = r.fix.pull_request.as_mut() {
                    p.state = state;
                    p.draft = draft;
                }
            });
        }
    }
}

const MEASURE_VERSION: &str = "6";

/// When the measurement changed, redo it from the kept results.json and
/// transcript.json: no GitHub calls. Runs once per version, marked in the data dir.
pub fn remeasure(app: &App) -> R<u64> {
    let marker = app.dir.join("measure.version");
    if std::fs::read_to_string(&marker).is_ok_and(|v| v.trim() == MEASURE_VERSION) {
        return Ok(0);
    }
    let runs: Vec<RunFile> = app.st().runs.values().cloned().collect();
    let mut redone = 0;
    for mut rf in runs {
        let mut changed = false;
        for rec in rf.cases.iter_mut() {
            let dir = app
                .dir
                .join("cases")
                .join(rf.run.gh_run_id.to_string())
                .join(&rec.case.artifact);
            let Ok(raw) = std::fs::read(dir.join("results.json")) else {
                continue;
            };
            let results: Value = serde_json::from_slice(&raw)?;
            let transcript: Value = std::fs::read(dir.join("transcript.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null);
            let (case, hits) = measure(
                &results,
                &transcript,
                rf.run.gh_run_id,
                &rec.case.artifact,
                rec.case.repetition,
            );
            *rec = CaseRec { case, hits };
            changed = true;
            redone += 1;
        }
        if changed {
            let tokens: Vec<f64> = rf
                .cases
                .iter()
                .map(|c| c.case.metrics.tokens as f64)
                .collect();
            let errors: Vec<f64> = rf
                .cases
                .iter()
                .map(|c| c.case.metrics.call_errors as f64)
                .collect();
            rf.run.tokens_per_case = mean(&tokens);
            rf.run.errors_per_case = mean(&errors);
            app.save_run(rf)?;
        }
    }
    write_atomic(&marker, MEASURE_VERSION.as_bytes())?;
    Ok(redone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_like_the_page_wants() {
        assert_eq!(thousands(1703), "1,703");
        assert_eq!(thousands(2000), "2,000");
        assert_eq!(thousands(12), "12");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn titles_parse() {
        let t =
            parse_title("E2E run · pr · deepseek/deepseek-flash · wf-study-workflow-3").unwrap();
        assert_eq!(
            (t.suite.as_str(), t.model.as_str(), t.request.as_deref()),
            ("pr", "deepseek/deepseek-flash", Some("wf-study-workflow-3"))
        );
        let t = parse_title("E2E run · regression · zai/glm-5").unwrap();
        assert_eq!(t.request, None);
        let t = parse_title("E2E run · custom suite · a/b · eval-fx_0123abcd-control").unwrap();
        assert_eq!(t.suite, "custom suite");
        assert!(parse_title("E2E · 5b5f0e3e-0000-4000-8000-000000000000").is_none());
        assert!(parse_title("Execute exact-stack Harness E2E campaign").is_none());
    }

    #[test]
    fn proof_requests_are_recognized() {
        let tag = proof_tag("eval-fx_0123abcd-control").unwrap();
        assert_eq!(
            (tag.fix_id.as_str(), tag.side),
            ("fx_0123abcd", Side::Control)
        );
        assert_eq!(
            proof_tag("eval-fx_0123abcd-a2-candidate").unwrap().side,
            Side::Candidate
        );
        assert!(proof_tag("wf-study-workflow-3").is_none());
        assert!(proof_tag("eval-something-control").is_none());
    }

    #[test]
    fn repetition_comes_from_the_artifact_name() {
        assert_eq!(
            repetition_of("e2e-observation-48439006648-pr-r01-case-shell-coder-sandbox-gh-1"),
            Some(1)
        );
        assert_eq!(
            repetition_of("e2e-observation-1-regression-r12-case-timer-gh-1"),
            Some(12)
        );
        assert_eq!(repetition_of("e2e-observation-1-case-timer-gh-1"), None);
    }
}
