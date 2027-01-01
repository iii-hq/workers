//! Who observes `email::message::on-event`, and how it is called. An observer
//! names its watch in its args, or with a filter that refuses other watches.

use async_trait::async_trait;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{Call, CallRequest, Dispatch, IIIClient, Keys, Match, Observer};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::event::{Kind, MailWatchEvent, ON_EVENT_FN, StoppedBecause, WatchedMail};
use super::record::Watch;

/// How long one call of the event may take.
const TELL_TIMEOUT_MS: u64 = 10_000;
/// What an observer without a `watch_id` in its args is filed under.
const EVERY_WATCH: &str = "";
/// No watch has this id: none has a space.
const ANOTHER_WATCH: &str = "another watch";

/// The args of an observer of `email::message::on-event`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventArgs {
    /// The watch to hear of: the `watch_id` given to `email::message::watch`.
    /// Without it, every watch, unless `filters` say otherwise.
    #[schemars(length(min = 1, max = 128))]
    pub watch_id: Option<String>,
}

/// The watch that an observer's args or an event name.
fn watch_in(by: &Value) -> &str {
    by["watch_id"].as_str().unwrap_or(EVERY_WATCH)
}

/// An observer gets the events of the watch in its args. One that names none
/// gets every event, and its filters choose.
pub fn by_watch() -> Match {
    Match::keys(
        |observer| Keys::from(watch_in(observer.args_value())),
        |call| Keys::from(vec![watch_in(&call.input), EVERY_WATCH]),
    )
}

/// Who a call of `email::message::on-event` reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Nobody,
    /// Only observers that would get another watch's event as well.
    Others,
    /// An observer that names this watch. Only this one counts: news it did
    /// not get is still to be told.
    Watcher,
}

#[async_trait]
pub trait Outlet: Send + Sync {
    /// Who observes `watch`: gets at least one of the events it could call. One
    /// with the watch in its args does, however its filters narrow it.
    fn watched_by(&self, watch: &Watch) -> Audience;
    /// Who would get `event`.
    fn audience(&self, event: &MailWatchEvent) -> Audience;
    /// Calls the function and waits for it to return; `false` when it failed,
    /// and then the news is still to be told.
    async fn tell(&self, event: &MailWatchEvent) -> bool;
}

#[async_trait]
impl Outlet for IIIClient {
    fn watched_by(&self, watch: &Watch) -> Audience {
        let observers = self.observers(ON_EVENT_FN);
        let mut named = observers.iter().map(|by| watch_in(by.args_value()));
        if named.any(|named| named == watch.watch_id) {
            return Audience::Watcher;
        }
        reached(&observers, &watch.watch_id, || possible_events(watch))
    }

    fn audience(&self, event: &MailWatchEvent) -> Audience {
        let observers = self.observers(ON_EVENT_FN);
        reached(&observers, &event.watch_id, || vec![event.clone()])
    }

    async fn tell(&self, event: &MailWatchEvent) -> bool {
        // Without the engine the SDK would keep each try and send them all once
        // it is back.
        if self.get_connection_state() != IIIConnectionState::Connected {
            return false;
        }
        // Through the engine, which delivers it: a call within this process
        // would succeed while the engine is away.
        let request = CallRequest {
            timeout_ms: Some(TELL_TIMEOUT_MS),
            ..CallRequest::new(ON_EVENT_FN, json!(event))
        }
        .dispatch(Dispatch::Remote);
        let told = self.call(request).await;
        if let Err(error) = &told {
            tracing::warn!(watch_id = %event.watch_id, %error, "email::message::on-event call failed; tried again");
        }
        told.is_ok()
    }
}

/// Who of `observers` gets at least one of `events`, all of the watch
/// `watch_id`. They are made only when somebody may get them.
/// [`Observer::matches`] asks an observer's filters only, so its args are
/// compared here.
fn reached(
    observers: &[Observer],
    watch_id: &str,
    events: impl FnOnce() -> Vec<MailWatchEvent>,
) -> Audience {
    let mut found = Audience::Nobody;
    let mut asked = Vec::new();
    for observer in observers {
        let named = watch_in(observer.args_value());
        if named == watch_id || named == EVERY_WATCH {
            asked.push((observer, named == watch_id));
        }
    }
    if asked.is_empty() {
        return found;
    }
    for event in events() {
        let (this, another) = (call(&event), call(&of_another_watch(&event)));
        for (observer, named) in &asked {
            if !observer.matches(&this) {
                continue;
            }
            if *named || !observer.matches(&another) {
                return Audience::Watcher;
            }
            found = Audience::Others;
        }
    }
    found
}

/// The same event of a watch that cannot exist.
fn of_another_watch(event: &MailWatchEvent) -> MailWatchEvent {
    let rest = event.event_id.strip_prefix(&event.watch_id);
    MailWatchEvent {
        event_id: format!("{ANOTHER_WATCH}{}", rest.unwrap_or_default()),
        watch_id: ANOTHER_WATCH.into(),
        ..event.clone()
    }
}

fn call(event: &MailWatchEvent) -> Call {
    let input = json!(event);
    Call {
        function_id: ON_EVENT_FN.to_string(),
        output: Some(input.clone()),
        input,
        ..Call::default()
    }
}

/// One event of each sort `watch` could call: each reason to end or none, with
/// a message of each kind or none.
fn possible_events(watch: &Watch) -> Vec<MailWatchEvent> {
    let event = watch.event();
    let place = (watch.account.clone(), watch.folder.clone());
    let mut events = Vec::new();
    for stopped_because in [
        None,
        Some(StoppedBecause::Done),
        Some(StoppedBecause::Expired),
        Some(StoppedBecause::Unreadable),
        Some(StoppedBecause::NoProgress),
    ] {
        for kind in [
            None,
            Some(Kind::Reply),
            Some(Kind::Mail),
            Some(Kind::Bounce),
            Some(Kind::AutomaticReply),
        ] {
            let message = (event.uid_validity, 1);
            let item = |kind| WatchedMail::new(&watch.watch_id, &place, message, kind);
            events.push(MailWatchEvent {
                items: kind.map(item).into_iter().collect(),
                stopped_because,
                final_event: stopped_because.is_some(),
                ..event.clone()
            });
        }
    }
    events
}
