//! What the side bar's items are called in a sentence, and what a change of it
//! did.

use crate::dashboard::deeds::NOTHING;
use crate::dashboard::model::{By, Who};
use crate::dashboard::refusal::joined;
use crate::dashboard::said::PLAIN;
use crate::dashboard::words::line;
use crate::sidebar::names::WORKER;

/// Characters of a sentence, and of a name in one.
const MOST: usize = 160;
const MAX_NAME: usize = 64;
/// More items than these are counted.
const NAMED: usize = 3;

/// An item, by its key. A worker goes by its namespace: the title of its page is
/// the app's to draw, and nobody knows it while the worker is away.
pub fn called(item: &str) -> String {
    let name = match item {
        "chat" => "the Chat",
        "dashboard" => "the Dashboard",
        "ide" => "the IDE",
        "storage" => "Storage",
        "agents" => "Agents",
        "workers" => "Workers",
        other => other.strip_prefix(WORKER).unwrap_or(other),
    };
    line(name, MAX_NAME)
}

/// Who did something, `own` when it is who asks. A device goes by the name that
/// the person gave it.
pub fn by_whom(by: &By, own: bool) -> String {
    if own {
        return "you".to_string();
    }
    let device = by.device.as_ref().map(|device| device.name.as_str());
    let plain = PLAIN.iter().find(|(name, _)| Some(*name) == device);
    match (by.kind, device, &by.harness) {
        (Who::Person, Some(name), _) => {
            plain.map_or_else(|| line(name, MAX_NAME), |(_, plain)| (*plain).to_string())
        }
        (Who::Person, None, _) => "the person".to_string(),
        (Who::Agent, _, Some(harness)) => format!("an agent of {}", line(harness, MAX_NAME)),
        (Who::Agent, _, None) => "an agent".to_string(),
        (Who::Worker, ..) => "a worker".to_string(),
    }
}

fn all(items: &[&str]) -> String {
    match items.len() {
        ..=NAMED => joined(items.iter().map(|item| called(item))),
        count => format!("{count} items"),
    }
}

/// What was done, by the keys of what came, went and was moved.
pub fn did(added: &[&str], gone: &[&str], moved: &[&str]) -> String {
    let did = match (added, gone, moved) {
        ([], [], []) => NOTHING.to_string(),
        (added, [], []) => format!("Added {} to the side bar", all(added)),
        ([], gone, []) => format!("Took {} off the side bar", all(gone)),
        ([], [], [one]) => format!("Moved {} on the side bar", called(one)),
        ([], [], _) => "Rearranged the side bar".to_string(),
        (added, gone, moved) => {
            let parts = [("added", added), ("took off", gone), ("moved", moved)];
            let parts = parts.iter().filter(|(_, items)| !items.is_empty());
            let parts = parts.map(|(verb, items)| format!("{verb} {}", all(items)));
            let parts: Vec<_> = parts.collect();
            format!("Changed the side bar: {}", parts.join("; "))
        }
    };
    line(&did, MOST)
}
