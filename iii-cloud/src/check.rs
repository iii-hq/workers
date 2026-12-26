//! `iii-cloud::check` (spec §4): the cloud plan for a commit, the checks here,
//! one list of problems, and the readiness rule. The pure rules (issue to
//! problem, owner table, plan digest, ready, report) are public for the tests.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::time::timeout_at;

use crate::cloud::Req;
use crate::ctx::{Ctx, new_id, now, short};
use crate::error::{CloudError, Res};
use crate::local::{LocalInput, Lock, Manifest, accepts_cloud_block, local_checks, parse_version};
use crate::tool::{self, git};
use crate::types::*;

/// `extra` tells apart problems of one code with no file (which variable, which runtime).
pub fn problem_id(
    source: Source,
    code: &str,
    file: Option<&str>,
    line: Option<u32>,
    extra: &str,
) -> String {
    let source = match source {
        Source::CloudPlan => "cloud_plan",
        Source::CheckHere => "check_here",
    };
    let mut hash = Sha1::new();
    hash.update(format!(
        "{source}\n{code}\n{}\n{}\n{extra}",
        file.unwrap_or(""),
        line.map(|l| l.to_string()).unwrap_or_default()
    ));
    hex::encode(hash.finalize())
}

/// Codes that always go to the person, whatever their `kind` (spec §4).
/// Pinned by a golden test; `skills/plan-codes.md` lists the same set.
pub const PERSON_CODES: [&str; 9] = [
    "LOCK_MISSING",
    "RUNTIME_UNSUPPORTED",
    "LITERAL_CREDENTIAL",
    "SECRET_MISSING",
    "MULTIPLE_HTTP_GROUPS",
    "LOCAL_CONFIG_NOT_SET",
    "ENV_FILE_MISSING",
    "EMPTY_DEFAULT_VARIABLE",
    "WEB_*",
];

/// Who handles a plan issue. `fix_in_repo` is the agent's, `resolve_here` the
/// person's; a note without a kind goes to the person when it warns and to
/// nobody when it is only information.
pub fn owner_for(code: &str, kind: Option<&str>, severity: Severity) -> Owner {
    if PERSON_CODES.contains(&code) || code.starts_with("WEB_") {
        return Owner::Person;
    }
    match (kind, severity) {
        (Some("fix_in_repo"), _) => Owner::Agent,
        (Some("resolve_here"), _) => Owner::Person,
        (_, Severity::Info) => Owner::None,
        _ => Owner::Person,
    }
}

fn severity_of(issue: &Value) -> Severity {
    match issue.get("severity").and_then(Value::as_str) {
        Some("block") => Severity::Block,
        Some("info") => Severity::Info,
        _ => Severity::Warn,
    }
}

/// The literal a `LITERAL_CREDENTIAL` issue shows: the value of its line in the excerpt (or of
/// every excerpt line when the issue has no line), and the cloud's own `context.value`.
fn literals_of(issue: &Value) -> Vec<String> {
    let value_of = |line: &str| -> Option<String> {
        let line = line.trim().trim_start_matches("- ").trim();
        let at = line.find([':', '='])?;
        let value = line[at + 1..].split(" #").next().unwrap_or("");
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (!value.is_empty() && !value.starts_with('$')).then(|| value.to_string())
    };
    let mut out: Vec<String> = issue
        .pointer("/context/value")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect();
    if let Some(e) = issue.get("excerpt") {
        let start = e.get("start_line").and_then(Value::as_u64);
        let at = issue.pointer("/location/line").and_then(Value::as_u64);
        for (i, l) in e
            .get("lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .enumerate()
        {
            if at.is_none() || start.is_some_and(|s| s + i as u64 == at.unwrap_or(0)) {
                out.extend(value_of(l));
            }
        }
    }
    out
}

/// The plan's excerpt and detail show the credential as written in the file: it never leaves
/// this worker (the page, the agent's brief, the report).
fn hide_literal(p: &mut Problem, issue: &Value) {
    let secrets = literals_of(issue);
    let hide = |t: &str| crate::run::redact(t, &secrets);
    if let Some(e) = p.excerpt.as_mut() {
        e.lines = e.lines.iter().map(|l| hide(l)).collect();
    }
    p.detail = p.detail.as_deref().map(hide);
    p.fix = p.fix.as_deref().map(hide);
}

/// `issues[]` and `deploy_issues[]` of a plan as problems.
pub fn plan_problems(plan: &Value) -> Vec<Problem> {
    ["issues", "deploy_issues"]
        .iter()
        .flat_map(|k| plan.get(*k).and_then(Value::as_array).into_iter().flatten())
        .map(|issue| {
            let cloud = issue
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_string();
            let code = issue
                .pointer("/context/iii_code")
                .and_then(Value::as_str)
                .unwrap_or(&cloud)
                .to_string();
            let severity = severity_of(issue);
            let file = issue
                .pointer("/location/file")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let line = issue
                .pointer("/location/line")
                .and_then(Value::as_u64)
                .map(|l| l as u32);
            let excerpt = issue.get("excerpt").and_then(|e| {
                Some(Excerpt {
                    start_line: e.get("start_line")?.as_u64()? as u32,
                    lines: e
                        .get("lines")?
                        .as_array()?
                        .iter()
                        .filter_map(|l| l.as_str().map(str::to_owned))
                        .collect(),
                })
            });
            let detail = crate::problems::plan_detail(issue);
            let kind = issue.get("kind").and_then(Value::as_str);
            // A YAML path identifies the same finding when edits above it move the line.
            // Without one, keep the location so separate occurrences stay separate.
            let path = issue
                .pointer("/location/path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty());
            let mut problem = Problem {
                skipped: false,
                variable: crate::problems::issue_variable(issue).map(str::to_owned),
                id: problem_id(
                    Source::CloudPlan,
                    &code,
                    file.as_deref(),
                    line.filter(|_| path.is_none()),
                    path.or(detail.as_deref()).unwrap_or(""),
                ),
                source: Source::CloudPlan,
                owner: owner_for(&code, kind, severity),
                title: crate::problems::title_for(&code),
                fix: crate::problems::plan_fix(&code, issue, plan),
                detail,
                code,
                cloud_code: Some(cloud),
                severity,
                file,
                line,
                excerpt,
            };
            if let Some(name) = crate::problems::issue_variable(issue) {
                crate::problems::database_value_owner(&mut problem, name);
            }
            if problem.code == "LITERAL_CREDENTIAL" {
                hide_literal(&mut problem, issue);
            }
            problem
        })
        .collect()
}

/// Sorted keys, no whitespace.
pub fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_default(),
                        canonical(&map[*k])
                    )
                })
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// The plan keys the digest covers (and `differing_keys` names).
pub const DIGEST_KEYS: [&str; 8] = [
    "overrides",
    "settings",
    "workers",
    "groups",
    "resources",
    "variables",
    "issues",
    "deploy_issues",
];

/// SHA-256 of the plan without its commit (spec §8): `source.commit`,
/// `source.branch` and `environment` are left out.
pub fn plan_digest(plan: &Value) -> String {
    let mut subset = Map::new();
    for key in DIGEST_KEYS {
        subset.insert(
            key.to_string(),
            plan.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    for key in ["manifest_sha256", "lock_sha256"] {
        subset.insert(
            key.to_string(),
            plan.pointer(&format!("/source/{key}"))
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    hex::encode(Sha256::digest(canonical(&Value::Object(subset)).as_bytes()))
}

/// The top-level keys of the digest input that differ between two plans.
pub fn differing_keys(a: &Value, b: &Value) -> Vec<String> {
    let mut keys = vec![];
    for key in DIGEST_KEYS {
        if a.get(key).unwrap_or(&Value::Null) != b.get(key).unwrap_or(&Value::Null) {
            keys.push(key.to_string());
        }
    }
    for key in ["manifest_sha256", "lock_sha256"] {
        let at = format!("/source/{key}");
        if a.pointer(&at) != b.pointer(&at) {
            keys.push(key.to_string());
        }
    }
    keys
}

/// Delete the saved plans of checks no longer kept.
pub fn prune_plans(ctx: &Ctx) {
    let kept: Vec<String> = ctx
        .store
        .read(|s| s.checks.iter().map(|c| c.id.clone()).collect());
    let Ok(read) = std::fs::read_dir(ctx.store.dir().join("plans")) else {
        return;
    };
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !kept.iter().any(|id| name == format!("{id}.json")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn confirmations(plan: &Value) -> Confirmations {
    let resources = plan
        .get("resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.get("action").and_then(Value::as_str) == Some("create"))
        .map(|r| ResourceConfirmation {
            kind: r
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            alias: r
                .get("alias")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            binding: r.get("binding").and_then(Value::as_str).map(str::to_owned),
            tier: r
                .pointer("/postgres/tier")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
        .collect();
    let overrides = plan
        .get("overrides")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|o| OverrideConfirmation {
            setting: o
                .get("setting")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            console: o.get("console").cloned().unwrap_or(Value::Null),
            file: o.get("file").cloned().unwrap_or(Value::Null),
        })
        .collect();
    Confirmations {
        resources,
        overrides,
    }
}

/// The workers of a plan of iii cloud, each with the runtime it runs with there.
pub(crate) fn plan_workers(plan: &Value) -> Option<Vec<(String, Option<String>)>> {
    let workers = plan.get("workers")?.as_array()?.iter();
    let each = workers.filter_map(|w| {
        let runtime = w["runtime"].as_str().map(str::to_owned);
        Some((w["name"].as_str()?.to_owned(), runtime))
    });
    Some(each.collect())
}

/// The plan part of a 200 answer.
pub fn plan_part(answer: &Value) -> (PlanPart, Vec<Problem>) {
    let plan = answer.get("plan").unwrap_or(&Value::Null);
    let problems = plan_problems(plan);
    let blocking = problems
        .iter()
        .filter(|p| p.severity == Severity::Block)
        .count() as u32;
    let warnings = problems
        .iter()
        .filter(|p| p.severity == Severity::Warn)
        .count() as u32;
    let can_deploy = answer
        .get("can_deploy")
        .and_then(Value::as_bool)
        .unwrap_or(blocking == 0);
    let part = PlanPart {
        status: if can_deploy {
            PlanStatus::Clean
        } else {
            PlanStatus::Blocked
        },
        fingerprint: answer
            .get("fingerprint")
            .and_then(Value::as_str)
            .map(str::to_owned),
        digest: Some(plan_digest(plan)),
        blocking,
        warnings,
        at_least: blocking > 0,
        confirmations: confirmations(plan),
        web_candidates: plan.pointer("/settings/web_candidates").cloned(),
        error: None,
        summary: plan
            .get("workers")
            .and_then(Value::as_array)
            .map(|workers| PlanSummary {
                workers: workers.len() as u32,
                groups: plan
                    .get("groups")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|g| g.get("name")?.as_str().map(str::to_owned))
                    .collect(),
            }),
    };
    (part, problems)
}

/// The plan problems the person skipped for now: `skipped`. By name
/// (`values::skip`), `EMPTY_DEFAULT_VARIABLE` turns to info (it never counts)
/// and `SECRET_MISSING` stays a block, since iii cloud needs a value to
/// deploy, even an empty one. By code (`problem::skip`), a warning turns to info.
pub fn mark_skipped(
    answer: &Value,
    part: &mut PlanPart,
    problems: &mut [Problem],
    skipped: &std::collections::BTreeSet<String>,
    codes: &std::collections::BTreeSet<String>,
) {
    for p in problems.iter_mut() {
        if codes.contains(&p.code) && p.severity == Severity::Warn {
            p.skipped = true;
            p.severity = Severity::Info;
        }
    }
    let plan = answer.get("plan").unwrap_or(&Value::Null);
    // `plan_problems` keeps the issues' order: one problem per issue.
    let issues = ["issues", "deploy_issues"]
        .iter()
        .flat_map(|k| plan.get(*k).and_then(Value::as_array).into_iter().flatten());
    for (p, issue) in problems.iter_mut().zip(issues) {
        if !crate::problems::issue_variable(issue).is_some_and(|n| skipped.contains(n)) {
            continue;
        }
        match p.code.as_str() {
            "EMPTY_DEFAULT_VARIABLE" => {
                p.skipped = true;
                p.severity = Severity::Info;
            }
            "SECRET_MISSING" => {
                p.skipped = true;
                p.detail = Some("iii cloud needs a value to deploy, even an empty one.".into());
            }
            _ => {}
        }
    }
    part.warnings = problems
        .iter()
        .filter(|p| p.severity == Severity::Warn)
        .count() as u32;
}

fn empty_plan(status: PlanStatus, error: Option<CloudError>) -> PlanPart {
    PlanPart {
        status,
        fingerprint: None,
        digest: None,
        blocking: 0,
        warnings: 0,
        at_least: false,
        confirmations: Confirmations {
            resources: vec![],
            overrides: vec![],
        },
        web_candidates: None,
        error: error.map(|e| e.to_worker_error()),
        summary: None,
    }
}

/// Codes of the checks here that are about the local run only: none changes what a deployment
/// does. Mirrored by `RUN_ONLY` in the page's `model.ts`.
pub const RUN_ONLY: [&str; 3] = [
    "LOCAL_ENGINE_VERSION",
    "LOCAL_VARIABLE_UNSET",
    "UNCOMMITTED_CHANGES",
];

/// The `iii` of this machine cannot run the project (`local::engine_version`).
pub fn no_run_here(problems: &[Problem]) -> bool {
    problems
        .iter()
        .any(|p| p.code == "LOCAL_ENGINE_VERSION" && p.severity == Severity::Block)
}

/// What Deploy needs: iii cloud's plan accepts the commit and no check here blocks it, the
/// run-only ones aside. The local run informs: iii cloud runs its own stages and keeps what is
/// live when a deployment fails them. A ready check is always deployable.
pub fn is_deployable(c: &Check) -> bool {
    c.ready
        || (c.plan.status == PlanStatus::Clean
            && !c.problems.iter().any(|p| {
                p.source == Source::CheckHere
                    && p.severity == Severity::Block
                    && !RUN_ONLY.contains(&p.code.as_str())
            }))
}

/// `ready = plan clean, no blocking problem here, and a passed run for this commit`.
pub fn is_ready(plan: &PlanPart, problems: &[Problem], run: Option<&Run>, commit: &str) -> bool {
    plan.status == PlanStatus::Clean
        && !problems
            .iter()
            .any(|p| p.source == Source::CheckHere && p.severity == Severity::Block)
        && run.is_some_and(|r| r.status == RunStatus::Passed && r.commit == commit)
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

pub fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// A run stage in plain words.
fn stage_words(stage: StageName) -> &'static str {
    match stage {
        StageName::Install => "the install",
        StageName::Build => "the build",
        StageName::Release => "the release command",
        StageName::ComposeUp => "compose up",
        StageName::Workers => "starting the workers",
        StageName::Routes => "checking the routes",
        StageName::Healthcheck => "the health check",
    }
}

/// The text the agent pastes into the pull request body (spec §4).
pub fn report(commit: &str, plan: &PlanPart, run: Option<&Run>) -> String {
    let sha = short(commit);
    let plan_line = match plan.status {
        PlanStatus::Clean => format!("Cloud plan for {sha}: no blocking issue."),
        PlanStatus::Blocked => format!(
            "Cloud plan for {sha}: {} blocking issue{}{}.",
            plan.blocking,
            if plan.blocking == 1 { "" } else { "s" },
            if plan.at_least { " at least" } else { "" }
        ),
        PlanStatus::NotPushed => format!(
            "Cloud plan for {sha}: not pushed to GitHub yet, so the cloud has no plan for it."
        ),
        PlanStatus::CommitNotPlanned => format!(
            "Cloud plan for {sha}: the cloud can't see this commit in the repository yet (push the branch)."
        ),
        PlanStatus::Unavailable => format!("Cloud plan for {sha}: unavailable."),
    };
    let run_line = match run {
        None => "Not run here yet.".to_string(),
        Some(r) if r.status == RunStatus::Running => "Running here like the cloud.".to_string(),
        Some(r) if r.status == RunStatus::Failed => match &r.error {
            Some(e) => format!(
                "Ran here like the cloud and failed at {}: {}.",
                stage_words(e.stage),
                e.code
            ),
            None => "Ran here like the cloud and failed.".to_string(),
        },
        Some(r) => {
            let prefix = r
                .routes
                .prefix
                .as_ref()
                .map(|p| format!(" under {p}"))
                .unwrap_or_default();
            let health = r
                .healthcheck
                .as_ref()
                .and_then(|h| h.status)
                .map(|s| format!(", healthcheck {s}"))
                .unwrap_or_default();
            // Its only container is the one that `cloud.web` serves, which registers nothing to count.
            if r.workers.total == 0 && r.routes.count == 0 {
                format!("Ran here like the cloud. The app started and stayed up{health}.")
            } else {
                format!(
                    "Ran here like the cloud: {} of {} workers, {} routes{prefix}{health}.",
                    r.workers.ready, r.workers.total, r.routes.count
                )
            }
        }
    };
    let covered = run
        .map(|r| r.not_covered.clone())
        .unwrap_or_else(default_not_covered);
    let covered: Vec<String> = covered.iter().map(|s| lower_first(s)).collect();
    format!(
        "## iii cloud readiness\n{plan_line}\n{run_line}\nNot covered: {}.\n",
        join_and(&covered)
    )
}

pub fn default_not_covered() -> Vec<String> {
    vec![
        "The cloud's build container".into(),
        "Production's secret values".into(),
        "Its machine size".into(),
        "Real traffic".into(),
    ]
}

/// Remote branch tips contain the commit: GitHub has it. Only the environment
/// branch is fetched by `fetch_remote`, so a commit on no tracking ref gets one
/// `git fetch origin` (every branch) before it counts as not pushed.
pub async fn pushed(ws: &std::path::Path, sha: &str) -> bool {
    let on_remote = || async {
        git(ws, &["branch", "-r", "--contains", sha])
            .await
            .is_ok_and(|o| !o.trim().is_empty())
    };
    if on_remote().await {
        return true;
    }
    let _ = tool::run("git", &["fetch", "origin"], Some(ws), None, "TOOL_MISSING").await;
    on_remote().await
}

/// The check's one GitHub round trip: the environment branch's tip into its
/// remote-tracking ref, and the commit too when it is not in the repository.
/// False when the branch could not be fetched: its remote head is then unknown.
pub async fn fetch_remote(ws: &std::path::Path, branch: &str, commit: &str) -> bool {
    let run = |args: Vec<String>| async move {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        tool::run("git", &refs, Some(ws), None, "TOOL_MISSING").await
    };
    let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    let here = run(vec![
        "cat-file".into(),
        "-e".into(),
        format!("{commit}^{{commit}}"),
    ])
    .await
    .is_ok_and(|o| o.ok());
    // One after the other: two git processes on a repository can fail on its lock.
    let fetched = run(vec!["fetch".into(), "origin".into(), spec]).await;
    if !here {
        let _ = run(vec!["fetch".into(), "origin".into(), commit.into()]).await;
    }
    fetched.is_ok_and(|o| o.ok())
}

/// The environment branch's head as of the last `fetch_remote`.
pub async fn fetched_head(ws: &std::path::Path, branch: &str) -> Res<String> {
    git(
        ws,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/remotes/origin/{branch}^{{commit}}"),
        ],
    )
    .await
    .map(|s| s.trim().to_string())
    .map_err(|_| CloudError::new("GIT_FAILED", format!("origin has no branch {branch}.")))
}

/// `base` is an ancestor of `commit`; only exit 0 counts. Local, no fetch.
pub async fn is_ancestor(ws: &std::path::Path, base: &str, commit: &str) -> bool {
    tool::run(
        "git",
        &["merge-base", "--is-ancestor", base, commit],
        Some(ws),
        None,
        "TOOL_MISSING",
    )
    .await
    .is_ok_and(|o| o.code == Some(0))
}

/// The commits of `base..commit` in the workspace, newest first, at most 50.
/// Empty when the base is unknown or either commit is not here.
pub async fn commits_between(ws: &std::path::Path, base: &str, commit: &str) -> Vec<CommitLine> {
    if base.is_empty() {
        return vec![];
    }
    let range = format!("{base}..{commit}");
    git(ws, &["log", "--format=%H%x1f%s", "-n", "50", &range])
        .await
        .map(|out| commit_lines(&out))
        .unwrap_or_default()
}

/// What GitHub has, as this folder last heard: this worker's own branches there are not the person's.
const ON_GITHUB: [&str; 3] = ["--not", "--exclude=origin/iii-cloud/*", "--remotes=origin"];
/// More than these are not a commit somebody forgot to send.
const ONLY_HERE_MAX: usize = 50;

/// The commits of `tip` that only this folder has: not on GitHub, and none of `places` has them, nor the same
/// changes in another commit: the environment's branch, what is live there, what is about to be. `sent`: as in
/// [`in_other_commits`]. None: not known.
pub(crate) async fn only_here(
    dir: &Path,
    tip: &str,
    places: &[Option<&str>],
    sent: &[(String, String)],
) -> Option<Vec<CommitLine>> {
    let mut on = vec![];
    let places: Vec<&str> = places.iter().copied().flatten().collect();
    for place in places {
        if has_commit(dir, place).await {
            on.push(place);
        }
    }
    let most = (ONLY_HERE_MAX + 1).to_string();
    let mut args = vec!["log", "--no-merges", "--format=%H%x1f%s", "-n", &most, tip];
    args.extend(ON_GITHUB);
    args.extend(&on);
    let mut lines = commit_lines(&git(dir, &args).await.ok()?);
    if lines.is_empty() {
        return Some(lines);
    }
    let mut there = vec![];
    for place in &on {
        there.extend(in_other_commits(dir, place, tip, sent).await);
    }
    if !there.is_empty() {
        args.extend(there.iter().map(String::as_str));
        lines = commit_lines(&git(dir, &args).await.ok()?);
    }
    if lines.len() > ONLY_HERE_MAX {
        return None;
    }
    for place in on {
        if !lines.is_empty() {
            // `- <sha>`: it has the same change, as after a squash or a rebase on GitHub.
            let same = git(dir, &["cherry", place, tip]).await.ok()?;
            lines.retain(|c| !same.lines().any(|l| l.strip_prefix("- ") == Some(&c.sha)));
        }
    }
    Some(lines)
}

/// Whether the folder has this commit. Local, no fetch.
pub(crate) async fn has_commit(dir: &Path, sha: &str) -> bool {
    let commit = format!("{sha}^{{commit}}");
    git(dir, &["cat-file", "-e", &commit]).await.is_ok()
}

/// The newest commits of `tip` that `base` has in other ones: all under each of them is there too, whatever its
/// identifiers say. The one question for "is it live" and "is it on GitHub" (D-237, D-245). `sent`: of
/// [`crate::status::sent_as_another`], for what another commit changed since is not the same any more, and the
/// deployment that took them knows.
pub(crate) async fn in_other_commits(
    dir: &Path,
    base: &str,
    tip: &str,
    sent: &[(String, String)],
) -> Vec<String> {
    let mut there: Vec<String> = in_another_commit(dir, base, tip)
        .await
        .into_iter()
        .collect();
    for (commit, landed) in sent {
        if is_ancestor(dir, landed, base).await && has_commit(dir, commit).await {
            there.push(commit.clone());
        }
    }
    there
}

/// The newest commit of `tip` that `base` has in another one: a squash or a merge on GitHub leaves one there, and
/// the branch goes on over its own. To merge it would change nothing. None too when git can't say.
pub(crate) async fn in_another_commit(dir: &Path, base: &str, tip: &str) -> Option<String> {
    /// What two commits answered: it never changes, and the page asks every few seconds.
    static ASKED: LazyLock<Mutex<HashMap<String, Option<String>>>> =
        LazyLock::new(Default::default);
    let of = [format!("{base}^{{commit}}"), format!("{base}^{{tree}}")];
    let of = git(dir, &["rev-parse", &of[0], &of[1]]).await.ok()?;
    let (base, files) = of.trim().split_once('\n')?;
    let not = format!("^{base}");
    let own = ["log", "--format=%H %P", "-n", "50", tip, &not];
    let own = git(dir, &own).await.ok()?;
    let own: Vec<(&str, &str)> = own.lines().filter_map(|l| l.split_once(' ')).collect();
    // One after the other over `base`, all of them came after it.
    if own.last()?.1 == base && own.iter().all(|(_, parents)| !parents.contains(' ')) {
        return None;
    }
    let key = format!("{base} {}", own[0].0);
    if let Some(answer) = ASKED.lock().unwrap().get(&key) {
        return answer.clone();
    }
    let mut found = None;
    for (commit, _) in &own {
        let merge = ["merge-tree", "--write-tree", base, commit];
        let out = tool::run("git", &merge, Some(dir), None, "TOOL_MISSING").await;
        let out = out.ok()?;
        match out.code {
            Some(0) if out.stdout.trim() == files => {
                found = Some((*commit).to_owned());
                break;
            }
            // 1: they conflict.
            Some(0 | 1) => {}
            _ => return None,
        }
    }
    let mut asked = ASKED.lock().unwrap();
    if asked.len() > 200 {
        asked.clear();
    }
    asked.insert(key, found.clone());
    found
}

/// What the environment's branch was on before all of `commit` got there, when `head` has nothing else: the merge of a
/// work is no commit that its branch lacks. None: there is more on it, or git can't say.
async fn before_its_merge(ws: &Path, head: &str, commit: &str) -> Option<String> {
    let files = [head, commit].map(|c| format!("{c}^{{tree}}"));
    let files = git(ws, &["rev-parse", &files[0], &files[1]]).await.ok()?;
    let (there, here) = files.trim().split_once('\n')?;
    if there != here {
        return None;
    }
    let not = format!("^{commit}");
    let landed = ["log", "--first-parent", "--format=%P", head, &not];
    let landed = git(ws, &landed).await.ok()?;
    let before = landed.lines().last()?.split(' ').next()?;
    is_ancestor(ws, before, commit)
        .await
        .then(|| before.to_owned())
}

/// The commits of a `git log --format=%H%x1f%s`.
pub fn commit_lines(log: &str) -> Vec<CommitLine> {
    log.lines()
        .filter_map(|l| {
            let (sha, message) = l.split_once('\x1f')?;
            Some(CommitLine {
                sha: sha.to_string(),
                message: message.to_string(),
            })
        })
        .collect()
}

/// `iii-cloud::check::get`: a kept check as it was recorded; nothing runs again.
pub fn get(ctx: &Ctx, request: CheckGetRequest) -> Res<Check> {
    ctx.store
        .read(|s| s.find_check(&request.id).cloned())
        .ok_or_else(|| CloudError::invalid("no such check (only the latest 20 are kept)"))
}

/// `iii-cloud::check::read`: a slice of the run's whole log, and a file the worker kept of it, served
/// by the worker so the agent needs no grant to the data folder. Redacted with everything the
/// worker knows as a secret.
pub fn read(ctx: &Ctx, request: CheckReadRequest) -> Res<CheckRead> {
    const LOG_LINES_MAX: u32 = 400;
    const LEFT_BYTES_MAX: u64 = 256 * 1024;
    let check = get(
        ctx,
        CheckGetRequest {
            id: request.id.clone(),
        },
    )?;
    let run = check
        .run
        .ok_or_else(|| CloudError::invalid("that check has no run"))?;
    let log_path = run
        .log_path
        .as_deref()
        .map(PathBuf::from)
        .ok_or_else(|| CloudError::invalid("that run has no log"))?;
    let secrets = crate::handoff::env_values(ctx);
    let log = match request.log {
        None => None,
        Some(slice) => {
            use std::io::BufRead;
            let file = std::fs::File::open(&log_path)
                .map_err(|_| CloudError::invalid("the log of that run is gone"))?;
            let from = slice.from_line.unwrap_or(1).max(1);
            let take = slice.lines.unwrap_or(LOG_LINES_MAX).min(LOG_LINES_MAX);
            // Streamed: the log has no size cap, and the slice is a few lines of it.
            let (mut total, mut lines) = (0u32, vec![]);
            for line in std::io::BufReader::new(file).lines() {
                let Ok(line) = line else { break };
                total += 1;
                if total >= from && (lines.len() as u32) < take {
                    lines.push(crate::run::redact(&line, &secrets));
                }
            }
            Some(LogLines {
                from_line: from,
                total_lines: total,
                lines,
            })
        }
    };
    let left = match request.left {
        None => None,
        Some(path) => {
            // The copies of an older run were written with no secret replaced: never served.
            if !run.left_redacted {
                return Err(CloudError::new(
                    "NOT_AVAILABLE",
                    "The kept files of that run are not available to read.",
                ));
            }
            // Only what the worker itself kept for this run: a path of its lists, never another.
            if !run
                .restored
                .iter()
                .chain(run.moved.iter())
                .any(|p| *p == path)
            {
                return Err(CloudError::invalid(
                    "that path is not one the run's restored or moved lists name",
                ));
            }
            let run_dir = log_path
                .parent()
                .ok_or_else(|| CloudError::invalid("that run has no kept files"))?;
            if !run_dir.join("left").is_dir() {
                return Err(CloudError::new(
                    "NOT_AVAILABLE",
                    "The folder of that run is gone (only the latest runs are kept).",
                ));
            }
            // A path the listing shows redacted is read by that name: the index maps it back and
            // says whether the kept copy is text.
            let entry = std::fs::read_to_string(run_dir.join(crate::run::LEFT_INDEX))
                .ok()
                .and_then(|t| {
                    serde_json::from_str::<
                            std::collections::BTreeMap<String, crate::run::LeftEntry>,
                        >(&t)
                        .ok()
                })
                .and_then(|mut m| m.remove(&path));
            if entry.as_ref().is_some_and(|e| !e.text) {
                return Err(CloudError::invalid(
                    "the file is kept, not text: it is kept as it was, in the run's folder, for the person",
                ));
            }
            let real = entry.map(|e| e.path).unwrap_or_else(|| path.clone());
            let file = run_dir.join("left").join(&real);
            // A deletion keeps nothing; a link under `left/` is never followed.
            let meta = std::fs::symlink_metadata(&file).map_err(|_| {
                CloudError::invalid("nothing is kept for that path (the run deleted it)")
            })?;
            if !meta.is_file() {
                return Err(CloudError::invalid("the kept entry is not a plain file"));
            }
            if meta.len() > LEFT_BYTES_MAX {
                return Err(CloudError::invalid("the kept file is over 256 KiB"));
            }
            let bytes = std::fs::read(&file)
                .map_err(|_| CloudError::invalid("the kept file can't be read"))?;
            let content = String::from_utf8(bytes)
                .ok()
                .filter(|t| !t.contains('\0'))
                .ok_or_else(|| CloudError::invalid("the kept file is not text"))?;
            Some(LeftFile {
                path,
                content: crate::run::redact(&content, &secrets),
            })
        }
    };
    Ok(CheckRead { log, left })
}

/// `check {push: true}`: the checked commit goes to the workspace's branch on
/// origin, replacing an earlier try's (`--force-with-lease`). The commit, not
/// `HEAD`: a commit made meanwhile is not what this check plans. Only an
/// `iii-cloud/` fix branch no environment tracks: an environment's branch is
/// pushed by the person's deploy.
async fn push_fix_branch(sel: &Selected, commit: &str) -> Res<()> {
    let branch = fix_branch(sel).await?;
    git(
        &sel.workspace,
        &[
            "push",
            "--force-with-lease",
            "origin",
            &format!("{commit}:refs/heads/{branch}"),
        ],
    )
    .await
    .map(|_| ())
}

/// The workspace's branch when the check may push it: an `iii-cloud/` branch no environment
/// tracks. An environment's branch is pushed by the person's deploy only.
pub(crate) async fn fix_branch(sel: &Selected) -> Res<String> {
    let branch = git(&sel.workspace, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await?
        .trim()
        .to_string();
    let tracked = branch == sel.env.branch
        || sel
            .project
            .as_ref()
            .is_some_and(|p| p.deployed_branches().any(|b| b == branch));
    if tracked {
        return Err(CloudError::new(
            "PUSH_REFUSED",
            format!("An environment deploys {branch}: only the person's deploy pushes it."),
        ));
    }
    if !branch.starts_with("iii-cloud/") {
        return Err(CloudError::new(
            "PUSH_REFUSED",
            format!("{branch} is not a fix branch: the check pushes only an iii-cloud/ branch."),
        ));
    }
    Ok(branch)
}

/// The environment branch's head on the remote.
pub async fn remote_head(ws: &std::path::Path, branch: &str) -> Res<String> {
    remote_ref(ws, branch)
        .await?
        .ok_or_else(|| CloudError::new("GIT_FAILED", format!("origin has no branch {branch}.")))
}

/// A branch's head on the remote: `Ok(None)` when origin answered and has no
/// such branch, `Err` when it did not answer.
pub async fn remote_ref(ws: &std::path::Path, branch: &str) -> Res<Option<String>> {
    let out = git(
        ws,
        &["ls-remote", "origin", &format!("refs/heads/{branch}")],
    )
    .await?;
    Ok(out.split_whitespace().next().map(str::to_owned))
}

/// `base` is an ancestor of `commit`. The base is fetched first, and the
/// commit too when it is not here; only exit 0 counts.
pub async fn base_is_ancestor(
    ws: &std::path::Path,
    branch: &str,
    base: &str,
    commit: &str,
) -> bool {
    let run = |args: Vec<String>| async move {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        tool::run("git", &refs, Some(ws), None, "TOOL_MISSING").await
    };
    let _ = run(vec!["fetch".into(), "origin".into(), branch.into()]).await;
    if !run(vec![
        "cat-file".into(),
        "-e".into(),
        format!("{commit}^{{commit}}"),
    ])
    .await
    .is_ok_and(|o| o.ok())
    {
        let _ = run(vec!["fetch".into(), "origin".into(), commit.into()]).await;
    }
    run(vec![
        "merge-base".into(),
        "--is-ancestor".into(),
        base.into(),
        commit.into(),
    ])
    .await
    .is_ok_and(|o| o.code == Some(0))
}

pub async fn local_iii_version(iii_bin: &str) -> Option<String> {
    local_iii_probe(iii_bin).await.ok()
}

/// `iii_bin --version`: the version, or why it could not be read.
pub async fn local_iii_probe(iii_bin: &str) -> Result<String, String> {
    let out = tool::run(iii_bin, &["--version"], None, None, "TOOL_MISSING")
        .await
        .map_err(|e| {
            e.message
                .trim_start_matches(&format!("`{iii_bin}` "))
                .trim_end_matches('.')
                .to_string()
        })?;
    parse_version(&out.stdout).ok_or_else(|| match out.code {
        Some(0) => "it printed no version".to_string(),
        Some(c) => format!("it exited {c}"),
        None => "it was stopped by a signal".to_string(),
    })
}

/// Whether `gh` has an active account on github.com, the host the merge uses (`gh auth status
/// --hostname github.com --active`, 5 s at most): an account with a problem on another host does
/// not count. `Err(Some(reason))` when not signed in; `Err(None)` when it did not answer in time.
async fn gh_login(gh_bin: &str) -> Result<(), Option<String>> {
    let asked = tokio::time::timeout(Duration::from_secs(5), async {
        let ask = |args: &'static [&'static str]| tool::run(gh_bin, args, None, None, "GH_FAILED");
        let first = ask(&["auth", "status", "--hostname", "github.com", "--active"]).await?;
        // A gh older than 2.40 does not know `--active`: ask again without it.
        if !first.ok() && first.stderr.contains("unknown flag") {
            return ask(&["auth", "status", "--hostname", "github.com"]).await;
        }
        Ok(first)
    })
    .await;
    match asked {
        Err(_) => Err(None),
        Ok(Err(e)) => Err(Some(e.message)),
        Ok(Ok(out)) if out.ok() => Ok(()),
        Ok(Ok(_)) => Err(Some("`gh auth status` says you are not logged in".into())),
    }
}

#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Selected {
    pub workspace: PathBuf,
    pub env: EnvironmentInfo,
    pub team_id: String,
    /// The project it is of: the hand-off's own, else the selected one.
    pub project: Option<Box<Project>>,
}

impl Selected {
    /// The person's own folder of the project, else where this works.
    pub fn checkout(&self) -> PathBuf {
        match &self.project {
            Some(p) => PathBuf::from(&p.path),
            None => self.workspace.clone(),
        }
    }

    /// The console's names of the team and the project.
    pub fn slugs(&self) -> (Option<String>, Option<String>) {
        let p = self.project.as_ref();
        (
            p.and_then(|p| p.team.as_ref()).map(|t| t.slug.clone()),
            p.and_then(|p| p.cloud_project.as_ref())
                .map(|c| c.slug.clone()),
        )
    }
}

/// The selected environment, its workspace and team.
pub fn selected(ctx: &Ctx) -> Res<Selected> {
    let project = ctx.store.read(|s| s.project.clone());
    selected_of(ctx, &project.ok_or_else(CloudError::no_project)?)
}

/// The same of a project that was read already.
pub fn selected_of(ctx: &Ctx, project: &crate::types::Project) -> Res<Selected> {
    let (Some(ws), Some(env)) = (project.workspace.clone(), project.environment.clone()) else {
        return Err(CloudError::no_project());
    };
    let team_id = project
        .team
        .as_ref()
        .map(|t| t.id.clone())
        .or_else(|| {
            ctx.store.read(|s| {
                s.connection
                    .as_ref()
                    .and_then(|c| c.api_key.as_ref())
                    .map(|k| k.team_id.clone())
            })
        })
        .ok_or_else(CloudError::no_project)?;
    Ok(Selected {
        workspace: PathBuf::from(ws.path),
        env,
        team_id,
        project: Some(Box::new(project.clone())),
    })
}

/// The environment, worktree and team an agent's call acts on: the hand-off the
/// caller names (its own, whatever the page has selected now), else the global
/// selection. A hand-off whose worktree is on another branch is `WRONG_WORKTREE`.
pub async fn selected_for(ctx: &Ctx, handoff_id: Option<&str>) -> Res<Selected> {
    let Some(id) = handoff_id else {
        return selected(ctx);
    };
    let h = ctx
        .store
        .read(|s| s.handoffs.iter().find(|h| h.is(id)).cloned())
        .ok_or_else(|| CloudError::invalid("no such hand-off"))?;
    let h = crate::project::catches_up(ctx, h).await;
    let (Some(env), false) = (h.env.clone(), h.workspace_path.is_empty()) else {
        // It knows its own project, and that project's code is not here: never the selection's.
        if let Some(home) = &h.live.home {
            return Err(crate::home::no_folder(home));
        }
        // A hand-off made before it recorded its worktree: the global selection.
        return selected(ctx);
    };
    let workspace = PathBuf::from(&h.workspace_path);
    let head = git(&workspace, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .map(|b| b.trim().to_string());
    if !h.branch.is_empty() && head.as_deref().ok() != Some(h.branch.as_str()) {
        return Err(CloudError::new(
            "WRONG_WORKTREE",
            format!(
                "This work is on {} in {}; the worktree is on {}.",
                h.branch,
                h.workspace_path,
                head.unwrap_or_else(|_| "an unknown branch".into())
            ),
        ));
    }
    let project = crate::home::project_of(ctx, &h).map(Box::new);
    Ok(Selected {
        workspace,
        env,
        team_id: h.team_id,
        project,
    })
}

/// The paths `git status` lists as changed in `dir`, every untracked file by
/// itself (`-z`; a rename or copy is not compared: `None`).
async fn changed_paths(dir: &Path) -> Option<Vec<String>> {
    let out = git(
        dir,
        &["status", "--porcelain", "-z", "--untracked-files=all"],
    )
    .await
    .ok()?;
    let mut paths = vec![];
    for entry in out.split('\0').filter(|e| !e.is_empty()) {
        if entry.len() < 4 || entry.starts_with(['R', 'C']) || entry[1..2].starts_with(['R', 'C']) {
            return None;
        }
        paths.push(entry[3..].to_string());
    }
    Some(paths)
}

/// Every uncommitted path of the worktree is uncommitted in the person's folder
/// too, with the same content: the files an older worker copied. Paths and
/// bytes only; anything else is not a copy.
pub(crate) async fn copies_of_the_folders_changes(ws: &Path, folder: &Path) -> Option<Vec<String>> {
    let mine = changed_paths(ws).await?;
    let theirs = changed_paths(folder).await?;
    if mine.is_empty() {
        return None;
    }
    for p in &mine {
        // A copy is a file both sides can read, with the same bytes: a deletion
        // on both sides, or a directory, is not.
        let read = |of: &Path| crate::bounded::plain(&of.join(p), crate::bounded::LONG);
        let same = match (read(ws), read(folder)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !theirs.contains(p) || !same {
            return None;
        }
    }
    Some(mine)
}

/// The newest commits of the person's that `commit` has, by what a copy took from their folder and by
/// what that folder is on now: all under them is theirs, whenever they made it. None in the folder itself.
pub(crate) async fn of_the_person(ctx: &Ctx, copy: &Path, commit: &str) -> Vec<String> {
    let Ok(folder) = crate::project::main_checkout(copy).await else {
        return vec![];
    };
    if crate::project::same_path(&folder, copy) {
        return vec![];
    }
    let of = copy.to_string_lossy().into_owned();
    let took = ctx.store.read(|s| s.worktree_source_sha.get(&of).cloned());
    let mut theirs = vec![];
    if let Some(took) = took
        && is_ancestor(copy, &took, commit).await
    {
        theirs.push(took);
    }
    if let Ok(head) = git(&folder, &["rev-parse", "HEAD"]).await
        && let Ok(both) = git(copy, &["merge-base", head.trim(), commit]).await
    {
        theirs.push(both.trim().to_owned());
    }
    theirs
}

/// A commit of the person's that a copy has by another identifier: asked for one more, the agent brings it with
/// `git cherry-pick`.
pub(crate) struct Picked {
    /// In the copy.
    pub sha: String,
    /// As it is in their folder.
    pub made: CommitLine,
}

/// The commits of `commit` that are the person's by another identifier, newest first (D-244). Their folder proves
/// each: the same change, with the same author, moment and name, was committed there first. One that they took from
/// the agent is not theirs, and in doubt nobody says that it is.
pub(crate) async fn picked(copy: &Path, commit: &str) -> Vec<Picked> {
    let all = async {
        let folder = crate::project::main_checkout(copy).await.ok()?;
        if crate::project::same_path(&folder, copy) {
            return None;
        }
        let head = git(&folder, &["rev-parse", "HEAD"]).await.ok()?;
        let head = head.trim();
        let theirs = committed_in(copy, head, commit).await?;
        let theirs: Vec<_> = theirs.lines().filter_map(committed).collect();
        if theirs.is_empty() {
            return None;
        }
        let here = committed_in(copy, commit, head).await?;
        let mut all: Vec<Picked> = vec![];
        for (sha, at, who) in here.lines().filter_map(committed) {
            let mut theirs = theirs.iter();
            if let Some((made, ..)) = theirs.find(|(_, made, by)| *by == who && *made < at) {
                let name = who.rsplit('\x1f').next().unwrap_or_default();
                all.push(Picked {
                    sha: sha.to_owned(),
                    made: CommitLine {
                        sha: (*made).to_owned(),
                        message: name.to_owned(),
                    },
                });
            }
        }
        if !all.is_empty() {
            // `- <sha>`: the folder has the same change.
            let same = git(copy, &["cherry", head, commit]).await.ok()?;
            all.retain(|p| same.lines().any(|l| l.strip_prefix("- ") == Some(&p.sha)));
        }
        Some(all)
    };
    all.await.unwrap_or_default()
}

/// The ones of `all`, commits of the person's folder, that `commit` of a copy of it does not have: neither the commit
/// itself, nor one with its author, moment and name. Brought over a conflict it is another change, and still that one.
pub(crate) async fn not_in_copy(
    copy: &Path,
    commit: &str,
    mut all: Vec<CommitLine>,
) -> Vec<CommitLine> {
    if all.is_empty() {
        return all;
    }
    let said = "--format=%H%x1f%an%x1f%ae%x1f%at%x1f%s";
    let there = git(copy, &["log", "--no-merges", said, "-n", "500", commit]).await;
    let there = there.unwrap_or_default();
    let there: Vec<_> = there.lines().filter_map(|l| l.split_once('\x1f')).collect();
    let mut args = vec!["show", "-s", said];
    args.extend(all.iter().map(|c| c.sha.as_str()));
    let made = git(copy, &args).await.unwrap_or_default();
    let made: Vec<_> = made.lines().filter_map(|l| l.split_once('\x1f')).collect();
    all.retain(|c| {
        let who = made
            .iter()
            .find(|(sha, _)| *sha == c.sha)
            .map(|(_, who)| who);
        let is_it = |(sha, by): &(&str, &str)| *sha == c.sha || who == Some(by);
        !there.iter().any(is_it)
    });
    all
}

/// The commits of `tip` that `not` does not have, one a line, for [`committed`].
async fn committed_in(copy: &Path, tip: &str, not: &str) -> Option<String> {
    let not = format!("^{not}");
    let said = "--format=%H%x1f%ct%x1f%an%x1f%ae%x1f%at%x1f%s";
    let args = ["log", "--no-merges", said, "-n", "200", tip, &not];
    git(copy, &args).await.ok()
}

/// Of a line of [`committed_in`]: the commit, when it was committed, and what a cherry-pick keeps.
fn committed(line: &str) -> Option<(&str, i64, &str)> {
    let (sha, rest) = line.split_once('\x1f')?;
    let (at, who) = rest.split_once('\x1f')?;
    Some((sha, at.parse().ok()?, who))
}

/// The person's commits that `commit` of a copy has and none of `not` does, newest first, at most `most`. None: git
/// did not say.
pub(crate) async fn theirs_in(
    ctx: &Ctx,
    copy: &Path,
    commit: &str,
    not: &[String],
    most: usize,
) -> Option<Vec<CommitLine>> {
    let theirs = of_the_person(ctx, copy, commit).await;
    if theirs.is_empty() {
        return Some(vec![]);
    }
    let not: Vec<String> = not.iter().map(|sha| format!("^{sha}")).collect();
    let limit = most.to_string();
    let mut args = vec!["log", "--no-merges", "--format=%H%x1f%s", "-n", &limit];
    args.extend(theirs.iter().chain(&not).map(String::as_str));
    let mut lines = commit_lines(&git(copy, &args).await.ok()?);
    let picked = picked(copy, commit).await;
    if !picked.is_empty() {
        let mut args = vec!["rev-list", commit];
        args.extend(not.iter().map(String::as_str));
        let goes = git(copy, &args).await.ok()?;
        let picked = picked.into_iter();
        let picked = picked.filter(|p| goes.lines().any(|sha| sha == p.sha));
        // They came after the ones the copy began with.
        let picked = picked.map(|Picked { sha, made }| CommitLine { sha, ..made });
        lines.splice(0..0, picked);
        lines.truncate(most);
    }
    Some(lines)
}

/// The person's commits that a copy takes to `env`, newest first: what the branch it deploys from does not
/// have, nor the same change in another commit.
pub(crate) async fn theirs_to_go(ctx: &Ctx, copy: &Path, env: &EnvironmentInfo) -> Vec<CommitLine> {
    let mut branch = format!("origin/{}", env.branch);
    if git(copy, &["rev-parse", "--verify", "-q", &branch])
        .await
        .is_err()
    {
        // Nothing was deployed there yet: what the copy began from.
        let of = copy.to_string_lossy().into_owned();
        let base = ctx.store.read(|s| s.worktree_base.get(&of).cloned());
        let Some((_, sha)) = base else { return vec![] };
        branch = sha;
    }
    let sent = ctx
        .store
        .read(|s| crate::status::sent_as_another(s, &env.id));
    // Several of them are one commit there after a squash.
    let mut there = in_other_commits(copy, &branch, "HEAD", &sent).await;
    there.push(branch.clone());
    let lines = theirs_in(ctx, copy, "HEAD", &there, 50).await;
    let mut lines = lines.unwrap_or_default();
    if !lines.is_empty() {
        // `- <sha>`: the branch has the same change, as after a squash or a rebase on GitHub.
        let same = git(copy, &["cherry", &branch, "HEAD"]).await;
        let same = same.unwrap_or_default();
        lines.retain(|c| !same.lines().any(|l| l.strip_prefix("- ") == Some(&c.sha)));
    }
    lines
}

/// Of `commits`, the person's that GitHub does not have: this worker's own branches there say nothing of them.
/// `there`: of [`in_other_commits`]. One that the agent brought is said by the identifier it has in their folder.
async fn unsent(
    ctx: &Ctx,
    sel: &Selected,
    commits: &[CommitLine],
    there: &[String],
) -> Vec<CommitLine> {
    let Some(newest) = commits.first() else {
        return vec![];
    };
    let theirs = of_the_person(ctx, &sel.workspace, &newest.sha).await;
    if theirs.is_empty() {
        return vec![];
    }
    let mut picked = picked(&sel.workspace, &newest.sha).await;
    let goes = |sha: &str| commits.iter().any(|x| x.sha == sha);
    picked.retain(|p| goes(&p.sha));
    let mut args = vec!["log", "--no-merges", "--format=%H%x1f%s"];
    args.extend(picked.iter().map(|p| p.made.sha.as_str()));
    args.extend(theirs.iter().map(String::as_str));
    args.extend(ON_GITHUB);
    args.extend(there.iter().map(String::as_str));
    let log = git(&sel.workspace, &args).await.unwrap_or_default();
    let mut lines = commit_lines(&log);
    lines.retain(|c| goes(&c.sha) || picked.iter().any(|p| p.made.sha == c.sha));
    lines
}

/// Whether the copy began again without the commits of an earlier request. The record proves them: the agent
/// of that request had them checked before this copy began. A date proves nothing, and the person's stay.
async fn left_an_earlier_try(ctx: &Ctx, sel: &Selected, id: &str, commit: &str) -> bool {
    let copy = sel.workspace.to_string_lossy().into_owned();
    if ctx.runs.lock().unwrap().contains_key(&copy) {
        return false;
    }
    let Ok(branch) = git(&sel.workspace, &["rev-parse", "--abbrev-ref", "HEAD"]).await else {
        return false;
    };
    let branch = branch.trim();
    let before = ctx.store.read(|s| {
        let time = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
        let began = time(s.worktree_started.get(&format!("{copy}\n{branch}"))?)?;
        let theirs = s.checks.iter().filter(|c| {
            c.environment_id == sel.env.id
                && c.handoff_id.as_deref().is_some_and(|h| h != id)
                && time(&c.checked_at).is_some_and(|at| at < began)
        });
        let mut all: Vec<String> = theirs.map(|c| c.commit.clone()).collect();
        all.dedup();
        Some(all)
    });
    let before = before.unwrap_or_default();
    if before.is_empty() {
        return false;
    }
    let theirs = of_the_person(ctx, &sel.workspace, commit).await;
    let origin = format!("refs/remotes/origin/{}", sel.env.branch);
    let mut old = vec![];
    for checked in before {
        let mut stays = !is_ancestor(&sel.workspace, &checked, commit).await;
        for has in theirs.iter().chain([&origin]) {
            stays |= is_ancestor(&sel.workspace, &checked, has).await;
        }
        if !stays {
            old.push(checked);
        }
    }
    if old.is_empty() {
        return false;
    }
    crate::project::without(&sel.workspace, branch, &origin, &theirs, &old).await
}

/// The cloud's 404 is about the commit (not planned yet), as opposed to an
/// environment or route that does not exist.
pub fn is_commit_404(body: &Value) -> bool {
    body.get("message")
        .and_then(Value::as_str)
        .is_some_and(|m| m.to_lowercase().contains("commit"))
}

/// The plan of a commit, with `manifest` in place of the environment's compose
/// file when given (the cloud stores nothing). The sha goes lowercase (the
/// cloud matches hex as written), and the plan must be of what was asked: its
/// `source.commit` starts with the commit, its `source.manifest` is the file.
pub async fn fetch_plan(
    ctx: &Ctx,
    sel: &Selected,
    commit: &str,
    manifest: Option<&str>,
) -> Res<(u16, Value)> {
    let asked = commit.to_lowercase();
    let mut req = Req::get(format!(
        "/teams/{}/environments/{}/plan",
        sel.team_id, sel.env.id
    ))
    .query("commit", asked.as_str());
    if let Some(m) = manifest {
        req = req.query("manifest", m);
    }
    let (status, body) = ctx.raw(&req).await?;
    if status == 200
        && let Some(got) = body.pointer("/plan/source/commit").and_then(Value::as_str)
    {
        let got = got.to_lowercase();
        if !(got.starts_with(&asked) || asked.starts_with(&got)) {
            return Err(CloudError::new(
                "CLOUD_ERROR",
                format!(
                    "The cloud planned {} instead of {}.",
                    short(&got),
                    short(&asked)
                ),
            ));
        }
    }
    // A cloud that ignores `manifest` plans the environment's file; a plan
    // that does not say which file it is is not taken as the asked one.
    if status == 200
        && let Some(want) = manifest
    {
        let got = body
            .pointer("/plan/source/manifest")
            .and_then(Value::as_str);
        if got != Some(want) {
            return Err(CloudError::new(
                "CLOUD_ERROR",
                format!(
                    "iii cloud planned {} instead of {want}.",
                    got.unwrap_or("the environment's file")
                ),
            ));
        }
    }
    Ok((status, body))
}

/// The cloud answers "try again" for a plan it could not read yet (a repository just made is not
/// readable for a moment): a 503 with `SOURCE_UNAVAILABLE`, or one whose own `fix` says to try again.
fn plan_may_come(status: u16, body: &Value) -> bool {
    status == 503
        && (body.get("code").and_then(Value::as_str) == Some("SOURCE_UNAVAILABLE")
            || body
                .get("fix")
                .and_then(Value::as_str)
                .is_some_and(|f| f.to_lowercase().contains("try again")))
}

/// `fetch_plan`, again when the cloud says to. The cloud answers `SOURCE_UNAVAILABLE` for a repository
/// it can't read yet AND for a suspended installation (one code, "Try again in a moment": they can't
/// be told apart), so the retry is rationed: one run of up to 3 tries, 2 s apart, per environment per
/// minute, and a try starts only if it can end inside the check's own `deadline` (a request is given
/// `REQUEST_TIMEOUT_SECS`), and the minute is spent only by a retry that goes. The worst this
/// adds is 4 s, once a minute per environment.
async fn fetch_plan_again(
    ctx: &Ctx,
    sel: &Selected,
    commit: &str,
    manifest: Option<&str>,
    deadline: Instant,
) -> Res<(u16, Value)> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Instant>>> =
        std::sync::OnceLock::new();
    let mut tries = 1;
    let mut allowed: Option<bool> = None;
    loop {
        let answer = fetch_plan(ctx, sel, commit, manifest).await;
        let again = match &answer {
            Ok((status, body))
                if plan_may_come(*status, body)
                    && tries < 3
                    && Instant::now() + ctx.secs(2 + crate::ctx::REQUEST_TIMEOUT_SECS)
                        < deadline =>
            {
                // Asked of the environment's minute once, on the first refusal that can retry.
                *allowed.get_or_insert_with(|| {
                    let mut last = LAST.get_or_init(Default::default).lock().unwrap();
                    let now = Instant::now();
                    let free = last
                        .get(&sel.env.id)
                        .is_none_or(|t| now.duration_since(*t) >= ctx.secs(60));
                    if free {
                        last.insert(sel.env.id.clone(), now);
                    }
                    free
                })
            }
            _ => false,
        };
        if !again {
            return answer;
        }
        tries += 1;
        tokio::time::sleep(ctx.secs(2)).await;
    }
}

pub async fn check(ctx: &Arc<Ctx>, request: CheckRequest) -> Res<Check> {
    check_and(ctx, request, |_| true).await
}

/// The check, whose run here is made only when `worth` says so of what the rest of it found.
pub(crate) async fn check_and(
    ctx: &Arc<Ctx>,
    request: CheckRequest,
    worth: fn(&Check) -> bool,
) -> Res<Check> {
    let started = Instant::now();
    // The harness drops a call at 300 s: every wait of this one ends by then,
    // counted from the start (the fetch and the plan read take from it too).
    let deadline = started + crate::run::call_wait(ctx);
    // A check pushes the fix branch: a hand-off the person only asked a question on makes none.
    crate::handoff::authorized(ctx, request.handoff_id.as_deref())?;
    if request.handoff_id.is_some() && request.push == Some(true) {
        return Err(CloudError::invalid(
            "a hand-off's branch is sent by `iii-cloud::handoff::push`, which checks it too: call that instead",
        ));
    }
    if let (Some(id), Some(seen)) = (&request.handoff_id, request.cause_found) {
        crate::fix::saw_cause(ctx, id, Some(seen));
    }
    if request
        .manifest
        .as_deref()
        .is_some_and(|m| !crate::local::manifest_path(m))
    {
        return Err(CloudError::invalid(
            "manifest must be a worker-compose*.yaml of the repository, from its root, such as api/worker-compose.yaml",
        ));
    }
    // The person's check is of what they committed since: the copy takes it first. An agent's (a hand-off) or a
    // named commit is checked as it is.
    if request.from_page && request.handoff_id.is_none() && request.commit.is_none() {
        crate::project::follow_checkout(ctx, request.expected_environment_id.as_deref()).await?;
    }
    // The execution snapshot is read after `follow_checkout` may replace the
    // worktree, and guarded again in case the selection moved meanwhile.
    let mut sel = selected_for(ctx, request.handoff_id.as_deref()).await?;
    if request
        .expected_environment_id
        .as_deref()
        .is_some_and(|expected| expected != sel.env.id)
    {
        return Err(CloudError::new(
            "ENVIRONMENT_CHANGED",
            "Another environment is selected now: read it again.",
        ));
    }
    // What this check is made for, read before anything slow: a `use` that lands meanwhile is not its source.
    let made_for = ctx.store.read(|s| s.checked_for_now(&sel.env.id));
    // Without a credential the checks on this machine still run; the plan is
    // unavailable and one sign-in problem says why.
    let signed_out = match ctx.credential().await {
        Ok(_) => None,
        Err(e)
            if matches!(
                e.code.as_str(),
                "NOT_CONNECTED" | "KEY_REJECTED" | "NEEDS_BROWSER_SIGN_IN"
            ) =>
        {
            Some(e)
        }
        Err(e) => return Err(e),
    };
    // An assisted environment's own branch that GitHub deleted (a head branch
    // removed after a merge) leaves nothing to compare with: the base is the
    // default branch, and the deploy creates the branch again.
    if !sel.env.production
        && sel.env.branch == crate::project::own_branch(&sel.env.name)
        && matches!(remote_ref(&sel.workspace, &sel.env.branch).await, Ok(None))
    {
        let stored = sel.project.as_ref().and_then(|p| p.default_branch.clone());
        let default = match crate::project::live_default_branch(&sel.workspace).await {
            Ok(d) => Some(d),
            Err(_) => stored,
        };
        if let Some(d) = default {
            sel.env.branch = d;
        }
    }
    let cfg = ctx.config().await;
    let explicit = request.commit.clone();
    let commit = match explicit {
        Some(c) => {
            if !(7..=40).contains(&c.len()) || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(CloudError::invalid("commit must be 7 to 40 hex characters"));
            }
            let c = c.to_lowercase();
            // The full sha when the commit is here: `ready` compares it with the
            // run's full HEAD. A commit only the cloud knows stays as given.
            git(
                &sel.workspace,
                &["rev-parse", "--verify", &format!("{c}^{{commit}}")],
            )
            .await
            .map(|full| full.trim().to_string())
            .unwrap_or(c)
        }
        None => git(&sel.workspace, &["rev-parse", "HEAD"])
            .await
            .map_err(|_| {
                CloudError::new(
                    "NO_COMMITS",
                    "The repository has no commits yet: commit first, then check.",
                )
            })?
            .trim()
            .to_string(),
    };
    if let (Some(id), None) = (&request.handoff_id, &request.commit)
        && left_an_earlier_try(ctx, &sel, id, &commit).await
    {
        return Box::pin(check_and(ctx, request, worth)).await;
    }
    // The page leaves `push` out: its check pushes when the copy is a worktree on a fix branch
    // (the push's own rules below), so the page keeps no copy of them.
    let push = match request.push {
        Some(p) => p,
        None => {
            request.from_page
                && request.handoff_id.is_none()
                && request.commit.is_none()
                && ctx.store.read(|s| {
                    s.project
                        .as_ref()
                        .and_then(|p| p.workspace.as_ref())
                        .is_some_and(|w| w.mode == WorkspaceMode::Worktree)
                })
                && fix_branch(&sel).await.is_ok()
        }
    };
    if push {
        push_fix_branch(&sel, &commit).await?;
    }
    // Everything that waits on a network or a process starts together: the one
    // GitHub round trip (then the three answers from local refs), the
    // environment, the support matrix and the local engine's version.
    let git_part = async {
        let fetched = fetch_remote(&sel.workspace, &sel.env.branch, &commit).await;
        let is_pushed = request.commit.is_some() || pushed(&sel.workspace, &commit).await;
        // The gate does not fail open: a failed fetch leaves the head unknown.
        let head = if fetched {
            fetched_head(&sel.workspace, &sel.env.branch).await
        } else {
            Err(CloudError::new(
                "GIT_FAILED",
                format!("Could not fetch {} from origin.", sel.env.branch),
            ))
        };
        let ancestor = match &head {
            Ok(h) if !h.is_empty() => Some(is_ancestor(&sel.workspace, h, &commit).await),
            _ => None,
        };
        (is_pushed, head, ancestor)
    };
    let env_part = async {
        if signed_out.is_some() {
            Ok(Value::Null)
        } else {
            ctx.call(&Req::get(format!(
                "/teams/{}/environments/{}",
                sel.team_id, sel.env.id
            )))
            .await
        }
    };
    // Production ships through a pull request: `gh` must be signed in before the merge needs it.
    let gh_part = async {
        if sel.env.production {
            gh_login(&cfg.gh_bin).await.err()
        } else {
            None
        }
    };
    let ((is_pushed, mut base_head, mut ancestor), env_body, matrix, iii_probe, gh_missing) = tokio::join!(
        git_part,
        env_part,
        support_matrix(ctx),
        local_iii_probe(&cfg.iii_bin),
        gh_part
    );
    // What the branch lacks may be only the merge of the ready fix this one began over.
    if let (Some(id), None, Some(false)) = (&request.handoff_id, &request.commit, ancestor)
        && crate::kept::take_in(ctx, id, &sel.workspace, &sel.env.branch).await
    {
        return Box::pin(check_and(ctx, request, worth)).await;
    }
    // Or only the merge of its own work: it is checked on what it was made on, as before the person pressed. What it has
    // there and did not commit is more work, which needs that merge.
    if let (Some(_), None, Some(false), Ok(head)) =
        (&request.handoff_id, &request.commit, ancestor, &base_head)
        && let Some(before) = before_its_merge(&sel.workspace, head, &commit).await
        && let Some((own, _)) = crate::run::dirty_split(ctx, &sel.workspace).await
        && own.is_empty()
    {
        (base_head, ancestor) = (Ok(before), Some(true));
    }
    // The person who has just deployed it, or whose copy nobody works in, has nothing to bring together by hand.
    if request.from_page
        && (&request.handoff_id, &request.commit, ancestor) == (&None, &None, Some(false))
        && Box::pin(crate::project::take_base(ctx, &sel)).await
    {
        return Box::pin(check_and(ctx, request, worth)).await;
    }
    let iii_version = iii_probe.as_ref().ok().cloned();
    let env_body = env_body?;
    // The cloud's answer when there is one (a null manifest is none); the
    // stored record only when signed out.
    let env_manifest = if env_body.is_null() {
        sel.env.manifest.clone()
    } else {
        env_body
            .get("manifest")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    // The file: the one asked, else the newest check's of this environment
    // (its work stays on it, however the check was started); the environment's
    // own is no ask.
    let asked = request
        .manifest
        .clone()
        .or_else(|| {
            ctx.store
                .read(|s| s.work_file(&sel.env.id, env_manifest.as_deref()))
        })
        .filter(|m| env_manifest.as_deref() != Some(m.as_str()));
    // What this check is for: the file the cloud has now, not the cache.
    // Recorded whatever is selected: a hand-off's check of another environment still has its file.
    let mut made_for = made_for.unwrap_or(crate::store::CheckedFor {
        source: None,
        source_sha: None,
        workspace: false,
        compose: None,
    });
    made_for.compose = env_manifest.clone();
    let manifest_path = asked.clone().or(env_manifest);

    // The check's time is taken before iii cloud is asked for the plan: a value saved while the plan is read may be
    // missing from it, so it counts as saved after this check (`values_changed_since`).
    let checked_at = now();
    let mut plan_value: Option<Value> = None;
    let (plan, mut problems, plan_workers) = if !is_pushed {
        (empty_plan(PlanStatus::NotPushed, None), vec![], None)
    } else if let Some(e) = &signed_out {
        (
            empty_plan(PlanStatus::Unavailable, Some(e.clone())),
            vec![],
            None,
        )
    } else {
        match fetch_plan_again(ctx, &sel, &commit, asked.as_deref(), deadline).await {
            Ok((200, body)) => {
                let (mut part, mut problems) = plan_part(&body);
                let skipped = crate::values::skipped_of(ctx, &sel.env.id);
                let codes = crate::values::skipped_problems_of(ctx, &sel.env.id);
                mark_skipped(&body, &mut part, &mut problems, &skipped, &codes);
                plan_value = body.get("plan").cloned();
                let workers = plan_value.as_ref().and_then(plan_workers);
                (part, problems, workers)
            }
            // Only a 404 about the commit is "the cloud can't see it yet"; another
            // 404 (no such environment) is the cloud being unavailable for this.
            Ok((404, body)) if is_commit_404(&body) => {
                (empty_plan(PlanStatus::CommitNotPlanned, None), vec![], None)
            }
            Ok((status, body)) => (
                empty_plan(
                    PlanStatus::Unavailable,
                    Some(crate::cloud::cloud_error(status, &body)),
                ),
                vec![],
                None,
            ),
            Err(e)
                if matches!(
                    e.code.as_str(),
                    "NOT_CONNECTED" | "KEY_REJECTED" | "NEEDS_BROWSER_SIGN_IN"
                ) =>
            {
                return Err(e);
            }
            Err(e) => (empty_plan(PlanStatus::Unavailable, Some(e)), vec![], None),
        }
    };

    let settings = env_body.get("settings").cloned().unwrap_or(Value::Null);
    let manifest = Manifest::load(&sel.workspace, manifest_path.as_deref());
    // The names the run here fills from the person's env files count as set
    // (`LOCAL_VARIABLE_UNSET` is what is left after the fill); their values are dropped here.
    let checkout = sel.checkout();
    // What iii cloud will resolve at deploy: the plan just fetched, so no round trip of its own.
    let cloud_set = crate::values::cloud_has(ctx, &sel.env.id, plan_value.as_ref());
    let from_files = crate::values::here_values(
        &checkout,
        &sel.workspace,
        manifest_path.as_deref(),
        &sel.env,
        &cloud_set,
    );
    let skipped = crate::values::skipped_of(ctx, &sel.env.id);
    let filled: Vec<String> = from_files
        .iter()
        .map(|(name, _, _)| name.clone())
        // A name skipped for now runs here with an empty value.
        .chain(skipped.iter().cloned())
        .collect();
    let unread = crate::values::pipe_unread(&checkout, manifest_path.as_deref(), &sel.env);
    let here_problems = local_checks(&LocalInput {
        workspace: &sel.workspace,
        manifest: manifest.as_ref(),
        filled: &filled,
        unread: unread.as_deref(),
        cloud_set: &cloud_set,
        settings: &settings,
        matrix: matrix.as_ref(),
        local_iii: iii_version.as_deref(),
        plan_workers: plan_workers.as_deref(),
    });
    let mut here_problems = here_problems;
    // A compose file that is there and isn't read: nothing of it was looked at.
    let file = manifest_path.as_deref().unwrap_or("worker-compose.yaml");
    if manifest.is_none()
        && let Some(why) = Manifest::left_out(&sel.workspace, file)
    {
        let mut unread = crate::local::here(
            "COMPOSE_FILE_NOT_READ",
            "The compose file was not checked here".into(),
            Some(format!(
                "{why} So it isn't checked here, and the run here can't start. iii cloud reads it by itself."
            )),
            Owner::Agent,
            Some(file.to_string()),
        );
        unread.severity = Severity::Warn;
        here_problems.push(unread);
    }
    // Why the local `iii` is missing, with the setting that fixes it.
    if let Err(why) = &iii_probe
        && let Some(p) = here_problems
            .iter_mut()
            .find(|p| p.code == "LOCAL_ENGINE_VERSION")
    {
        let engine = matrix
            .as_ref()
            .and_then(|m| m.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("the cloud's version");
        p.title = "iii can't be run here".into();
        p.detail = Some(format!(
            "iii_bin ({}) can't be run: {why}. Install iii {engine} or set iii_bin in this worker's settings.",
            cfg.iii_bin
        ));
    }
    // The cloud's engine version could not be read: the run goes on, and says so.
    if iii_probe.is_ok()
        && matrix
            .as_ref()
            .and_then(|m| m.get("engine"))
            .and_then(Value::as_str)
            .is_none()
    {
        let mut info = crate::local::here(
            "ENGINE_VERSION_NOT_COMPARED",
            "The iii version here was not compared with the cloud's".into(),
            Some("iii cloud's engine version could not be read, so the check did not compare it with the iii on this machine.".into()),
            Owner::None,
            None,
        );
        info.severity = Severity::Info;
        here_problems.push(info);
    }
    if let Some(why) = gh_missing {
        // No answer in 5 s is a doubt, not a refusal: a warning, and the merge says if it fails.
        let problem = match why {
            Some(why) => crate::local::here(
                "GH_NOT_LOGGED_IN",
                "GitHub's `gh` is not logged in".into(),
                Some(format!(
                    "{why}. The pull request needs it to merge. Run `gh auth login` in a terminal."
                )),
                Owner::Person,
                None,
            ),
            None => {
                let mut p = crate::local::here(
                    "GH_NOT_LOGGED_IN",
                    "Couldn't confirm the GitHub CLI login".into(),
                    Some(
                        "Couldn't confirm the GitHub CLI login in time; the merge may still work."
                            .into(),
                    ),
                    Owner::Person,
                    None,
                );
                p.severity = Severity::Warn;
                p
            }
        };
        here_problems.push(problem);
    }
    // A rebase, merge or checkout stops on the files a local run left in tracked paths.
    let restore_first = crate::run::tracked_aside_dirty(ctx, &sel.workspace).await;
    let restore_note = if restore_first {
        " Restore the local run's files first."
    } else {
        ""
    };
    // Ready pins what gets merged: the base is in the commit's history, and
    // the worktree has nothing uncommitted (the run's own files are excluded).
    match &base_head {
        Ok(head) if !head.is_empty() => {
            if ancestor != Some(true) {
                here_problems.push(crate::local::here(
                    "BASE_NOT_IN_HISTORY",
                    format!("{} has commits this branch does not have", sel.env.branch),
                    Some(format!(
                        "Merge or rebase origin/{} into the branch, then check again.{restore_note}",
                        sel.env.branch
                    )),
                    Owner::Agent,
                    None,
                ));
            }
        }
        // The gate does not fail open: an unreadable base is a problem too.
        _ => here_problems.push(crate::local::here(
            "BASE_NOT_IN_HISTORY",
            format!("Could not read {} on origin", sel.env.branch),
            Some("The check pins the branch's head; origin did not answer.".into()),
            Owner::Agent,
            None,
        )),
    }
    let base_head = base_head.unwrap_or_default();
    if signed_out.is_some() {
        here_problems.push(crate::local::here(
            "SIGN_IN_REQUIRED",
            "Not signed in to iii cloud".into(),
            Some("Only the checks on this machine ran: the cloud's plan was not read.".into()),
            Owner::Person,
            None,
        ));
    }
    // A reused or resumed fix branch may hold what an older worker brought from the
    // person's folder: a commit of copied uncommitted files. A deploy would push it.
    if !base_head.is_empty()
        && let Ok(subjects) = git(
            &sel.workspace,
            &["log", "--format=%H %s", &format!("{base_head}..{commit}")],
        )
        .await
        && let Some((sha, subject)) = subjects
            .lines()
            .filter_map(|l| l.split_once(' '))
            .find(|(_, s)| s.starts_with("Uncommitted changes from "))
    {
        here_problems.push(crate::local::here(
            "BROUGHT_FILES_COMMIT",
            "A commit holds files copied from your folder".into(),
            Some(format!(
                "\"{subject}\" was made by an older version of this worker: it holds copies of uncommitted files, and a deploy would send them. Drop only that commit and keep the rest: `git rebase --onto {sha}^ {sha}`, then check again.{restore_note}"
            )),
            Owner::Agent,
            None,
        ));
    }
    // As the run reads it: unreadable counts as dirty. What a local run left in the
    // worktree (rewritten seed files, data) is not the agent's: it counts again only
    // once its content is not what the run left.
    let split = crate::run::dirty_split(ctx, &sel.workspace).await;
    // While a local run goes, its own files are in the copy (it puts them aside when it ends): a
    // check that starts no run doesn't judge what is uncommitted then; the next one does.
    let slot = sel.workspace.to_string_lossy().into_owned();
    let run_going = !request.run.unwrap_or(false) && ctx.runs.lock().unwrap().contains_key(&slot);
    let own_changes = split.as_ref().map(|(agent, _)| agent.clone());
    let set_aside = split.map(|(_, aside)| aside).unwrap_or_default();
    let dirty = own_changes.as_ref().is_none_or(|p| !p.is_empty());
    // After the split (which clears the mark once the worktree is clean).
    let interrupted = crate::run::unrecorded(ctx, &sel.workspace);
    let folder = sel.project.as_ref().map(|p| PathBuf::from(&p.path));
    let copies = match &folder {
        Some(f) if request.commit.is_none() && dirty && !run_going && *f != sel.workspace => {
            copies_of_the_folders_changes(&sel.workspace, f).await
        }
        _ => None,
    };
    if let Some(files) = copies {
        // The same files, with the same content, are uncommitted in the person's
        // folder: an older worker copied them here. Committing them would send them.
        let shown = files.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        here_problems.push(crate::local::here(
            "BROUGHT_FILES",
            "The worktree holds copies of files from your folder".into(),
            Some(format!(
                "{shown}{} are uncommitted in your folder too, with the same content: an older version of this worker copied them here. Do not commit them: remove them from the copy (`git checkout -- <file>` for a tracked one, delete an untracked one), then check again.",
                if files.len() > 5 { " and more" } else { "" }
            )),
            Owner::Agent,
            None,
        ));
    } else if request.commit.is_none() && dirty && !run_going {
        here_problems.push(crate::local::here(
            "UNCOMMITTED_CHANGES",
            "The worktree has changes that are not committed".into(),
            Some(format!(
                "{}{}",
                match &own_changes {
                    Some(p) => format!(
                        "{}{}. ",
                        p.iter()
                            .take(5)
                            .map(|x| crate::run::redact(x, &crate::handoff::env_values(ctx)))
                            .collect::<Vec<_>>()
                            .join(", "),
                        if p.len() > 5 { " and more" } else { "" }
                    ),
                    None => String::new(),
                },
                // A run cut off by a restart never set its files aside: some of these may be its.
                if interrupted {
                    "Some of these may be what the interrupted local run wrote. Restore only the files you did not edit, one by one; commit yours (`git add <paths>`), then check and run again."
                } else {
                    "Commit your own changes (`git add <paths>`; the files the local run wrote are not yours: do not commit them), then check and run again."
                }
            )),
            Owner::Agent,
            None,
        ));
    }
    // The tracked files the last run rewrote and the worker put back: said once per check.
    if let Some((restored, moved, Some(dir))) = ctx.store.read(|s| {
        s.run_wrote
            .get(&sel.workspace.to_string_lossy().into_owned())
            .map(|w| (w.restored.clone(), w.moved.clone(), w.left_dir.clone()))
    }) && !(restored.is_empty() && moved.is_empty())
    {
        let secrets = crate::handoff::env_values(ctx);
        let say = |l: &[String]| -> Vec<String> {
            l.iter().map(|p| crate::run::redact(p, &secrets)).collect()
        };
        here_problems.push(crate::run::restored_problem(
            &say(&restored),
            &say(&moved),
            std::path::Path::new(&dir),
        ));
    }
    // A dependency folder the repo does not ignore: one problem, whose fix is the `.gitignore` line.
    let deps = crate::run::unignored_deps(ctx, &sel.workspace).await;
    if !deps.is_empty() {
        let list = deps
            .iter()
            .map(|d| format!("{d}/"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut p = crate::local::here(
            "DEPENDENCY_FOLDER_NOT_IGNORED",
            "A dependency folder is not ignored by git".into(),
            Some(format!(
                "The local run installed {list} and the repo does not ignore it, so git sees its files as new. Add {} to `.gitignore`, commit it, then check again. Never commit the folder.",
                if deps.len() == 1 {
                    "that line"
                } else {
                    "those lines"
                }
            )),
            Owner::Agent,
            None,
        );
        p.severity = Severity::Warn;
        here_problems.push(p);
    }
    // What a local run left is not counted. The run says which of them it created: those are
    // its own; the others were rewritten by it in a tracked path.
    if !set_aside.is_empty() {
        let created: Vec<String> = ctx.store.read(|s| {
            s.run_wrote
                .get(&sel.workspace.to_string_lossy().into_owned())
                .map(|w| w.created.clone())
                .unwrap_or_default()
        });
        let secrets = crate::handoff::env_values(ctx);
        // A folder set aside whole is listed once, as the run's.
        let whole = crate::run::whole_dirs(ctx, &sel.workspace);
        let mut aside: Vec<(bool, String)> = vec![];
        for p in &set_aside {
            let top = whole.iter().find(|d| {
                p.strip_prefix(d.as_str())
                    .is_some_and(|r| r.starts_with('/'))
            });
            let entry = match top {
                Some(d) => (true, crate::run::redact(&format!("{d}/"), &secrets)),
                None => (created.contains(p), crate::run::redact(p, &secrets)),
            };
            if top.is_none() || !aside.contains(&entry) {
                aside.push(entry);
            }
        }
        aside.sort_by_key(|(made, _)| !made);
        let made = aside.iter().filter(|(made, _)| *made).count();
        let mut info = crate::local::here(
            "RUN_LEFT_FILES",
            "The local run left files changed in the worktree".into(),
            Some(format!(
                "The local run left {} {} changed in the agent's copy; they do not count as uncommitted: {}{}.{}{} Never commit the run's files; commit the ones you wrote.",
                set_aside.len(),
                if set_aside.len() == 1 {
                    "file"
                } else {
                    "files"
                },
                aside
                    .iter()
                    .take(5)
                    .map(|(made, p)| if *made {
                        format!("{p} (created during the run)")
                    } else {
                        p.clone()
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                if aside.len() > 5 { " and more" } else { "" },
                if made > 0 {
                    " A file marked \"created during the run\" did not exist when the run began: it is the run's, so delete it (unless you wrote it yourself while the run went)."
                } else {
                    ""
                },
                if aside.iter().any(|(made, _)| !made) {
                    " Before a rebase, merge or checkout, restore the unmarked files (`git checkout -- <file>`)."
                } else {
                    ""
                },
            )),
            Owner::None,
            None,
        );
        info.severity = Severity::Info;
        here_problems.push(info);
    }
    let here = HerePart {
        // Blocking ones: a note (an info line) is not a problem to count.
        problems: here_problems
            .iter()
            .filter(|p| p.severity == Severity::Block)
            .count() as u32,
        accepts_cloud_block: accepts_cloud_block(iii_version.as_deref()),
        iii_version: iii_version.clone(),
    };
    problems.extend(here_problems);
    let base = base_head;
    let commits = commits_between(&sel.workspace, &base, &commit).await;
    let (went_up, sent) = ctx.store.read(|s| {
        let mut before = s.check.iter().chain(&s.checks);
        let went_up =
            before.any(|c| c.went_up && c.commit == commit && c.environment_id == sel.env.id);
        (went_up, crate::status::sent_as_another(s, &sel.env.id))
    });
    let there = in_other_commits(&sel.workspace, &base, &commit, &sent).await;
    let unsent = unsent(ctx, &sel, &commits, &there).await;
    let mut check = Check {
        id: new_id(),
        environment_id: sel.env.id.clone(),
        commit: commit.clone(),
        base,
        checked_at,
        duration_ms: started.elapsed().as_millis() as u64,
        report: report(&commit, &plan, None),
        ready: false,
        deployable: false,
        plan,
        here,
        problems,
        run: None,
        manifest: manifest_path,
        // The full id, even when the agent gave the marker's 8 characters.
        handoff_id: request.handoff_id.as_deref().map(|id| {
            ctx.store.read(|s| {
                s.handoffs
                    .iter()
                    .find(|h| h.is(id))
                    .map_or_else(|| id.to_string(), |h| h.id.clone())
            })
        }),
        commits,
        unsent,
        went_up,
    };
    // A call the running run would refuse is refused before anything is stored: a refused check
    // is not the environment's latest, and it takes no slot of the history.
    let run_plan = if request.run.unwrap_or(false) && worth(&check) {
        let key = run_key(
            &sel.workspace,
            manifest.as_ref(),
            iii_version.as_deref(),
            &sel.env.id,
            &settings,
            &from_files,
            &cloud_set,
            &skipped,
        )
        .await;
        let blocked = no_run_here(&check.problems);
        let reusable = match &key {
            Some(key) if !request.force.unwrap_or(false) && !dirty && !blocked => {
                passed_run(ctx, key, &check.commit)
            }
            _ => None,
        };
        if reusable.is_none() {
            crate::run::refuse_if_busy(ctx, &sel, key.clone().filter(|_| !dirty))?;
        }
        Some((key, reusable))
    } else {
        None
    };
    check.deployable = is_deployable(&check);
    let took_in = crate::kept::took_in(ctx, &sel.workspace, &check).await;
    let brought = crate::project::brought_in(ctx, &sel, &check.commit).await;
    ctx.store.update(|s| {
        if let Some(tip) = brought {
            let copy = sel.workspace.to_string_lossy();
            if s.took_from_source(&copy, &tip) {
                made_for.source_sha = Some(tip);
            }
        }
        if let Some(id) = check.handoff_id.as_ref().filter(|_| took_in) {
            crate::kept::caught_up(s, id);
        }
        // The latest of the environment only when it is the selected one.
        let latest = s.environment_id() == Some(check.environment_id.as_str());
        s.put_check_for(check.clone(), latest);
        s.check_sources.insert(check.id.clone(), made_for);
    });
    if let Some(plan) = &plan_value {
        crate::deploy::save_plan(ctx, &check.id, plan);
    }
    prune_plans(ctx);
    // What the compose file needs, including what the plan flags with empty defaults.
    let rows = ctx.store.read(|s| s.variables.clone());
    let merged = crate::status::merged_variables(ctx, &sel, rows);
    crate::status::put_variables(ctx, &sel, merged);
    emit_check(ctx, &check);
    if let Some((key, reusable)) = run_plan {
        if let Some(old) = reusable {
            let id = check.id.clone();
            update_check(ctx, &id, |c| {
                c.run = Some(Run {
                    check_id: id.clone(),
                    reused: true,
                    ..old
                })
            });
        } else {
            // One deadline for the whole call (attach wait and the loop below), under
            // the harness's 300 s dispatch timeout. A dirty workspace never attaches.
            let started = crate::run::start_with(
                ctx,
                check.id.clone(),
                sel.clone(),
                key.clone().filter(|_| !dirty),
                deadline,
            )
            .await;
            let run = match started {
                Ok(run) => run,
                Err(e) => {
                    // A gate's refusal (a value is missing) still ended the check:
                    // an agent that is observing hears of what it found.
                    if request.from_page && request.handoff_id.is_none() {
                        crate::handoff::person_check_ended(ctx, &check, &sel.workspace);
                    }
                    return Err(e);
                }
            };
            if let Some(key) = key {
                ctx.store.update(|s| {
                    s.run_keys.insert(run.id.clone(), key);
                    let held: Vec<String> = s
                        .checks
                        .iter()
                        .filter_map(|c| c.run.as_ref().map(|r| r.id.clone()))
                        .collect();
                    s.run_keys.retain(|id, _| held.contains(id));
                });
            }
        }
        // Back as soon as the run ended or says it waits on a worker (still running).
        // A check no longer kept (its project forgotten meanwhile) has nothing to wait on.
        while let Some(c) = ctx.store.read(|s| s.find_check(&check.id).cloned()) {
            check = c;
            if check
                .run
                .as_ref()
                .is_none_or(|r| r.status != RunStatus::Running || r.waiting_on.is_some())
                || Instant::now() >= deadline
            {
                break;
            }
            tokio::time::sleep(ctx.secs(1).min(Duration::from_millis(500))).await;
        }
    } else {
        // No run asked for (the worker's quick check after an agent turn, a "Check again" on
        // nothing new). Never starts one; the newest run of this commit stays the check's: one
        // going is followed (its Stop stays), a failed one keeps its reason and Run again, a
        // passed one counts only when made from the same inputs on a clean tree.
        // Of the same compose file: another file's run on this commit says nothing about this one.
        let newest = ctx.store.read(|s| {
            s.checks
                .iter()
                .filter(|c| {
                    c.environment_id == check.environment_id
                        && c.id != check.id
                        && c.manifest == check.manifest
                })
                .filter_map(|c| c.run.as_ref())
                .find(|r| r.commit.trim_end_matches("+dirty") == check.commit)
                .cloned()
        });
        let id = check.id.clone();
        let carried = match newest {
            Some(r) if r.status == RunStatus::Running => {
                // Only a run of this copy is followed: its publishes reach this check from now
                // on. One of another copy (or one that just ended) is not shown as going here.
                let joined = ctx
                    .runs
                    .lock()
                    .unwrap()
                    .get(&slot)
                    .filter(|a| a.id == r.id)
                    .map(|a| a.followers.lock().unwrap().push(id.clone()))
                    .is_some();
                // Read again after joining: what it published in between.
                joined
                    .then(|| {
                        ctx.store.read(|s| {
                            s.checks
                                .iter()
                                .filter_map(|c| c.run.as_ref())
                                .find(|x| x.id == r.id)
                                .cloned()
                        })
                    })
                    .flatten()
            }
            Some(r) if r.status == RunStatus::Failed => Some(Run {
                check_id: id.clone(),
                reused: true,
                ..r
            }),
            _ if !dirty && !no_run_here(&check.problems) => {
                let key = run_key(
                    &sel.workspace,
                    manifest.as_ref(),
                    iii_version.as_deref(),
                    &sel.env.id,
                    &settings,
                    &from_files,
                    &cloud_set,
                    &skipped,
                )
                .await;
                key.and_then(|k| passed_run(ctx, &k, &check.commit))
                    .map(|old| Run {
                        check_id: id.clone(),
                        reused: true,
                        ..old
                    })
            }
            _ => None,
        };
        if let Some(run) = carried
            && let Some(c) = update_check(ctx, &id, |c| c.run = Some(run))
        {
            check = c;
        }
    }
    // A check the person started on a hand-off's worktree: an agent that is observing hears of it.
    if request.from_page && request.handoff_id.is_none() {
        crate::handoff::person_check_ended(ctx, &check, &sel.workspace);
    }
    Ok(check)
}

/// A hash of what a local run of the workspace would be made from: the compose
/// file's path and content, the engine, the environment's settings and the
/// names and values the run reads (the worktree `.env`, the env files it fills
/// from, the names skipped). Values are only hashed, never kept. None without a
/// readable compose file.
///
/// It does not cover the versions of
/// the tools the run calls (node, pnpm, docker), the files git ignores, or the
/// network (a package that changed upstream): a run made from the same key can
/// differ. `force: true` on the request runs again.
#[allow(clippy::too_many_arguments)] // each argument is one part of the key
pub async fn run_key(
    ws: &std::path::Path,
    manifest: Option<&Manifest>,
    engine: Option<&str>,
    env_id: &str,
    settings: &Value,
    from_files: &[(String, String, String)],
    cloud_set: &[String],
    skipped: &std::collections::BTreeSet<String>,
) -> Option<String> {
    let m = manifest?;
    let head = git(ws, &["rev-parse", "HEAD"]).await.ok()?;
    let mut vars = crate::local::worktree_env(ws, m);
    vars.extend(from_files.iter().map(|(n, v, _)| (n.clone(), v.clone())));
    for name in skipped {
        if !vars.iter().any(|(n, _)| n == name) {
            vars.push((name.clone(), String::new()));
        }
    }
    vars.sort();
    // Which `${NAME:-}` names the cloud now fills: saving one there changes the key, a failed run is not served again.
    let applying = crate::values::applying_empty_defaults(m, cloud_set);
    let settings = canonical(settings);
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    for text in [
        ws.to_string_lossy().as_ref(),
        head.trim(),
        &m.file.to_string_lossy(),
        &m.text,
        engine.unwrap_or("unknown"),
        env_id,
        &settings,
    ] {
        part(text.as_bytes());
    }
    for (name, value) in &vars {
        part(name.as_bytes());
        part(value.as_bytes());
    }
    part(b"cloud-set");
    for name in &applying {
        part(name.as_bytes());
    }
    Some(hex::encode(hash.finalize()))
}

/// The passed run made from `key` on a clean `head`, from a check the store still keeps. `head`
/// is the check's own commit: the key holds the HEAD it read, so a commit that landed during the
/// check matches no run, and the check is never answered by a run of another commit. Only the
/// newest run of that key counts: one that failed after an older success (a forced run again) is
/// the answer, never the success before it.
fn passed_run(ctx: &Ctx, key: &str, head: &str) -> Option<Run> {
    ctx.store.read(|s| {
        s.checks
            .iter()
            .filter_map(|c| c.run.as_ref())
            .find(|r| r.commit == head && s.run_keys.get(&r.id).is_some_and(|k| k == key))
            .filter(|r| r.status == RunStatus::Passed)
            .cloned()
    })
}

pub fn emit_check(ctx: &Ctx, check: &Check) {
    let summary = if check.ready {
        format!("check {} is ready", short(&check.commit))
    } else {
        format!(
            "check {} is not ready: {} {}",
            short(&check.commit),
            check.problems.len(),
            if check.problems.len() == 1 {
                "problem"
            } else {
                "problems"
            }
        )
    };
    ctx.emit(EventKind::Check, &check.id, true, summary, check);
}

/// What a check of the worktree, as its files are now, would stop at for its agent to settle in them: it takes no
/// commit there, nor a plan of what they are now. What iii cloud has not said by `until` is not waited for, and
/// without how the environment is set there it is empty.
pub(crate) async fn stops_here(
    ctx: &Ctx,
    sel: &Selected,
    until: tokio::time::Instant,
) -> Vec<Problem> {
    let route = format!("/teams/{}/environments/{}", sel.team_id, sel.env.id);
    let route = Req::get(route);
    let (env, matrix, said) = tokio::join!(
        timeout_at(until, ctx.call(&route)),
        timeout_at(until, support_matrix(ctx)),
        timeout_at(until, runtimes_said(ctx, sel)),
    );
    let Ok(Ok(env)) = env else { return vec![] };
    let matrix = matrix.ok().flatten();
    let settings = &env["settings"];
    let own = env["manifest"].as_str();
    let work = ctx.store.read(|s| s.work_file(&sel.env.id, own));
    let file = work.as_deref().or(own);
    let manifest = Manifest::load(&sel.workspace, file);
    // The folder of each worker, and the runtime iii cloud said of the ones whose files, as they are now, name none.
    let containers = manifest.iter().flat_map(|m| {
        let workers = m.containers().into_iter();
        workers.filter_map(move |(name, c)| Some((m, name, m.path_worker_dir(c)?)))
    });
    let (mut folders, mut unnamed) = (vec![], vec![]);
    let mut said = said.ok().flatten().unwrap_or_default();
    for (m, name, dir) in containers {
        if crate::local::names_its_runtime(m, &name, &dir) {
            said.retain(|(worker, _)| *worker != name);
        } else {
            unnamed.push(dir.clone());
        }
        folders.push(dir);
    }
    let mut stops = local_checks(&LocalInput {
        workspace: &sel.workspace,
        manifest: manifest.as_ref(),
        filled: &[],
        unread: None,
        cloud_set: &[],
        settings,
        matrix: matrix.as_ref(),
        local_iii: None,
        plan_workers: Some(&said),
    });
    // A problem of one worker names its folder, and one of more of them none.
    let unlocked = |of: &Option<String>| {
        let one = of.as_ref().map(|dir| vec![sel.workspace.join(dir)]);
        let places = one.as_ref().unwrap_or(&folders).iter();
        let mut places = places.chain([&sel.workspace]);
        !places.any(|at| Lock::ALL.iter().any(|l| l.present(at)))
    };
    // Three of them are the plan of these files to say: the databases iii cloud has, and the runtime of a worker that
    // now has the lock or the command of another one than was said.
    stops.retain(|p| {
        let known = match &*p.code {
            "DATABASE_NOT_MANAGED" => false,
            "RUNTIME_LOCK_MISSING" => unlocked(&p.file),
            "RUN_COMMAND_NOT_IN_IMAGE" => {
                let of = p.file.as_ref().map(|dir| sel.workspace.join(dir));
                !of.is_some_and(|dir| unnamed.contains(&dir))
            }
            _ => true,
        };
        known && p.severity == Severity::Block && p.owner == Owner::Agent
    });
    if let Some(wrong) = manifest.and_then(|m| m.healthcheck_wrong()) {
        stops.retain(|p| p.code != "HEALTHCHECK_MISSING");
        let code = "INVALID_CLOUD_BLOCK";
        let title = "cloud.healthcheck is not valid".to_owned();
        stops.push(crate::local::here(
            code,
            title,
            Some(wrong),
            Owner::Agent,
            None,
        ));
    }
    stops
}

/// The runtime of each worker as iii cloud last said it: in the newest plan of the environment this machine kept, or
/// else in the one of its branch as it is there now. This machine makes no guess of its own.
async fn runtimes_said(ctx: &Ctx, sel: &Selected) -> Option<Vec<(String, Option<String>)>> {
    let checks: Vec<String> = ctx.store.read(|s| {
        let of_it = s.checks.iter().filter(|c| c.environment_id == sel.env.id);
        of_it.map(|c| c.id.clone()).collect()
    });
    let kept = checks.iter().find_map(|id| {
        let plan = std::fs::read(crate::deploy::plan_file(ctx, id)).ok()?;
        plan_workers(&serde_json::from_slice(&plan).ok()?).filter(|all| !all.is_empty())
    });
    if kept.is_some() {
        return kept;
    }
    let env = format!("/teams/{}/environments/{}", sel.team_id, sel.env.id);
    let answer = ctx.call(&Req::get(format!("{env}/plan"))).await.ok()?;
    plan_workers(&answer["plan"])
}

async fn support_matrix(ctx: &Ctx) -> Option<Value> {
    let cfg = ctx.config().await;
    let response = ctx
        .http
        .get(format!("{}/support-matrix", cfg.api_base()))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// Change a stored check (the run finished, say) and keep `ready` and the
/// report in step with it.
pub fn update_check(ctx: &Ctx, id: &str, f: impl FnOnce(&mut Check)) -> Option<Check> {
    let updated = ctx.store.update(|s| {
        let mut found = s.find_check(id).cloned()?;
        f(&mut found);
        // The page must not guess whose a failed run is: the worker says (and whether it is held
        // back because the person has something open first).
        let persons_open = crate::handoff::person_blocks(&found);
        if let Some(run) = found.run.as_mut()
            && let Some(ask) = crate::handoff::run_ask(run, persons_open)
            && let Some(e) = run.error.as_mut()
        {
            e.owner = Some(ask.owner);
            e.withheld = ask.withheld;
        }
        found.ready = is_ready(
            &found.plan,
            &found.problems,
            found.run.as_ref(),
            &found.commit,
        );
        found.deployable = is_deployable(&found);
        found.report = report(&found.commit, &found.plan, found.run.as_ref());
        // Only the latest check of the environment is `check`; an older one stays in the history.
        let is_latest = s.check.as_ref().is_some_and(|c| c.id == found.id);
        if let Some(slot) = s.checks.iter_mut().find(|c| c.id == found.id) {
            *slot = found.clone();
        }
        if is_latest {
            s.check = Some(found.clone());
        }
        Some(found)
    })?;
    emit_check(ctx, &updated);
    Some(updated)
}
