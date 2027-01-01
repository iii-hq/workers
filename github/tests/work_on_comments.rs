//! What a person does with their own comments, and reactions, over the real
//! `github` binary and a fake `gh`.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/day.rs"]
mod day;
use day::{Day, on};

/// The entries and the comments on the code that hold `words`.
fn find(item: &Value, words: &str) -> Vec<Value> {
    let talk = item["talk"].as_array().unwrap().iter();
    let mut found = Vec::new();
    for entry in talk {
        found.push(entry.clone());
        for thread in entry["threads"].as_array().into_iter().flatten() {
            found.extend(thread["comments"].as_array().unwrap().iter().cloned());
        }
    }
    found.retain(|c| c["body"].as_str().is_some_and(|b| b.contains(words)));
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_person_said_is_changed_and_taken_away() {
    let day = Day::new().await;
    // One of each kind: in the conversation, a review, and on the code.
    let said = json!({ "body": "Mine: talk" });
    day.call("github::pr::comment", on(482, said)).await;
    let line = json!({ "path": "inventory/src/backoff.ts", "line": 2, "body": "Mine: line" });
    let review = json!({ "event": "comment", "body": "Mine: review", "comments": [line] });
    day.call("github::pr::review", on(482, review)).await;
    let item = day.item(482).await;
    for (words, deleted) in [
        ("Mine: talk", true),
        ("Mine: line", true),
        ("Mine: review", false),
    ] {
        let mine = find(&item, words).remove(0);
        assert_eq!(mine["can_edit"], true, "{words}");
        assert_eq!(mine["can_delete"] == true, deleted, "{words}");
        let of = |was: &str, more: Value| {
            let mut call = on(482, json!({ "node_id": mine["node_id"], "was": was }));
            let more = more.as_object().unwrap().clone();
            call.as_object_mut().unwrap().extend(more);
            call
        };
        let new = format!("{words}, better");
        let body = of(words, json!({ "body": new }));
        let done = day.call("github::comment::edit", body.clone()).await;
        assert!(
            done["output"].as_str().unwrap().contains("/pull/482#"),
            "{done}"
        );
        assert_eq!(find(&day.item(482).await, &new).len(), 1);
        let again = day.call("github::comment::edit", body).await;
        assert_eq!(again["unchanged"], true);
        // The id alone would do for GitHub, not for whoever approves it.
        for (field, value) in [("number", json!(481)), ("repo", json!("acme/mailer"))] {
            let mut elsewhere = of(&new, json!({ "body": "x" }));
            elsewhere[field] = value;
            let (code, _) = day.refused("github::comment::edit", elsewhere).await;
            assert_eq!(code, "not_found", "another {field}");
        }
        let blank = of(&new, json!({ "body": " " }));
        let (_, why) = day.refused("github::comment::edit", blank).await;
        assert!(why.contains("cannot be blank"), "{why}");
        // It says `new` by now: whoever read it before changes nothing.
        for (function, more) in [
            ("github::comment::edit", json!({ "body": "x" })),
            ("github::comment::delete", json!({})),
        ] {
            let (code, why) = day.refused(function, of(words, more)).await;
            // GitHub deletes no review, whatever it says.
            let wants = if deleted || function.ends_with("edit") {
                "changed"
            } else {
                "unsupported"
            };
            assert_eq!(code, wants, "{why}");
        }
        assert_eq!(find(&day.item(482).await, &new).len(), 1);

        if deleted {
            let delete = of(&new, json!({}));
            let done = day.call("github::comment::delete", delete.clone()).await;
            // It can be written again from the answer.
            assert_eq!(done["body"], new.as_str());
            assert!(done["url"].as_str().unwrap().contains("/pull/482#"));
            // It is gone: nothing is deleted in its place.
            let (code, _) = day.refused("github::comment::delete", delete).await;
            assert_eq!(code, "not_found");
        } else {
            let delete = of(&new, json!({}));
            let (_, why) = day.refused("github::comment::delete", delete).await;
            assert!(why.contains("dismiss-review"), "{why}");
        }
        let left = find(&day.item(482).await, words).len();
        assert_eq!(left, usize::from(!deleted), "{words}");
    }
}

/// `github::item` gives the start of a long text. An edit that sends that back
/// would delete the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_text_that_was_cut_is_not_saved_as_the_whole() {
    let day = Day::new().await;
    let long = format!("Mine: long {}", "é\r\n".repeat(12_000));
    let said = json!({ "body": long });
    day.call("github::pr::comment", on(482, said)).await;
    let mine = find(&day.item(482).await, "Mine: long").remove(0);
    assert_eq!(
        (&mine["cut"], &mine["can_edit"]),
        (&json!(true), &json!(true))
    );
    let id = &mine["node_id"];
    let edit = |was: &Value| on(482, json!({ "node_id": id, "was": was, "body": "Short" }));
    let start = edit(&mine["body"]);
    let (code, why) = day.refused("github::comment::edit", start).await;
    assert_eq!(code, "changed");
    assert!(
        why.contains("only the start") && why.contains("github::comment::read"),
        "{why}"
    );

    let whole = day
        .call("github::comment::read", on(482, json!({ "node_id": id })))
        .await;
    assert!(whole["body"] == long.as_str() && whole["mine"] == true);
    let elsewhere = on(481, json!({ "node_id": id }));
    let (code, _) = day.refused("github::comment::read", elsewhere).await;
    assert_eq!(code, "not_found");
    // Whoever sends a text back may end its lines in another way.
    let plain = json!(long.replace("\r\n", "\n"));
    day.call("github::comment::edit", edit(&plain)).await;
    assert_eq!(find(&day.item(482).await, "Mine: long").len(), 0);

    // To know which one goes, its start is enough.
    let said = json!({ "body": long });
    day.call("github::pr::comment", on(482, said)).await;
    let mine = find(&day.item(482).await, "Mine: long").remove(0);
    let delete = on(
        482,
        json!({ "node_id": mine["node_id"], "was": mine["body"] }),
    );
    let done = day.call("github::comment::delete", delete).await;
    assert!(done["body"] == long.as_str(), "all of it is in the answer");
}

/// GitHub lets who can write in a repository change what others said there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_others_said_stays_as_it_is() {
    let day = Day::new().await;
    let theirs = find(&day.item(478).await, "Me too").remove(0);
    assert_eq!(theirs.get("can_edit"), None);
    assert_eq!(theirs.get("can_delete"), None);
    let mut call = on(
        478,
        json!({ "node_id": theirs["node_id"], "was": theirs["body"], "body": "Fine." }),
    );
    let (code, _) = day.refused("github::comment::edit", call.clone()).await;
    assert_eq!(code, "not_yours");
    call.as_object_mut().unwrap().remove("body");
    let (code, _) = day.refused("github::comment::delete", call).await;
    assert_eq!(code, "not_yours");
    assert_eq!(find(&day.item(478).await, "Me too").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reaction_is_given_counted_and_taken_back() {
    let day = Day::new().await;
    let item = day.item(482).await;
    let theirs = find(&item, "2.4 waits for this").remove(0)["node_id"].clone();
    let ask = json!({ "repo": "acme/shop", "node_ids": [theirs, "IC_gone", item["node_id"]] });
    let counts = async || {
        let got = day.call("github::comment::reactions", ask.clone()).await;
        assert_eq!(got["gone"], json!(["IC_gone"]));
        assert_eq!(got["subjects"][0]["node_id"], theirs);
        let of = |n: usize| got["subjects"][n]["reactions"].clone();
        (of(0), of(1))
    };
    assert_eq!(counts().await, (json!([]), json!([])));
    let react = |id: &Value, on_it: bool| {
        let more = json!({ "node_id": id, "reaction": "heart", "on": on_it });
        on(482, more)
    };
    let mut elsewhere = react(&theirs, true);
    elsewhere["repo"] = json!("acme/mailer");
    let (code, _) = day.refused("github::comment::react", elsewhere).await;
    assert_eq!(code, "not_found");
    // To a comment, and to the pull request itself.
    let heart = json!([{ "reaction": "heart", "count": 1, "mine": true }]);
    for id in [&theirs, &item["node_id"]] {
        day.call("github::comment::react", react(id, true)).await;
        let again = day.call("github::comment::react", react(id, true)).await;
        assert_eq!(again["unchanged"], true);
    }
    assert_eq!(counts().await, (heart.clone(), heart.clone()));
    // GitHub's own side fails, and its body has words and no status.
    day.change_state(|state| {
        state["fails_on"] = json!("removeReaction");
        state["fails_with"] = json!("gh: We had issues producing the response. (HTTP 502)");
    });
    let (code, words) = day
        .refused("github::comment::react", react(&theirs, false))
        .await;
    assert_eq!(code, "unavailable", "{words}");
    assert!(words.contains("may have happened or not"), "{words}");
    day.change_state(|state| state["fails_on"] = Value::Null);

    let back = react(&theirs, false);
    day.call("github::comment::react", back.clone()).await;
    assert_eq!(counts().await, (json!([]), heart));
    let again = day.call("github::comment::react", back).await;
    assert_eq!(again["unchanged"], true);

    let many: Vec<String> = (0..51).map(|n| format!("IC_{n}")).collect();
    for ids in [json!([]), json!(many)] {
        let ask = json!({ "repo": "acme/shop", "node_ids": ids });
        let (code, _) = day.refused("github::comment::reactions", ask).await;
        assert_eq!(code, "too_many");
    }
}
