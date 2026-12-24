//! What the workers say about linked items, and what of it is stored.

use std::time::{Duration, Instant};

use super::*;
use crate::linked_items::refresh;

const GITHUB: &str = "github::linked-items::read";
const GITLAB: &str = "gitlab::linked-items::read";
const MINUTE: Duration = Duration::from_secs(60);

/// The chat `s` with these items, and the workers that read items.
async fn chat(items: Vec<LinkedItem>, replies: Vec<(&str, Reply)>) -> Fixture {
    let fixture = fixture(&[
        ("s", json!({ LINKED_ITEMS_KEY: items })),
        ("child", json!({ "parent_session_id": "s" })),
    ])
    .await;
    register(&fixture, replies).await;
    fixture
}

pub(super) async fn register(fixture: &Fixture, replies: Vec<(&str, Reply)>) {
    let listed = replies
        .iter()
        .map(|(id, _)| crate::clients::FunctionDescriptor {
            function_id: id.split(' ').next().unwrap_or(id).to_string(),
            namespace: "default".into(),
            description: None,
            parameters: None,
        });
    crate::discovery::apply(&fixture.deps.functions, listed.collect()).await;
    let replies = replies
        .into_iter()
        .map(|(id, reply)| (id.to_string(), reply));
    fixture.readers.lock().unwrap().replies = replies.collect();
}

impl Fixture {
    async fn read_at(&self, asked: Instant, fresh: Duration) {
        refresh::read(&self.deps, "s", asked, fresh).await.unwrap();
    }

    async fn read_now(&self) {
        self.read_at(Instant::now(), Duration::ZERO).await;
    }

    fn items(&self) -> Vec<LinkedItem> {
        Links::read(self.metadata("s").as_object().unwrap()).items
    }

    fn writes(&self) -> usize {
        self.patches.lock().unwrap().len()
    }

    /// The keys each call asked for.
    fn asked(&self) -> Vec<Vec<String>> {
        let readers = self.readers.lock().unwrap();
        let keys = |request: &Value| -> Vec<String> {
            let items = request["items"].as_array().unwrap().iter();
            items
                .map(|item| item["key"].as_str().unwrap().to_string())
                .collect()
        };
        readers
            .calls
            .iter()
            .map(|(_, request)| keys(request))
            .collect()
    }

    fn meanwhile(&self, change: impl FnOnce(&mut Sessions) + Send + 'static) {
        self.readers.lock().unwrap().meanwhile = Some(Box::new(change));
    }

    /// What happens in the background, within ten seconds.
    async fn until(&self, done: impl Fn(&Self) -> bool) {
        for _ in 0..1_000 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("not within ten seconds: {:?}", self.items());
    }
}

fn in_state(mut item: LinkedItem, category: StateCategory) -> LinkedItem {
    item.state = Some(ItemState {
        category,
        name: None,
    });
    item
}

fn open(n: u64) -> LinkedItem {
    in_state(pr(n, LinkSource::Manual), StateCategory::Open)
}

/// One of GitLab, whose worker is another.
fn on_gitlab() -> LinkedItem {
    read(ISSUE_URL).unwrap()
}

fn says(item: &LinkedItem, title: &str, category: &str) -> Value {
    json!({ "id": item.id, "title": title, "state": { "category": category } })
}

fn answer(items: Vec<Value>) -> Reply {
    Reply::Answer(json!({ "items": items }))
}

fn titled(fixture: &Fixture, at: usize) -> Option<String> {
    fixture.items()[at].title.clone()
}

#[tokio::test]
async fn what_changed_is_stored_with_one_quiet_write_and_nothing_else_with_none() {
    let mut said = says(&open(1), " Fix\nthe till ", "open");
    said["state"]["name"] = json!("In\nreview");
    said["checks"] = json!({ "total": 3, "passed": 2, "failed": 0, "running": 1 });
    said["stack"] = json!({ "id": "shop-7", "size": 2, "position": 1 });
    let second = says(&open(2), "Count the change", "merged");
    let fixture = chat(
        vec![open(1), open(2)],
        vec![(GITHUB, answer(vec![said, second]))],
    )
    .await;
    fixture.read_now().await;

    let items = fixture.items();
    let mut wanted = open(1);
    wanted.title = Some("Fix the till".into());
    wanted.state.as_mut().unwrap().name = Some("In review".into());
    wanted.checks = Some(ItemChecks {
        total: 3,
        passed: 2,
        failed: 0,
        running: 1,
    });
    wanted.stack = stack("shop-7", 2, Some(1));
    assert_eq!(items[0], wanted);
    assert_eq!(items[1].title.as_deref(), Some("Count the change"));
    let asked = fixture.readers.lock().unwrap().calls[0].1["items"][0].clone();
    assert_eq!(
        asked,
        json!({ "id": "pull_request:github.com/acme/shop#1", "kind": "pull_request",
                "host": "github.com", "scope": "acme/shop", "key": "1" })
    );
    assert_eq!(fixture.writes(), 1);
    assert_eq!(fixture.patches.lock().unwrap()[0]["touch"], json!(false));

    // The same answer again.
    fixture.read_now().await;
    assert_eq!(fixture.asked().len(), 2);
    assert_eq!(fixture.writes(), 1);
}

#[tokio::test]
async fn a_look_reads_again_after_two_minutes_and_one_reading_serves_all_who_asked_before() {
    let fixture = chat(vec![open(1)], vec![(GITHUB, answer(vec![]))]).await;
    let start = Instant::now();
    let two = MINUTE * 2;
    for (after, fresh, calls) in [
        (MINUTE, two, 1),
        (two, two, 1),
        // A link or a turn's end doesn't wait.
        (two, Duration::ZERO, 2),
        // Asked before that one began.
        (MINUTE, Duration::ZERO, 2),
        (MINUTE * 5, two, 3),
    ] {
        fixture.read_at(start + after, fresh).await;
        assert_eq!(fixture.asked().len(), calls, "{after:?} {fresh:?}");
    }
}

#[tokio::test]
async fn readings_asked_for_at_once_are_one() {
    let fixture = chat(vec![open(1)], vec![(GITHUB, answer(vec![]))]).await;
    let now = Instant::now();
    futures_util::future::join_all((0..8).map(|_| fixture.read_at(now, Duration::ZERO))).await;
    assert_eq!(fixture.asked().len(), 1);
}

#[tokio::test]
async fn a_finished_item_is_read_again_after_an_hour() {
    let merged = in_state(pr(2, LinkSource::Agent), StateCategory::Merged);
    let said = vec![
        says(&open(1), "One", "open"),
        says(&merged, "Two", "merged"),
    ];
    let fixture = chat(vec![open(1), merged], vec![(GITHUB, answer(said))]).await;
    let start = Instant::now();
    // What a caller called merged is read once.
    for minutes in [0, 1, 59, 61] {
        fixture
            .read_at(start + MINUTE * minutes, Duration::ZERO)
            .await;
    }
    assert_eq!(
        fixture.asked(),
        [vec!["1", "2"], vec!["1"], vec!["1"], vec!["1", "2"]]
    );
}

#[tokio::test]
async fn a_finished_item_the_worker_left_out_is_asked_for_again() {
    let merged = in_state(pr(1, LinkSource::Agent), StateCategory::Merged);
    let fixture = chat(vec![merged], vec![(GITHUB, answer(vec![]))]).await;
    let start = Instant::now();
    for minutes in [0, 1] {
        fixture
            .read_at(start + MINUTE * minutes, Duration::ZERO)
            .await;
    }
    assert_eq!(fixture.asked(), [["1"], ["1"]]);
}

#[tokio::test]
async fn an_item_unlinked_during_the_reading_stays_unlinked() {
    let said = vec![says(&open(1), "One", "open"), says(&open(2), "Two", "open")];
    let fixture = chat(vec![open(1), open(2)], vec![(GITHUB, answer(said))]).await;
    fixture.meanwhile(|sessions| {
        let session = sessions.get_mut("s").unwrap();
        session["metadata"][LINKED_ITEMS_KEY] = json!([open(2)]);
    });
    fixture.read_now().await;
    let items = fixture.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title.as_deref(), Some("Two"));
}

#[tokio::test]
async fn what_a_caller_said_during_the_reading_stays() {
    let said = vec![says(&open(1), "One", "open"), says(&open(2), "Two", "open")];
    let fixture = chat(vec![open(1), open(2)], vec![(GITHUB, answer(said))]).await;
    fixture.meanwhile(|sessions| {
        let session = sessions.get_mut("s").unwrap();
        session["metadata"][LINKED_ITEMS_KEY][0]["state"] = json!({ "category": "merged" });
    });
    fixture.read_now().await;
    let items = fixture.items();
    assert_eq!(items[0], in_state(open(1), StateCategory::Merged));
    assert_eq!(items[1].title.as_deref(), Some("Two"));
}

#[tokio::test]
async fn a_worker_that_fails_leaves_its_items_and_the_others_are_read() {
    let said = answer(vec![says(&open(1), "One", "open")]);
    let fixture = chat(
        vec![on_gitlab(), open(1)],
        vec![(GITHUB, said), (GITLAB, Reply::Fails)],
    )
    .await;
    fixture.read_now().await;
    assert_eq!(fixture.asked().len(), 2);
    assert_eq!(fixture.items()[0], on_gitlab());
    assert_eq!(titled(&fixture, 1).as_deref(), Some("One"));
}

#[tokio::test]
async fn a_worker_that_does_not_answer_holds_up_no_other() {
    let said = answer(vec![says(&open(1), "One", "open")]);
    let fixture = chat(
        vec![on_gitlab(), open(1)],
        vec![(GITHUB, said), (GITLAB, Reply::Never)],
    )
    .await;
    refresh::soon(&fixture.deps, "s");
    fixture
        .until(|fixture| titled(fixture, 1).as_deref() == Some("One"))
        .await;
    assert_eq!(fixture.items()[0], on_gitlab());
    // Nor in the next reading, while the first still waits.
    refresh::soon(&fixture.deps, "s");
    let asked_twice = |fixture: &Fixture| {
        let readers = fixture.readers.lock().unwrap();
        readers.calls.iter().filter(|(id, _)| id == GITHUB).count() == 2
    };
    fixture.until(asked_twice).await;
}

#[tokio::test]
async fn only_a_registered_reader_is_called() {
    let said = answer(vec![says(&open(1), "One", "open")]);
    let fixture = chat(vec![on_gitlab(), open(1)], vec![(GITHUB, said)]).await;
    fixture.read_now().await;
    assert_eq!(fixture.asked(), [["1"]]);
    assert_eq!(fixture.items()[0], on_gitlab());
    // Nobody reads anything.
    register(&fixture, vec![("github::item", Reply::Fails)]).await;
    fixture.read_now().await;
    assert_eq!(fixture.asked().len(), 1);
}

#[tokio::test]
async fn a_provider_that_is_no_name_reaches_no_call() {
    let providers = ["", " github", "GitHub", "github::exec", "1st", "a b"];
    let items = providers.iter().zip(1..).map(|(provider, n)| {
        let mut item = open(n);
        item.provider = provider.to_string();
        item
    });
    let names: Vec<String> = providers
        .iter()
        .chain(&["github"])
        .map(|provider| format!("{provider}::linked-items::read"))
        .collect();
    let replies = names.iter().map(|name| (name.as_str(), answer(vec![])));
    let fixture = chat(items.collect(), replies.collect()).await;
    fixture.read_now().await;
    assert!(fixture.readers.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn more_than_fifty_items_are_two_calls_and_one_write() {
    let items: Vec<LinkedItem> = (1..=60).map(open).collect();
    let said = items.iter().map(|item| says(item, "Read", "open"));
    let said = answer(said.collect());
    let fixture = chat(items, vec![(GITHUB, said)]).await;
    fixture.read_now().await;
    let sizes: Vec<usize> = fixture.asked().iter().map(Vec::len).collect();
    assert_eq!(sizes, [50, 10]);
    assert_eq!(fixture.writes(), 1);
    assert!(
        fixture
            .items()
            .iter()
            .all(|item| item.title.as_deref() == Some("Read"))
    );
}

#[tokio::test]
async fn an_answer_is_outside_text() {
    let mut had = open(1);
    had.title = Some("Old".into());
    had.checks = Some(ItemChecks {
        total: 1,
        passed: 1,
        failed: 0,
        running: 0,
    });
    had.stack = stack("shop-7", 2, Some(1));
    let with = |key: &str, value: Value| {
        let mut said = says(&open(1), "New", "open");
        said[key] = value;
        said
    };
    // Without checks in the answer the old count is gone; the stack stays.
    let mut read = had.clone();
    read.title = Some("New".into());
    read.checks = None;
    let mut untitled = read.clone();
    untitled.title = Some("Old".into());
    let mut alone = read.clone();
    alone.stack = None;
    let mut cut = read.clone();
    cut.title = Some("x".repeat(300));
    for (said, wanted) in [
        (says(&open(1), "New", "open"), &read),
        (with("title", json!(" \n ")), &untitled),
        (with("title", json!("x".repeat(400))), &cut),
        (
            with(
                "checks",
                json!({ "total": 4, "passed": 1, "failed": 1, "running": 1 }),
            ),
            &read,
        ),
        (with("checks", json!("all green")), &read),
        (with("stack", Value::Null), &alone),
        (with("stack", json!({ "id": "", "size": 1 })), &read),
        (
            with("stack", json!({ "id": "a", "size": 2, "position": 3 })),
            &read,
        ),
        // Not as agreed, or of an item nobody asked for: nothing is known.
        (with("state", json!({ "category": "reverted" })), &had),
        (with("title", Value::Null), &had),
        (
            with("id", json!("pull_request:github.com/acme/shop#9")),
            &had,
        ),
        (json!("done"), &had),
    ] {
        let reply = answer(vec![said.clone()]);
        let fixture = chat(vec![had.clone()], vec![(GITHUB, reply)]).await;
        fixture.read_now().await;
        assert_eq!(fixture.items(), std::slice::from_ref(wanted), "{said}");
        assert_eq!(fixture.writes(), usize::from(*wanted != had), "{said}");
    }
}

#[tokio::test]
async fn an_answer_does_not_make_the_list_too_long_for_a_chat() {
    let mut links = Links::default();
    for n in 1..=40 {
        let mut item = open(n);
        item.url = Some(format!("https://example.com/{}", "x".repeat(2_000)));
        links.items.push(item);
        if !links.fits() {
            links.items.pop();
            break;
        }
    }
    // Filled up to less than the title that comes.
    while links.fits() {
        links.items[0].label.push_str(&"x".repeat(100));
    }
    let label = links.items[0].label.len() - 100;
    links.items[0].label.truncate(label);
    assert!(links.fits());
    let said = answer(vec![says(&open(2), &"x".repeat(300), "open")]);
    let fixture = chat(links.items.clone(), vec![(GITHUB, said)]).await;
    fixture.read_now().await;
    assert_eq!(fixture.items(), links.items);
    assert_eq!(fixture.writes(), 0);
}

#[tokio::test]
async fn linking_asks_the_worker_and_does_not_wait_for_it() {
    let fixture = fixture(&[("s", json!({}))]).await;
    register(&fixture, vec![(GITHUB, Reply::Never)]).await;
    let linked = tokio::time::timeout(
        Duration::from_secs(10),
        fixture.link("s", &[PR], LinkSource::Agent),
    );
    let linked = linked.await.expect("the link waits for nobody");
    assert_eq!(linked.items[0].title, None);
    fixture.until(|fixture| fixture.asked() == [["1"]]).await;
}

#[tokio::test]
async fn looking_at_a_sub_agent_reads_its_root() {
    let said = answer(vec![says(&open(1), "One", "open")]);
    let fixture = chat(vec![open(1)], vec![(GITHUB, said)]).await;
    let request = crate::context_items::ContextItemsRequest {
        session_id: "child".into(),
    };
    // What the pane shows besides is not this engine's.
    let _ = crate::context_items::handle(&fixture.deps, request).await;
    fixture
        .until(|fixture| titled(fixture, 0).as_deref() == Some("One"))
        .await;
}
