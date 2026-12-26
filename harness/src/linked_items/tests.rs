//! The links of a chat over an isolated SDK transport: a fake engine with an
//! in-memory session store. No live engine.

use super::*;
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::Message;

mod branching;
mod creating;
mod refreshing;

// ── addresses ──

fn read(url: &str) -> Option<LinkedItem> {
    LinkItemInput {
        url: Some(url.into()),
        ..LinkItemInput::default()
    }
    .into_item(LinkSource::Manual, 7)
    .ok()
}

#[test]
fn an_address_names_its_item() {
    for (url, id, provider, label, own) in [
        (
            "https://github.com/Acme/Shop/pull/482/files#diff-1",
            "pull_request:github.com/acme/shop#482",
            "github",
            "#482",
            "https://github.com/Acme/Shop/pull/482",
        ),
        (
            "https://github.com/acme/shop/issues/7?x=1",
            "issue:github.com/acme/shop#7",
            "github",
            "#7",
            "https://github.com/acme/shop/issues/7",
        ),
        (
            "https://code.example.com:8443/acme/shop/pull/3",
            "pull_request:code.example.com:8443/acme/shop#3",
            "github",
            "#3",
            "https://code.example.com:8443/acme/shop/pull/3",
        ),
        (
            "https://gitlab.example.com/a/b/shop/-/merge_requests/12/diffs",
            "pull_request:gitlab.example.com/a/b/shop#12",
            "gitlab",
            "!12",
            "https://gitlab.example.com/a/b/shop/-/merge_requests/12",
        ),
        (
            "https://code.example.com/a/shop/-/issues/incident/5",
            "issue:code.example.com/a/shop#5",
            "gitlab",
            "#5",
            "https://code.example.com/a/shop/-/issues/5",
        ),
        (
            "https://gitlab.com/a/shop/-/work_items/5",
            "issue:gitlab.com/a/shop#5",
            "gitlab",
            "#5",
            "https://gitlab.com/a/shop/-/work_items/5",
        ),
        (
            "https://bitbucket.org/acme/shop/pull-requests/9/diff",
            "pull_request:bitbucket.org/acme/shop#9",
            "bitbucket",
            "#9",
            "https://bitbucket.org/acme/shop/pull-requests/9",
        ),
        (
            "https://code.example.com/git/projects/SHOP/repos/till/pull-requests/12/overview",
            "pull_request:code.example.com/git/shop/till#12",
            "bitbucket",
            "#12",
            "https://code.example.com/git/projects/SHOP/repos/till/pull-requests/12",
        ),
        (
            "https://code.example.com/repos/projects/SHOP/repos/till/pull-requests/12",
            "pull_request:code.example.com/repos/shop/till#12",
            "bitbucket",
            "#12",
            "https://code.example.com/repos/projects/SHOP/repos/till/pull-requests/12",
        ),
        (
            "https://code.example.com/users/ada/repos/till/pull-requests/3",
            "pull_request:code.example.com/~ada/till#3",
            "bitbucket",
            "#3",
            "https://code.example.com/users/ada/repos/till/pull-requests/3",
        ),
        (
            "https://codeberg.org/acme/shop/issues/4",
            "issue:codeberg.org/acme/shop#4",
            "forgejo",
            "#4",
            "https://codeberg.org/acme/shop/issues/4",
        ),
        (
            "https://acme.atlassian.net/browse/shop-7?focusedCommentId=1",
            "issue:acme.atlassian.net/shop#shop-7",
            "jira",
            "SHOP-7",
            "https://acme.atlassian.net/browse/SHOP-7",
        ),
        (
            "https://acme.atlassian.net/jira/software/projects/SHOP/boards/1?selectedIssue=SHOP-7",
            "issue:acme.atlassian.net/shop#shop-7",
            "jira",
            "SHOP-7",
            "https://acme.atlassian.net/browse/SHOP-7",
        ),
        (
            "https://acme.atlassian.net/jira/software/c/projects/SHOP/issues/SHOP-7",
            "issue:acme.atlassian.net/shop#shop-7",
            "jira",
            "SHOP-7",
            "https://acme.atlassian.net/browse/SHOP-7",
        ),
        (
            "https://acme.atlassian.net/jira/core/projects/SHOP/issues/?selectedIssue=shop-7",
            "issue:acme.atlassian.net/shop#shop-7",
            "jira",
            "SHOP-7",
            "https://acme.atlassian.net/browse/SHOP-7",
        ),
        (
            "http://jira.example.com/jira/browse/SHOP-7",
            "issue:jira.example.com/jira/shop#shop-7",
            "jira",
            "SHOP-7",
            "http://jira.example.com/jira/browse/SHOP-7",
        ),
        (
            "https://linear.app/acme/issue/ENG-123/fix-the-till",
            "issue:linear.app/acme#eng-123",
            "linear",
            "ENG-123",
            "https://linear.app/acme/issue/ENG-123",
        ),
    ] {
        let item = read(url).unwrap_or_else(|| panic!("{url} names an item"));
        assert_eq!(item.id, id, "{url}");
        assert_eq!(item.provider, provider, "{url}");
        assert_eq!(item.label, label, "{url}");
        assert_eq!(item.url.as_deref(), Some(own), "{url}");
        // The page it names is the same item.
        assert_eq!(read(own).map(|again| again.id), Some(item.id), "{url}");
    }
}

#[test]
fn an_address_that_names_no_item_is_refused() {
    for url in [
        "https://github.com/acme/shop",
        "https://github.com/acme/shop/pulls",
        "https://github.com/acme/shop/pull/0",
        "https://github.com/acme/shop/pull/7a",
        // Anybody's path, on a host that says nothing.
        "https://example.com/acme/shop/issues/7",
        // A group's own work item, such as an epic.
        "https://gitlab.com/groups/acme/shop/-/work_items/5",
        // GitHub's list of them, not one.
        "https://github.com/acme/shop/pulls/7",
        // A file of a self-hosted Bitbucket.
        "https://code.example.com/projects/SHOP/repos/till/browse/release-7",
        "https://notlinear.app/acme/issue/ENG-1",
        "https://example.com/browse/main",
        "https://example.com/?selectedIssue=SHOP-7",
        "https://example.com/jira/software/c/projects/SHOP/issues/SHOP-7",
        "https://acme.atlassian.net/jira/software/c/projects/SHOP/issues",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "acme/shop#7",
    ] {
        assert!(read(url).is_none(), "{url}");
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
    links.link(vec![first]).unwrap();
    let mut again = pr(1, LinkSource::Created);
    again.linked_at_ms = 99;
    again.state = Some(ItemState {
        category: StateCategory::Merged,
        name: None,
    });
    links.link(vec![again]).unwrap();
    let [item] = links.items.as_slice() else {
        panic!("one item: {:?}", links.items)
    };
    assert_eq!(item.title.as_deref(), Some("Fix the till"));
    assert_eq!(item.stack, stack("shop-7", 2, Some(1)));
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
        format!("issue:kanban#{}", "x".repeat(2_000)),
        "issue:kanban#a\nb".into(),
        "issue:kanban".into(),
        String::new(),
    ] {
        let error = id_of(&bad, &[]).unwrap_err().to_string();
        assert!(error.len() < 300, "{error}");
    }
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
type Meanwhile = Box<dyn FnOnce(&mut Sessions) + Send>;

/// What stands in for the workers that read items.
#[derive(Default)]
struct Readers {
    /// By function id. One that isn't here fails.
    replies: BTreeMap<String, Reply>,
    /// Each call's function and request, in order.
    calls: Vec<(String, Value)>,
    /// Happens to the sessions while the next call is out.
    meanwhile: Option<Meanwhile>,
}

enum Reply {
    Answer(Value),
    Fails,
    Never,
}

struct Fixture {
    deps: Deps,
    sessions: Store,
    patches: Arc<Mutex<Vec<Value>>>,
    readers: Arc<Mutex<Readers>>,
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
    let patches = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (shared, written) = (store.clone(), patches.clone());
    let readers = Arc::new(Mutex::new(Readers::default()));
    let asked = readers.clone();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                continue;
            }
            let data = &msg["data"];
            let id = data["session_id"].as_str().unwrap_or_default();
            let mut failed = false;
            let result = {
                let mut store = shared.lock().unwrap();
                match msg["function_id"].as_str().unwrap() {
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
                        json!({ "sessions": store.values().collect::<Vec<_>>() })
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
                    reader if reader.contains("::linked-items::") || reader == "shell::exec" => {
                        // Of a command, by its first word: `shell::exec remote`.
                        let word = data["args"][0].as_str();
                        let reader = word.map_or(reader.into(), |word| format!("{reader} {word}"));
                        let mut readers = asked.lock().unwrap();
                        readers.calls.push((reader.clone(), data.clone()));
                        if let Some(meanwhile) = readers.meanwhile.take() {
                            meanwhile(&mut store);
                        }
                        match readers.replies.get(&reader) {
                            Some(Reply::Answer(answer)) => answer.clone(),
                            Some(Reply::Never) => continue,
                            Some(Reply::Fails) | None => {
                                failed = true;
                                Value::Null
                            }
                        }
                    }
                    _ => json!({ "swapped": true, "workers": [] }),
                }
            };
            let mut reply = json!({ "type": "invocationresult", "function_id": msg["function_id"],
                "invocation_id": msg["invocation_id"] });
            if failed {
                reply["error"] = json!({ "code": "refused", "message": "no login" });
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
    Fixture {
        deps,
        sessions: store,
        patches,
        readers,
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
    for chat in found.unwrap().chats {
        let items = Links::read(fixture.metadata(&chat.session_id).as_object().unwrap()).items;
        assert_eq!(chat.item, items[0].id);
    }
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
        expose: Default::default(),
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
