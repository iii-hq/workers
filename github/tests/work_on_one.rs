//! What is done with one pull request, over the real `github` binary and a
//! fake `gh` that refuses what GitHub refuses: what each write changes, what
//! it says when somebody was faster, and what when only half of it went
//! through.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/day.rs"]
mod day;
use day::{Day, on};

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";

/// Whether somebody says `words` in it.
fn says(item: &Value, words: &str) -> bool {
    let talk = item["talk"].as_array().unwrap();
    talk.iter().any(|entry| entry["body"] == words)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pull_request_is_closed_and_opened_again() {
    let day = Day::new().await;
    let bye = on(482, json!({ "comment": "Not this way" }));
    let done = day.call("github::pr::close", bye.clone()).await;
    assert!(done["output"].as_str().unwrap().contains("#issuecomment-"));
    let item = day.item(482).await;
    assert_eq!(item["card"]["state"], "CLOSED");
    assert!(says(&item, "Not this way"));
    // Somebody was faster: nothing is written, the comment neither.
    let mut again = bye;
    again["comment"] = json!("Me too");
    let done = day.call("github::pr::close", again).await;
    assert_eq!(done["unchanged"], true);
    assert!(done["note"].as_str().unwrap().ends_with("already closed"));
    assert!(!says(&day.item(482).await, "Me too"));

    // GitHub says why it doesn't open it, and the comment is not there alone.
    day.change(482, json!({ "gone": true }));
    let back = on(482, json!({ "comment": "After all" }));
    let (_, words) = day.refused("github::pr::reopen", back.clone()).await;
    assert!(words.contains("branch was deleted"), "{words}");
    assert!(!says(&day.item(482).await, "After all"));
    day.change(482, json!({ "gone": false }));
    day.call("github::pr::reopen", back).await;
    let item = day.item(482).await;
    assert_eq!(item["card"]["state"], "OPEN");
    assert!(says(&item, "After all"));
    let done = day.call("github::pr::reopen", on(482, json!({}))).await;
    assert_eq!(done["unchanged"], true);

    for function in ["github::pr::close", "github::pr::reopen"] {
        let (code, words) = day.refused(function, on(475, json!({}))).await;
        assert_eq!(code, "merged", "{words}");
        let (code, _) = day.refused(function, on(478, json!({}))).await;
        assert_eq!(code, "not_found", "an issue is no pull request");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_comment_that_fails_leaves_it_closed_and_says_so() {
    let day = Day::new().await;
    day.change(482, json!({ "locked": true }));
    let close = on(482, json!({ "comment": "Bye" }));
    let (code, words) = day.refused("github::pr::close", close).await;
    assert_eq!(code, "half_done");
    assert!(
        words.starts_with("acme/shop#482 is closed.") && words.contains("issue is locked"),
        "{words}"
    );
    assert_eq!(day.item(482).await["card"]["state"], "CLOSED");
    assert_eq!(day.runs("repos/acme/shop/issues/482/comments"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_draft_and_back() {
    let day = Day::new().await;
    for draft in [true, false] {
        let turn = on(482, json!({ "undo": draft }));
        let done = day.call("github::pr::ready", turn.clone()).await;
        assert_ne!(done["unchanged"], true, "{draft}");
        assert_eq!(day.item(482).await["card"]["pr"]["draft"], draft);
        let again = day.call("github::pr::ready", turn).await;
        assert_eq!(again["unchanged"], true, "{draft}: {again}");
    }
    let (_, words) = day.refused("github::pr::ready", on(475, json!({}))).await;
    assert!(words.contains("is closed"), "{words}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_branch_is_brought_up_to_date_from_the_commit_that_was_read() {
    let day = Day::new().await;
    let update = |sha: &str| on(482, json!({ "head_sha": sha }));
    let path = "repos/acme/shop/pulls/482/update-branch";
    let (code, _) = day
        .refused("github::pr::update-branch", update("9f2c1ab"))
        .await;
    assert_eq!(code, "invalid_commit");
    let other = "a".repeat(40);
    let (code, words) = day
        .refused("github::pr::update-branch", update(&other))
        .await;
    assert_eq!(code, "head_moved", "{words}");
    assert_eq!(day.runs(path), 0);
    let done = day.call("github::pr::update-branch", update(HEAD)).await;
    assert_eq!(done["unchanged"], true, "{done}");

    day.change(482, json!({ "conflicts": true }));
    let (_, words) = day.refused("github::pr::update-branch", update(HEAD)).await;
    assert!(words.contains("merge conflict"), "{words}");
    // Somebody pushes after the worker looked: GitHub sees it.
    day.change(
        482,
        json!({ "conflicts": false, "behind": true, "pushed": "eeeeeee" }),
    );
    let (code, words) = day.refused("github::pr::update-branch", update(HEAD)).await;
    assert_eq!(code, "head_moved", "{words}");
    let runs = day.runs(path);
    let newest = format!("eeeeeee{}", "0".repeat(33));
    let done = day.call("github::pr::update-branch", update(&newest)).await;
    assert_eq!(done["output"], "Updating pull request branch.");
    assert_eq!(day.runs(path), runs + 1);
    let head = &day.item(482).await["card"]["pr"]["head_sha"];
    assert!(head.as_str().unwrap().starts_with("abcdef1"), "{head}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reviewers_are_asked_and_let_off_one_by_one() {
    let day = Day::new().await;
    let ask = |more: Value| on(481, more);
    let done = day
        .call(
            "github::pr::reviewers",
            ask(json!({ "add": ["ana", "acme/web"] })),
        )
        .await;
    // Mira was asked before, by somebody else.
    assert_eq!(done, json!({ "asked": ["mira", "ana", "acme/web"] }));
    let path = "repos/acme/shop/pulls/481/requested_reviewers";
    assert_eq!(day.runs(path), 1);
    let same = ask(json!({ "add": ["Mira", "acme/web"], "remove": ["leo"] }));
    let done = day.call("github::pr::reviewers", same).await;
    assert_eq!(done["unchanged"], true);
    assert_eq!(day.runs(path), 1, "nobody is told twice");

    let swap = ask(json!({ "remove": ["mira", "acme/web"] }));
    let done = day.call("github::pr::reviewers", swap).await;
    assert_eq!(done, json!({ "asked": ["ana"] }));
    let (_, words) = day
        .refused("github::pr::reviewers", ask(json!({ "add": ["leo"] })))
        .await;
    assert!(words.contains("pull request author"), "{words}");
    let (_, words) = day
        .refused("github::pr::reviewers", ask(json!({ "add": ["zoe"] })))
        .await;
    assert!(words.contains("not a collaborator"), "{words}");

    // REST takes `web` alone, which here would be another team of that name.
    let runs = day.runs(path);
    let other = ask(json!({ "add": ["leo", "acme-labs/web"] }));
    let (code, words) = day.refused("github::pr::reviewers", other).await;
    assert_eq!(code, "invalid_reviewer", "{words}");
    assert_eq!(day.runs(path), runs);
    // The first half is refused, so nothing came of the second.
    let both = ask(json!({ "add": ["zoe"], "remove": ["ana"] }));
    let (_, words) = day.refused("github::pr::reviewers", both).await;
    assert!(words.ends_with("Nobody was let off."), "{words}");
    // GitHub answers well, and one of them is not asked.
    day.change(481, json!({ "passes": ["mira"] }));
    let one = ask(json!({ "add": ["mira"] }));
    let done = day.call("github::pr::reviewers", one).await;
    let note = "Not among those asked now: mira.";
    assert_eq!(done, json!({ "asked": ["ana"], "note": note }));
    day.change(481, json!({ "passes": [] }));

    // Asked for one, and not let off the other.
    day.change(481, json!({ "stuck": true }));
    let both = ask(json!({ "add": ["mira"], "remove": ["ana"] }));
    let (code, words) = day.refused("github::pr::reviewers", both).await;
    assert_eq!(code, "half_done");
    assert!(
        words.starts_with("The review of mira is asked for.") && words.contains("ana"),
        "{words}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_changes_people_and_the_milestone_and_nobody_else() {
    let day = Day::new().await;
    let edit = |more: Value| on(481, more);
    // Mira was assigned by somebody else meanwhile.
    day.change(481, json!({ "meanwhile": ["mira"] }));
    let more = json!({ "add_assignees": ["leo", "@me"], "milestone": "January" });
    let done = day.call("github::pr::edit", edit(more)).await;
    assert!(done["output"].as_str().unwrap().ends_with("/481"));
    let logins = |item: &Value| -> Vec<String> {
        let all = item["card"]["assignees"].as_array().unwrap().iter();
        all.map(|p| p["login"].as_str().unwrap().to_string())
            .collect()
    };
    let item = day.item(481).await;
    assert_eq!(logins(&item), ["mira", "leo", "ana"]);
    assert_eq!(item["milestone"]["title"], "January");
    // gh would send the whole list.
    assert_eq!(day.runs("--add-assignee"), 0);

    // People alone need no `gh pr edit`.
    let edits = day.runs("edit");
    let off = json!({ "remove_assignees": ["mira", "@me"] });
    let done = day.call("github::pr::edit", edit(off)).await;
    assert!(done["output"].as_str().unwrap().ends_with("/481"));
    assert_eq!(day.runs("edit"), edits);
    assert_eq!(logins(&day.item(481).await), ["leo"]);
    let none = json!({ "remove_milestone": true });
    day.call("github::pr::edit", edit(none)).await;
    assert_eq!(day.item(481).await["milestone"], Value::Null);

    // GitHub says nothing about whom it can't assign.
    let nobody = json!({ "add_assignees": ["mira", "zoe"] });
    let (code, words) = day.refused("github::pr::edit", edit(nobody)).await;
    assert_eq!(code, "not_assigned");
    assert!(words.contains("zoe") && !words.contains("mira"), "{words}");
    let half = json!({ "title": "Once a minute", "add_assignees": ["zoe"] });
    let (code, words) = day.refused("github::pr::edit", edit(half)).await;
    assert_eq!(code, "half_done", "{words}");
    assert_eq!(day.item(481).await["card"]["title"], "Once a minute");
    let both = json!({ "add_assignees": ["zoe"], "remove_assignees": ["mira"] });
    let (_, words) = day.refused("github::pr::edit", edit(both)).await;
    assert!(words.ends_with("Nobody was taken off."), "{words}");
    assert_eq!(logins(&day.item(481).await), ["leo", "mira"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thread_is_opened_again_and_resolved() {
    let day = Day::new().await;
    let files = on(482, json!({ "patches": true }));
    let thread = async || day.call("github::pr::files", files.clone()).await["threads"][0].clone();
    let before = thread().await;
    let id = before["node_id"].as_str().unwrap().to_string();
    let item = day.item(482).await.to_string();
    assert!(item.contains(&id), "both reads name it alike");
    let path = "inventory/src/sync.ts";
    assert_eq!(before["path"], path);
    let turn = |resolved: bool| {
        let more = json!({ "node_id": id, "path": path, "resolved": resolved });
        on(482, more)
    };
    assert_eq!(before["resolved"], true);
    let done = day.call("github::pr::resolve", turn(true)).await;
    assert_eq!(done["unchanged"], true);
    for (resolved, is) in [(false, "open"), (true, "resolved")] {
        let done = day.call("github::pr::resolve", turn(resolved)).await;
        // Nobody can read the id: the answer says which thread it was.
        let said = format!("The thread on {path}:46 is {is}");
        assert_eq!(done["output"], said.as_str());
        assert_eq!(thread().await["resolved"], resolved);
    }
    // The id alone would do for GitHub: whoever approves the call reads the
    // number and the file.
    for (field, value) in [
        ("number", json!(481)),
        ("path", json!("inventory/src/backoff.ts")),
        ("repo", json!("acme/mailer")),
    ] {
        let mut other = turn(false);
        other[field] = value;
        let (code, _) = day.refused("github::pr::resolve", other).await;
        assert_eq!(code, "not_found", "another {field}");
    }
    let gone = on(
        482,
        json!({ "node_id": "PRRT_x", "path": path, "resolved": true }),
    );
    let (code, _) = day.refused("github::pr::resolve", gone).await;
    assert_eq!(code, "not_found");
    assert_eq!(thread().await["resolved"], true);
}

/// The SDK that a page uses drops the code of an error and keeps its words.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_words_of_an_error_begin_with_its_code() {
    let day = Day::new().await;
    for (function, data, code) in [
        ("github::items::read", json!({ "id": "x" }), "invalid"),
        ("github::pr::close", on(475, json!({})), "merged"),
    ] {
        let (said, words) = day.error(function, data).await;
        assert_eq!(said, code, "{function}");
        assert!(words.starts_with(&format!("{code}: ")), "{words}");
    }
    // What was released answers as it did.
    let review = json!({ "event": "approve", "commit_sha": "a".repeat(40) });
    let (code, words) = day.error("github::pr::review", on(482, review)).await;
    assert_eq!(code, "head_moved");
    assert!(
        words.starts_with("acme/shop#482: the newest commit"),
        "{words}"
    );
}
