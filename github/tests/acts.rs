//! What the worker's functions do to each other: the real `github` binary
//! over a fake `gh` that refuses what GitHub refuses, called as anybody on the
//! bus calls it.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, Worker, at, now, worker};

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";
/// The one before it, still in the pull request.
const BEFORE: &str = "a7733e1000000000000000000000000000000000";

struct Day {
    engine: std::sync::Arc<Engine>,
    folder: tempfile::TempDir,
    _worker: Worker,
}

impl Day {
    async fn new(config: Value) -> Self {
        let engine = Engine::start().await;
        let folder = tempfile::tempdir().unwrap();
        let worker = worker(&engine, folder.path(), config, &[]);
        Self {
            engine,
            folder,
            _worker: worker,
        }
    }

    async fn call(&self, function: &str, data: Value) -> Value {
        self.engine.call(function, data).await
    }

    /// The code and the words of the error it ends with.
    async fn refused(&self, function: &str, data: Value) -> (String, String) {
        let error = match self.engine.ask(function, data).await {
            Ok(answer) => panic!("{function} did it: {answer}"),
            Err(error) => error,
        };
        let words = |key: &str| error[key].as_str().unwrap_or_default().to_string();
        (words("code"), words("message"))
    }

    fn state(&self) -> PathBuf {
        self.folder.path().join("day.json")
    }

    /// The state changes by itself, as when somebody pushes.
    fn change(&self, with: impl FnOnce(&mut Value)) {
        let mut state = read(&self.state());
        with(&mut state);
        std::fs::write(self.state(), state.to_string()).unwrap();
    }

    /// The gh runs so far.
    fn runs(&self) -> Vec<Value> {
        read(&self.state())["calls"].as_array().unwrap().clone()
    }

    async fn item(&self, number: u64) -> Value {
        self.call(
            "github::item",
            json!({ "repo": "acme/shop", "number": number }),
        )
        .await
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn the(state: &mut Value, number: u64) -> &mut Value {
    let items = state["items"].as_array_mut().unwrap();
    items.iter_mut().find(|i| i["number"] == number).unwrap()
}

/// A commit that arrives while somebody reads.
fn push(state: &mut Value) {
    let item = the(state, 482);
    item["sha"] = json!("eeeeeee");
    item["talk"].as_array_mut().unwrap().push(json!({
        "__typename": "PullRequestCommit", "createdAt": at("17:25:00"),
        "commit": { "oid": format!("eeeeeee{}", "0".repeat(33)), "abbreviatedOid": "eeeeeee", "messageHeadline": "One more thing",
            "committedDate": at("17:25:00"), "author": { "name": "acme-agent", "user": "acme-agent" } }
    }));
}

// Prevents: a run beside the job passed over without a word, as gh does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_job_runs_again_by_its_number() {
    let day = Day::new(json!({})).await;
    let failed = "/card/pr/checks/failed";
    assert_eq!(day.item(482).await.pointer(failed), Some(&json!(1)));
    let job = json!({ "repo": "acme/shop", "job_id": 4_820_014 });
    for (field, value) in [("run_id", json!(482_001)), ("failed", json!(true))] {
        let mut wrong = job.clone();
        wrong[field] = value;
        let (code, words) = day.refused("github::run::rerun", wrong).await;
        assert_eq!(code, "invalid_request", "{words}");
    }
    day.call("github::run::rerun", job).await;
    let runs = day.runs();
    let runs: Vec<_> = runs.iter().filter(|args| args[0] == "run").collect();
    let wants = json!(["run", "rerun", "--job", "4820014", "-R", "acme/shop"]);
    assert_eq!(runs, [&wants]);
    assert_eq!(day.item(482).await.pointer(failed), Some(&json!(0)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_approved_is_the_commit_that_was_read() {
    let day = Day::new(json!({})).await;
    let review = |event: &str, commit: &str| json!({ "repo": "acme/shop", "number": 482, "event": event, "body": "Seen", "commit_sha": commit });
    day.item(482).await;
    // One that was never there, and one that is no longer the newest.
    for commit in ["0".repeat(40).as_str(), BEFORE] {
        for event in ["approve", "request-changes"] {
            let (code, words) = day
                .refused("github::pr::review", review(event, commit))
                .await;
            assert_eq!(code, "head_moved", "{words}");
            assert!(
                words.contains("acme/shop#482") && words.contains("9f2c1ab"),
                "{words}"
            );
        }
    }
    let item = day.item(482).await;
    assert_eq!(item["pull"]["my_review"], Value::Null);
    // A comment stays on the code it was written on.
    day.call("github::pr::review", review("comment", BEFORE))
        .await;
    day.call("github::pr::review", review("approve", HEAD))
        .await;
    let mine = &day.item(482).await["pull"]["my_review"];
    assert_eq!(
        (&mine["approved"], &mine["older"]),
        (&json!(true), &json!(false))
    );
    let reviews: Vec<Value> = the(&mut read(&day.state()), 482)["talk"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["__typename"] == "PullRequestReview" && t["author"] == "ana")
        .map(|t| t["commit"]["oid"].clone())
        .collect();
    assert_eq!(reviews, [BEFORE, HEAD]);
    // Nobody named a commit: as before, the newest one.
    day.change(push);
    let any = json!({ "repo": "acme/shop", "number": 482, "event": "approve" });
    day.call("github::pr::review", any).await;
    // The merge says it the same way.
    let merge = json!({ "repo": "acme/shop", "number": 482, "method": "squash", "auto": true, "head_sha": HEAD });
    let (code, _) = day.refused("github::pr::merge", merge).await;
    assert_eq!(code, "head_moved");
    assert_eq!(day.item(482).await["card"]["state"], "OPEN");
}

/// gh merges whatever is there when it is given an empty commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_that_is_not_whole_is_refused() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    let before = day.runs().len();
    for sha in ["", "9f2c1ab", "HEAD"] {
        for (function, more) in [
            (
                "github::pr::merge",
                json!({ "method": "squash", "head_sha": sha }),
            ),
            (
                "github::pr::review",
                json!({ "event": "approve", "commit_sha": sha }),
            ),
            (
                "github::pr::review",
                json!({ "event": "comment", "body": "x", "commit_sha": sha }),
            ),
        ] {
            let mut data = json!({ "repo": "acme/shop", "number": 482 });
            data.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let (code, words) = day.refused(function, data).await;
            assert_eq!(code, "invalid_commit", "{function} {sha}: {words}");
        }
    }
    assert_eq!(day.runs().len(), before, "gh was asked: {:?}", day.runs());
}

/// Its author sends it to another branch while somebody reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_goes_into_the_branch_that_was_read() {
    let day = Day::new(json!({})).await;
    let item = day.item(482).await;
    assert_eq!(item["pull"]["base"], "main");
    day.change(|s| the(s, 482)["base"] = json!("production"));
    let merge = |base: &str| json!({ "repo": "acme/shop", "number": 482, "method": "squash", "auto": true, "head_sha": HEAD, "base": base });
    let (code, words) = day.refused("github::pr::merge", merge("main")).await;
    assert_eq!(code, "base_moved");
    assert!(
        words.contains("acme/shop#482") && words.contains("production"),
        "{words}"
    );
    assert!(
        !day.runs().iter().any(|r| r[1] == "merge"),
        "{:?}",
        day.runs()
    );
    day.call("github::pr::merge", merge("production")).await;
    assert_eq!(day.item(482).await["pull"]["auto_method"], "squash");
}

/// A merge without its commit is refused, and so is one while GitHub does not
/// know yet whether the pull request can go in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_names_its_commit_and_waits_for_github() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    let mut merge = json!({ "repo": "acme/shop", "number": 482, "method": "squash" });
    let (code, words) = day.refused("github::pr::merge", merge.clone()).await;
    assert_eq!(code, "head_needed");
    assert!(
        words.contains("card.pr.head_sha") && words.contains(HEAD),
        "{words}"
    );
    merge["head_sha"] = json!(HEAD);
    // Prevents: a merge whose caller believes that its watch ended with it.
    let mut watched = merge.clone();
    watched["watch_id"] = json!("not-there");
    let (code, words) = day.refused("github::pr::merge", watched).await;
    assert_eq!(code, "watch_not_found");
    assert!(words.ends_with("Nothing was merged."), "{words}");
    day.change(|s| the(s, 482)["merge_state"] = json!("UNKNOWN"));
    let (code, _) = day.refused("github::pr::merge", merge.clone()).await;
    assert_eq!(code, "merge_unknown");
    let merges = |day: &Day| day.runs().iter().filter(|r| r[1] == "merge").count();
    assert_eq!(merges(&day), 0);
    // Auto-merge waits by itself.
    let mut later = merge.clone();
    later["auto"] = json!(true);
    day.call("github::pr::merge", later).await;
    assert_eq!(merges(&day), 1);
    // Worked out by the second look.
    day.change(|s| {
        the(s, 482)["merge_state"] = json!("CLEAN");
        the(s, 482)["settles"] = json!(true);
        the(s, 482)["auto"] = Value::Null;
    });
    day.call("github::pr::merge", merge).await;
    assert_eq!(merges(&day), 2);
    assert_eq!(day.item(482).await["card"]["state"], "MERGED");
}

const MERGE: &str = "github::pr::merge";

fn merging(more: Value) -> Value {
    on_shop(
        json!({ "number": 482, "method": "squash", "auto": true, "head_sha": HEAD }),
        more,
    )
}

fn settings_calls(day: &Day) -> Vec<Value> {
    day.engine
        .wire
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
        .filter(|frame| frame["function_id"] == "harness::repositories::settings")
        .map(|frame| frame["data"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_cleans_only_the_credit_lines_of_the_given_message() {
    let day = Day::new(json!({})).await;
    *day.engine.remove_agent_credits.lock().unwrap() = Some(false);
    let call = merging(json!({
        "without_agent_credits": true,
        "commit_title": "Fix retries\nGenerated by Codex",
        "commit_body": "Co-authored-by: Alice <alice@example.com>\r\nCo-authored-by: Claude <noreply@anthropic.com>"
    }));
    let answer = day.call(MERGE, call).await;
    assert_eq!(answer["agent_credits_removed"], true);
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--squash",
            "--auto",
            "--match-head-commit",
            HEAD,
            "--subject",
            "Fix retries",
            "--body",
            "Co-authored-by: Alice <alice@example.com>"
        ])
    );
    assert!(settings_calls(&day).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn githubs_own_message_is_only_sent_when_it_changed() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    day.change(|s| {
        the(s, 482)["merge_bodies"] = json!({
            "SQUASH": "Details\n\nGenerated with [Claude Code](https://claude.com/claude-code)",
            "MERGE": "Human text only\n"
        })
    });
    let call = merging(json!({ "without_agent_credits": true }));
    let answer = day.call(MERGE, call.clone()).await;
    assert_eq!(answer["agent_credits_removed"], true);
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--squash",
            "--auto",
            "--match-head-commit",
            HEAD,
            "--body",
            "Details"
        ])
    );
    let plain = merging(json!({ "method": "merge", "without_agent_credits": true }));
    let answer = day.call(MERGE, plain).await;
    assert!(answer.get("agent_credits_removed").is_none());
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--merge",
            "--auto",
            "--match-head-commit",
            HEAD
        ])
    );
    // A GitHub Enterprise version without that field.
    day.change(|s| s["fails_on"] = json!("viewerMergeBodyText"));
    let answer = day.call(MERGE, call).await;
    assert!(answer.get("agent_credits_removed").is_none());
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--squash",
            "--auto",
            "--match-head-commit",
            HEAD
        ])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_repository_decides_only_when_the_caller_does_not() {
    let day = Day::new(json!({ "allowed_hosts": ["git.example.org"] })).await;
    let call = merging(
        json!({ "repo": "git.example.org/acme/shop", "commit_body": "Generated by Codex" }),
    );
    for setting in [None, Some(false), Some(true)] {
        *day.engine.remove_agent_credits.lock().unwrap() = setting;
        let answer = day.call(MERGE, call.clone()).await;
        let removed = setting == Some(true);
        assert_eq!(
            answer.get("agent_credits_removed"),
            removed.then_some(&Value::Bool(true))
        );
        let runs = day.runs();
        let args = runs.last().unwrap().as_array().unwrap();
        assert_eq!(
            args.last().unwrap(),
            if removed { "" } else { "Generated by Codex" }
        );
    }
    let mut keep = call;
    keep["without_agent_credits"] = json!(false);
    let answer = day.call(MERGE, keep).await;
    assert!(answer.get("agent_credits_removed").is_none());
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "git.example.org/acme/shop",
            "--squash",
            "--auto",
            "--match-head-commit",
            HEAD,
            "--body",
            "Generated by Codex"
        ])
    );
    assert_eq!(
        settings_calls(&day),
        vec![json!({ "host": "git.example.org", "repository": "acme/shop" }); 3]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rebase_and_a_merge_queue_choose_their_own_messages() {
    let day = Day::new(json!({})).await;
    *day.engine.remove_agent_credits.lock().unwrap() = Some(true);
    let answer = day
        .call(MERGE, merging(json!({ "method": "rebase" })))
        .await;
    assert!(answer.get("agent_credits_removed").is_none());
    assert!(settings_calls(&day).is_empty());
    assert_eq!(day.runs().len(), 1);
    day.change(|s| {
        let pull = the(s, 482);
        pull["queue"] = json!(2);
        pull["merge_bodies"] = json!({ "SQUASH": "Generated by Codex" });
    });
    let queued = merging(json!({ "base": "main", "without_agent_credits": true }));
    let answer = day.call(MERGE, queued).await;
    assert!(answer.get("agent_credits_removed").is_none());
    let runs = day.runs();
    assert_eq!(runs.len(), 3, "one look and the merge");
    assert_eq!(
        runs[2],
        json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--squash",
            "--auto",
            "--match-head-commit",
            HEAD
        ])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_message_read_keeps_the_merge_checks() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    day.change(|s| the(s, 482)["merge_bodies"] = json!({ "MERGE": "Why\nGenerated by Codex" }));
    let mut call =
        merging(json!({ "method": "merge", "without_agent_credits": true, "base": "old" }));
    assert_eq!(day.refused(MERGE, call.clone()).await.0, "base_moved");
    call["base"] = json!("main");
    call["head_sha"] = json!(BEFORE);
    assert_eq!(day.refused(MERGE, call.clone()).await.0, "head_moved");
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--merge",
            "--auto",
            "--match-head-commit",
            BEFORE
        ])
    );
    day.change(|s| the(s, 482)["merge_state"] = json!("UNKNOWN"));
    call["head_sha"] = json!(HEAD);
    call["auto"] = json!(false);
    assert_eq!(day.refused(MERGE, call.clone()).await.0, "merge_unknown");
    day.change(|s| the(s, 482)["merge_state"] = json!("CLEAN"));
    let answer = day.call(MERGE, call).await;
    assert_eq!(answer["agent_credits_removed"], true);
    assert_eq!(
        day.runs().last().unwrap(),
        &json!([
            "pr",
            "merge",
            "482",
            "-R",
            "acme/shop",
            "--merge",
            "--match-head-commit",
            HEAD,
            "--body",
            "Why"
        ])
    );
}

/// A comment that may be there is not told as refused. Of a merge that was
/// never sent it is certain that it did not happen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_does_not_answer_leaves_a_write_open_and_not_a_look() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    day.change(|s| s["fails"] = json!("gh: HTTP 502"));
    let this = |more: Value| {
        let mut data = json!({ "repo": "acme/shop", "number": 482 });
        let more = more.as_object().unwrap().clone();
        data.as_object_mut().unwrap().extend(more);
        data
    };
    let comment = this(json!({ "body": "Done." }));
    let (code, words) = day.refused("github::pr::comment", comment).await;
    assert_eq!(code, "unavailable", "{words}");
    assert!(words.contains("may have happened or not"), "{words}");
    // A branch and a commit are written after a look too.
    for (function, call) in [
        (
            "github::pr::merge",
            this(json!({ "method": "squash", "head_sha": HEAD })),
        ),
        (
            "github::branch::create",
            json!({ "repo": "acme/shop", "branch": "new" }),
        ),
        (
            "github::commit::create",
            json!({ "repo": "acme/shop", "branch": "warehouse-backoff", "head_sha": HEAD, "message": "x", "delete": ["x"] }),
        ),
    ] {
        let (code, words) = day.refused(function, call).await;
        assert_eq!(code, "offline", "{function}: {words}");
        assert!(words.ends_with("Nothing was sent."), "{function}: {words}");
    }
}

/// Somebody else adds to a description while it is being changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_description_that_changed_meanwhile_is_not_overwritten() {
    let day = Day::new(json!({})).await;
    for (function, number) in [("github::pr::edit", 482), ("github::issue::edit", 478)] {
        let was = day.item(number).await["body"].as_str().unwrap().to_string();
        day.change(|s| the(s, number)["body"] = json!(format!("{was}\n\nAnd one thing more.")));
        let change = |was: &str| json!({ "repo": "acme/shop", "number": number, "body": "New.", "was": was });
        let (code, words) = day.refused(function, change(&was)).await;
        assert_eq!(code, "changed", "{words}");
        assert!(words.contains("Nothing was written."), "{words}");
        // A title alone takes nothing away.
        let title = json!({ "repo": "acme/shop", "number": number, "title": "Better", "was": was });
        day.call(function, title).await;
        day.call(
            function,
            change(&format!("{was}\r\n\r\nAnd one thing more.")),
        )
        .await;
        let now = the(&mut read(&day.state()), number).clone();
        assert_eq!(
            (now["title"].as_str(), now["body"].as_str()),
            (Some("Better"), Some("New."))
        );
    }
}

/// Everything as long as GitHub takes it: more than one answer of gh may have.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_longest_conversation_is_still_read() {
    let day = Day::new(json!({})).await;
    day.item(478).await;
    let long = "w".repeat(65_536);
    day.change(|s| {
        let item = the(s, 482);
        let said = |n: usize| {
            json!({ "__typename": "IssueComment", "fullDatabaseId": (9_000 + n).to_string(), "author": "leo", "body": long,
                "createdAt": at("17:07:00"), "isMinimized": false, "minimizedReason": null })
        };
        item["talk"] = json!((0..80).map(said).collect::<Vec<_>>());
        let thread = item["threads"][0].clone();
        let of = |n: usize| {
            let mut t = thread.clone();
            let one = t["comments"][0].clone();
            t["comments"] = json!((0..30).map(|c| {
                let mut one = one.clone();
                one["fullDatabaseId"] = json!((20_000 + n * 100 + c).to_string());
                one["body"] = json!(long);
                one
            }).collect::<Vec<_>>());
            t
        };
        item["threads"] = json!((0..10).map(of).collect::<Vec<_>>());
    });
    let ask = |more: Value| {
        let mut data = json!({ "repo": "acme/shop", "number": 482, "fresh": true });
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        data
    };
    let mut before = json!({});
    let mut found = Vec::new();
    loop {
        let item = day.call("github::item", ask(before)).await;
        assert_eq!(item["card"]["number"], 482);
        for e in item["talk"].as_array().unwrap().iter().rev() {
            found.extend(e["id"].as_u64().filter(|_| e["kind"] == "comment"));
        }
        if item["earlier"].is_null() {
            break;
        }
        before = json!({ "before": item["earlier"] });
    }
    assert_eq!(found, (9_000..9_080).rev().collect::<Vec<u64>>());
    // The threads on the code: the start of each, and how many are left out.
    let files = day
        .call("github::pr::files", ask(json!({ "patches": true })))
        .await;
    let threads = files["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 10);
    let mut texts = 0;
    for t in threads {
        let comments = t["comments"].as_array().unwrap();
        assert!(comments[0]["body"].as_str().unwrap().len() >= 1_000);
        assert_eq!(comments.len() as u64 + t["more"].as_u64().unwrap(), 30);
        texts += comments
            .iter()
            .map(|c| c["body"].as_str().unwrap().len())
            .sum::<usize>();
    }
    assert!(texts <= 240_000, "{texts}");
}

/// GitHub's body is on stdout, and gh's own line has no reason in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refusal_comes_with_githubs_reason() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    day.change(|s| the(s, 482)["author"] = json!("ana"));
    for (event, reason) in [
        (
            json!({ "event": "approve" }),
            "Can not approve your own pull request",
        ),
        (
            json!({ "event": "comment", "comments": [{ "path": "no/such.ts", "line": 1, "body": "x" }] }),
            "Pull request review thread path is invalid",
        ),
    ] {
        let mut data = json!({ "repo": "acme/shop", "number": 482, "commit_sha": HEAD });
        data.as_object_mut()
            .unwrap()
            .extend(event.as_object().unwrap().clone());
        let (_, words) = day.refused("github::pr::review", data).await;
        assert!(words.contains(reason), "{words}");
    }
    let dismiss =
        json!({ "repo": "acme/shop", "number": 482, "review_id": 1, "message": "No longer" });
    let (_, words) = day.refused("github::pr::dismiss-review", dismiss).await;
    assert!(words.contains("Not Found"), "{words}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repository_that_is_not_there_is_said_in_its_place() {
    let day = Day::new(json!({})).await;
    let asked = json!({ "repos": ["acme/gone", "acme/shop"] });
    let got = day.call("github::pending", asked).await;
    let repos = got["repos"].as_array().unwrap();
    let row = |name: &str| repos.iter().find(|r| r["repo"] == name).unwrap();
    assert!(!row("acme/shop")["items"].as_array().unwrap().is_empty());
    assert_eq!(row("acme/shop")["problem"], Value::Null);
    assert_eq!(row("acme/gone")["problem"]["code"], "not_found");
    assert_eq!(row("acme/gone")["items"], json!([]));
    // It is not one more thing GitHub kept back from the whole list.
    assert_eq!(got["problems"], json!([]));
    let only = json!({ "repos": ["acme/gone"] });
    let got = day.call("github::pending", only).await;
    assert_eq!(got["repos"][0]["problem"]["code"], "not_found");
    let (code, _) = day
        .refused("github::repo::overview", json!({ "repo": "acme/gone" }))
        .await;
    assert_eq!(code, "not_found");
}

/// GitHub gives a query ten seconds, and answers `HTTP 502` to one that takes
/// more: a read is asked once again, and a write never is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_that_github_gave_up_on_is_asked_again() {
    let day = Day::new(json!({})).await;
    let gives_up = |times: u64| {
        let mut state = read(&day.state());
        state["gives_up"] = json!(times);
        std::fs::write(day.state(), state.to_string()).unwrap();
    };
    day.item(482).await;
    gives_up(1);
    let got = day.call("github::pending", json!({})).await;
    assert_eq!((&got["late"], &got["next"]), (&Value::Null, &Value::Null));
    assert!(!got["order"].as_array().unwrap().is_empty());
    gives_up(1);
    let viewed = json!({ "repo": "acme/shop", "number": 482, "path": "inventory/src/sync.ts", "viewed": true });
    day.call("github::pr::viewed", viewed).await;
    gives_up(24);
    let (code, words) = day
        .refused("github::pending", json!({ "fresh": true, "limit": 9 }))
        .await;
    assert_eq!(code, "github_error");
    assert!(words.contains("HTTP 502"), "{words}");
}

/// The page after another begins where that one ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_pages_of_what_waits_have_each_thing_once() {
    let day = Day::new(json!({})).await;
    let keys = |got: &Value| -> Vec<String> {
        let refs = got["order"].as_array().unwrap().iter();
        refs.map(|r| format!("{}#{}", r["repo"], r["number"]))
            .collect()
    };
    let mut whole = keys(&day.call("github::pending", json!({})).await);
    let mut paged = Vec::new();
    let mut ask = json!({ "limit": 2 });
    for _ in 0..12 {
        let got = day.call("github::pending", ask.clone()).await;
        paged.extend(keys(&got));
        if got["next"].is_null() {
            break;
        }
        ask["before"] = got["next"].clone();
    }
    whole.sort();
    paged.sort();
    assert_eq!(paged, whole);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_what_writes_makes_the_lists_old() {
    let day = Day::new(json!({})).await;
    let reads = |runs: Vec<Value>| runs.iter().filter(|r| r[1] == "graphql").count();
    day.call("github::pending", json!({})).await;
    let first = reads(day.runs());
    // An agent that looks around.
    for args in [
        json!(["pr", "list", "-R", "acme/shop"]),
        json!(["auth", "status"]),
        json!(["api", "repos/acme/shop/pulls/482"]),
        json!(["search", "prs", "cart"]),
    ] {
        let _ = day
            .engine
            .ask("github::exec", json!({ "args": args }))
            .await;
    }
    let path = json!({ "path": "repos/acme/shop/pulls/482" });
    day.call("github::api", path).await;
    day.call("github::pending", json!({})).await;
    assert_eq!(reads(day.runs()), first, "nothing was written");
    let close = json!({ "args": ["issue", "close", "478", "-R", "acme/shop"] });
    day.call("github::exec", close).await;
    let left = day.call("github::pending", json!({})).await;
    assert!(
        reads(day.runs()) > first && !left["order"].to_string().contains("478"),
        "{}",
        left["order"]
    );
}

/// Each write, and what the next read says of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_write_the_next_read_is_a_new_one() {
    let day = Day::new(json!({})).await;
    day.change(|s| {
        *s = json!({ "now": now(), "labels": { "area: a, b": ["ededed", ""], "say \"hi\"": ["ededed", ""] } });
    });
    let on = |number: u64, more: Value| {
        let mut data = json!({ "repo": "acme/shop", "number": number });
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        data
    };
    let odd = json!(["area: a, b", "say \"hi\""]);
    for (number, function, data, place, wants) in [
        (
            478,
            "github::issue::edit",
            on(478, json!({ "add_labels": odd, "title": "Sold twice" })),
            "/card/title",
            json!("Sold twice"),
        ),
        (
            478,
            "github::issue::comment",
            on(478, json!({ "body": "Mine" })),
            "/card/comments",
            json!(4),
        ),
        (
            478,
            "github::issue::close",
            on(478, json!({})),
            "/card/state",
            json!("CLOSED"),
        ),
        (
            478,
            "github::issue::reopen",
            on(478, json!({})),
            "/card/state",
            json!("OPEN"),
        ),
        (
            482,
            "github::pr::comment",
            on(482, json!({ "body": "Mine" })),
            "/card/comments",
            json!(3),
        ),
        (
            482,
            "github::pr::edit",
            on(482, json!({ "add_labels": odd, "title": "Wait for it" })),
            "/card/title",
            json!("Wait for it"),
        ),
        (
            482,
            "github::pr::review",
            on(482, json!({ "event": "approve" })),
            "/pull/my_review/approved",
            json!(true),
        ),
        (
            482,
            "github::pr::ready",
            on(482, json!({ "undo": true })),
            "/card/pr/draft",
            json!(true),
        ),
        (
            482,
            "github::pr::ready",
            on(482, json!({ "reviewers": ["leo"] })),
            "/card/pr/draft",
            json!(false),
        ),
        (
            482,
            "github::pr::merge",
            on(
                482,
                json!({ "method": "squash", "auto": true, "head_sha": HEAD }),
            ),
            "/card/pr/auto_merge",
            json!(true),
        ),
        (
            482,
            "github::pr::disable-auto-merge",
            on(482, json!({})),
            "/card/pr/auto_merge",
            json!(false),
        ),
        (
            482,
            "github::run::rerun",
            json!({ "repo": "acme/shop", "run_id": 482001, "failed": true }),
            "/card/pr/checks/failed",
            json!(0),
        ),
    ] {
        let before = day.item(number).await;
        assert_ne!(
            before.pointer(place),
            Some(&wants),
            "{function} has to change {place}"
        );
        day.call(function, data).await;
        let after = day.item(number).await;
        assert_eq!(after.pointer(place), Some(&wants), "{function}");
    }
    for number in [478, 482] {
        let labels = day.item(number).await["card"]["labels"].to_string();
        assert!(
            labels.contains("area: a, b") && labels.contains("say \\\"hi\\\""),
            "{labels}"
        );
    }
    let file = json!({ "repo": "acme/shop", "number": 482, "path": "inventory/src/sync.ts" });
    let viewed =
        async || day.call("github::pr::files", file.clone()).await["files"][0]["viewed"].clone();
    assert_eq!(viewed().await, false);
    let mut mark = file.clone();
    mark["viewed"] = json!(true);
    day.call("github::pr::viewed", mark).await;
    assert_eq!(viewed().await, true);
    // An answer in a thread, and a review taken back.
    let thread = async || {
        day.call(
            "github::pr::files",
            json!({ "repo": "acme/shop", "number": 482, "patches": true }),
        )
        .await["threads"][0]
            .clone()
    };
    let before = thread().await;
    let id = before["comment_id"].as_u64().unwrap();
    let reply = json!({ "repo": "acme/shop", "number": 482, "comment_id": id, "body": "Done" });
    day.call("github::pr::reply", reply).await;
    let said = |t: &Value| t["comments"].as_array().unwrap().len();
    assert_eq!(said(&thread().await), said(&before) + 1);
    let mine = day.item(482).await["pull"]["my_review"]["id"].clone();
    let dismiss =
        json!({ "repo": "acme/shop", "number": 482, "review_id": mine, "message": "Not yet" });
    day.call("github::pr::dismiss-review", dismiss).await;
    assert_eq!(day.item(482).await["pull"]["my_review"], Value::Null);
    // What is new in the list.
    let open = async || {
        let got = day.call("github::repo::overview", json!({ "repo": "acme/shop" }));
        let got = got.await;
        (got["open_prs"].clone(), got["open_issues"].clone())
    };
    let (prs, issues) = open().await;
    let more = |n: &Value| json!(n.as_u64().unwrap() + 1);
    let new = json!({ "repo": "acme/shop", "title": "New", "body": "", "labels": odd });
    day.call("github::issue::create", new).await;
    assert_eq!(open().await, (prs.clone(), more(&issues)));
    let revert = json!({ "repo": "acme/shop", "number": 475 });
    day.call("github::pr::revert", revert).await;
    assert_eq!(open().await, (more(&prs), more(&issues)));
}

/// Their own draft waits for them, and leaves the drafts when they say so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn out_of_draft_and_back_with_who_is_asked() {
    let day = Day::new(json!({})).await;
    day.item(474).await;
    let suggested = json!([["mira", false, true], ["leo", true, false]]);
    day.change(|s| {
        the(s, 474)["author"] = json!("ana");
        the(s, 474)["suggested"] = suggested;
    });
    let waits = async || {
        let got = day.call("github::pending", json!({ "fresh": true })).await;
        let shop = got["repos"].as_array().unwrap().iter();
        let shop = shop.clone().find(|r| r["repo"] == "acme/shop").unwrap();
        let mut items = shop["items"].as_array().unwrap().iter();
        let found = items.find(|i| i["number"] == 474);
        (
            found.map_or(Value::Null, |i| i["waits"]["reason"].clone()),
            got["order"].as_array().unwrap().len(),
        )
    };
    day.call("github::pr::viewed", json!({ "repo": "acme/billing", "number": 212, "path": "invoice/footer.html", "viewed": true })).await;
    let (reason, all) = waits().await;
    assert_eq!(reason, "draft");
    let of = json!({ "repo": "acme/shop", "number": 474 });
    let who = day.call("github::repo::choices", of.clone()).await["suggested"].clone();
    assert_eq!(
        who,
        json!([
            { "who": { "login": "mira", "name": "Mira", "bot": false }, "wrote": false, "reviewed": true },
            { "who": { "login": "leo", "name": "Leo", "bot": false }, "wrote": true, "reviewed": false }
        ])
    );
    let ready = async |more: Value| {
        let mut data = of.clone();
        let more = more.as_object().unwrap().clone();
        data.as_object_mut().unwrap().extend(more);
        day.call("github::pr::ready", data).await
    };
    let item = async || {
        let got = day.item(474).await;
        let to = |p: &str| got.pointer(p).unwrap().clone();
        (
            to("/card/pr/draft"),
            to("/card/pr/waits_for"),
            to("/can/ready"),
        )
    };
    assert_eq!(item().await, (json!(true), json!([]), json!(true)));
    // Out of draft, and somebody who cannot be asked: both are said.
    let half = ready(json!({ "reviewers": ["mira", "nobody"] })).await;
    assert_eq!(
        (&half["draft"], &half["asked"]),
        (&json!(false), &json!([]))
    );
    let why = half["not_asked"]["message"].as_str().unwrap();
    assert!(
        why.contains("only be requested from collaborators"),
        "{why}"
    );
    assert_eq!(item().await.0, false);
    // It is no draft any more, and nothing else of it waits for her.
    assert_eq!(waits().await, (Value::Null, all - 1));
    // The same again asks the ones that are left.
    let again = ready(json!({ "reviewers": ["mira"] })).await;
    assert_eq!(
        again,
        json!({ "draft": false, "unchanged": true, "asked": ["mira"], "not_asked": null })
    );
    assert_eq!(item().await.1[0]["login"], "mira");
    let back = ready(json!({ "undo": true })).await;
    assert_eq!(
        (&back["draft"], &back["unchanged"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(item().await.0, true);
    // Nothing is sent of what cannot be meant.
    let sent = day.runs().len();
    for more in [
        json!({ "reviewers": ["mira"], "undo": true }),
        json!({ "reviewers": ["a b"] }),
        json!({ "reviewers": ["../x"] }),
        json!({ "reviewers": [""] }),
        // GitHub would ask acme's team of that name.
        json!({ "reviewers": ["mira", "norte/web"] }),
    ] {
        let mut data = of.clone();
        let more = more.as_object().unwrap().clone();
        data.as_object_mut().unwrap().extend(more);
        let (code, _) = day.refused("github::pr::ready", data).await;
        assert_eq!(code, "invalid_reviewer");
    }
    assert_eq!(day.runs().len(), sent);
    // One of this organization goes, however it is written.
    let team = ready(json!({ "reviewers": ["ACME/ghosts"] })).await;
    let why = team["not_asked"]["message"].as_str().unwrap();
    assert!(why.contains("not a collaborator of the acme/shop"), "{why}");
    ready(json!({ "undo": true })).await;
    // One that does not leave the draft is one error, and nobody is asked.
    day.change(|s| the(s, 474)["state"] = json!("CLOSED"));
    let mut data = of;
    data["reviewers"] = json!(["leo"]);
    day.refused("github::pr::ready", data).await;
    let runs = day.runs();
    assert!(
        !runs
            .last()
            .unwrap()
            .to_string()
            .contains("requested_reviewers")
    );
}

/// The part of the list that GitHub does not give is said, in each row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_without_its_checks_says_so() {
    let day = Day::new(json!({})).await;
    day.item(482).await;
    let numbers = |got: &Value| got["order"].to_string();
    let of = |got: &Value, number: u64| {
        let repos = got["repos"].as_array().unwrap().iter();
        let mut items = repos.flat_map(|r| r["items"].as_array().unwrap());
        items.find(|i| i["number"] == number).cloned()
    };
    let fresh = json!({ "fresh": true });
    for (part, name) in [("...PullMerge", "merge"), ("...PullChecks", "checks")] {
        day.change(|s| s["fails_on"] = json!(part));
        let got = day.call("github::pending", fresh.clone()).await;
        assert_eq!(got["problems"][0]["code"], "not_answered", "{name}");
        // A review that was asked of her waits either way.
        let review = of(&got, 477).unwrap();
        assert_eq!(review["pr"]["unread"], json!([name]));
        assert!(review["pr"]["head_sha"].as_str().unwrap().len() > 6);
        assert_eq!(review["pr"]["ready"], false);
        // Approved and with a failed check: neither is known to be so.
        let approved = of(&got, 482).map(|c| c["waits"]["reason"].clone());
        assert_ne!(approved, Some(json!("ready")));
    }
    day.change(|s| s["fails_on"] = Value::Null);
    let whole = day.call("github::pending", fresh.clone()).await;
    assert_eq!(whole["problems"], json!([]));
    assert_eq!(of(&whole, 477).unwrap()["pr"]["unread"], json!([]));
    // With a whole one from before, that is the better answer.
    day.change(|s| s["fails_on"] = json!("...PullChecks"));
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let late = day.call("github::pending", fresh).await;
    assert_eq!(late["late"]["code"], "github_error");
    assert_eq!(numbers(&late), numbers(&whole));
}

/// A newest commit without checks, and the one before it that had some.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_no_checks_the_last_run_is_an_older_commits() {
    let day = Day::new(json!({})).await;
    let before = day.item(482).await;
    assert_eq!(before["pull"]["last_run"], Value::Null);
    day.change(|s| {
        let item = the(s, 482);
        item["before"] = json!({ "a7733e1": item["checks"] });
        item["checks"] = json!([]);
        item["conflicts"] = json!(true);
    });
    day.call(
        "github::issue::comment",
        json!({ "repo": "acme/shop", "number": 478, "body": "x" }),
    )
    .await;
    let got = day.item(482).await;
    let run = &got["pull"]["last_run"];
    assert_eq!(
        (&run["commit"]["sha"], &run["behind"]),
        (&json!("a7733e1"), &json!(1))
    );
    assert_eq!(run["checks"], before["pull"]["checks"]);
    assert_eq!(got["pull"]["checks"], json!([]));
    // None of them had any.
    day.change(|s| the(s, 482)["before"] = json!({}));
    day.call(
        "github::issue::comment",
        json!({ "repo": "acme/shop", "number": 478, "body": "y" }),
    )
    .await;
    assert_eq!(day.item(482).await["pull"]["last_run"], Value::Null);
}

/// `gh auth switch` changes who asks without a word to the worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_belongs_to_the_account_it_was_read_with() {
    let day = Day::new(json!({ "token": "" })).await;
    let active = day.folder.path().join("active-login");
    let other = day.folder.path().join("leo.json");
    std::fs::write(&active, day.state().to_str().unwrap()).unwrap();
    std::fs::write(&other, json!({ "now": now() }).to_string()).unwrap();
    let ana = day.call("github::pending", json!({})).await;
    assert_eq!(ana["viewer"]["login"], "ana");
    std::fs::write(&active, other.to_str().unwrap()).unwrap();
    // The first answer makes the state; then it is leo's.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    day.call(
        "github::item",
        json!({ "repo": "acme/shop", "number": 482 }),
    )
    .await;
    let mut state = read(&other);
    state["login"] = json!("leo");
    state["fails"] = json!("error connecting to api.github.com");
    std::fs::write(&other, state.to_string()).unwrap();
    // GitHub does not answer: what stands in is never another person's list.
    let (code, _) = day.refused("github::pending", json!({})).await;
    assert_eq!(code, "offline");
    state["fails"] = Value::Null;
    std::fs::write(&other, state.to_string()).unwrap();
    let leo = day.call("github::pending", json!({})).await;
    assert_eq!(leo["viewer"]["login"], "leo");
}

/// The switch comes between the look at whose token it is and the read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_read_during_a_switch_is_not_kept_for_the_one_before() {
    let day = Day::new(json!({ "token": "" })).await;
    let (ana, leo) = (day.state(), day.folder.path().join("leo.json"));
    let active = day.folder.path().join("active-login");
    std::fs::write(&active, ana.to_str().unwrap()).unwrap();
    day.call("github::pending", json!({})).await;
    let mut state = read(&ana);
    state["login"] = json!("leo");
    std::fs::write(&leo, state.to_string()).unwrap();
    let switch = day.folder.path().join("switch-login");
    std::fs::write(&switch, leo.to_str().unwrap()).unwrap();
    assert_eq!(day.item(482).await["viewer"]["login"], "leo");
    assert!(!switch.exists(), "gh was asked as ana, and read as leo");
    // Ana is back before what was read grows old.
    std::fs::write(&active, ana.to_str().unwrap()).unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert_eq!(day.item(482).await["viewer"]["login"], "ana");
}

/// A day of nobody's yet, for gh signed in as ana and as leo: their states, and
/// how gh becomes leo's (or nobody's, with "") once a run with `been` was there
/// and before one with `now`.
async fn two_accounts(ana: Value, leo: Value) -> (Day, [PathBuf; 2]) {
    let day = Day::new(json!({ "token": "" })).await;
    let files = [day.state(), day.folder.path().join("leo.json")];
    for (file, state) in files.iter().zip([ana, leo]) {
        std::fs::write(file, state.to_string()).unwrap();
    }
    let active = day.folder.path().join("active-login");
    std::fs::write(active, files[0].to_str().unwrap()).unwrap();
    (day, files)
}
fn switch(day: &Day, been: &str, now: &str, to: &str) {
    let words = format!("{been}\n{now}\n{to}");
    std::fs::write(day.folder.path().join("switch-then"), words).unwrap();
}

/// GitHub leaves the checks out for ana, who has no whole list of before. Then
/// gh is leo's, or nobody's, and that one is given nothing at all: what came of
/// hers is no answer for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_without_its_checks_is_only_for_who_it_was_read_for() {
    let part = json!({ "now": now(), "fails_on": "...PullChecks" });
    let down = json!({ "now": now(), "fails": "error connecting to api.github.com" });
    for (to, wants) in [("leo", "offline"), ("", "not_signed_in")] {
        let (day, [_, leo]) = two_accounts(part.clone(), down.clone()).await;
        let to = if to.is_empty() {
            ""
        } else {
            leo.to_str().unwrap()
        };
        switch(&day, "api graphql", "auth token", to);
        let (code, words) = day.refused("github::pending", json!({})).await;
        assert_eq!(code, wants, "{words}");
        let switched = !day.folder.path().join("switch-then").exists();
        assert!(switched, "her list was read before that");
    }
    // Leo is given his own, without its checks too.
    let mut his = part.clone();
    his["login"] = json!("leo");
    let (day, [_, leo]) = two_accounts(part, his).await;
    switch(&day, "api graphql", "auth token", leo.to_str().unwrap());
    let his = day.call("github::pending", json!({})).await;
    assert_eq!(his["problems"][0]["code"], "not_answered");
    assert_eq!(his["viewer"]["login"], "leo");
}

/// Out of draft and who is asked are two writes, and of one person.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_takes_it_out_of_draft_is_who_asks() {
    let ready = json!({ "repo": "acme/shop", "number": 474, "reviewers": ["mira"] });
    let whole = json!({ "now": now() });
    let asked = |file: &Path| {
        let runs = read(file)["calls"].as_array().cloned().unwrap_or_default();
        let asks = |run: &&Value| run.to_string().contains("requested_reviewers");
        runs.iter().filter(asks).count()
    };
    // Somebody else signs in between the two: nobody is asked, and it says so.
    let (day, [ana, leo]) = two_accounts(whole.clone(), whole.clone()).await;
    day.item(474).await;
    switch(&day, "pr ready", "auth token", leo.to_str().unwrap());
    let half = day.call("github::pr::ready", ready.clone()).await;
    assert_eq!(
        (&half["draft"], &half["asked"], &half["not_asked"]["code"]),
        (&json!(false), &json!([]), &json!("account_changed"))
    );
    assert_eq!((asked(&ana), asked(&leo)), (0, 0));
    // Or when all but the asking itself was done: it is still hers.
    let (day, [ana, leo]) = two_accounts(whole.clone(), whole.clone()).await;
    day.item(474).await;
    switch(
        &day,
        "pr ready",
        "requested_reviewers",
        leo.to_str().unwrap(),
    );
    let both = day.call("github::pr::ready", ready).await;
    assert_eq!(
        (&both["draft"], &both["asked"], &both["not_asked"]),
        (&json!(false), &json!(["mira"]), &Value::Null)
    );
    assert_eq!((asked(&ana), asked(&leo)), (1, 0));
}

/// From nothing to a pull request's branch without a checkout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_branch_and_its_commits_need_no_checkout() {
    let day = Day::new(json!({})).await;
    let new = |more: Value| on_shop(json!({ "branch": "fix/cart" }), more);
    let made = day.call("github::branch::create", new(json!({}))).await;
    let start = "1".repeat(40);
    assert_eq!(made, json!({ "head_sha": start }));
    let (code, words) = day.refused("github::branch::create", new(json!({}))).await;
    assert_eq!(code, "branch_exists", "{words}");
    // From another branch, from a commit, and from what is not there.
    for (branch, from) in [("two", "fix/cart"), ("three", start.as_str())] {
        let made = day
            .call(
                "github::branch::create",
                new(json!({ "branch": branch, "from": from })),
            )
            .await;
        assert_eq!(made["head_sha"], json!(start));
    }
    for from in ["no/such", &"2".repeat(40)] {
        let from = new(json!({ "branch": "four", "from": from }));
        let (code, words) = day.refused("github::branch::create", from).await;
        assert_eq!(code, "not_found", "{words}");
    }

    let commit = |head: &str, more: Value| {
        let call = json!({
            "branch": "fix/cart", "head_sha": head, "message": "Fix the cart\n\nIt was empty.",
            "files": [{ "path": "cart.ts", "content": "ok\n" }], "delete": ["old.ts"]
        });
        on_shop(call, more)
    };
    let first = day
        .call("github::commit::create", commit(&start, json!({})))
        .await;
    let head = first["head_sha"].as_str().unwrap().to_string();
    assert!(first["url"].as_str().unwrap().ends_with(&head), "{first}");
    // The next one builds on it, and not on what was there before.
    day.call("github::commit::create", commit(&head, json!({})))
        .await;
    let (code, words) = day
        .refused("github::commit::create", commit(&head, json!({})))
        .await;
    assert_eq!(code, "head_moved", "{words}");

    let kept = read(&day.state())["commits"].clone();
    assert_eq!(kept.as_array().unwrap().len(), 2);
    assert_eq!(
        (&kept[0]["message"], &kept[0]["fileChanges"]),
        (
            &json!({ "headline": "Fix the cart", "body": "It was empty." }),
            &json!({
                "additions": [{ "path": "cart.ts", "contents": "b2sK" }],
                "deletions": [{ "path": "old.ts" }]
            })
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_never_goes_where_it_was_not_meant_to() {
    let day = Day::new(json!({})).await;
    let start = "1".repeat(40);
    let commit = |more: Value| {
        let call = json!({
            "branch": "fix/cart", "head_sha": start, "message": "m",
            "files": [{ "path": "a", "content": "" }]
        });
        on_shop(call, more)
    };
    day.call(
        "github::branch::create",
        on_shop(json!({ "branch": "fix/cart" }), json!({})),
    )
    .await;
    for (more, wants) in [
        (json!({ "branch": "main" }), "default_branch"),
        (json!({ "branch": "no/such" }), "not_found"),
        // Never read as main, by GitHub either.
        (json!({ "branch": "refs/heads/main" }), "not_found"),
        (json!({ "branch": "Main" }), "not_found"),
        (json!({ "head_sha": "2".repeat(40) }), "head_moved"),
        (json!({ "head_sha": "1111111" }), "invalid_commit"),
        (json!({ "files": [] }), "no_changes"),
    ] {
        let (code, words) = day.refused("github::commit::create", commit(more)).await;
        assert_eq!(code, wants, "{words}");
    }
    // GitHub does not say which branch is the default one.
    day.change(|s| s["headless"] = json!(true));
    let (code, words) = day
        .refused("github::commit::create", commit(json!({})))
        .await;
    assert_eq!(code, "default_branch", "{words}");
    assert!(words.contains("did not say"), "{words}");
    day.change(|s| s["headless"] = json!(false));
    // Somebody pushes after the look and before the write: GitHub sees it.
    day.change(|s| s["pushes"] = json!({ "fix/cart": "3".repeat(40) }));
    let (code, words) = day
        .refused("github::commit::create", commit(json!({})))
        .await;
    assert_eq!(code, "head_moved", "{words}");
    let state = read(&day.state());
    assert_eq!(state["commits"], Value::Null);
    assert_eq!(state["branches"]["shop"]["fix/cart"], "3".repeat(40));
}

/// At the look and at the write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_github_keeps_back_is_said_as_what_it_is() {
    let day = Day::new(json!({})).await;
    let new = |branch: &str| on_shop(json!({ "branch": branch }), json!({}));
    let made = day.call("github::branch::create", new("fix/cart")).await;
    let commit = json!({ "branch": "fix/cart", "head_sha": made["head_sha"], "message": "m", "delete": ["a"] });
    let commit = on_shop(commit, json!({}));
    for (kind, said, wants) in [
        (
            "FORBIDDEN",
            "Resource protected by organization SAML enforcement.",
            "saml",
        ),
        (
            "INSUFFICIENT_SCOPES",
            "Your token needs the workflow scope",
            "missing_scope",
        ),
        (
            "FORBIDDEN",
            "Resource not accessible by personal access token",
            "forbidden",
        ),
    ] {
        for (field, function, call) in [
            ("repository", "github::branch::create", new("two")),
            ("repository", "github::commit::create", commit.clone()),
            ("createRef", "github::branch::create", new("two")),
            (
                "createCommitOnBranch",
                "github::commit::create",
                commit.clone(),
            ),
        ] {
            day.change(|s| s["withheld"] = json!({ field: [kind, said] }));
            let (code, words) = day.refused(function, call).await;
            assert_eq!((code.as_str(), words.as_str()), (wants, said), "{field}");
        }
    }
    let state = read(&day.state());
    assert_eq!(state["commits"], Value::Null);
    assert_eq!(state["branches"]["shop"]["two"], Value::Null);
}

/// What was kept of a pull request is read again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_shows_in_the_pull_request_of_its_branch() {
    let day = Day::new(json!({})).await;
    let before = day.item(482).await["card"]["pr"]["head_sha"].clone();
    assert_eq!(before, HEAD);
    let branch = the(&mut read(&day.state()), 482)["head"].clone();
    let commit =
        json!({ "branch": branch, "head_sha": HEAD, "message": "m", "delete": ["old.ts"] });
    let made = day
        .call("github::commit::create", on_shop(commit, json!({})))
        .await;
    assert_eq!(
        day.item(482).await["card"]["pr"]["head_sha"],
        made["head_sha"]
    );
}

/// A call about acme/shop, with `more` over it.
fn on_shop(mut call: Value, more: Value) -> Value {
    let own = call.as_object_mut().unwrap();
    own.insert("repo".into(), json!("acme/shop"));
    own.extend(more.as_object().unwrap().clone());
    call
}
