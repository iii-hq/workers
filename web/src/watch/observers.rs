//! Which observers of `web::page::on-event` hear of a watch.

use iii_sdk::{Call, Keys, Match, Observer};
use serde_json::{Value, json};

use super::ON_EVENT_FN;
use super::changes::Excerpt;
use super::types::{ChangeKind, NOTICE, PageChange, PageEvent, StoppedBecause, Watch};

/// No watch has this id.
const EVERY_WATCH: &str = "";

/// The watch an observer's args or an event's input name.
fn watch_named(by: &Value) -> &str {
    by["watch_id"].as_str().unwrap_or(EVERY_WATCH)
}

/// An observer gets the events of the watch in its args. One that names none
/// gets every event, and its filters choose.
pub fn by_watch() -> Match {
    Match::keys(
        |observer| Keys::from(watch_named(observer.args_value())),
        |call| Keys::from(vec![watch_named(&call.input), EVERY_WATCH]),
    )
}

/// Who hears of a watch right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Nobody,
    /// Only observers that take any watch, such as a log.
    Others,
    /// An observer that named this watch.
    Own,
}

/// Who of `observers` hears of this watch. One with the watch in its args
/// does, however its filters narrow it. For the others the filters are asked
/// about every event it can have, and they name the watch when they
/// would refuse the same event of another one, which has an id like any other:
/// filters may well refuse an empty one.
pub fn audience(observers: &[Observer], watch: &Watch) -> Audience {
    let another = format!("{}.another", watch.spec.watch_id);
    let mut found = Audience::Nobody;
    for observer in observers {
        let named = watch_named(observer.args_value());
        if named == watch.spec.watch_id {
            return Audience::Own;
        }
        if named != EVERY_WATCH {
            continue;
        }
        let takes = |watch_id: &str| {
            shapes()
                .iter()
                .any(|(kinds, last)| observer.matches(&example(watch, watch_id, kinds, *last)))
        };
        if takes(&watch.spec.watch_id) {
            if !takes(&another) {
                return Audience::Own;
            }
            found = Audience::Others;
        }
    }
    found
}

/// Every event a watch can have: the kinds of its items, and why the watch
/// ended when it is the last one.
fn shapes() -> Vec<(Vec<ChangeKind>, Option<StoppedBecause>)> {
    use ChangeKind::{Changed, PageGone, TextAppeared, TextDisappeared};
    use StoppedBecause::{Done, Expired, NoProgress, Unreadable};
    let mut shapes = vec![
        (vec![PageGone], Some(Done)),
        (vec![], Some(Expired)),
        (vec![], Some(Unreadable)),
    ];
    for kind in [Changed, TextAppeared, TextDisappeared] {
        shapes.push((vec![kind, PageGone], Some(Done)));
        for last in [
            None,
            Some(Done),
            Some(Expired),
            Some(Unreadable),
            Some(NoProgress),
        ] {
            shapes.push((vec![kind], last));
        }
    }
    shapes
}

/// A call this watch could make, to ask an observer's filters about.
fn example(
    watch: &Watch,
    watch_id: &str,
    kinds: &[ChangeKind],
    last: Option<StoppedBecause>,
) -> Call {
    let item = |kind: &ChangeKind| PageChange {
        event_id: String::new(),
        kind: *kind,
        added: Excerpt::default(),
        removed: Excerpt::default(),
    };
    let event = json!(PageEvent {
        event_id: String::new(),
        watch_id: watch_id.into(),
        url: watch.spec.part.url.clone(),
        items: kinds.iter().map(item).collect(),
        notice: NOTICE.into(),
        error: None,
        stopped_because: last,
        final_event: last.is_some(),
    });
    Call {
        function_id: ON_EVENT_FN.into(),
        input: event.clone(),
        output: Some(event),
        ..Call::default()
    }
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;
