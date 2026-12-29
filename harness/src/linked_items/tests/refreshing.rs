//! What the workers say about linked items, and what of it is recorded.

use std::time::{Duration, Instant};

use super::*;
use crate::clients::session::PATCH_META_FN;
use crate::linked_items::refresh;

const GITHUB: &str = "github::linked-items::read";
const GITLAB: &str = "gitlab::linked-items::read";
const MINUTE: Duration = Duration::from_secs(60);

/// The chat `s` with these items, and the workers that read items.
async fn chat(items: Vec<LinkedItem>, replies: Vec<(&str, Reply)>) -> Fixture {
    let fixture = fixture(&[
        ("s", json!({})),
        ("child", json!({ "parent_session_id": "s" })),
    ])
    .await;
    fixture.give("s", &items);
    register(&fixture, replies).await;
    fixture
}

/// The functions that the engine lists.
pub(super) async fn list<'a>(fixture: &Fixture, functions: impl Iterator<Item = &'a str>) {
    let listed = functions.map(|id| crate::clients::FunctionDescriptor {
        function_id: id.split(' ').next().unwrap_or(id).to_string(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    });
    crate::discovery::apply(&fixture.deps.functions, listed.collect()).await;
}

pub(super) async fn register(fixture: &Fixture, replies: Vec<(&str, Reply)>) {
    let readers = replies.iter().map(|(id, _)| *id);
    list(fixture, readers.chain([PATCH_META_FN])).await;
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

    pub(super) fn items(&self) -> Vec<LinkedItem> {
        self.links("s").whole()
    }

    /// Writes to the metadata, writes to the record, and events.
    async fn writes(&self) -> [usize; 3] {
        let events = self.told().await.len();
        let [patches, recorded] =
            [&self.patches, &self.recorded].map(|all| all.lock().unwrap().len());
        [patches, recorded, events]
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

    fn meanwhile(&self, change: impl FnOnce(&mut Sessions, &mut Sessions) + Send + 'static) {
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

/// The cases that a worker's own tests can run too.
#[tokio::test]
async fn an_answer_is_taken_as_the_shared_cases_say() {
    let file: Value =
        serde_json::from_str(include_str!("../../../tests/golden/linked-items-read.json")).unwrap();
    for case in file["cases"].as_array().unwrap() {
        let name = &case["name"];
        let mut stored = serde_json::to_value(open(1)).unwrap();
        for (field, value) in case["stored"].as_object().unwrap() {
            stored[field] = value.clone();
        }
        let fixture = chat(
            vec![serde_json::from_value(stored).unwrap()],
            vec![(GITHUB, Reply::Answer(case["response"].clone()))],
        )
        .await;
        fixture.read_now().await;
        let now = serde_json::to_value(&fixture.items()[0]).unwrap();
        for (field, wanted) in case["then"].as_object().unwrap() {
            assert_eq!(
                now.get(field).unwrap_or(&Value::Null),
                wanted,
                "{name}: {field}"
            );
        }
        assert_eq!(fixture.readers.lock().unwrap().calls[0].1, file["request"]);
        let asked = file["request"]["items"].as_array().unwrap();
        let logged = json!(refresh::withheld(&case["response"], asked));
        let wanted = case.get("withheld").cloned().unwrap_or(json!([]));
        assert_eq!(logged, wanted, "{name}: withheld");
    }
}

#[tokio::test]
async fn an_answer_that_is_not_as_agreed_is_told_once_an_hour_for_each_chat_and_worker() {
    let wrong = |item: &LinkedItem| {
        let mut said = says(item, "Fix", "open");
        said["checks"] = json!({ "total": 9, "passed": 1, "failed": 0, "running": 0 });
        said
    };
    let fixture = chat(
        vec![open(1), on_gitlab()],
        vec![
            (GITHUB, answer(vec![wrong(&open(1))])),
            (GITLAB, answer(vec![says(&on_gitlab(), "Slow", "open")])),
        ],
    )
    .await;
    let asked = Instant::now();
    fixture.read_at(asked, Duration::ZERO).await;
    let readings = &fixture.deps.linked_readings;
    let github = refresh::key("s", GITHUB);
    assert!(!readings.tells(&github, asked + MINUTE), "the reading did");
    assert!(
        readings.tells(&github, asked + 60 * MINUTE),
        "an hour later"
    );
    assert!(
        readings.tells(&refresh::key("s", GITLAB), asked + MINUTE),
        "nothing was wrong there, so nothing was told"
    );
}

#[tokio::test]
async fn what_the_workers_login_may_not_see_keeps_what_it_had_and_is_told_once_an_hour() {
    let unseen = |id: &str| json!({ "id": id, "reason": "saml", "message": "Sign in to acme" });
    let answer =
        json!({ "items": [], "withheld": [unseen("issue:kanban#1"), unseen(&open(1).id)] });
    // One that nobody asked for is not counted, and an older worker has none.
    let asked = [json!({ "id": open(1).id })];
    assert_eq!(
        refresh::withheld(&answer, &asked),
        [format!("{}: saml", open(1).id)],
        "without the worker's own words"
    );
    assert!(refresh::withheld(&json!({ "items": [] }), &asked).is_empty());

    let fixture = chat(vec![open(1)], vec![(GITHUB, Reply::Answer(answer))]).await;
    let before = fixture.items();
    let asked = Instant::now();
    fixture.read_at(asked, Duration::ZERO).await;
    assert_eq!(fixture.items(), before);
    let readings = &fixture.deps.linked_readings;
    let key = refresh::key("s", GITHUB);
    assert!(!readings.tells(&key, asked + MINUTE), "the reading did");
    assert!(readings.tells(&key, asked + 60 * MINUTE), "an hour later");
}

#[test]
fn what_is_wrong_is_told_without_what_the_worker_said() {
    let secret = "https://user:token@ci.example.com/runs/7";
    let asked = open(1);
    let with = |field: &str| {
        let mut said = says(&asked, "Fix", "open");
        said[field] = json!(secret);
        said
    };
    let response = json!({ "items": [
        secret,
        says(&asked, "Fix", secret),
        with("state"),
        { "id": secret, "title": "Fix" },
        with("checks"),
        with("stack"),
        { "id": asked.id, "title": "Fix", "state": { "category": "open" }, "branch": [secret] },
    ] });
    let mut faults = Vec::new();
    let answers = refresh::taken(&response, &[json!({ "id": asked.id })], &mut faults);
    assert_eq!(faults.len(), 4, "{faults:?}");
    for answer in &answers {
        answer.on(&asked, &mut faults);
    }
    assert_eq!(faults.len(), 7, "{faults:?}");
    assert!(faults[1].contains(&asked.id) && faults[1].contains("`merged`"));
    assert!(faults[4].contains("`checks`") && faults[5].contains("`stack`"));
    assert!(faults[6].contains("`branch`"));
    assert!(
        !faults.iter().any(|fault| fault.contains("token")),
        "{faults:?}"
    );
}

#[tokio::test]
async fn an_answer_without_items_takes_nothing_away_and_is_told() {
    let fixture = chat(vec![open(1)], vec![(GITHUB, Reply::Answer(json!({})))]).await;
    let before = fixture.items();
    let asked = Instant::now();
    fixture.read_at(asked, Duration::ZERO).await;
    assert_eq!(fixture.items(), before);
    let key = refresh::key("s", GITHUB);
    assert!(!fixture.deps.linked_readings.tells(&key, asked + MINUTE));
}

#[tokio::test]
async fn what_was_read_is_recorded_with_one_write_and_told_when_it_changed() {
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
    let metadata = fixture.metadata("s");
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
    // The metadata still only names the items.
    assert_eq!(fixture.metadata("s"), metadata);
    assert_eq!(fixture.writes().await, [0, 1, 1]);
    let event = fixture.told().await[0].clone();
    let ids = [open(1).id, open(2).id];
    assert_eq!(event["session_id"], "s");
    assert_eq!(event["item_ids"], json!(ids));
    // Which items, and never how they stand.
    let says: Vec<&String> = event.as_object().unwrap().keys().collect();
    assert_eq!(says, ["event_id", "item_ids", "session_id", "timestamp"]);

    // The same answer again: only the time is new, and nobody has to know.
    let read_at = |fixture: &Fixture| fixture.links("s").standings[&ids[0]].read_at_ms;
    let first = read_at(&fixture);
    tokio::time::sleep(Duration::from_millis(5)).await;
    fixture.read_now().await;
    assert_eq!(fixture.asked().len(), 2);
    assert_eq!(fixture.items(), items);
    assert!(read_at(&fixture) > first);
    assert_eq!(fixture.writes().await, [0, 2, 1]);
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

/// Prevents: a pull request linked before there was a `branch` never gets one.
#[tokio::test]
async fn a_finished_item_without_a_branch_gets_it_at_the_next_reading() {
    let mut merged = in_state(pr(1, LinkSource::Agent), StateCategory::Merged);
    merged.title = Some("One".into());
    let mut said = says(&merged, "One", "merged");
    said["branch"] = json!("fix/till");
    let fixture = chat(vec![merged.clone()], vec![(GITHUB, answer(vec![said]))]).await;
    let start = Instant::now();
    fixture.read_at(start, Duration::ZERO).await;
    merged.branch = Some("fix/till".into());
    assert_eq!(fixture.items(), [merged]);
    // In the record only, and who shows the chat is told.
    assert_eq!(fixture.writes().await, [0, 1, 1]);
    assert_eq!(fixture.row("s")["items"][&open(1).id]["branch"], "fix/till");
    assert!(!fixture.metadata("s").to_string().contains("fix/till"));
    // It has it, and rests.
    fixture.read_at(start + MINUTE, Duration::ZERO).await;
    assert_eq!(fixture.asked().len(), 1);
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

/// How a caller calls the first one, and nothing about the rest.
async fn called(fixture: &Fixture, category: StateCategory) {
    let mut request = request("s", &[PR], LinkSource::Agent);
    request.items[0].state = in_state(open(1), category).state;
    link(&fixture.deps, request).await.unwrap();
}

#[tokio::test]
async fn an_item_a_caller_says_ended_otherwise_is_read_again() {
    let said = vec![says(&open(1), "One", "closed")];
    let fixture = chat(vec![open(1)], vec![(GITHUB, answer(said))]).await;
    let start = Instant::now();
    fixture.read_at(start, Duration::ZERO).await;
    // Without a reading of its own, which would be this one.
    let end = |category| {
        let mut rows = fixture.rows.lock().unwrap();
        let row = rows.get_mut("s").unwrap();
        row["items"][open(1).id]["state"] = json!({ "category": category });
    };
    for (minutes, category, calls) in [(1, "closed", 1), (2, "merged", 2), (3, "closed", 2)] {
        end(category);
        fixture
            .read_at(start + MINUTE * minutes, Duration::ZERO)
            .await;
        assert_eq!(fixture.asked().len(), calls, "{category}");
    }
}

#[tokio::test]
async fn an_answer_that_is_not_stored_is_asked_for_again() {
    let merged = in_state(pr(1, LinkSource::Agent), StateCategory::Merged);
    let said = vec![says(&merged, "One", "merged")];
    let fixture = chat(vec![merged], vec![(GITHUB, answer(said))]).await;
    let start = Instant::now();
    // The state worker can't store it.
    fixture.readers.lock().unwrap().full = true;
    fixture.read_at(start, Duration::ZERO).await;
    fixture.readers.lock().unwrap().full = false;
    // The item changed meanwhile, so the answer is not taken.
    fixture.meanwhile(|sessions, _| {
        let session = sessions.get_mut("s").unwrap();
        session["metadata"][LINKED_ITEMS_KEY][0]["title"] = json!("Mine");
    });
    for minutes in [1, 2, 3] {
        fixture
            .read_at(start + MINUTE * minutes, Duration::ZERO)
            .await;
    }
    assert_eq!(titled(&fixture, 0).as_deref(), Some("One"));
    // The fourth found it stored.
    assert_eq!(fixture.asked().len(), 3);
}

#[tokio::test]
async fn an_older_answer_is_not_put_over_an_item_linked_again_as_it_was() {
    let said = vec![says(&open(1), "One", "closed")];
    let fixture = chat(vec![open(1)], vec![(GITHUB, answer(said))]).await;
    let readings = fixture.deps.linked_readings.clone();
    fixture.meanwhile(move |_, _| readings.outdate("s", [open(1).id.as_str()].into_iter()));
    let start = Instant::now();
    fixture.read_at(start, Duration::ZERO).await;
    assert_eq!(fixture.items(), [open(1)]);
    // The reading that the link asked for says how it stands.
    fixture.read_at(start + MINUTE, Duration::ZERO).await;
    assert_eq!(
        fixture.items()[0].state.as_ref().unwrap().category,
        StateCategory::Closed
    );
}

#[tokio::test]
async fn linking_an_item_again_as_it_was_writes_nothing_and_outdates_what_is_being_read() {
    let fixture = chat(vec![open(1)], Vec::new()).await;
    let readings = &fixture.deps.linked_readings;
    let begun = Instant::now();
    assert!(readings.is_current("s", &open(1), begun));
    called(&fixture, StateCategory::Open).await;
    let [metadata, _, events] = fixture.writes().await;
    assert_eq!((metadata, events), (0, 0));
    assert!(!readings.is_current("s", &open(1), begun));
    assert!(readings.is_current("s", &open(1), Instant::now()));
    assert!(readings.is_current("other", &open(1), begun));
}

#[tokio::test]
async fn an_item_unlinked_during_the_reading_stays_unlinked() {
    let said = vec![says(&open(1), "One", "open"), says(&open(2), "Two", "open")];
    let fixture = chat(vec![open(1), open(2)], vec![(GITHUB, answer(said))]).await;
    fixture.meanwhile(|sessions, _| {
        let session = sessions.get_mut("s").unwrap();
        session["metadata"][LINKED_ITEMS_KEY] = json!([pr(2, LinkSource::Manual)]);
    });
    fixture.read_now().await;
    let items = fixture.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title.as_deref(), Some("Two"));
    assert!(fixture.row("s")["items"].get(open(1).id).is_none());
}

#[tokio::test]
async fn what_a_caller_said_during_the_reading_stays() {
    let said = vec![says(&open(1), "One", "open"), says(&open(2), "Two", "open")];
    let fixture = chat(vec![open(1), open(2)], vec![(GITHUB, answer(said))]).await;
    fixture.meanwhile(|_, rows| {
        let row = rows.get_mut("s").unwrap();
        row["items"][open(1).id]["state"] = json!({ "category": "merged" });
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
    assert_eq!(fixture.writes().await, [0, 1, 1]);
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
    had.branch = Some("fix/till".into());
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
    let mut moved = read.clone();
    moved.branch = Some("fix/till-2".into());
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
        (with("branch", json!(" fix/till-2 ")), &moved),
        (with("branch", json!("")), &read),
        (with("branch", json!("x".repeat(256))), &read),
        (with("branch", json!("fix/\u{1b}[2Jtill")), &read),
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
        let [metadata, _, events] = fixture.writes().await;
        assert_eq!(
            (metadata, events),
            (0, usize::from(*wanted != had)),
            "{said}"
        );
    }
}

#[tokio::test]
async fn a_list_as_long_as_a_chat_takes_is_read_too() {
    let mut links = Links::default();
    for n in 1..=40 {
        let mut item = pr(n, LinkSource::Manual);
        item.url = Some(format!("https://example.com/{}", "x".repeat(2_000)));
        links.items.push(item);
        if !links.fits() {
            links.items.pop();
            break;
        }
    }
    // Filled up: how the items stand doesn't count.
    while links.fits() {
        links.items[0].label.push_str(&"x".repeat(100));
    }
    let label = links.items[0].label.len() - 100;
    links.items[0].label.truncate(label);
    assert!(links.fits());
    let said = answer(vec![says(&open(2), &"x".repeat(300), "open")]);
    let fixture = chat(links.items.clone(), vec![(GITHUB, said)]).await;
    fixture.read_now().await;
    assert_eq!(fixture.items()[1].title, Some("x".repeat(300)));
    assert_eq!(fixture.links("s").items, links.items);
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
