//! One item, against `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::can::Action;
use super::format::{MergeState, ProblemCode};
use super::read::{ReadResponse, Relation, read};
use super::talk::TalkKind;
use super::tests::{later, reset, spent};
use crate::functions::pr;
use crate::reads::demo::{Day, asked};
use crate::reads::item;

pub(super) const PULL: &str = "pull_request:github.com/acme/shop#482";
const MINUTE: Duration = Duration::from_secs(60);

async fn opened(day: &Day, request: Value) -> Result<ReadResponse, Error> {
    read(&day.cfg, &asked(request)).await
}

pub(super) fn action<'a>(got: &'a ReadResponse, name: &str) -> &'a Action {
    let found = got.can.iter().find(|a| a.action == name);
    found.unwrap_or_else(|| panic!("no {name} in {:?}", got.can))
}

#[tokio::test]
async fn a_pull_request_whole() {
    let day = Day::new().await;
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    assert_eq!(got.item.id, PULL);
    assert_eq!(got.item.comments, Some(2));
    assert_eq!(got.item.checks.as_ref().map(|c| c.failed), Some(1));
    assert_eq!(got.body.markup, "markdown");
    assert_eq!(got.body.base_url.as_deref(), Some(got.item.url.as_str()));
    let kinds: Vec<TalkKind> = got.talk.iter().map(|t| t.kind).collect();
    use TalkKind::*;
    assert_eq!(
        kinds,
        [
            Commit, Review, Thread, Commit, Review, Commit, Comment, Review, Comment
        ]
    );
    // A page never reads the commit out of the `id`.
    let shas: Vec<_> = got.talk.iter().filter_map(|t| t.sha.as_ref()).collect();
    let head = &got.item.branch.as_ref().unwrap().head_sha;
    assert_eq!((shas.len(), shas[2]), (3, head));
    let ids: std::collections::BTreeSet<_> = got.talk.iter().map(|t| &t.id).collect();
    assert_eq!(ids.len(), got.talk.len());
    let thread = &got.talk[2];
    let on = thread.on.as_ref().unwrap();
    assert_eq!(
        (on.path.as_str(), on.new_line),
        ("inventory/src/sync.ts", Some(46))
    );
    assert_eq!(thread.resolved, Some(true));
    assert_eq!(thread.replies.as_ref().unwrap().len(), 1);

    let checks = got.checks.as_ref().unwrap();
    let failed: Vec<_> = checks.iter().filter(|c| c.group.is_some()).collect();
    assert_eq!((checks.len(), failed.len()), (5, 5));
    assert_eq!(checks[4].name_of_state.as_deref(), Some("failure"));
    assert_eq!(got.approvals.as_ref().unwrap()[0].by[0].id, "mira");
    let tie = &got.ties.as_ref().unwrap()[0];
    assert_eq!(tie.relation, Relation::Closes);
    assert_eq!(tie.item.id, "issue:github.com/acme/shop#478");
    assert_eq!(got.milestone.as_ref().unwrap().title, "Release 2.4");
    assert!(got.unread.is_empty() && got.problems.is_empty());
}

#[tokio::test]
async fn what_can_be_done_is_what_was_seen() {
    let day = Day::new().await;
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    let names: Vec<&str> = got.can.iter().map(|a| a.action.as_str()).collect();
    assert_eq!(
        names,
        [
            "comment",
            "review",
            "approve",
            "merge",
            "auto_merge",
            "draft",
            "close",
            "edit",
            "labels",
            "reviewers",
            "assignees",
            "milestone",
            "react",
            "rerun",
            "watch"
        ]
    );
    let merge = action(&got, "merge");
    let head = got.item.branch.as_ref().unwrap().head_sha.clone();
    assert_eq!(
        Value::Object(merge.input.clone()),
        json!({ "repo": "acme/shop", "number": 482, "head_sha": head, "base": "main" })
    );
    assert!(merge.asks && action(&got, "auto_merge").asks && action(&got, "rerun").asks);
    assert_eq!(
        merge.blocked.as_ref().unwrap().why,
        "1 of its checks failed."
    );
    assert_eq!(merge.choices.as_ref().unwrap()[0].id, "squash");
    // With the choice, the function takes it, for that commit only.
    let mut input = merge.input.clone();
    input.insert("method".into(), json!("squash"));
    let args = pr::merge_args(&asked(Value::Object(input)));
    assert_eq!(
        args[args.len() - 2..],
        ["--match-head-commit", head.as_str()]
    );

    // An issue has others, and one that is closed can be opened.
    let issue = opened(&day, json!({ "id": "issue:github.com/acme/shop#478" })).await;
    let issue = issue.unwrap();
    let names: Vec<&str> = issue.can.iter().map(|a| a.action.as_str()).collect();
    assert_eq!(
        names,
        [
            "comment",
            "close",
            "edit",
            "labels",
            "assignees",
            "milestone",
            "react",
            "watch"
        ]
    );
    assert!(issue.checks.is_none() && issue.item.branch.is_none());
    let closed = opened(&day, json!({ "id": "issue:github.com/acme/shop#473" })).await;
    action(&closed.unwrap(), "reopen");
    let merged = opened(
        &day,
        json!({ "id": "pull_request:github.com/acme/shop#475" }),
    )
    .await;
    let merged = merged.unwrap();
    assert!(action(&merged, "revert").asks && merged.item.merge.is_none());
    let gone = ["merge", "watch"];
    assert!(!merged.can.iter().any(|a| gone.contains(&a.action.as_str())));
    assert!(merged.refresh_after_ms > 10 * 60_000, "it is done with");

    // Each names a function of this worker, and only fields that it takes.
    let all = crate::functions::catalog();
    let said = got.talk.iter().chain(&issue.talk);
    let said = said.flat_map(|t| {
        let answers = t.replies.iter().flatten();
        let answers = answers.filter_map(|reply| reply.can.as_ref());
        t.can.iter().chain(answers).flatten()
    });
    let of_checks = got.checks.iter().flatten();
    let of_checks = of_checks.filter_map(|check| check.can.as_ref()).flatten();
    let every = got.can.iter().chain(&issue.can).chain(&merged.can);
    let every = every.chain(of_checks);
    for action in every.chain(said) {
        let id = &action.function_id;
        let function = all.iter().find(|f| f.function_id == id).unwrap();
        let schema = serde_json::to_value(&function.request_schema).unwrap();
        let choices = action.choices.iter().flatten();
        let more = choices.flat_map(|choice| choice.needs.iter().flatten());
        let needs = action.needs.iter().flatten().chain(more);
        let needs = needs.map(|need| &need.field);
        for field in action.input.keys().chain(needs) {
            assert!(schema["properties"][field].is_object(), "{field} of {id}");
        }
        let given = |name: &str| {
            let mut needs = action.needs.iter().flatten();
            // A page chooses these for whoever watches.
            let own = action.action == "watch" && ["watch_id", "expires_at"].contains(&name);
            own || action.input.contains_key(name) || needs.any(|need| need.field == name)
        };
        let required = schema["required"].as_array().unwrap();
        for field in required.iter().filter_map(Value::as_str) {
            assert!(given(field), "{id} takes {field} too");
        }
    }
}

/// `github::item` and a page's read are one read of GitHub, and so are all
/// windows that have it open.
#[tokio::test]
async fn an_open_item_costs_at_most_a_point_a_minute() {
    let day = Day::new().await;
    let request: item::ItemRequest = asked(json!({ "repo": "acme/shop", "number": 482 }));
    item::item(&day.cfg, &request).await.unwrap();
    let request: item::ItemRequest = asked(json!({ "repo": "ACME/Shop", "number": 482 }));
    item::item(&day.cfg, &request).await.unwrap();
    assert_eq!(spent(&day), (1, 1), "it is one name");
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    assert_eq!(spent(&day), (2, 2), "and who is signed in");
    assert!((110_000..=120_000).contains(&got.refresh_after_ms));

    // Two windows that keep no time with each other, for an hour.
    for _ in 0..120 {
        later(MINUTE / 2).await;
        opened(&day, json!({ "id": PULL })).await.unwrap();
    }
    let (requests, points) = spent(&day);
    assert_eq!(requests as u64, points);
    assert!(points - 2 <= 60, "{points}");
}

#[tokio::test]
async fn one_whose_checks_run_is_read_every_minute() {
    let day = Day::new().await;
    opened(&day, json!({ "id": PULL })).await.unwrap();
    // Two minutes after they started.
    day.change(|state| state["now"] = json!("2026-12-18T16:50:00Z"));
    later(MINUTE).await;
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    assert!(got.item.checks.as_ref().unwrap().running > 0);
    assert_eq!(got.item.merge.as_ref().unwrap().state, MergeState::Waiting);
    assert!(got.refresh_after_ms <= 60_000);
}

/// Opening one goes on to the last point. Keeping it up to date does not.
#[tokio::test]
async fn the_last_tenth_opens_items_and_refreshes_none() {
    let day = Day::new().await;
    let again = || opened(&day, json!({ "id": PULL }));
    again().await.unwrap();
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 90, "resetAt": reset });
    });
    later(MINUTE * 2).await;
    assert!(again().await.unwrap().late.is_none());
    let before = spent(&day).0;
    later(MINUTE * 10).await;
    let got = again().await.unwrap();
    let late = got.late.unwrap();
    assert_eq!(late.problem.code, ProblemCode::RateLimited);
    assert_eq!(late.problem.retry_at.as_ref(), Some(&reset));
    assert_eq!(got.talk.len(), 9);
    assert_eq!(spent(&day).0, before);

    let other = json!({ "id": "issue:github.com/acme/shop#478" });
    assert!(opened(&day, other).await.unwrap().late.is_none());
    later(MINUTE * 2).await;
    let asked_for = opened(&day, json!({ "id": PULL, "fresh": true })).await;
    assert!(asked_for.unwrap().late.is_none());
    // What a person wrote is read back.
    later(MINUTE * 2).await;
    crate::reads::forget();
    assert!(again().await.unwrap().late.is_none());
    assert_eq!(spent(&day).0, before + 3);
    // Whoever comes back to it later opens it anew, and gets no old answer.
    later(MINUTE * 20).await;
    assert!(again().await.unwrap().late.is_none());
    assert_eq!(spent(&day).0, before + 4);
}

/// gh is signed in as somebody else, or they have another name: what one can
/// do is never told as another's.
#[tokio::test]
async fn an_answer_is_of_the_account_that_it_names() {
    let day = Day::new().await;
    opened(&day, json!({ "id": PULL })).await.unwrap();
    day.change(|state| state["login"] = json!("leo"));
    later(MINUTE).await;
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    assert_eq!(got.item.account.as_deref(), Some("leo"));
    let ana = json!({ "id": PULL, "account": "ana" });
    assert!(opened(&day, ana).await.is_err());
}

/// The worker started without a network: the address is right, and only GitHub
/// does not answer.
#[tokio::test]
async fn an_id_on_a_host_without_an_answer_is_not_wrong() {
    let day = Day::new().await;
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    let code = |refused: Result<ReadResponse, Error>| match refused {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("{other:?}"),
    };
    let silent = opened(&day, json!({ "id": PULL })).await;
    assert_eq!(code(silent), "unavailable");
    let wrong = opened(&day, json!({ "id": "pull_request:acme/shop" })).await;
    assert_eq!(code(wrong), "invalid");
    day.change(|state| state["fails"] = Value::Null);
    later(MINUTE).await;
    assert_eq!(
        opened(&day, json!({ "id": PULL })).await.unwrap().item.id,
        PULL
    );
}

#[tokio::test]
async fn what_is_missing_is_named() {
    let day = Day::new().await;
    opened(&day, json!({ "id": PULL })).await.unwrap();
    day.change(|state| {
        let pull = &mut state["items"][0];
        let thread = pull["threads"][0].clone();
        pull["threads"] = json!(vec![thread; 140]);
        let mut mine = pull["talk"][1].clone();
        mine["fullDatabaseId"] = json!("77");
        mine["state"] = json!("PENDING");
        mine["author"] = json!("ana");
        pull["talk"].as_array_mut().unwrap().push(mine);
    });
    later(MINUTE).await;
    let got = opened(&day, json!({ "id": PULL })).await.unwrap();
    assert_eq!(got.unread, ["threads", "own_unsent_review"]);
    assert_eq!(got.more, Some(40));
    let gone = opened(&day, json!({ "id": "issue:github.com/acme/shop#9999" })).await;
    let Err(Error::Remote { code, message, .. }) = gone else {
        panic!("it is there");
    };
    assert_eq!(code, "not_found");
    assert_eq!(
        message,
        "acme/shop#9999 was not found, or ana can't see it."
    );
    let other = json!({ "id": PULL, "account": "leo" });
    assert!(opened(&day, other).await.is_err());
}
