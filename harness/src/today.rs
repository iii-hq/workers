//! The day, for the model: "NOTE: today is Sunday, 27 December 2026 (Europe/Paris)."
//!
//! The note says that it counts: a request can carry another date (a service
//! on the way to the model that adds its own, an older note of ours).
//!
//! A model doesn't know the date. It is told once in a chat and once more on
//! every later day, as a notice where the chat is then. The system prompt and
//! the frozen runtime context stay as they are, so the prompt cache holds;
//! the time of day is left out for the same reason.
//!
//! The day comes from this machine's clock. A client only says which time zone
//! the person is in (`options.time_zone`), so a phone with a wrong clock can't
//! tell a wrong day.
//!
//! - A person's message brings the zone the chat keeps, for turns that nobody
//!   wrote and for the sub-agents it starts.
//! - A zone in a worker's message (a schedule's) counts for the turn it starts
//!   and that turn's sub-agents: it may arrive in a person's chat, and must not
//!   move it to another zone. In a running turn it changes nothing; one that
//!   waited until that turn was over has its zone for the next, unless another
//!   message that waited goes by the chat's, as a person's does.
//! - Without one the day is UTC's, and the notice says so.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::session::LoadedEntry;
use crate::functions::send::DeliveryChannel;
use crate::state::QueuedMessage;
use crate::types::turn::{TurnOptions, TurnRecord};
use crate::window::Window;

pub const NOTICE_KIND: &str = "today";

const IT_COUNTS: &str = "The latest note like this one is right: go by it wherever anything else in this conversation gives another date for today.";

/// The IANA name of `zone`, or `None` when nobody knows it: a send never fails
/// on it.
fn known(zone: Option<&str>) -> Option<String> {
    let zone: Tz = zone?.trim().parse().ok()?;
    Some(zone.name().to_string())
}

/// What a send named as its zone, when it is none: its sender is told.
pub fn unknown(sent: Option<&str>) -> Option<String> {
    sent.filter(|zone| known(Some(zone)).is_none())
        .map(str::to_string)
}

/// Put a send's zone where it belongs, on the options of its turn.
pub fn take_in(options: &mut TurnOptions, sent: Option<&str>, by_a_person: bool) {
    let zone = known(sent);
    if by_a_person {
        options.time_zone = zone;
        options.run_time_zone = None;
    } else {
        options.run_time_zone = zone;
    }
}

/// The options of a turn that goes on where `options`' turn ended, with no
/// message of its own to name a zone.
pub fn carried(mut options: TurnOptions) -> TurnOptions {
    options.run_time_zone = None;
    options
}

/// The options a message that names no zone takes from the chat's last turn.
/// Not that turn's zone: a person's message may bring another one before this
/// is delivered, and the chat has it then ([`inherit`]).
pub fn without_zone(options: TurnOptions) -> TurnOptions {
    let mut options = carried(options);
    options.time_zone = None;
    options
}

/// What the messages say about the day of the turn they open, when they waited
/// until the one before was over.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NextDay {
    /// One of them goes by the chat's zone, and so does the turn: a person's
    /// message or answer to a card, or a worker's that named none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    chat: bool,
    /// The zone the last worker's message named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time_zone: Option<String>,
}

/// Messages that waited are delivered, and `record`'s turn is at its end.
pub fn note_waited(record: &mut TurnRecord, rows: &[QueuedMessage]) {
    for row in rows {
        if row.time_zone.is_some() {
            record.next_day.get_or_insert_default().time_zone = row.time_zone.clone();
        } else if row.channel == Some(DeliveryChannel::Direct) {
            record.next_day.get_or_insert_default().chat = true;
        }
    }
}

/// The options of the turn that answers them.
pub fn after(record: &TurnRecord) -> TurnOptions {
    let mut options = carried(record.options.clone());
    // After a stop only a person's message is answered, queued or not.
    let next = record.next_day.as_ref();
    let next = next.filter(|next| !next.chat && !record.written_after_stop());
    options.run_time_zone = next.and_then(|next| next.time_zone.clone());
    options
}

/// The zone of a sub-agent: its parent's turn's, for as long as it lives.
pub fn of_a_child(parent: &TurnOptions) -> Option<String> {
    let run = parent.run_time_zone.as_ref();
    run.or(parent.time_zone.as_ref()).cloned()
}

/// The chat's zone outlives its turns; a turn's own doesn't.
pub fn inherit(options: &mut TurnOptions, prior: &TurnOptions) {
    if options.time_zone.is_none() {
        options.time_zone = prior.time_zone.clone();
    }
}

/// Whether a message that joins a running turn brings the person's new zone.
pub fn moves(running: &TurnOptions, incoming: &TurnOptions) -> bool {
    incoming.time_zone.is_some() && incoming.time_zone != running.time_zone
}

pub fn adopt(running: &mut TurnOptions, incoming: &TurnOptions) -> bool {
    let moved = moves(running, incoming);
    if moved {
        running.time_zone = incoming.time_zone.clone();
    }
    moved
}

fn text(options: &TurnOptions, now: DateTime<Utc>) -> String {
    let zone = options
        .run_time_zone
        .as_deref()
        .or(options.time_zone.as_deref())
        .and_then(|zone| zone.parse().ok())
        .unwrap_or(Tz::UTC);
    let day = now.with_timezone(&zone).format("%A, %-d %B %Y");
    format!("NOTE: today is {day} ({}). {IT_COUNTS}", zone.name())
}

/// The day, unless the notice still in the window says it. A window without a
/// message gets none: the notice alone is no request.
pub fn notice(
    record: &TurnRecord,
    entries: &[LoadedEntry],
    window: &Window,
    now: DateTime<Utc>,
) -> Option<String> {
    #[cfg(test)]
    if UNTOLD.try_with(|_| ()).is_ok() {
        return None;
    }
    if window.candidate.is_empty() {
        return None;
    }
    let text = text(&record.options, now);
    let told = crate::window::latest_notice_text(entries, window, NOTICE_KIND);
    (told != Some(text.as_str())).then_some(text)
}

#[cfg(test)]
tokio::task_local! {
    /// Set around a step whose request is compared with a fixture: it has to
    /// be the same on every day.
    pub(crate) static UNTOLD: ();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    fn turn(zone: Option<&str>) -> TurnRecord {
        let mut record = crate::side_chat::tests::main_record();
        take_in(&mut record.options, zone, true);
        record
    }

    fn note(day: &str) -> String {
        format!("NOTE: today is {day}. {IT_COUNTS}")
    }

    /// The person's message and the notices told so far, all in the window.
    fn log(told: &[&str]) -> (Vec<LoadedEntry>, Window) {
        let asked = json!({ "entry_id": "e_user", "message": {
            "role": "user", "content": [], "timestamp": 1 } });
        let entries: Vec<LoadedEntry> = std::iter::once(serde_json::from_value(asked).unwrap())
            .chain(told.iter().enumerate().map(|(n, text)| {
                serde_json::from_value(json!({ "entry_id": format!("e{n}"), "custom": {
                    "custom_type": crate::window::MODEL_NOTICE,
                    "data": { "kind": NOTICE_KIND, "text": text } } }))
                .unwrap()
            }))
            .collect();
        let message = json!({ "role": "user", "content": [], "timestamp": 1 });
        let candidate = entries
            .iter()
            .map(|e| {
                (
                    e.entry_id.clone(),
                    serde_json::from_value(message.clone()).unwrap(),
                )
            })
            .collect();
        (
            entries,
            Window {
                candidate,
                new_order: None,
            },
        )
    }

    fn told(record: &TurnRecord, before: &[&str], now: &str) -> Option<String> {
        let (entries, window) = log(before);
        notice(record, &entries, &window, at(now))
    }

    #[test]
    fn it_is_told_once_a_day_in_the_persons_zone() {
        let record = turn(Some("Europe/Paris"));
        let sunday = &note("Sunday, 27 December 2026 (Europe/Paris)");
        let monday = &note("Monday, 28 December 2026 (Europe/Paris)");
        assert_eq!(&told(&record, &[], "2026-12-27T17:30:00Z").unwrap(), sunday);
        assert_eq!(told(&record, &[sunday], "2026-12-27T22:59:59Z"), None);
        // Midnight in Paris, not in UTC.
        assert_eq!(
            &told(&record, &[sunday], "2026-12-27T23:00:00Z").unwrap(),
            monday
        );
        assert_eq!(
            told(&record, &[sunday, monday], "2026-12-28T09:00:00Z"),
            None
        );
    }

    #[test]
    fn it_is_told_again_when_a_summary_took_it() {
        let record = turn(Some("Europe/Paris"));
        let sunday = note("Sunday, 27 December 2026 (Europe/Paris)");
        let (entries, _) = log(&[&sunday]);
        let (_, summarized) = log(&[]);
        assert!(notice(&record, &entries, &summarized, at("2026-12-27T17:30:00Z")).is_some());
    }

    #[test]
    fn without_a_known_zone_it_says_utc() {
        for zone in [None, Some("Middle/Earth"), Some("")] {
            assert_eq!(
                told(&turn(zone), &[], "2026-12-27T23:30:00Z").unwrap(),
                note("Sunday, 27 December 2026 (UTC)")
            );
        }
    }

    #[test]
    fn a_workers_zone_is_for_its_own_turn() {
        let mut run = turn(None).options;
        inherit(&mut run, &turn(Some("Europe/Paris")).options);
        take_in(&mut run, Some("Asia/Tokyo"), false);
        assert_eq!(run.time_zone.as_deref(), Some("Europe/Paris"));
        assert!(text(&run, at("2026-12-27T17:30:00Z")).contains("(Asia/Tokyo). "));

        let mut child = turn(None).options;
        child.time_zone = of_a_child(&run);
        assert_eq!(child.time_zone.as_deref(), Some("Asia/Tokyo"));

        // A turn an observer starts, with the options of the one before.
        assert_eq!(carried(run.clone()).run_time_zone, None);

        // The next turn of the chat, which nobody gives a zone.
        let mut next = turn(None).options;
        inherit(&mut next, &run);
        assert!(text(&next, at("2026-12-27T17:30:00Z")).contains("(Europe/Paris). "));
    }

    #[test]
    fn after_a_stop_the_person_is_answered_by_their_day() {
        let mut record = turn(Some("Europe/Paris"));
        record.next_day = Some(NextDay {
            chat: false,
            time_zone: Some("Asia/Tokyo".into()),
        });
        assert_eq!(after(&record).run_time_zone.as_deref(), Some("Asia/Tokyo"));
        (record.stopped_at, record.written_at) = (Some(1), Some(2));
        assert_eq!(after(&record).run_time_zone, None);
    }

    #[test]
    fn a_message_that_joins_a_running_turn_brings_the_persons_new_zone() {
        let mut running = turn(Some("Europe/Paris")).options;
        assert!(!adopt(&mut running, &turn(None).options));
        assert!(!adopt(&mut running, &turn(Some("Europe/Paris")).options));
        assert!(adopt(&mut running, &turn(Some("America/New_York")).options));
        assert_eq!(running.time_zone.as_deref(), Some("America/New_York"));
    }

    #[test]
    fn it_is_not_told_to_an_empty_conversation() {
        let nothing = Window {
            candidate: Vec::new(),
            new_order: None,
        };
        let now = at("2026-12-27T17:30:00Z");
        assert_eq!(notice(&turn(None), &[], &nothing, now), None);
    }
}
