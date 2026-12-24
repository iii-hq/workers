//! A mailbox, `state` and an observer to try watches on, on a clock the test
//! moves. The test file declares `mod imap` beside this one.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::imap::{Mail, Server};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use email::config::Limits;
use email::provider::imap::state_marks::StateBus;
use email::watch::event::{MailWatchEvent, WatchedMail};
use email::watch::folder::{Ask, Failure, Folders, Place, read};
use email::watch::functions::{WatchRequest, WatchResponse};
use email::watch::lost::Lost;
use email::watch::observers::{Audience, Outlet};
use email::watch::record::{Found, Watch};
use email::watch::store::{Store, WATCH_SCOPE};
use email::watch::watches::Watches;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

pub const OWN: &str = "help@example.com";
pub const ANNA: &str = "Anna <anna@example.com>";
pub const ASKED: &str = "In-Reply-To: <asked@example.com>";

/// What `email::message::on-event` was called with, and who observes it.
#[derive(Default)]
pub struct Told {
    /// Whether an observer names the watch.
    pub observed: AtomicBool,
    /// Whether that observer takes only the last event.
    pub only_last: AtomicBool,
    /// Whether one observes every watch.
    pub others: AtomicBool,
    pub fails: AtomicBool,
    pub events: Mutex<Vec<MailWatchEvent>>,
}

impl Told {
    fn by_whom(&self, last: bool) -> Audience {
        let takes_it = last || !self.only_last.load(Ordering::SeqCst);
        if self.observed.load(Ordering::SeqCst) && takes_it {
            Audience::Watcher
        } else if self.others.load(Ordering::SeqCst) {
            Audience::Others
        } else {
            Audience::Nobody
        }
    }
}

#[async_trait]
impl Outlet for Told {
    fn watched_by(&self, _watch: &Watch) -> Audience {
        self.by_whom(true)
    }
    fn audience(&self, event: &MailWatchEvent) -> Audience {
        self.by_whom(event.final_event)
    }
    async fn tell(&self, event: &MailWatchEvent) -> bool {
        if self.fails.load(Ordering::SeqCst) {
            return false;
        }
        self.events.lock().unwrap().push(event.clone());
        true
    }
}

/// The mailbox, over a new connection for each look.
pub struct Mailbox {
    pub server: Server,
    pub lost: Lost,
    pub looks: AtomicUsize,
}

#[async_trait]
impl Folders for Mailbox {
    async fn look(&self, place: &Place, asks: &[Ask]) -> (Vec<(String, Found)>, Option<Failure>) {
        self.looks.fetch_add(1, Ordering::SeqCst);
        let (client, stream) = tokio::io::duplex(64 * 1024);
        let server = self.server.clone();
        tokio::spawn(async move { server.serve(stream).await });
        let client = async_imap::Client::new(client);
        let Ok(mut session) = client.login("user", "pass").await else {
            let failure = Failure {
                code: "E614".into(),
                message: "no login".into(),
                refused: false,
            };
            return (Vec::new(), Some(failure));
        };
        let own = [OWN.to_string()];
        let (found, ended) = read(&mut session, place, &own, asks, &self.lost).await;
        (found, ended.err().map(Failure::from))
    }
    async fn limits(&self) -> Limits {
        Limits::default()
    }
}

/// `state`'s private namespace.
#[derive(Default)]
pub struct State {
    pub values: Mutex<BTreeMap<String, Value>>,
    pub down: AtomicBool,
    /// Runs once, while the next record is written.
    pub meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[async_trait]
impl StateBus for State {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Timeout);
        }
        let mut values = self.values.lock().unwrap();
        match function_id {
            "state::claim-namespace" => {
                assert_eq!(payload["scopes"], json!([WATCH_SCOPE]));
                Ok(json!({}))
            }
            "email::state::list" => Ok(values.values().cloned().collect()),
            "email::state::compare-and-set" => {
                if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
                    meanwhile();
                }
                let key = payload["key"].as_str().unwrap().to_string();
                let current = values.get(&key).cloned().unwrap_or_default();
                if payload.get("expected").cloned().unwrap_or_default() != current {
                    return Ok(json!({ "swapped": false, "current": current }));
                }
                match payload["value"].clone() {
                    Value::Null => values.remove(&key),
                    value => values.insert(key, value),
                };
                Ok(json!({ "swapped": true }))
            }
            other => panic!("unexpected call of {other}"),
        }
    }
}

pub struct World {
    pub server: Server,
    pub told: Arc<Told>,
    pub mailbox: Arc<Mailbox>,
    pub state: Arc<State>,
    pub watches: Arc<Watches>,
    pub now: DateTime<Utc>,
}

impl World {
    pub async fn new() -> Self {
        let server = Server::new(true);
        let mailbox = Arc::new(Mailbox {
            server: server.clone(),
            lost: Lost::default(),
            looks: AtomicUsize::new(0),
        });
        let told = Arc::new(Told {
            observed: AtomicBool::new(true),
            ..Told::default()
        });
        let state = Arc::new(State::default());
        let watches = Self::started(&told, &mailbox, &state).await;
        Self {
            server,
            told,
            mailbox,
            state,
            watches,
            now: Utc::now(),
        }
    }

    async fn started(told: &Arc<Told>, mailbox: &Arc<Mailbox>, state: &Arc<State>) -> Arc<Watches> {
        let watches = Self::process(told, mailbox, state);
        watches.load().await.unwrap();
        watches
    }

    /// A process of the worker that has loaded nothing yet.
    pub fn process(told: &Arc<Told>, mailbox: &Arc<Mailbox>, state: &Arc<State>) -> Arc<Watches> {
        let store = Store::new(state.clone());
        Arc::new(Watches::new(told.clone(), mailbox.clone(), store))
    }

    /// The worker stops and starts again.
    pub async fn restart(&mut self) {
        self.watches = Self::started(&self.told, &self.mailbox, &self.state).await;
    }

    pub async fn ask(&self, id: &str, more: Value) -> Result<WatchResponse, Error> {
        let mut request = json!({
            "watch_id": id,
            "account": "support",
            "expires_at": Utc::now() + Duration::days(2),
            // As a request comes from the engine.
            "_caller_worker_id": "made-up",
        });
        let fields = more.as_object().unwrap().clone();
        request.as_object_mut().unwrap().extend(fields);
        let request: WatchRequest = serde_json::from_value(request).unwrap();
        self.watches.watch(request, 30).await
    }

    pub async fn watch(&self, more: Value) -> WatchResponse {
        self.ask("w", more).await.unwrap()
    }

    pub fn deliver(&self, uid: u32, from: &str, more: &[&str]) {
        self.server.deliver(Mail::new(uid, from, "Offer", more));
    }

    pub fn observe(&self, observed: bool) {
        self.told.observed.store(observed, Ordering::SeqCst);
    }

    /// Lets `seconds` pass, five at a time: a longer step is one in which the
    /// worker did not run.
    pub async fn pass(&mut self, seconds: i64) {
        for _ in 0..(seconds / 5).max(1) {
            self.now += Duration::seconds(5);
            self.watches.settle(self.now).await;
            for place in self.watches.due(self.now) {
                self.watches.look(&place, self.now).await;
            }
        }
    }

    pub fn status(&self) -> WatchResponse {
        self.watches.get("w").unwrap().into()
    }

    pub fn events(&self) -> Vec<MailWatchEvent> {
        self.told.events.lock().unwrap().clone()
    }

    /// The UIDs of each event.
    pub fn uids(&self) -> Vec<Vec<u32>> {
        self.events().iter().map(|e| uids(&e.items)).collect()
    }
}

pub fn uids(items: &[WatchedMail]) -> Vec<u32> {
    items.iter().map(|mail| mail.uid).collect()
}

pub fn code(error: Error) -> String {
    let Error::Handler(body) = error else {
        panic!("{error:?}");
    };
    let body: Value = serde_json::from_str(&body).unwrap();
    body["code"].as_str().unwrap().to_string()
}
