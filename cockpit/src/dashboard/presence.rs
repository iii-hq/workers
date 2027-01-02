//! Which device is looking at what. In memory: a device says it when the
//! Dashboard shows, or its app comes to the front, and every minute after, and
//! is forgotten when it stops.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::dashboard::model::{Board, DeviceName};
use crate::open::address::Kind;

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

/// What an app says of itself, whatever it shows.
#[derive(Debug, Clone)]
pub struct SaidByApp {
    pub device: Device,
    pub opens: BTreeSet<Kind>,
    /// It is in front.
    pub visible: bool,
    /// The person just did something on it.
    pub touched: bool,
}

/// A device that has the app in front now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFront {
    pub device: DeviceName,
    /// What its app opens when it is asked to: nothing, if it is one of before.
    pub opens: BTreeSet<Kind>,
}

struct App {
    device: Device,
    opens: BTreeSet<Kind>,
    visible: bool,
    said: Instant,
    came: u64,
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
    apps: BTreeMap<String, App>,
    coming: u64,
}

impl There {
    fn comes(&mut self) -> u64 {
        self.coming += 1;
        self.coming
    }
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
            None => there.comes(),
        };
        let seen = Seen {
            device: device.clone(),
            view,
            said: now,
            came,
        };
        there.seen.insert(device.id, seen);
    }

    pub fn say_app(&self, said: SaidByApp, now: Instant) {
        let SaidByApp {
            device,
            opens,
            visible,
            touched,
        } = said;
        let mut there = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        there.apps.retain(|_, app| now - app.said < FORGOTTEN);
        let stays = there.apps.get(&device.id);
        let stays = stays.filter(|app| app.visible && visible && !touched);
        let came = match stays {
            Some(app) => app.came,
            None => there.comes(),
        };
        let app = App {
            device: device.clone(),
            opens,
            visible,
            said: now,
            came,
        };
        there.apps.insert(device.id, app);
    }

    /// The devices with the app in front, the one that the person came to or
    /// touched last first. One of before says only that it shows the Dashboard.
    pub fn in_front(&self, now: Instant) -> Vec<InFront> {
        let there = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = there.seen.iter();
        let seen: BTreeMap<_, _> = seen
            .filter(|(_, seen)| now - seen.said < FORGOTTEN)
            .collect();
        let apps = there.apps.iter();
        let apps: BTreeMap<_, _> = apps.filter(|(_, app)| now - app.said < FORGOTTEN).collect();
        let of_before = seen.iter().filter(|(id, _)| !apps.contains_key(*id));
        let of_before = of_before.map(|(_, seen)| (seen.came, &seen.device, BTreeSet::new()));
        let visible = apps.iter().filter(|(_, app)| app.visible);
        let of_now = visible.map(|(id, app)| {
            let came = seen
                .get(*id)
                .map_or(app.came, |seen| seen.came.max(app.came));
            (came, &app.device, app.opens.clone())
        });
        let mut all: Vec<_> = of_now.chain(of_before).collect();
        all.sort_by_key(|(came, ..)| std::cmp::Reverse(*came));
        let all = all.into_iter().map(|(_, device, opens)| InFront {
            device: device.clone().into(),
            opens,
        });
        all.collect()
    }

    /// The devices that said anything of themselves lately, in front or not.
    pub fn around(&self, now: Instant) -> Vec<DeviceName> {
        let there = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let apps = there.apps.values().map(|app| (app.said, &app.device));
        let seen = there.seen.values().map(|seen| (seen.said, &seen.device));
        let lately = apps.chain(seen).filter(|(said, _)| now - *said < FORGOTTEN);
        lately.map(|(_, device)| device.clone().into()).collect()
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
    fn the_app_in_front_is_the_one_touched_last_and_one_of_before_opens_nothing() {
        let presence = Presence::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let app = |id: &str, visible, touched, seconds| {
            let said = SaidByApp {
                device: device(id),
                opens: BTreeSet::from([Kind::Chat]),
                visible,
                touched,
            };
            presence.say_app(said, at(seconds));
        };
        let dashboard = |id: &str, touched, seconds| {
            let said = Said {
                device: device(id),
                view: None,
                visible: true,
                touched,
            };
            presence.say(said, at(seconds));
        };
        let front = |seconds| -> Vec<(String, usize)> {
            let front = presence.in_front(at(seconds)).into_iter();
            front.map(|one| (one.device.id, one.opens.len())).collect()
        };
        let is = |all: &[(&str, usize)]| -> Vec<(String, usize)> {
            all.iter().map(|(id, n)| (id.to_string(), *n)).collect()
        };
        app("mac", true, false, 0);
        app("phone", true, false, 5);
        assert_eq!(front(5), is(&[("phone", 1), ("mac", 1)]));
        app("mac", true, false, 60);
        assert_eq!(front(60), is(&[("phone", 1), ("mac", 1)]), "no news");
        app("mac", true, true, 61);
        assert_eq!(front(61), is(&[("mac", 1), ("phone", 1)]));
        // A hand on its Dashboard is a hand on it.
        dashboard("phone", true, 62);
        assert_eq!(front(62), is(&[("phone", 1), ("mac", 1)]));
        dashboard("old", false, 63);
        let all = [("old", 0), ("phone", 1), ("mac", 1)];
        assert_eq!(front(63), is(&all));
        // It went away, whatever its Dashboard said last.
        app("phone", false, false, 64);
        assert_eq!(front(64), is(&[("old", 0), ("mac", 1)]));
        let around = presence.around(at(64)).into_iter().map(|one| one.id);
        assert!(around.collect::<Vec<_>>().contains(&"phone".to_string()));
        app("phone", true, false, 70);
        assert_eq!(front(212), is(&[("phone", 1), ("old", 0)]));
        assert!(front(220).is_empty(), "each went quiet");
        assert!(presence.around(at(220)).is_empty());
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
