//! What is not offered, or not now, and what is not shown as if all were well.
//! Against `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use serde_json::{Value, json};

use super::can::{Action, Of};
use super::format::ProblemCode;
use super::read::{ReadResponse, read};
use super::read_tests::{PULL, action};
use super::talk::TalkKind;
use super::tests::later;
use crate::reads::demo::{Day, asked};

const ISSUE: &str = "issue:github.com/acme/shop#478";

pub(super) async fn opened(day: &Day, id: &str) -> ReadResponse {
    read(&day.cfg, &asked(json!({ "id": id }))).await.unwrap()
}

/// It becomes the day with the first question, and changes then.
pub(super) async fn day(change: impl FnOnce(&mut Value)) -> Day {
    let day = Day::new().await;
    opened(&day, PULL).await;
    day.change(change);
    later(Duration::from_secs(60)).await;
    day
}

fn why(action: &Action) -> Option<&str> {
    action.blocked.as_ref().map(|blocked| blocked.why.as_str())
}

/// What can be done with each thing that was said, the answers in the threads
/// included.
fn said(got: &ReadResponse) -> Vec<&Action> {
    let mut all = Vec::new();
    for talk in &got.talk {
        all.extend(talk.can.iter().flatten());
        let replies = talk.replies.iter().flatten();
        all.extend(replies.flat_map(|reply| reply.can.iter().flatten()));
    }
    all
}

fn fields(action: &Action) -> Vec<&str> {
    let needs = action.needs.iter().flatten();
    needs.map(|need| need.field.as_str()).collect()
}

pub(super) fn item(state: &mut Value, number: u64) -> &mut Value {
    let mut items = state["items"].as_array_mut().unwrap().iter_mut();
    items.find(|item| item["number"] == number).unwrap()
}

/// A page tells the two apart by this, and not by what a field is called.
#[tokio::test]
async fn a_field_that_takes_something_away_says_so() {
    let day = Day::new().await;
    let got = opened(&day, ISSUE).await;
    let needs = got
        .can
        .iter()
        .flat_map(|action| action.needs.iter().flatten());
    let away = needs.filter(|need| need.removes.is_some());
    let away: Vec<_> = away.map(|n| (n.field.as_str(), n.removes)).collect();
    let fields = ["remove_labels", "remove_assignees", "remove_milestone"];
    assert_eq!(away, fields.map(|field| (field, Some(true))));
    let pull = opened(&day, PULL).await;
    let asked = action(&pull, "reviewers").needs.iter().flatten();
    let away: Vec<_> = asked.map(|n| (n.field.as_str(), n.removes)).collect();
    assert_eq!(away, [("add", None), ("remove", Some(true))]);
}

/// The function replaces all of a description, and here is only its start.
#[tokio::test]
async fn a_text_that_is_cut_is_not_sent_back() {
    let day = day(|state| {
        for number in [482, 478] {
            item(state, number)["body"] = json!("é".repeat(30_000));
        }
    })
    .await;
    for id in [PULL, ISSUE] {
        let got = opened(&day, id).await;
        assert_eq!(got.body.cut, Some(true));
        assert_eq!(fields(action(&got, "edit")), ["title"]);
    }
    let whole = opened(&day, "issue:github.com/acme/shop#484").await;
    assert_eq!(fields(action(&whole, "edit")), ["title", "body"]);
}

#[tokio::test]
async fn checks_that_github_keeps_back_did_not_fail() {
    let day = day(|state| state["checks_hidden"] = json!(true)).await;
    let got = opened(&day, PULL).await;
    assert_eq!(got.checks.as_deref(), Some(&[][..]));
    assert!(got.item.checks.is_none());
    assert_eq!(got.unread, ["checks"]);
    assert_eq!(got.problems[0].code, ProblemCode::Forbidden);
}

#[tokio::test]
async fn a_hidden_answer_in_a_thread_says_so() {
    let day = day(|state| {
        let comments = &mut item(state, 482)["threads"][0]["comments"];
        for (n, reason) in [(0, "off-topic"), (1, "abuse")] {
            comments[n]["isMinimized"] = json!(true);
            comments[n]["minimizedReason"] = json!(reason);
        }
    })
    .await;
    let got = opened(&day, PULL).await;
    let mut threads = got.talk.iter().filter(|t| t.kind == TalkKind::Thread);
    let thread = threads.next().unwrap();
    assert_eq!(thread.hidden.as_deref(), Some("off-topic"));
    let replies = thread.replies.as_ref().unwrap();
    assert_eq!(replies[0].hidden.as_deref(), Some("abuse"));
}

#[tokio::test]
async fn a_locked_conversation_takes_nothing_from_a_stranger() {
    let day = day(|state| {
        for number in [482, 478] {
            item(state, number)["locked"] = json!(true);
        }
    })
    .await;
    // Whoever may write there still can.
    assert_eq!(why(action(&opened(&day, PULL).await, "comment")), None);
    day.change(|state| state["permission"] = json!("READ"));
    later(Duration::from_secs(60)).await;
    let got = opened(&day, PULL).await;
    let locked = Some("Its conversation is locked.");
    for name in ["comment", "review", "approve", "react"] {
        assert_eq!(why(action(&got, name)), locked, "{name}");
    }
    // Nor to anything that was said there. It can still be closed, without a
    // word.
    let all: Vec<&Action> = said(&got);
    assert!(all.iter().any(|a| a.action == "comment"));
    assert!(all.iter().all(|a| why(a) == locked));
    assert_eq!(why(action(&got, "close")), None);
    assert!(fields(action(&got, "close")).is_empty());
    let issue = opened(&day, ISSUE).await;
    assert_eq!(why(action(&issue, "comment")), locked);
}

#[tokio::test]
async fn an_archived_repository_is_only_read() {
    let day = day(|state| state["repos"]["shop"]["archived"] = json!(true)).await;
    for id in [PULL, ISSUE] {
        let got = opened(&day, id).await;
        assert!(got.can.is_empty(), "{:?}", got.can);
        assert!(said(&got).is_empty());
    }
}

#[tokio::test]
async fn a_review_that_waits_unsent_comes_first() {
    let day = day(|state| {
        let talk = item(state, 482)["talk"].as_array_mut().unwrap();
        let mut mine = talk[1].clone();
        mine["fullDatabaseId"] = json!("77");
        mine["state"] = json!("PENDING");
        mine["author"] = json!("ana");
        talk.push(mine);
    })
    .await;
    let got = opened(&day, PULL).await;
    for name in ["review", "approve"] {
        let why = why(action(&got, name)).unwrap();
        assert!(why.starts_with("A review of yours waits"), "{why}");
    }
    // So does an answer in a thread, and a reaction does not.
    let all = said(&got);
    let blocked = |name: &str| -> Vec<bool> {
        let of = all.iter().filter(|a| a.action == name);
        of.map(|a| why(a).is_some()).collect()
    };
    assert_eq!(blocked("comment"), [true]);
    let reactions = blocked("react");
    assert!(!reactions.is_empty() && !reactions.contains(&true));
    assert_eq!(why(action(&got, "comment")), None);
}

/// Another job of the run that failed still goes.
#[tokio::test]
async fn a_run_that_goes_is_not_run_again() {
    let day = day(|state| {
        let checks = item(state, 482)["checks"].as_array_mut().unwrap();
        let mut other = checks[0].clone();
        other["name"] = json!("Deploy");
        other["seconds"] = json!(1_000_000);
        checks.push(other);
    })
    .await;
    let got = opened(&day, PULL).await;
    let rerun = why(action(&got, "rerun"));
    assert_eq!(rerun, Some("Other jobs of this run are not done yet."));
    let merge = why(action(&got, "merge"));
    let both = "1 of its checks failed. Not done yet: 1 of its checks.";
    assert_eq!(merge, Some(both));
}

/// GitHub says for certain that a review is missing. Of a check that failed it
/// is not known whether the branch asks for it.
#[tokio::test]
async fn a_merge_names_the_review_before_the_checks() {
    let day = Day::new().await;
    for (number, said) in [
        ("billing#212", "A review is missing."),
        (
            "billing#209",
            "A review is missing. 1 of its checks failed.",
        ),
        ("mailer#96", "Changes were asked for."),
    ] {
        let id = format!("pull_request:github.com/acme/{number}");
        let got = opened(&day, &id).await;
        assert_eq!(why(action(&got, "merge")), Some(said), "{number}");
    }
}

/// Two in a row by one person are one entry of `github::item`.
#[tokio::test]
async fn each_commit_has_its_own_time() {
    let day = day(|state| {
        let talk = item(state, 482)["talk"].as_array_mut().unwrap();
        let mut next = talk[0].clone();
        next["createdAt"] = json!("2026-12-18T14:55:00Z");
        next["commit"]["committedDate"] = json!("2026-12-18T14:55:00Z");
        next["commit"]["abbreviatedOid"] = json!("5555555");
        talk.insert(1, next);
    })
    .await;
    let got = opened(&day, PULL).await;
    let at: Vec<(&str, &str)> = got.talk[..2]
        .iter()
        .map(|t| (t.id.as_str(), t.at.as_str()))
        .collect();
    assert_eq!(
        at,
        [
            ("commit:41d0e7c", "2026-12-18T14:50:00Z"),
            ("commit:5555555", "2026-12-18T14:55:00Z"),
        ]
    );
}

#[tokio::test]
async fn a_list_that_is_cut_is_named() {
    let day = day(|state| {
        let pull = item(state, 482);
        let labels: Vec<String> = (0..21).map(|n| format!("label {n}")).collect();
        pull["labels"] = json!(labels);
        pull["closes"] = json!(vec!["shop#478"; 11]);
    })
    .await;
    let got = opened(&day, PULL).await;
    assert_eq!(got.unread, ["labels", "ties"]);
    day.change(|state| {
        let pull = item(state, 482);
        pull["labels"] = json!([]);
        pull["closes"] = json!([]);
        let of = |n: usize| json!(["leo", format!("p{n}"), "2026-12-18T15:00:00Z"]);
        pull["asked"] = json!((0..11).map(of).collect::<Vec<_>>());
    });
    later(Duration::from_secs(60)).await;
    assert_eq!(opened(&day, PULL).await.unread, ["reviewers"]);
    day.change(|state| {
        let talk = item(state, 482)["talk"].as_array_mut().unwrap();
        let review = talk.iter().find(|t| t["state"] == "APPROVED").unwrap();
        let review = review.clone();
        talk.extend((0..10).map(|n| {
            let mut other = review.clone();
            other["author"] = json!(format!("p{n}"));
            other["fullDatabaseId"] = json!(format!("{}", 70 + n));
            other
        }));
    });
    later(Duration::from_secs(60)).await;
    let got = opened(&day, PULL).await;
    assert_eq!(got.unread, ["reviewers", "approvals"]);
}

/// With nothing to wait for, `gh pr merge --auto` merges at once.
#[tokio::test]
async fn auto_merge_is_offered_while_there_is_something_to_wait_for() {
    let day = day(|_| {}).await;
    for (state, waits) in [
        ("UNKNOWN", true),
        ("BLOCKED", true),
        ("CLEAN", false),
        ("UNSTABLE", false),
        ("HAS_HOOKS", false),
    ] {
        day.change(|all| item(all, 482)["merge_state"] = json!(state));
        later(Duration::from_secs(60)).await;
        let got = opened(&day, PULL).await;
        let offered = got.can.iter().any(|a| a.action == "auto_merge");
        assert_eq!(offered, waits, "{state}");
        // The merge itself is there each time.
        assert_eq!(action(&got, "merge").blocked.is_some(), waits, "{state}");
    }
}

/// GitHub merges by itself when the last thing it waits for is there, and that
/// is most often an approval.
#[tokio::test]
async fn an_approval_asks_while_auto_merge_is_on() {
    let day = Day::new().await;
    assert!(!action(&opened(&day, PULL).await, "approve").asks);
    day.change(|state| item(state, 482)["auto"] = json!("SQUASH"));
    later(Duration::from_secs(60)).await;
    let got = opened(&day, PULL).await;
    assert!(action(&got, "approve").asks);
    // Asking for changes only holds it up.
    assert!(!action(&got, "review").asks);
}

/// GitHub refuses it for one, whatever the repository allows.
#[tokio::test]
async fn a_draft_is_not_offered_to_merge_by_itself() {
    let day = day(|state| item(state, 482)["draft"] = json!(true)).await;
    let got = opened(&day, PULL).await;
    assert!(!action(&got, "ready").asks);
    assert!(got.can.iter().all(|a| a.action != "auto_merge"));
}

/// GitHub merges by itself when the last thing it waits for is there.
#[tokio::test]
async fn what_can_make_github_merge_asks_first() {
    let day = day(|state| {
        let pull = item(state, 482);
        pull["behind"] = json!(true);
        pull["threads"][0]["isResolved"] = json!(false);
    })
    .await;
    let turn = |got: &ReadResponse| {
        let all = said(got).into_iter();
        let mut turns = all.filter(|a| a.action == "resolve");
        turns.next().unwrap().clone()
    };
    let got = opened(&day, PULL).await;
    assert!(!turn(&got).asks && !action(&got, "update_branch").asks);
    day.change(|state| {
        item(state, 482)["auto"] = json!("SQUASH");
    });
    later(Duration::from_secs(60)).await;
    let got = opened(&day, PULL).await;
    let thread = turn(&got);
    assert!(thread.asks);
    assert_eq!(thread.input["path"], "inventory/src/sync.ts");
    assert_eq!(thread.input["resolved"], true);
    let update = action(&got, "update_branch");
    assert!(update.asks && why(update).is_none());
    let head = got.item.branch.as_ref().unwrap().head_sha.as_str();
    assert_eq!(update.input["head_sha"], head);
    // A draft holds it up, and is ready with one click.
    let draft = action(&got, "draft");
    assert!(!draft.asks);
    assert_eq!(draft.function_id, "github::pr::ready");
    assert_eq!(draft.input["undo"], true);
    day.change(|state| {
        let pull = item(state, 482);
        pull["draft"] = json!(true);
        pull["conflicts"] = json!(true);
        pull["threads"][0]["isResolved"] = json!(true);
    });
    later(Duration::from_secs(60)).await;
    let got = opened(&day, PULL).await;
    let ready = action(&got, "ready");
    assert!(ready.asks && !ready.input.contains_key("undo"));
    let conflict = "It has conflicts with the branch it goes into.";
    assert_eq!(why(action(&got, "update_branch")), Some(conflict));
    // Opening a thread again can only hold it up.
    let thread = turn(&got);
    assert_eq!(
        (thread.asks, &thread.input["resolved"]),
        (false, &json!(false))
    );
}

#[tokio::test]
async fn it_leaves_the_queue_while_it_is_in_it() {
    let day = day(|state| item(state, 482)["queue"] = json!(3)).await;
    let got = opened(&day, PULL).await;
    assert_eq!(why(action(&got, "leave_queue")), None);
    // A queue writes the message of the commit itself.
    let merge = action(&got, "merge").choices.as_ref().unwrap();
    assert!(merge.iter().all(|choice| choice.needs.is_none()));
    assert!(
        !opened(&day, ISSUE)
            .await
            .can
            .iter()
            .any(|a| a.action == "leave_queue")
    );
    assert_eq!(action(&got, "merge").queues, Some(true));
    // There is one day at a time.
    drop(day);
    let without = opened(&Day::new().await, PULL).await;
    assert_eq!(action(&without, "merge").queues, None);
}

/// Only what somebody wrote themselves, with the text it has now.
#[tokio::test]
async fn ones_own_words_can_be_changed_and_taken_back() {
    let long = "é".repeat(30_000);
    let day = day(|state| {
        let talk = item(state, 478)["talk"].as_array_mut().unwrap();
        talk[0]["author"] = json!("ana");
        talk[1]["author"] = json!("ana");
        talk[1]["body"] = json!(long);
        item(state, 482)["threads"][0]["comments"][1]["author"] = json!("ana");
    })
    .await;
    let names = |all: &Option<Vec<Action>>| -> Vec<String> {
        let all = all.iter().flatten();
        all.map(|a| a.action.clone()).collect()
    };
    let got = opened(&day, ISSUE).await;
    let own = got.talk[0].can.as_ref().unwrap();
    assert_eq!(names(&got.talk[0].can), ["edit", "delete", "react"]);
    let text = got.talk[0].body.as_ref().unwrap().value.as_str();
    for action in &own[..2] {
        assert_eq!(action.input["was"], text);
        assert_eq!(action.asks, action.action == "delete");
    }
    assert_eq!(names(&got.talk[2].can), ["react"], "leo said that");
    // Of this one only the start was read: it can go, and not be changed.
    let cut = got.talk[1].can.as_ref().unwrap();
    assert_eq!(why(&cut[0]), Some("It is too long to be read whole here."));
    assert_eq!((why(&cut[1]), cut[1].asks), (None, true));
    // An answer in a thread is somebody's own too.
    let got = opened(&day, PULL).await;
    let mut threads = got.talk.iter().filter(|t| t.kind == TalkKind::Thread);
    let thread = threads.next().unwrap();
    assert_eq!(names(&thread.can), ["comment", "resolve", "react"]);
    let answer = &thread.replies.as_ref().unwrap()[0];
    assert_eq!(names(&answer.can), ["edit", "delete", "react"]);
}

#[tokio::test]
async fn an_issue_says_what_it_repeats() {
    let day = Day::new().await;
    let got = opened(&day, ISSUE).await;
    let close = action(&got, "close");
    for choice in close.choices.as_ref().unwrap() {
        let needs = choice.needs.iter().flatten();
        let needs: Vec<_> = needs
            .map(|n| (n.field.as_str(), n.required, n.of))
            .collect();
        let wants: &[(&str, bool, Option<Of>)] = match choice.id.as_str() {
            "duplicate" => &[("duplicate_of", true, Some(Of::Number))],
            _ => &[],
        };
        assert_eq!(needs, wants, "{}", choice.id);
    }
}
