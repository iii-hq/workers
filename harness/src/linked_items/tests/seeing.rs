//! What an agent is told of linked items, and what the person's console is.

use super::*;
use crate::context_items::{PullRequestItem, readable_prs};

const GITHUB: &str = "github::linked-items::read";
const GITLAB: &str = "gitlab::linked-items::read";
const GATE: &str = "approval::evaluate";

/// A call over the connection of this name, with this metadata.
pub(super) fn call_with(name: &str, metadata: Option<Value>) -> iii_sdk::InvocationCtx {
    let caller = iii_sdk::protocol::Caller {
        worker_id: Some("c-1".into()),
        worker_name: Some(name.into()),
        ..Default::default()
    };
    iii_sdk::InvocationCtx {
        function_id: LINKS_ID.into(),
        invocation_id: "i_1".into(),
        caller: Some(caller),
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage: None,
    }
}

/// As the agent of `s`.
pub(super) async fn as_agent<T>(call: impl Future<Output = T>) -> T {
    let metadata = crate::clients::engine::session_stamp("s");
    let harness = crate::engine_worker_name();
    iii_sdk::scope(call_with(&harness, Some(metadata)), call).await
}

/// One of GitHub and one of GitLab, with all that a worker says.
fn told() -> Vec<LinkedItem> {
    let mut items = vec![pr(1, LinkSource::Manual), read(ISSUE_URL).unwrap()];
    for item in &mut items {
        item.title = Some("Fix the till".into());
        item.state = Some(ItemState {
            category: StateCategory::Open,
            name: None,
        });
        item.checks = Some(ItemChecks {
            total: 1,
            passed: 1,
            failed: 0,
            running: 0,
        });
        item.stack = stack("shop-7", 2, Some(1));
        item.branch = Some("fix/till".into());
    }
    items
}

/// The chat `s` with [`told`], whose agent may call `allow`, and the gate's
/// answer when there is a gate. The readers are gone, and what they read is
/// told like when they were there.
pub(super) async fn chat(allow: &[&str], gate: Option<Reply>) -> Fixture {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture.give("s", &told());
    let mut replies = vec![("github::exec", Reply::Fails)];
    replies.extend(gate.map(|gate| (GATE, gate)));
    refreshing::register(&fixture, replies).await;
    let mut turn = crate::types::turn::tests::record();
    turn.options.functions = Some(crate::types::turn::FunctionPolicy {
        allow: allow.iter().map(|id| id.to_string()).collect(),
        ..Default::default()
    });
    let turns = Sessions::from([("s".to_string(), json!(turn))]);
    fixture.readers.lock().unwrap().turns = turns;
    fixture
}

fn verdict(verdict: &str) -> Option<Reply> {
    Some(Reply::Answer(json!({ "verdict": verdict })))
}

async fn listed(fixture: &Fixture) -> Vec<LinkedItem> {
    let request = LinksRequest {
        session_id: "s".into(),
    };
    links(&fixture.deps, request).await.unwrap().items
}

/// The providers of those that say how they stand; the others say nothing.
fn standing(items: &[LinkedItem]) -> Vec<&str> {
    let whole = told();
    let mut standing = Vec::new();
    for item in items {
        let full = whole.iter().find(|full| full.id == item.id).unwrap();
        if item == full {
            standing.push(item.provider.as_str());
            continue;
        }
        let mut named = full.clone();
        (named.title, named.state, named.checks, named.stack) = (None, None, None, None);
        named.branch = None;
        assert_eq!(*item, named, "all or nothing");
    }
    standing
}

#[tokio::test]
async fn an_agent_is_told_how_an_item_stands_when_it_could_ask_itself() {
    let both: &[&str] = &["github", "gitlab"];
    for (allow, gate, sees) in [
        (&["harness::*"][..], None, &[][..]),
        (&["*"], None, both),
        (&[GITHUB], None, &["github"]),
        (&[GITHUB, GITLAB], verdict("allow"), both),
        (&["*"], verdict("needs_approval"), &[]),
        (&["*"], verdict("deny"), &[]),
        // A gate that fails, says nothing, or doesn't answer.
        (&["*"], Some(Reply::Fails), &[]),
        (&["*"], Some(Reply::Answer(json!({}))), &[]),
        (&["*"], Some(Reply::Never), &[]),
    ] {
        let fixture = chat(allow, gate).await;
        let items = as_agent(listed(&fixture)).await;
        assert_eq!(standing(&items), sees, "{allow:?}");
        // The chat has all of it, and so has the person's console.
        assert_eq!(standing(&listed(&fixture).await), both);
        let console = call_with("browser:387093df", Some(json!({})));
        let console = iii_sdk::scope(console, listed(&fixture)).await;
        assert_eq!(standing(&console), both);
    }
}

/// Any other caller gets the links, and nothing that was read for the person.
#[tokio::test]
async fn a_caller_nobody_knows_is_told_the_names_only() {
    let fixture = chat(&["*"], None).await;
    let stamp = || Some(crate::clients::engine::session_stamp("s"));
    // A stamp that somebody else puts on is none.
    for (name, metadata) in [
        ("box:4711", None),
        ("iii-rbac", None),
        ("box:4711", stamp()),
    ] {
        let items = iii_sdk::scope(call_with(name, metadata), listed(&fixture)).await;
        assert_eq!(items.len(), 2, "{name}");
        assert!(standing(&items).is_empty(), "{name}");
    }
}

#[tokio::test]
async fn an_agent_without_a_turn_on_record_is_told_the_names_only() {
    let fixture = chat(&["*"], None).await;
    fixture.readers.lock().unwrap().turns.clear();
    assert!(standing(&as_agent(listed(&fixture)).await).is_empty());
}

#[tokio::test]
async fn linking_and_unlinking_answer_an_agent_the_same() {
    let fixture = chat(&[GITLAB], None).await;
    let linked = as_agent(fixture.link("s", &[PR], LinkSource::Agent)).await;
    assert_eq!(standing(&linked.items), ["gitlab"]);
    let unlinked = |item: &str| UnlinkRequest {
        session_id: "s".into(),
        items: vec![item.into()],
    };
    let left = as_agent(unlink(&fixture.deps, unlinked(ISSUE_URL))).await;
    let left = left.unwrap().items;
    assert_eq!((left.len(), standing(&left)), (1, vec![]));
}

#[tokio::test]
async fn the_gate_is_asked_about_the_call_that_would_read_the_items() {
    let fixture = chat(&[GITHUB], verdict("allow")).await;
    as_agent(listed(&fixture)).await;
    let asked = fixture.readers.lock().unwrap().gate.clone();
    let [asked] = asked.as_slice() else {
        panic!("once, and not for what the policy denies: {asked:?}")
    };
    assert_eq!(asked["session_id"], "s");
    assert_eq!(asked["function_id"], GITHUB);
    assert_eq!(asked["arguments"], refresh::request(&told()[..1]));
}

#[tokio::test]
async fn items_that_only_have_a_name_are_told_without_asking_anybody() {
    let fixture = fixture(&[("s", json!({}))]).await;
    let linked = as_agent(fixture.link("s", &[PR], LinkSource::Agent)).await;
    assert_eq!(linked.items.len(), 1);
    assert_eq!(fixture.readers.lock().unwrap().turns_read, 0);
}

#[tokio::test]
async fn an_agent_reads_the_state_of_a_pull_request_only_where_it_could_itself() {
    let mentioned = |n: u64| PullRequestItem {
        repo: "acme/shop".into(),
        number: n,
        url: format!("https://github.com/acme/shop/pull/{n}"),
        title: None,
        state: None,
        checks: None,
        entry_id: "e1".into(),
        source: "mentioned".into(),
    };
    for (allow, gate, readable) in [
        ("harness::*", None, 0),
        ("github::exec", None, 2),
        ("github::exec", verdict("needs_approval"), 0),
        ("github::exec", verdict("allow"), 2),
    ] {
        let fixture = chat(&[allow], gate).await;
        let mut prs = [mentioned(1), mentioned(2)];
        let found = as_agent(readable_prs(&fixture.deps, &mut prs)).await.len();
        assert_eq!(found, readable, "{allow}");
        assert_eq!(readable_prs(&fixture.deps, &mut prs).await.len(), 2);
    }
    // Nobody is asked when there is nothing to read, or nothing to read it with.
    let fixture = chat(&["*"], verdict("allow")).await;
    assert!(
        as_agent(readable_prs(&fixture.deps, &mut []))
            .await
            .is_empty()
    );
    refreshing::register(&fixture, vec![(GATE, Reply::Fails)]).await;
    let mut prs = [mentioned(1)];
    assert!(
        as_agent(readable_prs(&fixture.deps, &mut prs))
            .await
            .is_empty()
    );
    let readers = fixture.readers.lock().unwrap();
    assert_eq!((readers.turns_read, readers.gate.len()), (0, 0));
}
