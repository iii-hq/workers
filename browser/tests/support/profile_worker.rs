//! The worker's own `Sessions` in the test's process, on a scratch folder and
//! with nobody on the bus, and what a person does with its tabs.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser::config::WorkerConfig;
use browser::events::{Emitter, EventKind, EventSink};
use browser::session::{OpenRequest, Session, Sessions};
use iii_sdk::{InitOptions, register_worker};
use serde_json::Value;
use tokio::time::timeout;

use crate::profile_world::Scratch;

/// Everything the worker would have told, by event and in order.
#[derive(Default)]
pub struct Told(pub Mutex<Vec<(EventKind, Value)>>);

#[async_trait::async_trait]
impl EventSink for Told {
    fn is_observed(&self, _: EventKind, _: &str) -> bool {
        true
    }

    async fn call(&self, kind: EventKind, event: Value) {
        self.0.lock().unwrap().push((kind, event));
    }
}

pub fn worker(
    scratch: &Scratch,
    change: impl FnOnce(&mut WorkerConfig),
) -> (Arc<Sessions>, Arc<Told>) {
    let told = Arc::new(Told::default());
    // Nobody listens there: these tests need no engine.
    let nobody = Arc::new(register_worker("ws://127.0.0.1:9", InitOptions::default()));
    let mut config = scratch.config();
    change(&mut config);
    let emitter = Arc::new(Emitter::new(told.clone()));
    (Sessions::new(config.into_shared(), emitter, nobody), told)
}

/// Open a tab as a person does.
pub async fn open(sessions: &Arc<Sessions>, profile: Option<&str>, url: String) -> Arc<Session> {
    let profile = sessions
        .profile_to_open(profile, false, false)
        .expect("a profile to open");
    let (session, error, _) = sessions
        .open(OpenRequest {
            url: Some(url),
            profile,
            ..OpenRequest::default()
        })
        .await
        .expect("open a tab");
    assert_eq!(error, None);
    session
}

pub async fn title(session: &Session) -> String {
    let title = timeout(Duration::from_secs(20), session.page.get_title())
        .await
        .expect("the page answers");
    title.expect("a title").unwrap_or_default()
}
