//! Which device is looking at what. In memory: a device says it when the
//! Dashboard shows and every minute after, and is forgotten when it stops.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::dashboard::model::{Board, DeviceName};

/// A device says it is there every 60 seconds.
const FORGOTTEN: Duration = Duration::from_secs(150);

/// A device, as it says it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    /// The same for as long as the iii app is installed on it.
    pub id: String,
    /// What the person calls it. Without one, its form is its name: "Phone".
    #[serde(default)]
    pub name: String,
    /// `phone` for a window under 600 points wide, `computer` for any other;
    /// `tablet` is a computer that is called "Tablet" when it has no name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
}

impl From<Device> for DeviceName {
    fn from(device: Device) -> Self {
        Self {
            id: device.id,
            name: device.name,
        }
    }
}

/// A device that shows the Dashboard now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Looking {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    /// The id of the view it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
}

/// What a device says of itself.
#[derive(Debug, Clone)]
pub struct Said {
    pub device: Device,
    pub view: Option<String>,
    pub visible: bool,
    /// The person just did something on it.
    pub touched: bool,
}

struct Seen {
    device: Device,
    view: Option<String>,
    /// When it last said it is there.
    said: Instant,
    /// The order in which devices came to what they show.
    came: u64,
}

#[derive(Default)]
struct There {
    seen: BTreeMap<String, Seen>,
    coming: u64,
}

#[derive(Default)]
pub struct Presence(Mutex<There>);

impl Presence {
    pub fn say(&self, said: Said, now: Instant) {
        let Said {
            device,
            view,
            visible,
            touched,
        } = said;
        let mut there = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        there.seen.retain(|_, seen| now - seen.said < FORGOTTEN);
        if !visible {
            there.seen.remove(&device.id);
            return;
        }
        // Every device says it each minute, so the last to say it is anybody.
        // The one looking last came to a view last, or was touched since.
        let stays = there.seen.get(&device.id);
        let stays = stays.filter(|seen| seen.view == view && !touched);
        let came = match stays {
            Some(seen) => seen.came,
            None => {
                there.coming += 1;
                there.coming
            }
        };
        let seen = Seen {
            device: device.clone(),
            view,
            said: now,
            came,
        };
        there.seen.insert(device.id, seen);
    }

    /// The devices that show the Dashboard, the one that came last first. A
    /// view that is gone from `board` is not said.
    pub fn looking(&self, board: &Board, now: Instant) -> Vec<Looking> {
        let there = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = there.seen.values();
        let mut seen: Vec<_> = seen.filter(|seen| now - seen.said < FORGOTTEN).collect();
        seen.sort_by_key(|seen| std::cmp::Reverse(seen.came));
        let each = seen.into_iter().map(|seen| Looking {
            id: seen.device.id.clone(),
            name: seen.device.name.clone(),
            form: seen.device.form.clone(),
            view: seen.view.clone().filter(|view| board.view(view).is_some()),
        });
        each.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> Device {
        Device {
            id: id.to_string(),
            name: format!("{id}'s"),
            form: None,
        }
    }

    #[test]
    fn who_came_or_was_touched_last_looks_last_and_who_goes_quiet_is_forgotten() {
        let presence = Presence::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let say = |id: &str, view: &str, touched, seconds| {
            let said = Said {
                device: device(id),
                view: Some(view.to_string()),
                visible: true,
                touched,
            };
            presence.say(said, at(seconds));
        };
        let looking = |seconds| -> Vec<String> {
            let looking = presence.looking(&Board::default(), at(seconds)).into_iter();
            looking.map(|device| device.id).collect()
        };
        say("mac", "today", false, 0);
        say("phone", "today", false, 10);
        assert_eq!(looking(10), ["phone", "mac"]);
        say("mac", "today", false, 60);
        assert_eq!(looking(60), ["phone", "mac"], "a repeat is no news");
        say("mac", "today", true, 62);
        assert_eq!(looking(62), ["mac", "phone"], "a hand on it is");
        say("phone", "night", false, 70);
        assert_eq!(looking(70), ["phone", "mac"], "and another view");
        assert_eq!(looking(215), ["phone"], "the other went quiet");
        let away = Said {
            device: device("phone"),
            view: None,
            visible: false,
            touched: false,
        };
        presence.say(away, at(216));
        assert!(looking(216).is_empty());
    }
}
