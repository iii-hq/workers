//! The links of a chat over an isolated SDK transport: a fake engine with an
//! in-memory session store. No live engine.

use super::*;
use crate::linked_items::standing::{ON_CHANGED_ID, Row, SCOPE};
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::Message;

mod branching;
mod by_branch;
mod creating;
mod refreshing;
mod seeing;
mod standing;

// ── addresses ──

fn read(url: &str) -> Option<LinkedItem> {
    LinkItemInput {
        url: Some(url.into()),
        ..LinkItemInput::default()
    }
    .into_item(LinkSource::Manual, 7)
    .ok()
}

/// The cases that anybody else who reads addresses can run too.
fn addresses(list: &str) -> Vec<Value> {
    let file: Value =
        serde_json::from_str(include_str!("../../tests/golden/item-addresses.json")).unwrap();
    file[list].as_array().unwrap().clone()
}

#[test]
fn an_address_names_its_item() {
    for case in addresses("items") {
        let of = |field: &str| case[field].as_str().unwrap();
        let url = of("address");
        let item = read(url).unwrap_or_else(|| panic!("{url} names an item"));
        assert_eq!(item.id, of("id"), "{url}");
        assert_eq!(item.kind, of("kind"), "{url}");
        assert_eq!(item.provider, of("provider"), "{url}");
        assert_eq!(item.label, of("label"), "{url}");
        assert_eq!(item.url.as_deref(), Some(of("page")), "{url}");
        // The page it names is the same item.
        let again = read(of("page")).map(|again| again.id);
        assert_eq!(again, Some(item.id), "{url}");
    }
}

#[test]
fn an_address_that_names_no_item_is_refused() {
    for url in addresses("none") {
        assert!(read(url.as_str().unwrap()).is_none(), "{url}");
    }
}

#[test]
fn an_address_that_names_its_item_wins_over_what_the_caller_says() {
    let input = |url: &str, kind: &str, key: &str| {
        LinkItemInput {
            url: Some(url.into()),
            kind: Some(kind.into()),
            provider: Some("github".into()),
            key: Some(key.into()),
            ..LinkItemInput::default()
        }
        .into_item(LinkSource::Agent, 0)
        .unwrap()
        .id
    };
    for (url, kind, id) in [
        (
            "https://github.com/acme/shop/pull/482",
            "pull_request",
            "pull_request:github.com/acme/shop#482",
        ),
        (
            "https://github.com/acme/other/pull/482",
            "PR",
            "pull_request:github.com/acme/other#482",
        ),
        (
            "https://gitlab.com/acme/shop/-/merge_requests/12",
            "issue",
            "pull_request:gitlab.com/acme/shop#12",
        ),
    ] {
        assert_eq!(input(url, kind, "482"), id);
    }
}

#[test]
fn items_of_two_workers_on_one_host_are_two() {
    let id = |provider: &str| {
        LinkItemInput {
            url: Some("http://localhost:3113/5".into()),
            kind: Some("issue".into()),
            provider: Some(provider.into()),
            key: Some("5".into()),
            ..LinkItemInput::default()
        }
        .into_item(LinkSource::Agent, 0)
        .unwrap()
        .id
    };
    assert_eq!(id("kanban"), "issue:kanban@localhost:3113#5");
    assert_ne!(id("kanban"), id("sentinel"));
}

#[test]
fn the_caller_can_name_the_service_of_a_self_hosted_issue() {
    let input = |provider: &str| {
        LinkItemInput {
            url: Some("https://code.example.com/acme/shop/issues/7".into()),
            provider: Some(provider.into()),
            ..LinkItemInput::default()
        }
        .into_item(LinkSource::Manual, 0)
    };
    assert_eq!(
        input("github").unwrap().id,
        "issue:code.example.com/acme/shop#7"
    );
    assert_eq!(input("gitea").unwrap().provider, "gitea");
    assert!(input("sentry").is_err());
}

#[test]
fn a_sign_in_in_an_address_is_never_kept() {
    let item = read("https://ada:secret@github.com/acme/shop/pull/1").unwrap();
    assert!(!serde_json::to_string(&item).unwrap().contains("secret"));
}

#[test]
fn a_worker_names_an_item_of_its_own() {
    let ticket = || LinkItemInput {
        kind: Some("issue".into()),
        provider: Some("kanban".into()),
        key: Some("KAN-5".into()),
        title: Some(" Fix\nthe till ".into()),
        ..LinkItemInput::default()
    };
    let item = ticket().into_item(LinkSource::Agent, 7).unwrap();
    assert_eq!(item.id, "issue:kanban#kan-5");
    assert_eq!(
        (item.label.as_str(), item.title.as_deref()),
        ("KAN-5", Some("Fix the till"))
    );
    assert_eq!(item.url, None);
    // Any page will do once the item is named.
    let paged = LinkItemInput {
        url: Some("https://example.com/error/5".into()),
        ..ticket()
    };
    assert_eq!(
        paged.into_item(LinkSource::Agent, 7).unwrap().id,
        "issue:kanban@example.com#kan-5"
    );
    for broken in [
        LinkItemInput {
            key: None,
            ..ticket()
        },
        LinkItemInput {
            kind: None,
            ..ticket()
        },
        LinkItemInput {
            provider: Some("Kan Ban".into()),
            ..ticket()
        },
        LinkItemInput {
            key: Some("a\nb".into()),
            ..ticket()
        },
        LinkItemInput {
            scope: Some("a#b".into()),
            ..ticket()
        },
        LinkItemInput {
            checks: Some(ItemChecks {
                total: 4,
                passed: 1,
                failed: 1,
                running: 1,
            }),
            ..ticket()
        },
        LinkItemInput {
            stack: stack("shop-7", 2, Some(3)),
            ..ticket()
        },
    ] {
        assert!(broken.into_item(LinkSource::Agent, 7).is_err());
    }
}

fn stack(id: &str, size: u32, position: Option<u32>) -> Option<ItemStack> {
    Some(ItemStack {
        id: id.into(),
        size,
        position,
    })
}

#[test]
fn a_stack_has_an_id_and_a_place_within_its_size() {
    let checked = |stack: Option<ItemStack>| stack.unwrap().checked().ok();
    for (given, kept) in [
        (stack(" shop-7 ", 3, Some(1)), stack("shop-7", 3, Some(1))),
        (stack("shop-7", 3, Some(3)), stack("shop-7", 3, Some(3))),
        (stack("shop-7", 1, None), stack("shop-7", 1, None)),
        (stack(" ", 3, None), None),
        (stack("a\nb", 3, None), None),
        (stack(&"x".repeat(201), 3, None), None),
        (stack("shop-7", 0, None), None),
        (stack("shop-7", 3, Some(0)), None),
        (stack("shop-7", 3, Some(4)), None),
    ] {
        assert_eq!(checked(given.clone()), kept, "{given:?}");
    }
}

// ── the record ──

fn pr(n: u64, source: LinkSource) -> LinkedItem {
    LinkItemInput {
        url: Some(format!("https://github.com/acme/shop/pull/{n}")),
        ..LinkItemInput::default()
    }
    .into_item(source, n as i64)
    .unwrap()
}

#[test]
fn linking_again_updates_what_was_read_and_keeps_the_rest() {
    let mut links = Links::default();
    let mut first = pr(1, LinkSource::Manual);
    first.title = Some("Fix the till".into());
    first.stack = stack("shop-7", 2, Some(1));
    first.branch = Some("fix/till".into());
    links.link(vec![first]).unwrap();
    let mut again = pr(1, LinkSource::Created);
    again.linked_at_ms = 99;
    again.state = Some(ItemState {
        category: StateCategory::Merged,
        name: None,
    });
    links.link(vec![again]).unwrap();
    let whole = links.whole();
    let [item] = whole.as_slice() else {
        panic!("one item: {whole:?}")
    };
    assert_eq!(item.title.as_deref(), Some("Fix the till"));
    assert_eq!(item.stack, stack("shop-7", 2, Some(1)));
    assert_eq!(item.branch.as_deref(), Some("fix/till"));
    assert_eq!(item.state.as_ref().unwrap().category, StateCategory::Merged);
    assert_eq!((item.source, item.linked_at_ms), (LinkSource::Manual, 1));
}

#[test]
fn what_was_unlinked_comes_back_only_when_somebody_links_it() {
    let mut links = Links::default();
    links.link(vec![pr(1, LinkSource::Created)]).unwrap();
    let id = links.items[0].id.clone();
    links.unlink(id.clone());
    for source in [LinkSource::Created, LinkSource::Branch] {
        assert_eq!(links.link(vec![pr(1, source)]).unwrap(), [id.as_str()]);
        assert!(links.items.is_empty());
    }
    assert!(
        links
            .link(vec![pr(1, LinkSource::Agent)])
            .unwrap()
            .is_empty()
    );
    assert_eq!(links.items.len(), 1);
    assert!(links.unlinked.is_empty());
}

#[test]
fn the_list_is_bounded() {
    let mut links = Links::default();
    let many = |range: std::ops::RangeInclusive<u64>| {
        range.map(|n| pr(n, LinkSource::Manual)).collect::<Vec<_>>()
    };
    links.link(many(1..=100)).unwrap();
    assert!(links.link(many(101..=101)).is_err());
    let mut links = Links::default();
    for n in 1..=250 {
        links.unlink(format!("issue:kanban#{n}"));
    }
    assert_eq!(links.unlinked.len(), MAX_UNLINKED);
    assert_eq!(links.unlinked[0], "issue:kanban#51");
    for n in 0..100 {
        links.unlink(format!("issue:kanban#{n}{}", "x".repeat(900)));
    }
    let bytes: usize = links.unlinked.iter().map(String::len).sum();
    assert!(bytes <= MAX_UNLINKED_BYTES, "{bytes}");

    let mut links = Links::default();
    let heavy = (1..=50).map(|n| {
        let mut item = pr(n, LinkSource::Manual);
        item.title = Some("x".repeat(300));
        item.url = Some(format!("https://example.com/{}", "x".repeat(1_900)));
        item
    });
    assert!(links.link(heavy.collect()).is_err());
}

#[test]
fn an_id_is_short_and_one_line() {
    for bad in [
        format!("issue:kanban#{}", "x".repeat(3_000)),
        "issue:kanban#a\nb".into(),
        "issue:kanban".into(),
        String::new(),
    ] {
        let error = id_of(&bad, &[]).unwrap_err().to_string();
        assert!(error.len() < 300, "{error}");
    }
}

#[test]
fn an_id_that_linking_makes_is_one_that_is_taken() {
    let item = |scope: &str| LinkItemInput {
        kind: Some("issue".into()),
        provider: Some("kanban".into()),
        scope: Some(scope.into()),
        key: Some("7".into()),
        ..LinkItemInput::default()
    };
    // As long as a scope may be, of characters that take four bytes.
    let linked = item(&"😀".repeat(256)).into_item(LinkSource::Agent, 0);
    let id = linked.unwrap().id;
    assert!(id.len() > 1_024);
    assert_eq!(id_of(&id, &[]).unwrap(), id);
}

/// A session worker that can only replace all of the metadata could undo what
/// another one links at the same time.
#[tokio::test]
async fn an_older_session_worker_gets_no_links() {
    let fixture = fixture(&[("s", json!({ "tenant": "acme" }))]).await;
    fixture.link("s", &[PR], LinkSource::Manual).await;
    let before = fixture.metadata("s");
    fixture.readers.lock().unwrap().old_sessions = true;
    let linked = link(&fixture.deps, request("s", &[ISSUE_URL], LinkSource::Agent)).await;
    let gone = UnlinkRequest {
        session_id: "s".into(),
        items: vec![PR.into()],
    };
    for error in [
        linked.unwrap_err(),
        unlink(&fixture.deps, gone).await.unwrap_err(),
    ] {
        assert_eq!(error.code(), "harness/dependency");
        assert!(
            error.to_string().contains("session-manager 1.3.0"),
            "{error}"
        );
    }
    assert_eq!(fixture.metadata("s"), before);
    // Nothing to write is no matter.
    fixture.link("s", &[PR], LinkSource::Manual).await;
}

#[test]
fn an_entry_this_version_cannot_read_is_not_shown_and_not_lost() {
    let mut newer = json!(pr(2, LinkSource::Manual));
    newer["source"] = json!("babysat");
    let metadata = json!({ LINKED_ITEMS_KEY: [newer, pr(1, LinkSource::Manual)],
                           UNLINKED_KEY: "x" });
    let mut links = Links::read(metadata.as_object().unwrap());
    assert_eq!(links.items, [pr(1, LinkSource::Manual)]);
    assert!(links.unlinked.is_empty());
    let before = links.clone();
    links.link(vec![pr(3, LinkSource::Agent)]).unwrap();
    let written = &links.patch(&before).unwrap().set[LINKED_ITEMS_KEY];
    assert!(written.as_array().unwrap().contains(&newer));
    links.unlink(pr(2, LinkSource::Manual).id);
    assert!(!links.stored().contains(&newer));
}

// ── the functions ──

type Sessions = BTreeMap<String, Value>;
type Store = Arc<Mutex<Sessions>>;
type Meanwhile = Box<dyn FnOnce(&mut Sessions, &mut Sessions) + Send>;

/// What stands in for the workers that read items.
#[derive(Default)]
struct Readers {
    /// By function id. One that isn't here fails.
    replies: BTreeMap<String, Reply>,
    /// Each call's function and request, in order.
    calls: Vec<(String, Value)>,
    /// Happens to the sessions and the records while the next call is out.
    meanwhile: Option<Meanwhile>,
    /// The turn on record of each session.
    turns: Sessions,
    /// So many sessions a page of `session::list` has; 0 is all of them.
    page: usize,
    /// The session worker is one without `session::patch-meta`.
    old_sessions: bool,
    /// The session worker isn't there: nobody can read a session.
    no_sessions: bool,
    /// The scopes the harness claimed: the state worker serves one through
    /// the harness's own accessors then, and through nothing else.
    claimed: Vec<Value>,
    /// The state worker stores nothing.
    full: bool,
    /// How often a turn was read.
    turns_read: usize,
    /// What the approval gate was asked. Its answer is one of `replies`.
    gate: Vec<Value>,
    /// How often all records were read.
    lists: usize,
}

enum Reply {
    Answer(Value),
    Fails,
    Never,
}

struct Fixture {
    deps: Deps,
    sessions: Store,
    /// The harness's own record of each chat.
    rows: Store,
    /// Each write to the metadata.
    patches: Arc<Mutex<Vec<Value>>>,
    /// Each write to a record.
    recorded: Arc<Mutex<Vec<Value>>>,
    /// What `harness::links::on-changed` said.
    events: Arc<Mutex<Vec<Value>>>,
    readers: Arc<Mutex<Readers>>,
    observations: tokio::sync::mpsc::UnboundedReceiver<Value>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Fixture {
    fn metadata(&self, session: &str) -> Value {
        self.sessions.lock().unwrap()[session]["metadata"].clone()
    }

    fn row(&self, session: &str) -> Value {
        let rows = self.rows.lock().unwrap();
        rows.get(session).cloned().unwrap_or_default()
    }

    /// The links of a session, as they are stored.
    fn links(&self, session: &str) -> Links {
        let kept = Row::read(self.row(session)).standings();
        Links::read(self.metadata(session).as_object().unwrap()).with_record(kept)
    }

    /// What `harness::links::on-changed` said until now.
    async fn told(&self) -> Vec<Value> {
        // Nobody answers an event: a call after it has one.
        self.deps.session().await.exists("s").await.unwrap();
        self.events.lock().unwrap().clone()
    }

    /// Give `session` these links: what names them, and how they stand.
    fn give(&self, session: &str, items: &[LinkedItem]) {
        let mut named = items.to_vec();
        let mut row = json!({ "session_id": session, "items": {} });
        for item in &mut named {
            if item.is_read() {
                row["items"][&item.id] = json!(item.take_standing(true, 1));
            }
        }
        let mut sessions = self.sessions.lock().unwrap();
        sessions.get_mut(session).unwrap()["metadata"][LINKED_ITEMS_KEY] = json!(named);
        self.rows.lock().unwrap().insert(session.into(), row);
    }

    async fn link(&self, session: &str, urls: &[&str], source: LinkSource) -> LinkResponse {
        link(&self.deps, request(session, urls, source))
            .await
            .unwrap()
    }
}

fn request(session: &str, urls: &[&str], source: LinkSource) -> LinkRequest {
    LinkRequest {
        session_id: session.into(),
        items: urls
            .iter()
            .map(|url| LinkItemInput {
                url: Some(url.to_string()),
                ..LinkItemInput::default()
            })
            .collect(),
        source,
    }
}

/// An engine that holds `sessions`: each its metadata, `updated_at` by place.
async fn fixture(sessions: &[(&str, Value)]) -> Fixture {
    let store: Store = Arc::new(Mutex::new(
        sessions
            .iter()
            .enumerate()
            .map(|(at, (id, metadata))| {
                let session = json!({ "session_id": id, "title": format!("Chat {id}"),
                    "status": "idle", "updated_at": at, "metadata": metadata });
                (id.to_string(), session)
            })
            .collect(),
    ));
    let rows = Store::default();
    let patches = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (shared, written) = (store.clone(), patches.clone());
    let (own, stored, told) = (rows.clone(), recorded.clone(), events.clone());
    let readers = Arc::new(Mutex::new(Readers::default()));
    let asked = readers.clone();
    let (observed, observations) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let hello = json!({ "type": "workerregistered", "worker_id": "w",
            "features": ["observe.v2"] });
        let hello = socket.send(Message::Text(hello.to_string().into())).await;
        hello.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            if msg["type"] == "observe" || msg["type"] == "unobserve" {
                let reply = if msg["type"] == "observe" {
                    json!({ "type": "observeresult", "id": msg["id"], "state": "active" })
                } else {
                    json!({ "type": "observerstatechanged", "id": msg["id"],
                            "state": "disposed", "fires": 0 })
                };
                let sent = socket.send(Message::Text(reply.to_string().into()));
                sent.await.unwrap();
                observed.send(msg).unwrap();
                continue;
            }
            if msg["type"] == "registerfunction" && msg["id"] == ON_CHANGED_ID {
                let observed = json!({ "type": "functionregistered", "id": ON_CHANGED_ID,
                    "revision": 1, "observers": [{ "id": "o", "target": "test::console" }] });
                let sent = socket.send(Message::Text(observed.to_string().into()));
                sent.await.unwrap();
            }
            let data = &msg["data"];
            if msg["type"] == "invokefunction" && msg["function_id"] == ON_CHANGED_ID {
                told.lock().unwrap().push(data.clone());
            }
            if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                continue;
            }
            let id = data["session_id"].as_str().unwrap_or_default();
            let mut failed = None;
            let result = {
                let mut store = shared.lock().unwrap();
                let mut rows = own.lock().unwrap();
                let key = data["key"].as_str().unwrap_or_default();
                match msg["function_id"].as_str().unwrap() {
                    "session::get" if asked.lock().unwrap().no_sessions => {
                        failed = Some("function_not_found");
                        Value::Null
                    }
                    "session::get" => store
                        .get(id)
                        .map_or(Value::Null, |session| json!({ "meta": session })),
                    "session::get-message" => {
                        let entry = data["entry_id"].as_str().unwrap_or_default();
                        store.get(id).map_or(
                            Value::Null,
                            |session| json!({ "entry": session["entries"][entry] }),
                        )
                    }
                    "session::list" => {
                        let page = asked.lock().unwrap().page;
                        let from = data["cursor"].as_str().map_or(0, |at| at.parse().unwrap());
                        let most = if page == 0 { store.len() } else { page };
                        let sessions: Vec<_> = store.values().skip(from).take(most).collect();
                        let next = from + most;
                        let next = (next < store.len()).then(|| next.to_string());
                        json!({ "sessions": sessions, "next_cursor": next })
                    }
                    "session::patch-meta" if asked.lock().unwrap().old_sessions => {
                        failed = Some("function_not_found");
                        Value::Null
                    }
                    "session::set-meta" => {
                        let session = store.get_mut(id).unwrap();
                        session["metadata"] = data["metadata"].clone();
                        json!({ "meta": session })
                    }
                    "session::patch-meta" => {
                        written.lock().unwrap().push(data.clone());
                        let session = store.get_mut(id).unwrap();
                        let metadata = session["metadata"].as_object_mut().unwrap();
                        for key in data["unset"].as_array().into_iter().flatten() {
                            metadata.remove(key.as_str().unwrap());
                        }
                        for (key, value) in data["set"].as_object().into_iter().flatten() {
                            metadata.insert(key.clone(), value.clone());
                        }
                        json!({ "meta": session })
                    }
                    "harness::link" => json!({ "seen": data }),
                    // The session worker has a name of its own here.
                    "engine::workers::info" if data["name"] == "sessions-2" => json!({
                        "worker": { "name": "sessions-2", "id": "c-sessions" },
                        "functions": [{ "function_id": "session::search" }],
                    }),
                    "engine::workers::info" => {
                        failed = Some("not_found");
                        Value::Null
                    }
                    "state::claim-namespace" => {
                        let scopes = data["scopes"].as_array().unwrap();
                        asked.lock().unwrap().claimed.clone_from(scopes);
                        json!({ "claimed": true })
                    }
                    accessor
                        if data["scope"] == SCOPE
                            && accessor.contains("state::")
                            && accessor.starts_with("harness::")
                                != asked.lock().unwrap().claimed.contains(&data["scope"]) =>
                    {
                        let own = accessor.starts_with("harness::");
                        failed = Some(if own {
                            "INVALID_SCOPE"
                        } else {
                            "RESERVED_SCOPE"
                        });
                        Value::Null
                    }
                    "state::set" if data["scope"] == SCOPE => {
                        rows.insert(key.into(), data["value"].clone());
                        json!({})
                    }
                    "state::get" if data["scope"] == SCOPE => {
                        rows.get(key).cloned().unwrap_or_default()
                    }
                    "state::list" if data["scope"] == SCOPE => {
                        asked.lock().unwrap().lists += 1;
                        json!(rows.values().collect::<Vec<_>>())
                    }
                    "harness::state::get" if data["scope"] == SCOPE => {
                        rows.get(key).cloned().unwrap_or_default()
                    }
                    "harness::state::list" if data["scope"] == SCOPE => {
                        asked.lock().unwrap().lists += 1;
                        json!(rows.values().collect::<Vec<_>>())
                    }
                    "harness::state::compare-and-set"
                        if data["scope"] == SCOPE && asked.lock().unwrap().full =>
                    {
                        failed = Some("FLUSH_ERROR");
                        Value::Null
                    }
                    "harness::state::compare-and-set" if data["scope"] == SCOPE => {
                        assert_eq!(data.get("expected"), rows.get(key), "compared");
                        stored.lock().unwrap().push(data.clone());
                        if data["value"].is_null() {
                            rows.remove(key);
                        } else {
                            rows.insert(key.into(), data["value"].clone());
                        }
                        json!({ "swapped": true })
                    }
                    "state::get" if data["scope"] == crate::state::TURN_SCOPE => {
                        let mut readers = asked.lock().unwrap();
                        readers.turns_read += 1;
                        let turn = readers.turns.get(data["key"].as_str().unwrap());
                        turn.cloned().unwrap_or_default()
                    }
                    reader
                        if reader.contains("::linked-items::")
                            || ["shell::exec", "approval::evaluate"].contains(&reader) =>
                    {
                        // Of a command, by its first word: `shell::exec remote`.
                        let args = &data["args"];
                        let word = args[if args[0] == "-c" { 3 } else { 0 }].as_str();
                        let reader = word.map_or(reader.into(), |word| format!("{reader} {word}"));
                        let mut readers = asked.lock().unwrap();
                        if reader == "approval::evaluate" {
                            readers.gate.push(data.clone());
                        } else {
                            readers.calls.push((reader.clone(), data.clone()));
                        }
                        if let Some(meanwhile) = readers.meanwhile.take() {
                            meanwhile(&mut store, &mut rows);
                        }
                        match readers.replies.get(&reader) {
                            Some(Reply::Answer(answer)) => answer.clone(),
                            Some(Reply::Never) => continue,
                            Some(Reply::Fails) | None => {
                                failed = Some("refused");
                                Value::Null
                            }
                        }
                    }
                    _ => json!({ "swapped": true, "workers": [] }),
                }
            };
            let mut reply = json!({ "type": "invocationresult", "function_id": msg["function_id"],
                "invocation_id": msg["invocation_id"] });
            if let Some(code) = failed {
                reply["error"] = json!({ "code": code, "message": "no login" });
            } else {
                reply["result"] = result;
            }
            let sent = socket.send(Message::Text(reply.to_string().into())).await;
            if sent.is_err() {
                break;
            }
        }
    });
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions::default(),
    ));
    let deps = Deps::new(
        iii.clone(),
        Arc::new(tokio::sync::RwLock::new(Arc::new(
            crate::config::WorkerConfig::default(),
        ))),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    while !iii.is_observed(ON_CHANGED_ID) {
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    Fixture {
        deps,
        sessions: store,
        rows,
        patches,
        recorded,
        events,
        readers,
        observations,
        server,
    }
}

const PR: &str = "https://github.com/acme/shop/pull/1";
const ISSUE_URL: &str = "https://gitlab.com/acme/shop/-/issues/2";

#[tokio::test]
async fn a_sub_agent_links_its_root_and_a_side_chat_its_conversation() {
    let fixture = fixture(&[
        ("root", json!({ "tenant": "acme" })),
        ("child", json!({ "parent_session_id": "root" })),
        ("side", json!({ "side_chat_of": "root" })),
        ("side_child", json!({ "parent_session_id": "side" })),
        (
            "decision",
            json!({ "side_chat_of": "side_child", "side_chat_question": "q" }),
        ),
    ])
    .await;
    for (at, session) in ["child", "side", "side_child", "decision"]
        .into_iter()
        .enumerate()
    {
        let url = format!("https://github.com/acme/shop/pull/{}", at + 1);
        let linked = fixture.link(session, &[&url], LinkSource::Agent).await;
        assert_eq!(linked.session_id, "root");
        assert_eq!(linked.items.len(), at + 1);
    }
    assert_eq!(fixture.metadata("root")["tenant"], "acme");
    for other in ["child", "side", "side_child", "decision"] {
        assert!(fixture.metadata(other).get(LINKED_ITEMS_KEY).is_none());
    }
    // A link is no activity: the chat keeps its place in the list.
    let patches = fixture.patches.lock().unwrap();
    assert!(patches.iter().all(|patch| patch["touch"] == json!(false)));
}

#[tokio::test]
async fn links_made_at_once_all_land() {
    let fixture = fixture(&[("s", json!({}))]).await;
    let urls: Vec<String> = (1..=8)
        .map(|n| format!("https://github.com/acme/shop/pull/{n}"))
        .collect();
    futures_util::future::join_all(urls.iter().map(|url| {
        link(
            &fixture.deps,
            request("s", &[url.as_str()], LinkSource::Agent),
        )
    }))
    .await
    .into_iter()
    .for_each(|linked| drop(linked.unwrap()));
    let items = Links::read(fixture.metadata("s").as_object().unwrap()).items;
    assert_eq!(items.len(), 8);
}

#[tokio::test]
async fn the_same_link_again_writes_nothing_and_a_broken_one_links_none() {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture.link("s", &[PR], LinkSource::Manual).await;
    fixture.link("s", &[PR], LinkSource::Manual).await;
    assert_eq!(fixture.patches.lock().unwrap().len(), 1);
    let broken = request("s", &[ISSUE_URL, "https://example.com"], LinkSource::Manual);
    let error = link(&fixture.deps, broken).await.unwrap_err();
    assert_eq!(error.code(), "harness/invalid_request");
    for empty in [
        request("s", &[], LinkSource::Manual),
        request("none", &[PR], LinkSource::Manual),
    ] {
        assert!(link(&fixture.deps, empty).await.is_err());
    }
    assert_eq!(fixture.patches.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unlinking_takes_an_id_or_an_address() {
    let fixture = fixture(&[("s", json!({}))]).await;
    fixture
        .link("s", &[PR, ISSUE_URL], LinkSource::Manual)
        .await;
    let unlink = |item: &str| {
        let items = vec![item.to_string()];
        unlink(
            &fixture.deps,
            UnlinkRequest {
                session_id: "s".into(),
                items,
            },
        )
    };
    let left = unlink("https://github.com/acme/shop/pull/1/files").await;
    assert_eq!(left.unwrap().items.len(), 1);
    let left = unlink("issue:gitlab.com/Acme/shop#2").await.unwrap();
    assert!(left.items.is_empty());
    assert!(fixture.metadata("s").get(LINKED_ITEMS_KEY).is_none());
    let mut own = request("s", &["https://kanban.example.com"], LinkSource::Agent);
    own.items[0].kind = Some("issue".into());
    own.items[0].provider = Some("kanban".into());
    own.items[0].key = Some("5".into());
    link(&fixture.deps, own).await.unwrap();
    let left = unlink("https://Kanban.example.com").await.unwrap();
    assert!(left.items.is_empty());
    // One the chat never linked is remembered too: a finder may know it.
    unlink("https://github.com/acme/shop/pull/9").await.unwrap();
    let found = fixture
        .link(
            "s",
            &["https://github.com/acme/shop/pull/9"],
            LinkSource::Branch,
        )
        .await;
    assert_eq!(found.skipped, ["pull_request:github.com/acme/shop#9"]);
    assert!(unlink("the till").await.is_err());
}

/// On a host whose name doesn't say what runs there, the caller names the
/// service. Later the address alone has to do.
#[tokio::test]
async fn an_address_is_read_as_the_linked_items_service_reads_it() {
    let comment = "https://code.example.com/acme/shop/issues/7#issuecomment-1";
    let fixture = fixture(&[("s", json!({}))]).await;
    let mut request = request("s", &[comment], LinkSource::Manual);
    request.items[0].provider = Some("github".into());
    link(&fixture.deps, request).await.unwrap();
    for address in [comment, "https://code.example.com/Acme/shop/issues/7"] {
        let item = address.to_string();
        let found = linked_chats(&fixture.deps, LinkedChatsRequest { item }).await;
        let found = found.unwrap();
        assert_eq!(found.item, "issue:code.example.com/acme/shop#7");
        assert_eq!(found.chats.len(), 1);
    }
    let off = |address: &str| UnlinkRequest {
        session_id: "s".into(),
        items: vec![address.into()],
    };
    // Another issue there is still nobody's.
    let other = off("https://code.example.com/acme/shop/issues/8");
    assert!(unlink(&fixture.deps, other).await.is_err());
    // Two addresses of one item: the second is read as well, though the
    // first has named it already.
    let mut both = off(comment);
    both.items
        .push("https://code.example.com/acme/shop/issues/7".into());
    let left = unlink(&fixture.deps, both).await.unwrap();
    assert!(left.items.is_empty());
}

/// `keep` gives a side chat its own links while it holds those of its
/// conversation. An unlink that waited for them belongs to the side chat then.
#[tokio::test]
async fn an_unlink_that_waited_for_keep_goes_to_the_kept_chat() {
    let fixture = fixture(&[
        (
            "main",
            json!({ LINKED_ITEMS_KEY: [pr(1, LinkSource::Manual)] }),
        ),
        ("side", json!({ "side_chat_of": "main" })),
    ])
    .await;
    let held = hold(&fixture.deps, "side").await.unwrap();
    assert_eq!(held.1, "main");
    let deps = fixture.deps.clone();
    let waiting = tokio::spawn(async move {
        let items = vec![PR.to_string()];
        let session_id = "side".to_string();
        unlink(&deps, UnlinkRequest { session_id, items }).await
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!waiting.is_finished());
    // What `keep` writes.
    fixture.sessions.lock().unwrap().get_mut("side").unwrap()["metadata"] =
        json!({ LINKED_ITEMS_KEY: [pr(1, LinkSource::Manual)] });
    drop(held);
    let left = waiting.await.unwrap().unwrap();
    assert_eq!(left.session_id, "side");
    assert!(left.items.is_empty());
    assert!(fixture.metadata("side").get(LINKED_ITEMS_KEY).is_none());
    assert!(fixture.metadata("main").get(LINKED_ITEMS_KEY).is_some());
}

/// Items a worker named itself can share a page.
#[tokio::test]
async fn an_address_of_two_items_says_which_is_linked_where() {
    let fixture = fixture(&[("a", json!({})), ("b", json!({}))]).await;
    let board = "https://kanban.example.com/board";
    for (session, key) in [("a", "5"), ("b", "6")] {
        let mut card = request(session, &[board], LinkSource::Agent);
        card.items[0].kind = Some("issue".into());
        card.items[0].provider = Some("kanban".into());
        card.items[0].key = Some(key.into());
        link(&fixture.deps, card).await.unwrap();
    }
    let item = board.to_string();
    let found = linked_chats(&fixture.deps, LinkedChatsRequest { item }).await;
    let chats = found.unwrap().chats;
    for chat in &chats {
        let items = Links::read(fixture.metadata(&chat.session_id).as_object().unwrap()).items;
        assert_eq!(chat.item, items[0].id);
    }
    let chats: std::collections::BTreeSet<_> = chats
        .iter()
        .map(|chat| (chat.session_id.as_str(), chat.item.as_str()))
        .collect();
    assert_eq!(
        chats,
        std::collections::BTreeSet::from([
            ("a", "issue:kanban@kanban.example.com#5"),
            ("b", "issue:kanban@kanban.example.com#6"),
        ])
    );
}

/// Both limits count letters, so what can be linked can be looked up.
#[tokio::test]
async fn a_linked_item_is_found_by_its_id_in_any_script() {
    let fixture = fixture(&[("s", json!({}))]).await;
    let mut card = request("s", &[""], LinkSource::Agent);
    card.items[0].kind = Some("issue".into());
    card.items[0].provider = Some("kanban".into());
    card.items[0].scope = Some("界".repeat(256));
    card.items[0].key = Some("界".repeat(128));
    let linked = link(&fixture.deps, card).await.unwrap();
    let item = linked.items[0].id.clone();
    assert!(item.len() > 1_024);
    let asked = LinkedChatsRequest { item: item.clone() };
    let found = linked_chats(&fixture.deps, asked).await.unwrap();
    assert_eq!(found.item, item);
    assert_eq!(found.chats[0].session_id, "s");
    let items = vec![item.clone()];
    let session_id = "s".to_string();
    let left = unlink(&fixture.deps, UnlinkRequest { session_id, items }).await;
    assert!(left.unwrap().items.is_empty());
    let gone = linked_chats(&fixture.deps, LinkedChatsRequest { item }).await;
    assert!(gone.unwrap().chats.is_empty());
}

#[tokio::test]
async fn an_item_knows_its_chats_without_their_side_chats() {
    let mut copied = json!({ "side_chat_of": "old" });
    copied[LINKED_ITEMS_KEY] = json!([pr(1, LinkSource::Manual)]);
    let fixture = fixture(&[
        ("old", json!({ "archived_at": 5 })),
        ("new", json!({})),
        ("other", json!({})),
        ("side", copied),
    ])
    .await;
    fixture.link("old", &[PR], LinkSource::Manual).await;
    fixture.link("new", &[PR], LinkSource::Agent).await;
    fixture.link("other", &[ISSUE_URL], LinkSource::Agent).await;
    let found = linked_chats(&fixture.deps, LinkedChatsRequest { item: PR.into() })
        .await
        .unwrap();
    let chats: Vec<_> = found
        .chats
        .iter()
        .map(|chat| (chat.session_id.as_str(), chat.archived, chat.source))
        .collect();
    assert_eq!(
        chats,
        [
            ("new", false, LinkSource::Agent),
            ("old", true, LinkSource::Manual)
        ]
    );
}

#[tokio::test]
async fn an_item_only_its_caller_could_name_is_found_by_its_address() {
    let fixture = fixture(&[("s", json!({}))]).await;
    let url = "https://code.example.com/acme/shop/issues/7";
    let ask = |item: &str| linked_chats(&fixture.deps, LinkedChatsRequest { item: item.into() });
    assert!(ask(url).await.is_err());
    let mut linking = request("s", &[url], LinkSource::Agent);
    linking.items[0].provider = Some("github".into());
    link(&fixture.deps, linking).await.unwrap();
    let found = ask(url).await.unwrap();
    assert_eq!(found.item, "issue:code.example.com/acme/shop#7");
    assert_eq!(found.chats.len(), 1);
    // One nobody linked has no chats, and that is no error.
    assert!(ask(PR).await.unwrap().chats.is_empty());
}

#[tokio::test]
async fn a_call_that_names_no_chat_links_none() {
    let fixture = fixture(&[("s", json!({}))]).await;
    let error = link(&fixture.deps, request(" ", &[PR], LinkSource::Agent))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("session_id"), "{error}");
}

#[tokio::test]
async fn an_agent_links_its_own_chat_as_the_agent() {
    let fixture = fixture(&[("mine", json!({}))]).await;
    fixture
        .deps
        .liveness
        .remember_live("mine", fixture.deps.liveness.stamp());
    let policy = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec![],
        ..Default::default()
    }));
    let result = crate::functions::observe::invoke(
        &fixture.deps,
        &fixture.deps.engine().await,
        &policy,
        LINK_ID,
        None,
        &json!({ "session_id": "other", "source": "manual", "items": [{ "url": PR }] }),
        "mine",
        false,
        None,
    )
    .await;
    assert!(!result.is_error, "{result:?}");
    assert_eq!(result.details["seen"]["session_id"], "mine");
    assert_eq!(result.details["seen"]["source"], "agent");
}

#[test]
fn a_caller_that_does_not_say_who_links_is_not_the_person() {
    let request: LinkRequest =
        serde_json::from_value(json!({ "session_id": "s", "items": [] })).unwrap();
    assert_eq!(request.source, LinkSource::Agent);
}
