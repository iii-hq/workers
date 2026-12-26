//! What the worker's functions do to each other: the real `github` binary
//! over a fake `gh` that refuses what GitHub refuses, called as anybody on the
//! bus calls it.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, Worker, worker};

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
        Self::with(config, &[]).await
    }

    async fn with(config: Value, env: &[(&str, &str)]) -> Self {
        let engine = Engine::start().await;
        let folder = tempfile::tempdir().unwrap();
        let worker = worker(&engine, folder.path(), config, env);
        if !env.is_empty() {
            // The lists of the repository rules are the configuration worker's.
            *engine.configuration.lock().unwrap() = Some(read(&folder.path().join("config.yaml")));
        }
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

    async fn refused_as(&self, wants: &str, function: &str, data: Value) {
        let (code, words) = self.refused(function, data).await;
        assert_eq!(code, wants, "{words}");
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
        "__typename": "PullRequestCommit", "createdAt": "2026-12-18T17:25:00Z",
        "commit": { "oid": format!("eeeeeee{}", "0".repeat(33)), "abbreviatedOid": "eeeeeee", "messageHeadline": "One more thing",
            "committedDate": "2026-12-18T17:25:00Z", "author": { "name": "acme-agent", "user": "acme-agent" } }
    }));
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
                "createdAt": "2026-12-18T17:07:00Z", "isMinimized": false, "minimizedReason": null })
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
        *s = json!({ "now": "2026-12-18T17:26:00Z", "labels": { "area: a, b": ["ededed", ""], "say \"hi\"": ["ededed", ""] } });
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
            on(482, json!({ "method": "squash", "auto": true })),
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
    let team = ready(json!({ "reviewers": ["ACME/web"] })).await;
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
    std::fs::write(&other, r#"{"now":"2026-12-18T17:26:00Z"}"#).unwrap();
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

const NOW: &str = "2026-12-18T17:26:00Z";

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
    let part = json!({ "now": NOW, "fails_on": "...PullChecks" });
    let down = json!({ "now": NOW, "fails": "error connecting to api.github.com" });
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
    let whole = json!({ "now": NOW });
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

const RULES: [(&str, &str); 1] = [("GITHUB_REPOSITORY_RULES", "true")];

fn pull(repo: &str) -> Value {
    json!({ "repo": repo, "title": "Fix it", "body": "It was broken.", "head": "fix/it" })
}

fn opened(state: &Value) -> usize {
    let items = state["items"].as_array().unwrap();
    items.iter().filter(|i| i["title"] == "Fix it").count()
}

/// What an approval policy, which sees only a function's name, rests on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pull_request_goes_where_the_repository_rules_let_it() {
    let rules = json!({ "ask": ["acme/billing"], "refuse": ["Acme/Mailer"] });
    let day = Day::with(json!({ "repository_rules": rules }), &RULES).await;
    let (create, any) = ("github::pr::create", "github::pr::create-any");
    day.call("github::pending", json!({})).await;
    day.change(|s| {
        s["moved"] = json!({ "old-billing": "billing", "old-shop": "shop", "post": "mailer" })
    });

    // On no list: it opens. A maintainer may be named.
    let mut named = pull("acme/shop");
    named["body"] = json!("@mira, could you look?");
    named["repo"] = json!("ACME/old-shop");
    let made = day.call(create, named).await;
    assert!(made["output"].as_str().unwrap().contains("acme/shop/pull/"));
    assert_eq!(opened(&read(&day.state())), 1);
    // Under GitHub's own name, and nobody else may push to the branch.
    let ran = day.runs().pop().unwrap().to_string();
    assert!(ran.contains(r#""-R","acme/shop""#), "{ran}");
    assert!(ran.contains("--no-maintainer-edit"), "{ran}");

    // However the name is written, and whatever it was before.
    for repo in ["acme/billing", "ACME/Billing", "acme/old-billing"] {
        let (code, words) = day.refused(create, pull(repo)).await;
        assert_eq!(code, "ask_first", "{words}");
        assert!(words.contains(any), "{words}");
    }
    for (function, repo) in [
        (create, "acme/mailer"),
        (create, "acme/Post"),
        (any, "ACME/MAILER"),
        (any, "acme/post"),
    ] {
        let (code, words) = day.refused(function, pull(repo)).await;
        assert_eq!(code, "takes_none", "{words}");
    }
    // Nobody can tell which one that is.
    let (code, words) = day.refused(create, pull("acme/gone")).await;
    assert_eq!(code, "ask_first", "{words}");
    assert_eq!(opened(&read(&day.state())), 1);

    // GitHub says nothing of an entry: refused is refused, by its name.
    // What isn't may be that one.
    day.change(|s| s["withheld_parts"] = json!(["r1"]));
    for function in [create, any] {
        day.refused_as("rules_unreadable", function, pull("acme/shop"))
            .await;
        day.refused_as("takes_none", function, pull("acme/mailer"))
            .await;
    }
    // And of the repository itself.
    day.change(|s| s["withheld_parts"] = json!(["r0"]));
    day.refused_as("ask_first", create, pull("acme/shop")).await;
    for function in [create, any] {
        day.refused_as("takes_none", function, pull("Acme/mailer"))
            .await;
    }
    // Half an answer for a reason that is not about the part: none.
    day.change(|s| s["withheld_as"] = json!("RATE_LIMITED"));
    for function in [create, any] {
        day.refused_as("rate_limited", function, pull("acme/shop"))
            .await;
    }
    day.change(|s| s["withheld_parts"] = json!([]));
    assert_eq!(opened(&read(&day.state())), 1);

    // Once a person said yes, and to the name they read.
    let (code, words) = day.refused(any, pull("acme/old-billing")).await;
    assert_eq!(code, "moved", "{words}");
    assert!(words.contains("acme/billing"), "{words}");
    let mut long = pull("acme/billing");
    long["head"] = json!("h".repeat(250));
    let (code, words) = day.refused(any, long).await;
    assert_eq!(code, "too_long", "{words}");
    day.call(any, pull("Acme/Billing")).await;
    assert_eq!(opened(&read(&day.state())), 2);
    let ran = day.runs().pop().unwrap().to_string();
    assert!(ran.contains("--no-maintainer-edit"), "{ran}");

    // GitHub answers nothing: neither opens one.
    day.change(|s| s["fails"] = json!("error connecting to api.github.com"));
    for function in [create, any] {
        let (code, words) = day.refused(function, pull("acme/shop")).await;
        assert_eq!(code, "offline", "{words}");
    }
    day.change(|s| s["fails"] = Value::Null);
    assert_eq!(opened(&read(&day.state())), 2);
    let info = day.call("github::info", json!({})).await;
    assert_eq!(info["repository_rules"], true);
}

/// A mistake in the lists asks more often, never less.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_whole_rules_a_person_is_asked_everywhere() {
    for config in [
        json!({}),
        json!({ "repository_rules": { "ask": [] } }),
        json!({ "repository_rules": { "refuse": ["acme/mailer"] } }),
        json!({ "repository_rules": { "ask": ["acme/gone"], "refuse": [] } }),
        json!({ "repository_rules": { "ask": ["billing"], "refuse": [] } }),
    ] {
        let day = Day::with(config.clone(), &RULES).await;
        let (code, words) = day.refused("github::pr::create", pull("acme/shop")).await;
        assert_eq!(code, "ask_first", "{config}: {words}");
        assert_eq!(opened(&read(&day.state())), 0);
        day.call("github::pr::create-any", pull("acme/shop")).await;
        assert_eq!(opened(&read(&day.state())), 1);
    }
    let empty = json!({ "repository_rules": { "ask": [], "refuse": [] } });
    let day = Day::with(empty, &RULES).await;
    day.call("github::pr::create", pull("acme/shop")).await;
}

/// It may be the very project that takes nothing, and a yes would open it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn while_an_entry_of_refuse_is_not_known_nothing_is_opened() {
    let none = json!([]);
    for (entry, ask, says) in [
        ("nobody/*", &none, "no nobody/*"),
        ("acme/gone", &none, "no acme/gone"),
        ("billing", &none, "\"billing\" in repository_rules.refuse"),
        // The other list is missing too.
        ("acme/mailr", &Value::Null, "no acme/mailr"),
    ] {
        let rules = json!({ "repository_rules": { "ask": ask, "refuse": [entry] } });
        let day = Day::with(rules, &RULES).await;
        for id in ["github::pr::create", "github::pr::create-any"] {
            let (code, words) = day.refused(id, pull("acme/shop")).await;
            assert_eq!(code, "rules_unreadable", "{id} {entry}: {words}");
            assert!(words.contains(says), "{id} {entry}: {words}");
        }
        assert_eq!(opened(&read(&day.state())), 0, "{entry}");
    }
}

/// What the lists say now counts, whoever tells the worker or not: a change, a
/// list written wrong, and a configuration worker that is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_lists_are_read_for_every_call() {
    let rules = json!({ "ask": [], "refuse": [] });
    let day = Day::with(json!({ "repository_rules": rules }), &RULES).await;
    let (create, any) = ("github::pr::create", "github::pr::create-any");
    let whole = read(&day.folder.path().join("config.yaml"));
    let with = |ask: Value| {
        let mut config = whole.clone();
        config["repository_rules"]["ask"] = ask;
        *day.engine.configuration.lock().unwrap() = Some(config);
    };
    day.call(create, pull("acme/shop")).await;
    with(json!(["acme/shop"]));
    day.refused_as("ask_first", create, pull("acme/shop")).await;
    day.call(create, pull("acme/docs")).await;
    // Written wrong: also what was open before asks.
    for ask in [json!("acme/shop"), json!([7]), json!({ "acme/shop": true })] {
        with(ask);
        day.refused_as("ask_first", create, pull("acme/docs")).await;
        day.refused_as("rules_unreadable", any, pull("acme/docs"))
            .await;
        // What else the worker was told still holds.
        day.item(482).await;
    }
    with(json!([]));
    day.call(create, pull("acme/docs")).await;
    // Nothing stored: no list, as before the first one.
    *day.engine.configuration.lock().unwrap() = Some(Value::Null);
    day.refused_as("ask_first", create, pull("acme/docs")).await;
    day.call(any, pull("acme/docs")).await;
    *day.engine.configuration.lock().unwrap() = None;
    day.refused_as("ask_first", create, pull("acme/docs")).await;
    day.refused_as("rules_unreadable", any, pull("acme/docs"))
        .await;
}

/// The lists are of the host gh itself uses, so another one need not know their
/// entries; `refuse` holds everywhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_a_host_of_its_own_a_person_is_asked() {
    let config = json!({
        "allowed_hosts": ["ghe.example.com"],
        "repository_rules": { "ask": [], "refuse": ["acme/mailer", "nobody/*"] },
    });
    let day = Day::with(config, &RULES).await;
    let there = |name: &str| pull(&format!("ghe.example.com/acme/{name}"));
    let (create, any) = ("github::pr::create", "github::pr::create-any");
    let (code, words) = day.refused(create, there("shop")).await;
    assert_eq!(code, "ask_first", "{words}");
    for function in [create, any] {
        let (code, words) = day.refused(function, there("mailer")).await;
        assert_eq!(code, "takes_none", "{words}");
    }
    day.call(any, there("shop")).await;
    let ran = day.runs().pop().unwrap().to_string();
    assert!(ran.contains(r#""-R","ghe.example.com/acme/shop""#), "{ran}");
    // The person has to read the name it has now, there too.
    day.change(|s| s["moved"] = json!({ "old-shop": "shop" }));
    let (code, words) = day.refused(any, there("old-shop")).await;
    assert_eq!(code, "moved", "{words}");
    assert!(words.contains("ghe.example.com/acme/shop"), "{words}");

    // Written as a call names it, which no list can: it may well mean this one.
    let config = json!({
        "allowed_hosts": ["ghe.example.com"],
        "repository_rules": { "ask": [], "refuse": ["ghe.example.com/acme/mailer"] },
    });
    let day = Day::with(config, &RULES).await;
    for function in [create, any] {
        day.refused_as("rules_unreadable", function, there("mailer"))
            .await;
    }
}

/// The lists alone do nothing, and there is no second function.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_flag_nothing_changes() {
    let rules = json!({ "ask": ["acme/shop"], "refuse": ["acme/*"] });
    let day = Day::new(json!({ "repository_rules": rules })).await;
    day.call("github::pr::create", pull("acme/shop")).await;
    let runs = day.runs();
    assert!(!runs.iter().any(|run| run[1] == "graphql"), "{runs:?}");
    assert!(!json!(runs).to_string().contains("maintainer"), "{runs:?}");
    let info = day.call("github::info", json!({})).await;
    assert_eq!(info["repository_rules"], false);
    assert!(!day.engine.has("github::pr::create-any"));
}

/// approval-gate takes a describer only when it is marked read_only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_function_to_ask_about_has_a_line_for_the_person() {
    let day = Day::with(json!({}), &RULES).await;
    let call = json!({ "arguments": pull("acme/billing") });
    let said = day.call("github::pr::create-any::describe", call).await;
    assert_eq!(
        said["summary"],
        r#"GitHub: open a pull request in "acme/billing" into its default branch from "fix/it": "Fix it", "It was broken.""#
    );
    let describer = "github::pr::create-any::describe";
    let asks = day.engine.metadata_of("github::pr::create-any");
    assert_eq!(asks["approval_describe"], describer);
    assert_eq!(day.engine.metadata_of(describer)["read_only"], true);
    let open = day.engine.metadata_of("github::pr::create");
    assert_eq!(open["approval_describe"], Value::Null);
}
