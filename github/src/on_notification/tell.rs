//! Telling the observers what they have not heard.
//!
//! One event goes to one observer at a time, in turns, so that a slow or
//! failing target takes no more than its share. Once the next look is due the
//! telling stops, and goes on after it.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use chrono::{DateTime, Utc};
use iii_sdk::errors::Error;
use iii_sdk::protocol::observe_codes;
use iii_sdk::{Call, CallRequest, IIIClient, ObserveRejection, Observer};
use serde_json::{Value, json};

use super::place::Place;
use super::{Listener, ON_NOTIFICATION_FN, Session};

/// How long a target may take: a little longer than the engine gives it, so
/// that the engine's own answer arrives.
const TARGET_TIMEOUT: Duration = Duration::from_secs(35);
const CALL_TIMEOUT: Duration = Duration::from_secs(40);

/// `onObservationDeliver`: each call is for the one observer its metadata names,
/// and the answer of that observer's target is the call's.
pub(super) async fn deliver(
    iii: &IIIClient,
    call: Call,
    observers: Vec<Observer>,
) -> Result<Value, Error> {
    let Some(obs) = observers.first() else {
        return Err(ObserveRejection::new(
            observe_codes::OBSERVER_NOT_ACTIVE,
            "the observer is not there",
        )
        .into());
    };
    let event = call.output.unwrap_or(call.input);
    iii.call(CallRequest::observer(obs, event).timeout(TARGET_TIMEOUT))
        .await
}

/// What came of telling one observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Told {
    Yes,
    /// The engine doesn't know the observer.
    Gone,
    /// Nothing reached it, and it can come back: its worker or its target is
    /// away, the connection is down, or it has enough to do. One that is gone
    /// for good is not listed the next time.
    NotNow,
    /// Its target failed, or its answer was lost.
    Failed,
}

impl Told {
    pub fn of(answer: &Result<Value, Error>) -> Self {
        let Err(e) = answer else {
            return Self::Yes;
        };
        match e.code() {
            Some(observe_codes::OBSERVER_NOT_FOUND) => Self::Gone,
            // The last but one: another copy of the worker hosts the event by
            // now.
            Some(
                observe_codes::OBSERVER_NOT_ACTIVE
                | observe_codes::NOT_FUNCTION_OWNER
                | observe_codes::OVERFLOW,
            ) => Self::NotNow,
            _ if matches!(e, Error::NotConnected) => Self::NotNow,
            _ => Self::Failed,
        }
    }
}

/// The observer whose turn is the longest ago, and the oldest event for it.
fn next<'a>(
    place: &Place,
    calls: &'a [(String, Call)],
    observers: &'a [Observer],
    passed_over: &HashMap<String, bool>,
    turns: &HashMap<String, u64>,
) -> Option<(&'a Observer, &'a str, &'a Call)> {
    let first_for = |obs: &Observer| {
        calls.iter().find(|(thread, call)| {
            let held = place.held.get(thread);
            held.is_some_and(|held| held.is_for(obs.id())) && obs.matches(call)
        })
    };
    observers
        .iter()
        .filter(|obs| !passed_over.contains_key(obs.id()))
        .filter_map(|obs| first_for(obs).map(|(thread, call)| (obs, thread.as_str(), call)))
        .min_by_key(|(obs, ..)| turns.get(obs.id()).copied())
}

/// The call for each event that waits, the oldest first.
fn calls(place: &Place) -> std::io::Result<Vec<(String, Call)>> {
    let mut calls = Vec::new();
    for thread in place.oldest_first() {
        if let Some(held) = place.held.get(&thread) {
            let event = serde_json::to_value(&held.event)?;
            let call = Call {
                function_id: ON_NOTIFICATION_FN.into(),
                input: event.clone(),
                output: Some(event),
                ..Call::default()
            };
            calls.push((thread, call));
        }
    }
    Ok(calls)
}

impl Listener {
    /// Tells every observer what it has not heard of `login`'s notifications,
    /// until the next look is due at `until`. Whether to go on soon.
    pub(super) async fn tell(
        &self,
        session: &mut Session,
        login: &str,
        until: DateTime<Utc>,
    ) -> std::io::Result<bool> {
        let Session {
            opened,
            book,
            turns,
        } = session;
        let Some(place) = book.places.get_mut(login) else {
            return Ok(false);
        };
        let calls = calls(place)?;
        for obs in self.iii.observers(ON_NOTIFICATION_FN) {
            for (thread, call) in &calls {
                if !obs.matches(call) {
                    place.is_not_for(thread, obs.id());
                }
            }
        }
        // One that did not take an event gets no other in this round. `true`
        // for one that may take it later.
        let mut passed_over: HashMap<String, bool> = HashMap::new();
        let mut turn = turns.values().max().copied().unwrap_or_default();
        loop {
            // Asked anew each time: an observer that delivers once is gone.
            let observers = self.iii.observers(ON_NOTIFICATION_FN);
            let Some(place) = book.places.get_mut(login) else {
                break;
            };
            let Some((obs, thread, call)) = next(place, &calls, &observers, &passed_over, turns)
            else {
                break;
            };
            if !self.connected() {
                return Ok(true);
            }
            turn += 1;
            turns.insert(obs.id().to_owned(), turn);
            // Whom else it is meant for. The filter of one that is away is not
            // known; it is asked when it is back.
            let mut others: BTreeSet<String> = book.observers.keys().cloned().collect();
            for other in &observers {
                if other.matches(call) {
                    others.insert(other.id().to_owned());
                } else {
                    others.remove(other.id());
                }
            }
            let request = CallRequest::new(ON_NOTIFICATION_FN, call.input.clone())
                .metadata(json!({ "observer": obs.id() }))
                .timeout(CALL_TIMEOUT);
            let answer = self.iii.call(request).await;
            let came_of_it = match Told::of(&answer) {
                Told::Failed if !self.connected() => Told::NotNow,
                came_of_it => came_of_it,
            };
            if let Err(e) = &answer {
                tracing::debug!(observer = obs.id(), %thread, error = %e, "a GitHub notification did not arrive");
            }
            match came_of_it {
                Told::Yes => place.settle(thread, obs.id(), &others),
                Told::Gone => book.forget(obs.id()),
                Told::NotNow => {}
                Told::Failed => {
                    if place.failed(thread, obs.id()) {
                        tracing::warn!(observer = obs.id(), %thread, "a GitHub notification is not tried again: the observer's target keeps failing");
                        place.settle(thread, obs.id(), &others);
                    }
                }
            }
            if came_of_it != Told::Yes {
                passed_over.insert(obs.id().to_owned(), came_of_it != Told::Gone);
            }
            if came_of_it != Told::NotNow {
                opened.save(book)?;
            }
            if Utc::now() >= until {
                return Ok(true);
            }
        }
        Ok(passed_over.values().any(|later| *later))
    }
}
