//! `harness::links::by-branch`: the chats with a linked pull request from a
//! branch.

use super::*;
use crate::caller::Stamp;
use crate::linked_items::by_branch::{ByBranchRequest, by_branch};
use iii_sdk::protocol::Caller;

/// A pull request from `branch`.
fn from(n: u64, branch: &str) -> LinkedItem {
    let mut item = pr(n, LinkSource::Agent);
    item.branch = Some(branch.into());
    item
}

/// When the items of `session` were read.
fn read_at(fixture: &Fixture, session: &str, at: i64) {
    let mut rows = fixture.rows.lock().unwrap();
    let items = rows.get_mut(session).unwrap()["items"].as_object_mut();
    for standing in items.unwrap().values_mut() {
        standing["read_at_ms"] = json!(at);
    }
}

fn named(worker: &str) -> Stamp {
    Stamp {
        worker_id: Some("c-1".into()),
        worker_name: Some(worker.into()),
        ..Stamp::default()
    }
}

/// A search from the person's console.
fn console() -> Stamp {
    named("browser:387093df")
}

/// One of the agent of `s`.
fn agent() -> Stamp {
    Stamp {
        session_id: Some("s".into()),
        ..named(&crate::engine_worker_name())
    }
}

/// The answer to a call over the connection `id` of `worker`.
async fn answered(
    fixture: &Fixture,
    (worker, id): (&str, &str),
    asked_by: Stamp,
    branch: &str,
) -> Result<Vec<(String, String)>, HarnessError> {
    let mut call = seeing::call_with(worker, None);
    call.caller = Some(Caller {
        worker_id: Some(id.into()),
        worker_name: Some(worker.into()),
        ..Caller::default()
    });
    let request = ByBranchRequest {
        branch: branch.into(),
        asked_by,
    };
    let answer = iii_sdk::scope(call, by_branch(&fixture.deps, request)).await?;
    let chats = answer.sessions.into_iter();
    Ok(chats.map(|chat| (chat.session_id, chat.branch)).collect())
}

const SESSIONS: (&str, &str) = ("sessions-2", "c-sessions");

/// What a search of `asked_by` gets.
async fn found_by(fixture: &Fixture, asked_by: Stamp, branch: &str) -> Vec<(String, String)> {
    let answer = answered(fixture, SESSIONS, asked_by, branch).await;
    answer.unwrap()
}

async fn found(fixture: &Fixture, branch: &str) -> Vec<(String, String)> {
    found_by(fixture, console(), branch).await
}

fn hits(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let expected = expected.iter();
    expected
        .map(|(chat, branch)| (chat.to_string(), branch.to_string()))
        .collect()
}

#[tokio::test]
async fn every_chat_with_a_pull_request_from_the_branch_is_found_by_its_whole_name() {
    let fixture = fixture(&[
        ("a", json!({})),
        ("b", json!({})),
        ("other", json!({})),
        ("named", json!({})),
        ("side", json!({ "side_chat_of": "a" })),
    ])
    .await;
    // Not only the last one of a chat, and two from one branch are one chat.
    fixture.give(
        "a",
        &[
            from(1, "Fix/Till"),
            from(2, "fix/till"),
            from(3, "fix/stock"),
        ],
    );
    fixture.give("b", &[from(1, "Fix/Till")]);
    fixture.give("other", &[from(4, "fix/till-2")]);
    fixture.give("named", &[pr(1, LinkSource::Manual)]);
    fixture.give("side", &[from(1, "Fix/Till")]);
    let gone = json!({ "session_id": "gone", "items": fixture.row("b")["items"] });
    fixture.rows.lock().unwrap().insert("gone".into(), gone);
    read_at(&fixture, "b", 9);

    let both = hits(&[("b", "Fix/Till"), ("a", "Fix/Till")]);
    for name in ["fix/till", "FIX/till", " Fix/Till "] {
        assert_eq!(found(&fixture, name).await, both, "{name}");
    }
    assert_eq!(
        found(&fixture, "fix/stock").await,
        hits(&[("a", "fix/stock")])
    );
    for part in ["fix", "till", "fix/til", "ix/till", "fix/tills", "fix till"] {
        assert_eq!(found(&fixture, part).await, hits(&[]), "{part}");
    }
    for name in [String::new(), " ".into(), "a\nb".into(), "x".repeat(256)] {
        let refused = answered(&fixture, SESSIONS, console(), &name).await;
        assert_eq!(refused.unwrap_err().code(), "harness/invalid_request");
    }
}

#[tokio::test]
async fn an_unlinked_pull_request_finds_its_chat_no_more() {
    let fixture = fixture(&[("a", json!({})), ("b", json!({}))]).await;
    for chat in ["a", "b"] {
        fixture.give(chat, &[from(1, "fix/till")]);
    }
    let off = |chat: &str| UnlinkRequest {
        session_id: chat.into(),
        items: vec![PR.into()],
    };
    unlink(&fixture.deps, off("a")).await.unwrap();
    let left = hits(&[("b", "fix/till")]);
    assert_eq!(found(&fixture, "fix/till").await, left);
    // The record's write can fail after the metadata's.
    fixture.readers.lock().unwrap().full = true;
    assert!(unlink(&fixture.deps, off("b")).await.is_err());
    assert_ne!(fixture.row("b"), Value::Null);
    assert_eq!(found(&fixture, "fix/till").await, hits(&[]));
}

#[tokio::test]
async fn an_agent_finds_the_chats_whose_pull_request_it_could_read_itself() {
    const GITHUB: &str = "github::linked-items::read";
    let needs_a_person = || Reply::Answer(json!({ "verdict": "needs_approval" }));
    for (allow, gate, finds) in [
        (&["harness::*"][..], None, &[][..]),
        (&["gitlab::*"], None, &["on_gitlab"]),
        (&[GITHUB], None, &["other", "s"]),
        (&["*"], None, &["on_gitlab", "other", "s"]),
        (&["*"], Some(needs_a_person()), &[]),
        (&["*"], Some(Reply::Fails), &[]),
    ] {
        // Its own chat is `s`. Another has the same pull request, one more
        // has one of GitLab from a branch of that name.
        let fixture = seeing::chat(allow, gate).await;
        {
            let mut sessions = fixture.sessions.lock().unwrap();
            for chat in ["other", "on_gitlab"] {
                let mut session = sessions["s"].clone();
                session["session_id"] = json!(chat);
                sessions.insert(chat.into(), session);
            }
        }
        for chat in ["s", "other"] {
            fixture.give(chat, &[from(1, "fix/till")]);
        }
        let mut theirs = read(ISSUE_URL).unwrap();
        theirs.branch = Some("fix/till".into());
        fixture.give("on_gitlab", &[theirs]);

        let mut told = found_by(&fixture, agent(), "fix/till").await;
        told.sort();
        let told: Vec<&str> = told.iter().map(|(chat, _)| chat.as_str()).collect();
        assert_eq!(told, finds, "{allow:?}");
        assert_eq!(found(&fixture, "fix/till").await.len(), 3, "the person");
    }
}

#[tokio::test]
async fn only_the_worker_of_the_search_asks_and_it_says_for_whom() {
    let fixture = fixture(&[("a", json!({}))]).await;
    fixture.give("a", &[from(1, "fix/till")]);
    for caller in [
        ("browser:387093df", "c-1"),
        ("iii-cli:call", "c-1"),
        ("harness", "c-1"),
        // Of its name, over another connection.
        ("sessions-2", "c-1"),
    ] {
        let refused = answered(&fixture, caller, console(), "fix/till").await;
        assert_eq!(refused.unwrap_err().code(), "harness/invalid_request");
    }
    let stamped = |worker: &str| Stamp {
        session_id: Some("s".into()),
        ..named(worker)
    };
    let observed = Stamp {
        observer: true,
        ..console()
    };
    for nobody in [
        Stamp::default(),
        named("palette"),
        named("iii-cli:call"),
        named("browser:4242"),
        stamped("sandbox-code-runner:run"),
        observed,
    ] {
        let hits = found_by(&fixture, nobody.clone(), "fix/till").await;
        assert!(hits.is_empty(), "{nobody:?}");
    }
    let all = hits(&[("a", "fix/till")]);
    assert_eq!(found(&fixture, "fix/till").await, all);
}

/// Prevents: all records read again at each letter that somebody types, and an
/// answer from before a change.
#[tokio::test]
async fn who_asks_at_the_same_time_shares_one_read_until_a_record_changes() {
    let fixture = fixture(&[("a", json!({})), ("b", json!({}))]).await;
    for chat in ["a", "b"] {
        fixture.give(chat, &[from(1, "fix/till")]);
    }
    let lists = || fixture.readers.lock().unwrap().lists;
    let asks = (0..8).map(|_| found(&fixture, "fix/till"));
    let answers = futures_util::future::join_all(asks).await;
    assert!(answers.iter().all(|chats| chats.len() == 2));
    assert_eq!(found(&fixture, "fix/other").await, hits(&[]));
    assert_eq!(lists(), 1);

    let off = UnlinkRequest {
        session_id: "a".into(),
        items: vec![PR.into()],
    };
    unlink(&fixture.deps, off).await.unwrap();
    let left = hits(&[("b", "fix/till")]);
    assert_eq!(found(&fixture, "fix/till").await, left);
    assert_eq!(lists(), 2);
    crate::linked_items::standing::purge(&fixture.deps, "b")
        .await
        .unwrap();
    assert_eq!(found(&fixture, "fix/till").await, hits(&[]));
    assert_eq!(lists(), 3);
}

#[tokio::test]
async fn at_most_two_hundred_are_answered_the_ones_read_last_first() {
    let names: Vec<String> = (0..205).map(|n| format!("c{n:03}")).collect();
    let chats: Vec<(&str, Value)> = names.iter().map(|id| (id.as_str(), json!({}))).collect();
    let fixture = fixture(&chats).await;
    for (at, chat) in names.iter().enumerate() {
        fixture.give(chat, &[from(1, "main")]);
        read_at(&fixture, chat, at as i64);
    }
    let side = json!({ "side_chat_of": "c000" });
    for chat in &names[200..] {
        fixture.sessions.lock().unwrap().get_mut(chat).unwrap()["metadata"] = side.clone();
    }
    // What isn't found makes room for the next.
    let found = found(&fixture, "main").await;
    assert_eq!(found.len(), 200);
    assert_eq!(
        (found[0].0.as_str(), found[199].0.as_str()),
        ("c199", "c000")
    );
}

#[tokio::test]
async fn a_chat_that_cannot_be_read_is_left_out() {
    let fixture = fixture(&[("a", json!({}))]).await;
    fixture.give("a", &[from(1, "fix/till")]);
    fixture.readers.lock().unwrap().no_sessions = true;
    assert_eq!(found(&fixture, "fix/till").await, hits(&[]));
}
