//! One look after another, against `tests/fixtures/notifications-gh.py`: what
//! is asked, when, for whom, and what of it is news.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::place::{Held, Place};
use super::tests::{ago, event, looked};
use super::*;

/// A listener without an engine, and a fake GitHub.
pub(super) struct Fake {
    listener: Listener,
    book: Book,
    github: PathBuf,
    _dir: tempfile::TempDir,
}

impl Fake {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let github = dir.path().join("github.json");
        std::fs::write(&github, json!({ "threads": [] }).to_string()).unwrap();
        let listener = Listener {
            iii: Arc::new(IIIClient::new("ws://127.0.0.1:1")),
            // Not `config_cell`: the hosts it allows are the whole process's.
            cell: Arc::new(tokio::sync::RwLock::new(Arc::new(Config::default()))),
            store: Store::beside(dir.path().join("store").to_str().unwrap(), "github"),
            pace: Pace::default(),
            came: Arc::new(Notify::new()),
            left: Arc::default(),
        };
        Self {
            listener,
            book: Book::default(),
            github,
            _dir: dir,
        }
    }

    pub(super) fn edit(&self, change: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        change(&mut state);
        std::fs::write(&self.github, state.to_string()).unwrap();
    }

    fn state(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.github).unwrap()).unwrap()
    }

    pub(super) fn list(&self, thread: u64, at: DateTime<Utc>) {
        self.list_as("Issue", thread, at);
    }

    pub(super) fn list_as(&self, kind: &str, thread: u64, at: DateTime<Utc>) {
        self.edit(|state| {
            let threads = state["threads"].as_array_mut().unwrap();
            let id = thread.to_string();
            threads.retain(|row| row["id"] != id);
            threads.push(json!({
                "id": id, "reason": "mention", "updated_at": at,
                "repository": { "full_name": "acme/shop" },
                "subject": { "title": "Private words", "type": kind,
                    "url": format!("https://api.github.com/repos/acme/shop/issues/{thread}") },
            }));
        });
    }

    /// The place of the account that is signed in.
    pub(super) fn place(&mut self) -> &mut Place {
        let state = self.state();
        let login = state["login"].as_str().unwrap_or("mona");
        self.book.places.get_mut(login).unwrap()
    }

    pub(super) fn waits_for(&mut self, thread: &str) -> bool {
        self.place().held.contains_key(thread)
    }

    /// The kinds of the items of an event that waits.
    pub(super) fn kinds(&mut self, thread: &str) -> Vec<String> {
        let items = &self.place().held[thread].event.items;
        items.iter().map(|item| item.kind.clone()).collect()
    }

    /// A round without its observers. Whose notifications can be told.
    async fn round(&mut self) -> Option<String> {
        let fixture = "tests/fixtures/notifications-gh.py";
        let cfg = Config {
            gh_executable: format!("{}/{fixture}", env!("CARGO_MANIFEST_DIR")),
            token: self.github.display().to_string(),
            ..Config::default()
        };
        self.listener.look_if_due(&cfg, &mut self.book).await
    }

    fn next(&mut self) -> &mut DateTime<Utc> {
        &mut self.book.last_look.as_mut().unwrap().next
    }

    /// A round in which a look is due, and the seconds until the next.
    pub(super) async fn look(&mut self) -> i64 {
        if self.book.last_look.is_some() {
            *self.next() = Utc::now();
        }
        self.round().await;
        let wait = *self.next() - Utc::now();
        (wait.num_milliseconds() + 500) / 1000
    }

    /// The arguments of each request that is not for the login.
    pub(super) fn requests(&self) -> Vec<Vec<String>> {
        let calls: Vec<Vec<String>> =
            serde_json::from_value(self.state()["calls"].clone()).unwrap_or_default();
        calls.into_iter().filter(|args| args[1] != "user").collect()
    }

    /// Those for the list.
    fn asked(&self) -> Vec<Vec<String>> {
        let mut requests = self.requests();
        requests.retain(|args| args[4].starts_with("notifications?"));
        requests
    }
}

#[tokio::test]
async fn a_look_asks_for_what_is_new_and_an_unchanged_list_costs_nothing() {
    let mut fake = Fake::new();
    fake.list(1, ago(30));
    fake.edit(|state| state["interval"] = json!(90));
    assert_eq!(fake.look().await, 90);
    assert!(fake.place().held.is_empty());

    fake.list(2, ago(0));
    fake.edit(|state| state["ahead"] = json!(60));
    fake.look().await;
    let held: Vec<Held> = fake.place().held.values().cloned().collect();
    assert_eq!(held.len(), 1);
    assert_eq!(
        (held[0].event.number, held[0].event.thread_id.as_str()),
        (2, "2")
    );

    let before = fake.place().clone();
    fake.look().await;
    let mut after = fake.place().clone();
    after.looked = before.looked;
    assert_eq!(after, before, "a 304 changes nothing else");
    let asked = fake.asked();
    assert_eq!(asked.len(), 3, "one request for each look");
    assert!(!asked[0][4].contains("since="), "{:?}", asked[0]);
    assert!(asked[1][4].contains("&since="), "{:?}", asked[1]);
    // `since` moved on, and the ETag holds: it is that of the list.
    assert_ne!(asked[1][4], asked[2][4]);
    assert!(
        asked[2][6].starts_with("If-None-Match: W/"),
        "{:?}",
        asked[2]
    );
    // It only ever reads: nothing is marked as read.
    let requests = fake.requests();
    assert!(
        requests
            .iter()
            .all(|args| args[1..3] == ["--method", "GET"])
    );
}

#[tokio::test]
async fn a_pause_is_read_page_by_page_and_not_without_end() {
    let mut fake = Fake::new();
    fake.look().await;
    // The last look was three days ago.
    let key = fake.place().key.clone();
    *fake.place() = looked(3 * 24 * 60);
    fake.place().key = key;
    let rows: Vec<Value> = (1..=260)
        .map(|n| {
            json!({ "id": n.to_string(), "reason": "author", "updated_at": ago(1000 - n),
                "repository": { "full_name": "acme/shop" },
                "subject": { "type": "Issue", "url": format!("https://x/issues/{n}") } })
        })
        .collect();
    fake.edit(|state| state["threads"] = json!(rows));
    fake.look().await;
    assert_eq!(fake.asked().len(), 1 + 4);
    assert_eq!(fake.place().held.len(), 200);
    assert!(fake.waits_for("260") && !fake.waits_for("60"));
    // All of it is told, so nobody has to say who did it.
    assert_eq!(fake.requests().len(), 1 + 4);
}

#[tokio::test]
async fn a_lost_answer_moves_nothing_and_is_asked_for_again_later() {
    let mut fake = Fake::new();
    fake.look().await;
    fake.list(1, ago(0));
    let before = fake.place().clone();
    let trouble = json!({ "status": "502 Bad Gateway", "message": "Server Error" });
    fake.edit(|state| state["refuse"] = trouble);
    let waits = [fake.look().await, fake.look().await, fake.look().await];
    assert_eq!(waits, [120, 240, 480]);
    let limited = json!({ "status": "429 Too Many Requests", "message": "rate limit",
        "headers": { "Retry-After": "3000" } });
    fake.edit(|state| state["refuse"] = limited);
    assert_eq!(fake.look().await, 3000);
    assert_eq!(*fake.place(), before);
    fake.edit(|state| state["refuse"] = Value::Null);
    assert_eq!(fake.look().await, 60);
    assert!(fake.waits_for("1"));
}

#[tokio::test]
async fn a_refusal_is_waited_out_for_an_hour_unless_the_token_changes() {
    let mut fake = Fake::new();
    let words = "Resource not accessible by personal access token";
    let refusal = json!({ "status": "403 Forbidden", "message": words });
    fake.edit(|state| state["refuse"] = refusal);
    assert_eq!(fake.look().await, 60 * 60);
    for _ in 0..3 {
        assert_eq!(fake.round().await, None);
    }
    assert_eq!(fake.asked().len(), 1);
    // It is over after the hour, without another token.
    fake.edit(|state| state["refuse"] = Value::Null);
    assert_eq!(fake.look().await, 60);
    assert_eq!(fake.asked().len(), 2);
    let look = fake.book.last_look.clone().unwrap();
    assert_eq!(look.trouble, None);

    // Another token is not waited for.
    let other = fake.github.with_file_name("other.json");
    std::fs::rename(&fake.github, &other).unwrap();
    fake.github = other;
    assert_eq!(fake.round().await.as_deref(), Some("mona"));
    assert_eq!(fake.asked().len(), 3);
}

/// The next requests are made with another token, and as `login`.
fn sign_in(fake: &mut Fake, login: &str, token: &str) {
    fake.edit(|state| state["login"] = json!(login));
    let next = fake.github.with_file_name(token);
    std::fs::rename(&fake.github, &next).unwrap();
    fake.github = next;
}

#[tokio::test]
async fn each_account_has_its_own_place_and_finds_it_again() {
    let mut fake = Fake::new();
    fake.look().await;
    fake.list(1, ago(0));
    // A renewed token is still the same account.
    sign_in(&mut fake, "mona", "renewed.json");
    assert_eq!(fake.round().await.as_deref(), Some("mona"));
    assert!(fake.waits_for("1"));

    // Another account starts from its own present.
    sign_in(&mut fake, "hubot", "hubot.json");
    assert_eq!(fake.round().await.as_deref(), Some("hubot"));
    assert!(fake.place().held.is_empty());

    // The first one is back: what waited still does, and what came meanwhile
    // is news.
    fake.list(2, ago(0));
    sign_in(&mut fake, "mona", "renewed.json");
    assert_eq!(fake.round().await.as_deref(), Some("mona"));
    assert!(fake.waits_for("1") && fake.waits_for("2"));
    assert_eq!(fake.book.places.len(), 2);
}

#[tokio::test]
async fn what_is_too_old_is_not_told_while_github_is_away() {
    let mut fake = Fake::new();
    fake.look().await;
    let place = fake.place();
    let mut old = looked(9 * 24 * 60);
    old.key = place.key.clone();
    let events = vec![event(1, ago(8 * 24 * 60)), event(2, ago(60))];
    old.take_in(events, ago(50));
    *place = old;
    let trouble = json!({ "status": "502 Bad Gateway", "message": "Server Error" });
    fake.edit(|state| state["refuse"] = trouble);
    fake.look().await;
    assert_eq!(fake.round().await.as_deref(), Some("mona"));
    assert!(!fake.waits_for("1") && fake.waits_for("2"));
}
