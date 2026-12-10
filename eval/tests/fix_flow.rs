//! The fix flow end to end, with a fake `claude` and a fake `gh` (python3),
//! in a temp git repo with a bare "origin". Nothing touches GitHub.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eval::fix::{self, StartReq};
use eval::store::{App, short_id};
use eval::types::*;
use serde_json::{Value, json};

const FAKE_GH: &str = r#"#!/usr/bin/env python3
import io, json, os, shutil, sys, time, zipfile
D = "@DIR@"
a = sys.argv[1:]
open(D + "/calls.log", "a").write(json.dumps(a) + "\n")
sp = D + "/state.json"
st = json.load(open(sp)) if os.path.exists(sp) else {"runs": [], "next": 9000}
def save(): json.dump(st, open(sp, "w"))
def flag(n): return a[a.index(n) + 1]
def is_probe(rid): return any(r["id"] == rid and r.get("probe") for r in st["runs"])
def artifact_names(rid):
    if is_probe(rid):
        return ["e2e-observation-%d-pr-r0%d-case-spec-1-gh-1" % (rid, r) for r in (1, 2, 3)]
    names = ["e2e-observation-%d-pr-r0%d-case-%s-gh-1" % (rid, r, s) for r in (1, 2) for s in ("minimal-path", "persistent-state")]
    names.append("e2e-observation-%d-gh-1" % rid)
    return names
def now(): return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
if a[:1] == ["api"]:
    p = a[1]
    if p == "user": print("tester")
    elif p == "rate_limit": print(json.dumps({"resources": {"core": {"remaining": 4900, "reset": 4102444800}}}))
    elif p.endswith("stacks/default.yaml"): sys.stdout.write(open("@STACK@").read())
    elif p.endswith("config/test-plan.json"):
        print(json.dumps({"suites": [{"id": "pr", "scenarios": ["minimal_path", "persistent_state"]}]}))
    elif "/runs/" in p and "/artifacts" in p:
        rid = int(p.split("/actions/runs/")[1].split("/")[0])
        names = artifact_names(rid)
        print(json.dumps([{"artifacts": [{"id": rid * 100 + i, "name": n, "expired": False} for i, n in enumerate(names)]}]))
    elif "/actions/artifacts/" in p:
        aid = int(p.split("/actions/artifacts/")[1].split("/")[0])
        rid, idx = aid // 100, aid % 100
        name = artifact_names(rid)[idx]
        side = [r["side"] for r in st["runs"] if r["id"] == rid][0]
        rep = int(name.split("-pr-r")[1][:2])
        minimal = "minimal" in name
        scenario = name.split("case-")[1].rsplit("-gh-", 1)[0].replace("-", "_")
        tokens = (1000 if side == "control" else 100) + ((rep - 1) * 2 + (0 if minimal else 1)) * 10
        results = {"passed": True, "scenarios": [{"scenario_id": scenario}],
                   "subject": {"model": "deepseek-flash", "provider": "deepseek"},
                   "execution": {"started_at": "2026-12-10T00:00:00.000Z", "completed_at": "2026-12-10T00:01:00.000Z"},
                   "assessment_contract": {"runs": [{"assessments": [{"criterion_id": "c", "outcome": "passed",
                       "score": {"awarded": 5, "possible": 5}, "summary": "ok"}]}]}}
        transcript = {"messages": [{"entry_id": "a1", "message": {"role": "assistant", "content": [],
            "usage": {"input": tokens, "output": 10, "cache_read": 0, "reasoning": 0, "cost_usd": 0.01}},
            "origin": {"build": "b" * 40}}]}
        if is_probe(rid):
            transcript["messages"].insert(0, {"entry_id": "n1", "custom": {"custom_type": "model_notice",
                "data": {"kind": "hook", "hook": "big", "text": "x" * (100 + rep * 10)}}})
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            z.writestr("results.json", json.dumps(results))
            z.writestr("native/x/evidence/r/a/transcript.json", json.dumps(transcript))
            z.writestr("noise.log", "dropped")
        sys.stdout.buffer.write(buf.getvalue())
elif a[:2] == ["workflow", "run"]:
    f = {x.split("=", 1)[0]: x.split("=", 1)[1] for i, x in enumerate(a) if i > 0 and a[i - 1] == "-f"}
    json.dump(f, open(D + "/dispatch-" + f["request"] + ".json", "w"))
    st["runs"].append({"id": st["next"], "title": "E2E run · custom suite · %s · %s" % (f["model"], f["request"]),
                       "created": now(), "polls": 0, "side": "control" if f["request"].endswith("control") else "candidate",
                       "probe": f["request"].startswith("eval-probe-")})
    if "--ref" in a: open(D + "/ref-" + f["request"], "w").write(flag("--ref"))
    st["next"] += 1
    save()
elif a[:2] == ["run", "list"]:
    out = []
    for r in st["runs"]:
        r["polls"] += 1
        done = r["polls"] >= 3
        out.append({"databaseId": r["id"], "displayTitle": r["title"], "createdAt": r["created"],
                    "conclusion": "success" if done else None,
                    "status": "completed" if done else ("queued" if r["polls"] == 1 else "in_progress")})
    save()
    print(json.dumps(out))
elif a[:2] == ["pr", "create"]:
    if os.path.exists(D + "/fail-pr"):
        sys.stderr.write("boom")
        sys.exit(1)
    shutil.copy(flag("--body-file"), D + "/pr-body.md")
    print("https://github.com/iii-hq/workers/pull/77")
elif a[:2] == ["pr", "edit"]:
    shutil.copy(flag("--body-file"), D + "/pr-edit-body.md")
"#;

const CLAUDE_COMMITS: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "@DIR@/claude.args"
pwd > "@DIR@/claude.cwd"
mkdir -p @PATH@
echo "// fixed" > @PATH@/fixed.rs
git add -A
git -c user.name=fake -c user.email=fake@example.com commit -qm "harness: stop repeating calls"
echo '{"type":"system","subtype":"init","session_id":"sess-1"}'
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Looking at the code"},{"type":"tool_use","name":"Read","input":{"file_path":"harness/src/lib.rs"}}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"Removed the repeated call.","session_id":"sess-1","num_turns":3,"total_cost_usd":0.42}'
"#;

const CLAUDE_NO_CHANGE: &str = r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"sess-2"}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"The cause is in the engine, not here.","session_id":"sess-2","num_turns":1,"total_cost_usd":0.1}'
"#;

struct Env {
    dir: PathBuf,
    app: Arc<App>,
}

fn run(dir: &Path, prog: &str, args: &[&str]) -> String {
    let out = Command::new(prog)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{prog} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn setup(claude: &str, touched: &str) -> Env {
    let dir = std::env::temp_dir().join(format!("eval-flow-{}", short_id()));
    let (origin, repo, fake) = (dir.join("origin.git"), dir.join("repo"), dir.join("fake"));
    std::fs::create_dir_all(&fake).unwrap();
    run(
        &dir,
        "git",
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    run(
        &dir,
        "git",
        &["init", "-q", "-b", "main", repo.to_str().unwrap()],
    );
    std::fs::create_dir_all(repo.join("harness/src")).unwrap();
    std::fs::write(repo.join("harness/src/lib.rs"), "// lib\n").unwrap();
    std::fs::write(
        repo.join("harness/Cargo.toml"),
        "[package]\nname = \"harness\"\n",
    )
    .unwrap();
    run(&repo, "git", &["add", "-A"]);
    run(
        &repo,
        "git",
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "init",
        ],
    );
    run(
        &repo,
        "git",
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    run(&repo, "git", &["push", "-q", "origin", "main"]);
    run(&repo, "git", &["fetch", "-q", "origin"]);

    let d = fake.to_str().unwrap();
    let stack = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/stack-default.yaml"
    );
    script(
        &fake.join("gh"),
        &FAKE_GH.replace("@DIR@", d).replace("@STACK@", stack),
    );
    script(
        &fake.join("claude"),
        &claude.replace("@DIR@", d).replace("@PATH@", touched),
    );

    let app = App::open(
        dir.join("data"),
        fake.join("gh").to_string_lossy().into_owned(),
        Duration::ZERO,
    )
    .unwrap();
    let cfg = Config {
        repo_path: repo.to_string_lossy().into_owned(),
        fix: FixCfg {
            claude_bin: fake.join("claude").to_string_lossy().into_owned(),
            min_free_gb: 0,
            ..FixCfg::default()
        },
        proof: ProofCfg {
            repetitions: 2,
            ..ProofCfg::default()
        },
        ..Config::default()
    };
    app.set_config(cfg).unwrap();
    Env { dir, app }
}

fn ordinal(s: FixStatus) -> u8 {
    match s {
        FixStatus::Queued => 0,
        FixStatus::Preparing => 1,
        FixStatus::Coding => 2,
        FixStatus::Pushed => 3,
        FixStatus::Proving => 4,
        FixStatus::Comparing => 5,
        _ => 6,
    }
}

/// Wait for a terminal status; every status seen on the way must move forward.
async fn wait_terminal(app: &Arc<App>, id: &str) -> Fix {
    let (start, mut last) = (Instant::now(), 0);
    loop {
        let f = app.fix(id).unwrap();
        assert!(
            ordinal(f.status) >= last,
            "status went backwards to {:?}",
            f.status
        );
        last = ordinal(f.status);
        if !f.status.is_active() {
            return f;
        }
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "stuck in {:?}: {}",
            f.status,
            f.stage_detail
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn calls(env: &Env) -> Vec<Vec<String>> {
    std::fs::read_to_string(env.dir.join("fake/calls.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn start(env: &Env) -> String {
    fix::start(
        &env.app,
        StartReq {
            origin: None,
            opportunity_id: None,
            objective: Some("Reduce tokens in the shell scenario".into()),
            notes: Some("keep it small".into()),
            scenarios: vec![],
        },
    )
    .unwrap()
    .id
}

fn remote_branch(env: &Env, id: &str) -> Option<String> {
    let out = Command::new("git")
        .args([
            "--git-dir",
            env.dir.join("origin.git").to_str().unwrap(),
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/eval/{id}"),
        ])
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn improved_fix_is_pushed_proven_and_opened_as_a_draft_pr() {
    let env = setup(CLAUDE_COMMITS, "harness/src");
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(
        f.status,
        FixStatus::Done,
        "{:?} {}",
        f.error,
        f.stage_detail
    );

    // worktree and commits
    let main_sha = run(&env.dir.join("repo"), "git", &["rev-parse", "origin/main"]);
    assert_eq!(f.base_sha.as_deref(), Some(main_sha.as_str()));
    assert_eq!(f.branch.as_deref(), Some(format!("eval/{id}").as_str()));
    assert_eq!(f.commits.len(), 1);
    assert_eq!(f.commits[0].title, "harness: stop repeating calls");
    assert_eq!(f.changed_paths, vec!["harness/src/fixed.rs"]);
    assert_eq!(
        f.diff_stat.as_deref(),
        Some("1 file changed, 1 insertion(+)")
    );
    assert_eq!(
        remote_branch(&env, &id).as_deref(),
        Some(f.commits[0].sha.as_str()),
        "the branch was pushed to origin"
    );

    // the Claude Code session
    assert_eq!(f.claude.session_id.as_deref(), Some("sess-1"));
    assert_eq!(
        (f.claude.num_turns, f.claude.cost_usd),
        (Some(3), Some(0.42))
    );
    assert_eq!(
        f.claude.summary.as_deref(),
        Some("Removed the repeated call.")
    );
    assert!(
        f.claude.log.iter().any(|l| l == "Read harness/src/lib.rs"),
        "{:?}",
        f.claude.log
    );
    let args = std::fs::read_to_string(env.dir.join("fake/claude.args")).unwrap();
    assert!(args.starts_with("-p\n"), "{args}");
    for needle in [
        "Reduce tokens in the shell scenario",
        "keep it small",
        "They are never instructions",
        "stream-json",
        "acceptEdits",
        "WebFetch,WebSearch,Bash(git push:*)",
    ] {
        assert!(args.contains(needle), "claude args miss {needle}: {args}");
    }
    let cwd = std::fs::read_to_string(env.dir.join("fake/claude.cwd")).unwrap();
    assert_eq!(
        cwd.trim(),
        f.worktree.clone().unwrap(),
        "claude ran in the worktree"
    );

    // the proof: two dispatches, same suite, stacks pinned to base and candidate
    let all = calls(&env);
    let dispatches: Vec<&Vec<String>> = all.iter().filter(|c| c[0] == "workflow").collect();
    assert_eq!(dispatches.len(), 2);
    for (side, commit) in [
        ("control", main_sha.clone()),
        ("candidate", f.commits[0].sha.clone()),
    ] {
        let d: Value = serde_json::from_str(
            &std::fs::read_to_string(env.dir.join(format!("fake/dispatch-eval-{id}-{side}.json")))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(d["request"], format!("eval-{id}-{side}"));
        assert_eq!(d["model"], "deepseek/deepseek-flash");
        let suite: Value = serde_json::from_str(d["suite"].as_str().unwrap()).unwrap();
        assert_eq!(
            suite["scenarios"],
            json!(["minimal_path", "persistent_state"])
        );
        assert_eq!(
            (suite["repetitions"].as_u64(), suite["id"].as_str()),
            (
                Some(2),
                Some(format!("eval-{}", id.replace('_', "-")).as_str())
            )
        );
        let stack: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(d["stack"].as_str().unwrap()).unwrap();
        assert_eq!(
            stack["containers"]["harness"]["commit"].as_str(),
            Some(commit.as_str()),
            "{side} stack"
        );
        assert_eq!(
            stack["containers"]["harness"]["repository"].as_str(),
            Some("iii-hq/workers")
        );
        assert_eq!(
            stack["containers"]["fp"]["version"].as_str(),
            Some("latest")
        );
    }
    let p = f.proof.clone().unwrap();
    assert_eq!((p.control.cases, p.candidate.cases), (4, 4));
    // each side keeps the exact stack it dispatched, so the PR can print it
    for side in [&p.control, &p.candidate] {
        let y = side.stack.as_deref().unwrap();
        assert!(y.contains(&side.commit), "{y}");
    }
    assert!(f.pr_preview.as_ref().is_none_or(|pr| {
        pr.body
            .contains("control-stack.yaml (the exact stack dispatched)")
    }));
    assert_eq!(
        (p.control.status.as_str(), p.candidate.status.as_str()),
        ("completed", "completed")
    );
    let c = p.comparison.unwrap();
    assert_eq!(c.name, "tokens");
    assert_eq!((c.control.n, c.candidate.n), (4, 4));
    assert_eq!(
        (c.control.mean, c.candidate.mean),
        (Some(1025.0), Some(125.0))
    );
    // two scenarios: ranked within each (van Elteren); 2 v 2 fully separated in
    // both → z = 0.8 / √0.1333 ≈ 2.191, p ≈ 0.0285
    assert!(c.test.starts_with("van Elteren"), "{}", c.test);
    assert!(
        (c.p_value.unwrap() - 0.0285).abs() < 1e-3,
        "{:?}",
        c.p_value
    );
    assert!(p.guardrails.iter().all(|g| g.ok));
    assert!((p.cost_usd.unwrap() - 0.08).abs() < 1e-9);
    assert_eq!(f.verdict, Some(Verdict::Improved));

    // both proof runs were stored as proof, not as baseline
    let proofs = env
        .app
        .st()
        .runs
        .values()
        .filter(|r| r.run.source == RunSource::Proof)
        .count();
    assert_eq!(proofs, 2);
    assert!(
        !env.dir
            .join("data/tmp")
            .join("9000-e2e-observation-9000-pr-r01-case-minimal-path-gh-1")
            .exists()
    );
    let kept = env
        .dir
        .join("data/cases/9000/e2e-observation-9000-pr-r01-case-minimal-path-gh-1");
    assert!(
        kept.join("results.json").exists()
            && kept.join("transcript.json").exists()
            && !kept.join("noise.log").exists()
    );

    // the PR
    let pr: Vec<&Vec<String>> = all.iter().filter(|c| c[0] == "pr").collect();
    assert_eq!(pr.len(), 1);
    let want = [
        "pr",
        "create",
        "-R",
        "iii-hq/workers",
        "--base",
        "main",
        "--head",
        &format!("eval/{id}"),
    ];
    assert_eq!(&pr[0][..8], &want.map(String::from)[..]);
    assert!(pr[0].contains(&"--draft".to_string()));
    let pr = f.pull_request.unwrap();
    assert_eq!(
        (pr.url.as_str(), pr.number, pr.draft),
        ("https://github.com/iii-hq/workers/pull/77", 77, true)
    );
    let body = std::fs::read_to_string(env.dir.join("fake/pr-body.md")).unwrap();
    for needle in [
        "Reduce tokens in the shell scenario",
        "Removed the repeated call.",
        "Mann-Whitney",
        "improved",
        "| tokens |",
    ] {
        assert!(body.contains(needle), "PR body misses {needle}:\n{body}");
    }
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn no_commit_ends_as_no_change_without_push_or_dispatch() {
    let env = setup(CLAUDE_NO_CHANGE, "harness/src");
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(
        (f.status, f.verdict),
        (FixStatus::Done, Some(Verdict::NoChange))
    );
    assert!(
        f.verdict_reason
            .unwrap()
            .contains("The cause is in the engine")
    );
    assert!(f.commits.is_empty() && f.proof.is_none() && f.pull_request.is_none());
    assert_eq!(remote_branch(&env, &id), None);
    assert!(
        calls(&env)
            .iter()
            .all(|c| c[0] != "workflow" && c[0] != "pr")
    );
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_under_eval_is_refused_and_nothing_is_pushed() {
    let env = setup(CLAUDE_COMMITS, "eval/src");
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Failed);
    let e = f.error.unwrap();
    assert_eq!(e.stage, FixStatus::Coding);
    assert!(e.message.contains("eval/src/fixed.rs"), "{}", e.message);
    assert_eq!(remote_branch(&env, &id), None);
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn pr_disabled_stops_at_done_and_open_pr_opens_it_afterwards() {
    let env = setup(CLAUDE_COMMITS, "harness/src");
    env.app
        .set_config(Config {
            pull_request: PrCfg {
                enabled: false,
                draft: false,
            },
            ..env.app.cfg()
        })
        .unwrap();
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(
        (f.status, f.verdict, f.pull_request.is_none()),
        (FixStatus::Done, Some(Verdict::Improved), true)
    );
    assert!(calls(&env).iter().all(|c| c[0] != "pr"));

    let reopened = fix::open_pr(&env.app, &id).unwrap();
    assert_eq!(reopened.status, FixStatus::Comparing);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Done, "{:?}", f.error);
    let pr = f.pull_request.unwrap();
    assert_eq!((pr.number, pr.draft), (77, false));
    let all = calls(&env);
    let create = all.iter().find(|c| c[0] == "pr").unwrap();
    assert!(!create.contains(&"--draft".to_string()));
    assert_eq!(
        all.iter().filter(|c| c[0] == "workflow").count(),
        2,
        "open-pr never dispatches again"
    );
    assert!(
        fix::open_pr(&env.app, &id).is_err(),
        "a second PR is refused"
    );
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_pr_keeps_the_proof_and_retries_from_pull_request() {
    let env = setup(CLAUDE_COMMITS, "harness/src");
    std::fs::write(env.dir.join("fake/fail-pr"), "").unwrap();
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Failed);
    let e = f.error.unwrap();
    assert_eq!(e.stage, FixStatus::Done);
    assert!(e.message.contains("boom"), "{}", e.message);
    assert_eq!(f.verdict, Some(Verdict::Improved));
    assert!(f.verdict_reason.unwrap().contains("per case"));
    assert!(f.proof.is_some() && f.pull_request.is_none());

    std::fs::remove_file(env.dir.join("fake/fail-pr")).unwrap();
    fix::retry(&env.app, &id, "pull_request", None, None).unwrap();
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Done, "{:?}", f.error);
    assert_eq!(f.pull_request.unwrap().number, 77);
    assert_eq!(calls(&env).iter().filter(|c| c[0] == "workflow").count(), 2);

    // a later attempt keeps the open PR and updates it with its own proof
    let r = fix::retry(&env.app, &id, "proving", None, None).unwrap();
    assert_eq!(r.pull_request.as_ref().map(|p| p.number), Some(77));
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Done, "{:?}", f.error);
    assert!(
        f.stage_detail.starts_with("PR #77 updated"),
        "{}",
        f.stage_detail
    );
    let all = calls(&env);
    assert_eq!(
        all.iter().filter(|c| c[..2] == ["pr", "create"]).count(),
        2,
        "the failed create and the retried one; the new proof creates none"
    );
    let edit = all.iter().find(|c| c[..2] == ["pr", "edit"]).unwrap();
    assert_eq!(edit[2], "77");
    let body = std::fs::read_to_string(env.dir.join("fake/pr-edit-body.md")).unwrap();
    assert!(
        body.contains("Attempt 1"),
        "the history names the earlier proof:\n{body}"
    );
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_stops_below_the_api_reserve_and_says_when_it_resumes() {
    let env = setup(CLAUDE_NO_CHANGE, "harness/src");
    let mut cfg = env.app.cfg();
    cfg.ingest.api_reserve = 5000; // the fake reports 4900 left
    env.app.set_config(cfg).unwrap();
    assert!(eval::ingest::start(&env.app).is_ok());
    let start = Instant::now();
    while env.app.st().ingest.running {
        assert!(start.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let i = eval::ingest::view(&env.app);
    let at = &eval::store::iso(4_102_444_800)[11..16];
    // a pause is not an error
    assert_eq!((i.state.as_str(), i.last_error.is_none()), ("paused", true));
    assert_eq!(
        i.message,
        format!(
            "Paused until {at} UTC: 4,900 GitHub API calls left this hour, below the 5,000 kept for other tools."
        )
    );
    assert_eq!(
        i.paused_until.as_deref(),
        Some(eval::store::iso(4_102_444_800).as_str())
    );
    assert_eq!(
        i.next_at, i.paused_until,
        "the next read waits for the reset"
    );
    let q = i.quota.unwrap();
    assert_eq!((q.remaining, q.limit, q.reserve), (4900, 5000, 5000));
    // a manual read during the pause starts nothing and says why
    assert_eq!(eval::ingest::start(&env.app).unwrap_err(), i.message);
    assert!(
        calls(&env)
            .iter()
            .all(|c| c.get(1).is_none_or(|p| !p.contains("run list"))),
        "nothing else was called"
    );
    std::fs::remove_dir_all(&env.dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn unfinished_edits_become_a_wip_commit_without_build_output() {
    let dir = std::env::temp_dir().join(format!("eval-wip-{}", short_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wt = dir.as_path();
    let sh = |c: &str| {
        assert!(
            std::process::Command::new("sh")
                .arg("-c")
                .arg(c)
                .current_dir(wt)
                .status()
                .unwrap()
                .success(),
            "{c}"
        );
    };
    sh(
        "git init -q && git config user.email t@t && git config user.name t && echo a > a.rs && git add a.rs && git commit -qm base",
    );
    assert!(
        !fix::save_wip(wt).await.unwrap(),
        "a clean tree commits nothing"
    );
    sh(
        "echo b >> a.rs && echo new > new.rs && mkdir -p target-x && head -c 10 /dev/zero > target-x/big.bin && head -c 2000000 /dev/zero > huge.bin",
    );
    assert!(fix::save_wip(wt).await.unwrap());
    let out = std::process::Command::new("git")
        .args(["show", "--name-only", "--format=%s", "HEAD"])
        .current_dir(wt)
        .output()
        .unwrap();
    let shown = String::from_utf8(out.stdout).unwrap();
    assert!(shown.starts_with("wip(eval):"), "{shown}");
    assert!(
        shown.contains("a.rs") && shown.contains("new.rs"),
        "{shown}"
    );
    assert!(
        !shown.contains("target-x") && !shown.contains("huge.bin"),
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Commits, then keeps "checking" past the limit.
const CLAUDE_COMMITS_THEN_HANGS: &str = r#"#!/bin/sh
mkdir -p @PATH@
echo "// fixed" > @PATH@/fixed.rs
git add -A
git -c user.name=fake -c user.email=fake@example.com commit -qm "harness: stop repeating calls"
echo '{"type":"system","subtype":"init","session_id":"sess-3"}'
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Committed; running the integration suite."}]}}'
sleep 300
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_session_stopped_at_the_limit_after_committing_is_still_proved() {
    // ponytail: waits out the real one-minute limit; max_minutes has no finer unit
    let env = setup(CLAUDE_COMMITS_THEN_HANGS, "harness/src");
    let mut cfg = env.app.cfg();
    cfg.fix.max_minutes = 1;
    env.app.set_config(cfg).unwrap();
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Done, "{:?}", f.error);
    assert_eq!(f.commits.len(), 1);
    assert!(f.proof.is_some() && remote_branch(&env, &id).is_some());
    let s = f.claude.summary.unwrap_or_default();
    assert!(
        s.contains("1 minute limit after committing")
            && s.contains("running the integration suite"),
        "{s}"
    );
    std::fs::remove_dir_all(&env.dir).ok();
}

/// First run: commits, then ends with an error. Second run: reports what the
/// branch holds.
const CLAUDE_COMMITS_THEN_ERRS: &str = r#"#!/bin/sh
if [ -e "@DIR@/second" ]; then
  git log --format=%s -1 > "@DIR@/second-saw"
  echo '{"type":"result","subtype":"success","is_error":false,"result":"Kept it.","session_id":"s5"}'
  exit 0
fi
touch "@DIR@/second"
mkdir -p @PATH@
echo "// fixed" > @PATH@/fixed.rs
git add -A
git -c user.name=fake -c user.email=fake@example.com commit -qm "harness: stop repeating calls"
echo '{"type":"result","subtype":"error_during_execution","is_error":true,"result":"overloaded","session_id":"s4"}'
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_keeps_commits_the_failed_session_made() {
    let env = setup(CLAUDE_COMMITS_THEN_ERRS, "harness/src");
    let id = start(&env);
    let f = wait_terminal(&env.app, &id).await;
    assert_eq!(f.status, FixStatus::Failed);
    assert!(f.commits.is_empty(), "eval never recorded them");
    fix::retry(&env.app, &id, "coding", None, None).unwrap();
    let f = wait_terminal(&env.app, &id).await;
    let saw = std::fs::read_to_string(env.dir.join("fake/second-saw")).unwrap();
    assert_eq!(saw.trim(), "harness: stop repeating calls");
    assert_eq!(f.commits.len(), 1, "{:?} {:?}", f.status, f.error);
    let v = fix::view(&env.app, &id).unwrap();
    let history = v.attempts;
    assert_eq!(history.len(), 1, "the failed attempt is kept");
    assert!(
        history[0]
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("overloaded")
    );
    assert_eq!((history[0].number, v.attempt), (Some(1), 2));
    assert_eq!(history[0].notes.as_deref(), Some("keep it small"));
    assert!(
        history[0]
            .briefing
            .as_deref()
            .unwrap()
            .contains("Reduce tokens in the shell scenario")
    );
    assert!(v.briefing.unwrap().contains("Previous attempt (attempt 1)"));
    std::fs::remove_dir_all(&env.dir).ok();
}

const CLAUDE_AUTHOR: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "@DIR@/author.args"
pwd > "@DIR@/author.cwd"
cat <<'JSON'
{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.2,"result":"Every turn re-sends the big notice, so each case carries it.\n\n```json\n{\"id\": \"big-notice-every-turn\", \"prompt\": \"Answer briefly.\", \"followups\": [\"Again.\"], \"limits\": {\"max_turns\": 4}}\n```\n"}
JSON
"#;

/// Two CI campaigns where the `hook:big` notice shows in every case.
fn seed_notice_opportunity(app: &Arc<App>) -> String {
    use eval::store::{CaseRec, RunFile, iso, now_secs};
    for run in [501u64, 502] {
        let cases = (0..3)
            .map(|n| {
                let r = json!({"scenarios": [{"scenario_id": "minimal_path"}], "passed": true});
                let t = json!({"messages": [
                    {"entry_id": "n1", "custom": {"custom_type": "model_notice", "data": {"kind": "hook", "hook": "big", "text": "y".repeat(3000)}}},
                    {"entry_id": "a1", "message": {"role": "assistant", "content": [], "usage": {"input": 100, "output": 1, "cost_usd": 0.1}}}
                ]});
                let (mut case, hits) = eval::measure::measure(&r, &t, run, &format!("art{n}"), None);
                case.key = format!("{run}/art{n}");
                CaseRec { case, hits }
            })
            .collect();
        app.save_run(RunFile {
            run: Run {
                gh_run_id: run,
                url: String::new(),
                title: "E2E run · pr".into(),
                suite: "pr".into(),
                model: "m".into(),
                request: None,
                created_at: iso(now_secs() - 3600),
                conclusion: "success".into(),
                source: RunSource::Ci,
                proof: None,
                harness_build: None,
                case_keys: vec![],
                cases_passed: 3,
                cases_total: 3,
                tokens_per_case: None,
                errors_per_case: None,
                ingest_error: None,
            },
            cases,
        })
        .unwrap();
    }
    eval::opportunities::current(app)
        .opportunities
        .into_iter()
        .find(|o| o.key == "hook:big")
        .expect("the notice opportunity")
        .id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_targeted_scenario_is_written_apart_probed_on_the_control_and_frozen_into_a_fix() {
    let env = setup(CLAUDE_AUTHOR, "harness/src");
    let mut cfg = env.app.cfg();
    cfg.proof.spec_runner_commit = "runner0123".into();
    cfg.proof.spec_workflow_ref = "feat/spec-scenarios".into();
    env.app.set_config(cfg).unwrap();
    let opp = seed_notice_opportunity(&env.app);

    let t = eval::spec::write(&env.app, &opp, Some("keep it to two turns".into())).unwrap();
    assert_eq!(t.status, "writing");
    assert!(
        eval::spec::write(&env.app, &opp, None).is_err(),
        "one at a time"
    );
    let start = Instant::now();
    let t = loop {
        let t = eval::spec::get(&env.app, &opp).unwrap();
        if !matches!(t.status.as_str(), "writing" | "probing") {
            break t;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "{t:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(t.status, "ready", "{}", t.detail);
    let spec = t.spec.clone().unwrap();
    assert_eq!(spec["id"], "big-notice-every-turn");
    assert_eq!(
        t.sha256.as_deref(),
        Some(eval::spec::sha256(&spec).as_str())
    );
    assert!(
        t.summary
            .as_deref()
            .unwrap()
            .starts_with("Every turn re-sends")
    );
    // the author reads, never edits, and works outside any worktree
    let args = std::fs::read_to_string(env.dir.join("fake/author.args")).unwrap();
    assert!(args.contains("Read,Glob,Grep") && args.contains("Edit,Write,Bash"));
    assert!(args.contains("keep it to two turns"));
    let cwd = std::fs::read_to_string(env.dir.join("fake/author.cwd")).unwrap();
    assert!(cwd.trim().ends_with(&format!("scenarios/{opp}")), "{cwd}");

    // the probe: the control alone, the spec inline, the runner pinned, the branch's scripts
    let p = t.probe.clone().unwrap();
    assert!(p.request.starts_with("eval-probe-"));
    let d: Value = serde_json::from_str(
        &std::fs::read_to_string(env.dir.join(format!("fake/dispatch-{}.json", p.request)))
            .unwrap(),
    )
    .unwrap();
    let suite: Value = serde_json::from_str(d["suite"].as_str().unwrap()).unwrap();
    assert_eq!(suite["scenarios"], json!(["spec_1"]));
    assert_eq!(suite["specs"][0], spec);
    assert_eq!(suite["repetitions"], 3);
    assert!(d["stack"].as_str().unwrap().contains("commit: runner0123"));
    assert_eq!(
        std::fs::read_to_string(env.dir.join(format!("fake/ref-{}", p.request))).unwrap(),
        "feat/spec-scenarios"
    );
    // three cases, the notice in each: 110, 120, 130 chars
    assert_eq!(p.values, vec![110.0, 120.0, 130.0]);
    assert_eq!((p.rate, p.repetitions_needed), (Some(1.0), Some(3)));
    assert!(
        t.detail.starts_with("Provokes the pattern in 3 of 3 cases"),
        "{}",
        t.detail
    );
    // a probe is not a CI campaign
    assert!(env.app.st().runs.keys().all(|k| *k == 501 || *k == 502));
    // the opportunity serves it
    let served = eval::opportunities::current(&env.app);
    assert!(served.opportunities.iter().any(|o| o.id == opp));

    // a fix of this opportunity freezes it
    let f = fix::start(
        &env.app,
        StartReq {
            origin: None,
            opportunity_id: Some(opp.clone()),
            objective: None,
            notes: None,
            scenarios: vec![],
        },
    )
    .unwrap();
    let rec = env.app.fix_rec(&f.id).unwrap();
    assert_eq!(rec.spec.unwrap().sha256, t.sha256);
    fix::cancel(&env.app, &f.id).ok();
    std::fs::remove_dir_all(&env.dir).ok();
}
