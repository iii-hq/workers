//! The files of a pull request and one file of it, against
//! `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::can_tests::{day, item, opened};
use super::changes::{ChangesResponse, changes};
use super::format::ProblemCode;
use super::read_tests::PULL;
use super::tests::{later, reset, spent};
use super::whole_file::whole_file;
use crate::reads::code::{FileKind, FileResponse};
use crate::reads::demo::{Day, asked};
use crate::reads::files::PATCH_BYTES;

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";
const SYNC: &str = "inventory/src/sync.ts";

fn of(more: Value) -> Value {
    let mut request = json!({ "id": PULL });
    let more = more.as_object().unwrap().clone();
    request.as_object_mut().unwrap().extend(more);
    request
}

async fn files(day: &Day, more: Value) -> Result<ChangesResponse, Error> {
    changes(&day.cfg, &asked(of(more))).await
}

async fn file(day: &Day, more: Value) -> Result<FileResponse, Error> {
    whole_file(&day.cfg, &asked(of(more))).await
}

pub(super) fn code<T: std::fmt::Debug>(refused: Result<T, Error>) -> String {
    match refused.unwrap_err() {
        Error::Remote { code, .. } => code,
        other => panic!("{other}"),
    }
}

fn rows(from: usize, to: usize) -> Vec<Value> {
    (from..to)
        .map(|n| {
            json!([
                format!("f{n}.ts"),
                "modified",
                format!("@@ -1 +1 @@\n-a\n+{n}")
            ])
        })
        .collect()
}

#[tokio::test]
async fn the_files_have_marks_and_threads_and_no_patches() {
    let day = day(|state| item(state, 482)["viewed"] = json!([SYNC])).await;
    let (_, before) = spent(&day);
    let got = files(&day, json!({ "head_sha": HEAD })).await.unwrap();
    assert_eq!(spent(&day).1, before + 1);
    assert_eq!(
        (got.head_sha.as_str(), got.total),
        (HEAD, Some(got.files.len() as u64))
    );
    assert!(got.next.is_none() && got.problems.is_empty() && got.late.is_none());
    // It goes into `on`, where a thread has it too.
    let on = got.threads[0].on.as_ref().unwrap();
    assert!(got.version.is_some() && got.version == on.version);
    assert!(
        got.files
            .iter()
            .all(|f| f.patch.is_none() && f.no_patch.is_none())
    );
    let sync = got.files.iter().find(|f| f.path == SYNC).unwrap();
    assert_eq!((sync.viewed, sync.open_threads), (Some(true), Some(0)));
    let can = serde_json::to_value(&sync.can).unwrap();
    assert_eq!(
        can,
        json!([{
            "action": "view_file", "function_id": "github::pr::viewed", "asks": false,
            "input": { "repo": "acme/shop", "number": 482, "path": SYNC },
            "needs": [{ "field": "viewed", "name": "Viewed", "required": true, "of": "boolean" }]
        }])
    );
    let there = format!("https://github.com/acme/shop/blob/{HEAD}/{SYNC}");
    assert_eq!(sync.url.as_ref(), Some(&there));
    // A thread is the one that the item has, with what can be done with it.
    let item = opened(&day, PULL).await;
    let threads: Vec<_> = item.talk.iter().filter(|t| t.on.is_some()).collect();
    assert_eq!(got.threads.iter().collect::<Vec<_>>(), threads);
    assert!(got.threads[0].can.is_some());

    // Another window asks: one read. A page asks again after five minutes.
    let (_, before) = spent(&day);
    let got = files(&day, json!({ "patches": true })).await.unwrap();
    assert!(got.files.iter().all(|f| f.patch.is_some()));
    let got = files(&day, json!({ "path": SYNC })).await.unwrap();
    assert_eq!((got.files.len(), got.threads.len()), (1, 1));
    assert_eq!(spent(&day).1, before);
    assert!((240_000..=300_000).contains(&got.refresh_after_ms));

    let issue = json!({ "id": "issue:github.com/acme/shop#478" });
    assert_eq!(code(files(&day, issue).await), "invalid");
    assert_eq!(code(files(&day, json!({ "path": "x" })).await), "invalid");
    let short = json!({ "head_sha": "9f2c1ab" });
    assert_eq!(code(files(&day, short).await), "invalid");
}

#[tokio::test]
async fn a_long_list_comes_in_parts_and_a_file_is_found_in_any() {
    let day = day(|state| {
        let item = item(state, 482);
        let files = item["files"].as_array_mut().unwrap();
        files.extend(rows(0, 420));
        // On a file that is no longer changed.
        item["threads"][0]["path"] = json!("gone.ts");
    })
    .await;
    let first = files(&day, json!({})).await.unwrap();
    let after = first.next.clone().unwrap();
    assert_eq!((first.files.len(), first.threads.len()), (300, 1));
    let second = files(&day, json!({ "after": after })).await.unwrap();
    assert!(second.next.is_none() && second.threads.is_empty());
    let all = first.files.len() + second.files.len();
    assert_eq!(Some(all as u64), first.total);
    // Wherever it is, a page names only the file.
    let (_, before) = spent(&day);
    let one = files(&day, json!({ "path": "f410.ts" })).await.unwrap();
    assert_eq!((one.files.len(), one.next), (1, None));
    assert!(one.files[0].patch.as_ref().unwrap().ends_with("+410"));
    assert_eq!(spent(&day).1, before, "both parts were read");
    assert_eq!(code(files(&day, json!({ "after": "x" })).await), "invalid");

    // It goes into another branch, and then somebody pushes.
    later(Duration::from_secs(70)).await;
    day.change(|state| item(state, 482)["base"] = json!("release"));
    let again = files(&day, json!({ "after": after })).await;
    assert_eq!(code(again), "base_moved");
    day.change(|state| item(state, 482)["sha"] = json!("eeeeeee"));
    later(Duration::from_secs(70)).await;
    for old in [json!({ "after": after }), json!({ "head_sha": HEAD })] {
        assert_eq!(code(files(&day, old).await), "head_moved");
    }
}

/// The page read the item just now, and the files are from a moment before.
#[tokio::test]
async fn a_newer_commit_than_the_kept_one_is_read_and_not_refused() {
    let day = Day::new().await;
    files(&day, json!({ "head_sha": HEAD })).await.unwrap();
    day.change(|state| item(state, 482)["sha"] = json!("eeeeeee"));
    later(Duration::from_secs(5)).await;
    let newest = format!("eeeeeee{}", "0".repeat(33));
    let got = files(&day, json!({ "head_sha": newest })).await.unwrap();
    assert_eq!(got.head_sha, newest);
}

#[tokio::test]
async fn one_commit_has_neither_marks_nor_threads() {
    let day = day(|state| {
        let row = |n: usize| json!({ "filename": format!("f{n}"), "status": "added", "additions": 1, "deletions": 0, "patch": format!("+{n}") });
        let rows: Vec<Value> = (0..130).map(row).collect();
        state["diffs"][HEAD] = json!({ "message": "All of it", "files": rows });
    })
    .await;
    let of = |more: Value| {
        let mut ask = json!({ "commit": HEAD });
        ask.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        ask
    };
    let first = files(&day, of(json!({}))).await.unwrap();
    assert_eq!((first.files.len(), first.total), (100, None));
    let row = serde_json::to_value(&first.files[0]).unwrap();
    assert_eq!(
        row,
        json!({ "path": "f0", "status": "added", "additions": 1, "deletions": 0 })
    );
    assert!(first.threads.is_empty());
    let next = json!({ "after": first.next.unwrap(), "patches": true });
    let second = files(&day, of(next.clone())).await.unwrap();
    assert_eq!((second.files.len(), second.total), (30, Some(130)));
    assert_eq!(second.files[29].patch.as_deref(), Some("+129"));
    assert_eq!(second.next, None);
    let one = files(&day, of(json!({ "path": "f120" }))).await.unwrap();
    assert_eq!(one.files[0].patch.as_deref(), Some("+120"));
    assert_eq!(
        code(files(&day, of(json!({ "path": "x" }))).await),
        "invalid"
    );
    // The rest of another list.
    let mut other = of(next);
    other["commit"] = json!("a".repeat(40));
    assert_eq!(code(files(&day, other).await), "invalid");
}

#[tokio::test]
async fn a_patch_that_does_not_fit_is_asked_for_alone() {
    let day = day(|state| {
        let long = "x".repeat(PATCH_BYTES);
        let files = item(state, 482)["files"].as_array_mut().unwrap();
        files.push(json!(["long.ts", "modified", long]));
    })
    .await;
    let got = files(&day, json!({ "patches": true })).await.unwrap();
    let last = got.files.last().unwrap();
    assert_eq!(
        (last.patch.as_ref(), last.no_patch.as_deref()),
        (None, Some("too_big"))
    );
    let one = files(&day, json!({ "path": "long.ts" })).await.unwrap();
    assert!(one.files[0].patch.is_some());
}

#[tokio::test]
async fn the_last_tenth_opens_the_files_and_refreshes_none() {
    let day = Day::new().await;
    files(&day, json!({})).await.unwrap();
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 90, "resetAt": reset });
    });
    // Opening the item says what is left.
    opened(&day, PULL).await;
    later(Duration::from_secs(5 * 60)).await;
    let got = files(&day, json!({})).await.unwrap();
    let late = got.late.unwrap();
    assert_eq!(late.problem.code, ProblemCode::RateLimited);
    assert!(!got.files.is_empty());
    // A person wants it now.
    let got = files(&day, json!({ "fresh": true })).await.unwrap();
    assert!(got.late.is_none());
}

#[tokio::test]
async fn a_file_is_read_before_and_after_the_change() {
    let day = day(|state| {
        state["code"]["shop"] = json!({ SYNC: "new\n", "renamed.ts": "now\n", "f410.ts": "b\n" });
        state["left"]["shop"] =
            json!({ SYNC: "old\n", "before.ts": "then\n", "f410.ts": "a\n", "removed.ts": "x\n", "from.ts": "right\n", "swapped.ts": "other\n" });
        let item = item(state, 482);
        item["was"] = json!({ "renamed.ts": "before.ts", "late.ts": "before.ts", "swapped.ts": "from.ts" });
        let files = item["files"].as_array_mut().unwrap();
        files.push(json!(["renamed.ts", "renamed", "@@ -1 +1 @@\n-then\n+now"]));
        files.push(json!(["removed.ts", "removed", "@@ -1 +0,0 @@\n-x"]));
        files.extend(rows(0, 420));
        for name in ["late.ts", "swapped.ts"] {
            files.push(json!([name, "renamed", "@@ -1 +1 @@\n-then\n+now"]));
        }
    })
    .await;
    for (path, side, wants) in [
        (SYNC, "new", Some("new\n")),
        (SYNC, "old", Some("old\n")),
        // By the name it has now.
        ("renamed.ts", "old", Some("then\n")),
        ("removed.ts", "old", Some("x\n")),
        ("removed.ts", "new", None),
        ("checkout/src/StockBanner.tsx", "old", None),
        // In the second part of the list, with its name and with another one.
        ("f410.ts", "old", Some("a\n")),
        ("late.ts", "old", Some("then\n")),
        // Another file had this name before.
        ("swapped.ts", "old", Some("right\n")),
    ] {
        let ask = json!({ "path": path, "side": side, "head_sha": HEAD });
        let got = file(&day, ask).await.unwrap();
        assert_eq!(got.text.as_deref(), wants, "{path} {side}");
        let kind = wants.map_or(FileKind::Missing, |_| FileKind::Text);
        assert_eq!(got.kind, kind, "{path} {side}");
    }
    let got = files(&day, json!({ "path": "removed.ts" })).await.unwrap();
    assert_eq!(got.files[0].url, None, "it is not in that commit");
    // Where the branch began is asked once.
    let calls = day.state()["calls"].to_string();
    assert_eq!(calls.matches("/compare/").count(), 1);

    let ask = |path: &str, side: &str| json!({ "path": path, "side": side, "head_sha": HEAD });
    assert_eq!(code(file(&day, ask("../x", "new")).await), "invalid");
    assert_eq!(code(file(&day, ask("nowhere.ts", "old")).await), "invalid");
    // The page reads the item again: what it shows is no longer the diff.
    day.change(|state| item(state, 482)["sha"] = json!("eeeeeee"));
    later(Duration::from_secs(11 * 60)).await;
    assert_eq!(code(file(&day, ask(SYNC, "old")).await), "head_moved");
    let got = file(&day, ask(SYNC, "new")).await.unwrap();
    assert_eq!(got.text.as_deref(), Some("new\n"));
}

/// GitHub's list ends after 3,000 files. That one is not in it says nothing.
#[tokio::test]
async fn a_file_past_the_end_of_the_list_is_not_called_unchanged() {
    let day = day(|state| {
        item(state, 482)["extra"] = json!([0, 0, 3000]);
        let row = |n: usize| json!({ "filename": format!("f{n}"), "status": "added", "additions": 1, "deletions": 0 });
        let rows: Vec<Value> = (0..3001).map(row).collect();
        state["diffs"][HEAD] = json!({ "message": "All of it", "files": rows });
    })
    .await;
    let got = files(&day, json!({})).await.unwrap();
    assert_eq!(got.problems[0].code, ProblemCode::Unsupported);
    assert_eq!(
        code(files(&day, json!({ "path": "x" })).await),
        "unsupported"
    );
    let old = json!({ "path": "x", "side": "old", "head_sha": HEAD });
    assert_eq!(code(file(&day, old).await), "unsupported");
    let of_commit = json!({ "commit": HEAD, "path": "f3000" });
    assert_eq!(code(files(&day, of_commit).await), "unsupported");
}

/// Once it is merged, main has all of it: compared with that, the old side
/// would be the new one.
#[tokio::test]
async fn before_a_merge_is_before_its_own_commit() {
    let day = day(|state| {
        state["left"]["shop"] = json!({ SYNC: "old\n" });
        state["code"]["shop"] = json!({ SYNC: "new\n" });
        // GitHub names the merge base on the first page alone.
        state["short"] = json!(true);
        item(state, 482)["state"] = json!("MERGED");
    })
    .await;
    let old = json!({ "path": SYNC, "side": "old", "head_sha": HEAD });
    for (merge, wants) in [
        // GitHub does not say with which commit.
        (Value::Null, Err("unsupported")),
        (json!("e81f0d2"), Ok("old\n")),
        // Somebody pushed its own commits to main.
        (json!("9f2c1ab"), Err("unsupported")),
    ] {
        day.change(|state| item(state, 482)["mergeSha"] = merge.clone());
        later(Duration::from_secs(11 * 60)).await;
        let got = file(&day, old.clone()).await;
        match wants {
            Ok(text) => assert_eq!(got.unwrap().text.as_deref(), Some(text)),
            Err(wants) => assert_eq!(code(got), wants, "{merge}"),
        }
    }
}
