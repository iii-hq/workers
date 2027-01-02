//! A device this server holds, one that is on its way, whose they are, and when
//! it is time to do something about either.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::Model;
use crate::source::{Lease, Source};

/// A lease is kept while somebody did or watched something in this time. After
/// that it runs out at the source by itself.
const IN_USE: Duration = Duration::from_secs(15 * 60);
/// Between two times it is renewed, or looked after.
const LOOK_EVERY: Duration = Duration::from_secs(2 * 60);

/// The chat a device is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Who wants something of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// A person at one of their screens, as far as its name says.
    Person,
    /// A script, or an agent whose chat nobody could tell: kept from nothing but
    /// real phones.
    Anybody,
    /// A chat's agent, and the session it speaks in. A device can be noted
    /// under the session, when its chat wasn't known yet.
    Chat { id: String, session: String },
}

impl Who {
    /// An agent gets the devices of its own chat, and those a person opened.
    pub(crate) fn may_use(&self, owner: Option<&Owner>) -> Result<(), String> {
        let (Self::Chat { id, session }, Some(owner)) = (self, owner) else {
            return Ok(());
        };
        if owner.id == *id || owner.id == *session {
            return Ok(());
        }
        let whose = owner.name.as_deref().unwrap_or("another chat");
        Err(format!(
            "this device belongs to the chat '{whose}'; open one of your own with devices::open"
        ))
    }

    /// Whether it is this chat's own. Nobody but a chat owns one: what a person
    /// opened may be used by all, and deleted by none of them unasked.
    pub(crate) fn owns(&self, owner: Option<&Owner>) -> bool {
        match (self, owner) {
            (Self::Chat { id, session }, Some(owner)) => owner.id == *id || owner.id == *session,
            _ => false,
        }
    }
}

/// Who opened a device, in words for a person who is asked about it.
pub(crate) fn opened_by(owner: Option<&Owner>) -> &str {
    match owner {
        None => "a person",
        Some(owner) => owner.name.as_deref().unwrap_or("another chat"),
    }
}

/// A device this server holds.
#[derive(Clone)]
pub struct Held {
    /// The source's id in the settings.
    pub source: String,
    /// Where it came from, and stays with when the settings change.
    pub client: Arc<Source>,
    pub lease: Lease,
    /// `None`: a person opened it, for whoever works here.
    pub owner: Option<Owner>,
    /// By the clock on the wall, as it outlives a restart.
    pub(crate) opened: SystemTime,
    pub(crate) used: Instant,
    pub(crate) looked: Instant,
    /// It was used again after it wasn't kept any more, and its source hasn't
    /// heard of that yet: it can run out at any moment.
    pub(crate) to_renew: bool,
    /// Since when the source says it knows no such lease.
    pub(crate) unknown: Option<Instant>,
}

/// One that is on its way, or didn't come.
#[derive(Clone)]
pub struct Coming {
    pub source: String,
    pub client: Arc<Source>,
    pub model: Model,
    pub owner: Option<Owner>,
    pub stage: Stage,
    /// The source's id of the request, once it answered.
    pub(crate) request: Option<String>,
    /// It was asked for before a restart.
    pub(crate) again: bool,
    /// Nobody waits any more: given back as soon as it is there.
    pub(crate) unwanted: bool,
    pub(crate) asked: SystemTime,
    pub(crate) changed: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Asking,
    /// The place in line.
    Queued(Option<u32>),
    /// The source is making or starting it.
    Preparing,
    Failed(String),
}

/// What a source may be asked for by this server.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub at_once: usize,
    pub longest: Duration,
}

/// What a look at a held device comes to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Due {
    Nothing,
    Renew,
    /// Not kept any more: is it still there?
    Check,
    GiveBack,
}

pub(crate) fn due(longest: Duration, (open, used, looked): (Duration, Duration, Duration)) -> Due {
    if open >= longest {
        Due::GiveBack
    } else if looked < LOOK_EVERY {
        Due::Nothing
    } else if used < IN_USE {
        Due::Renew
    } else {
        Due::Check
    }
}

impl Held {
    pub(crate) fn due(&self, longest: Duration) -> Due {
        // A clock that was set back makes it no older.
        let open = self.opened.elapsed().unwrap_or_default();
        match due(longest, (open, self.used.elapsed(), self.looked.elapsed())) {
            Due::Nothing if self.to_renew => Due::Renew,
            Due::Nothing if self.unknown.is_some() => Due::Check,
            due => due,
        }
    }

    /// When its source ends it by itself, by the clock on the wall.
    pub(crate) fn ends_ms(&self) -> Option<u64> {
        let ends = self.opened + self.client.longest(&self.lease.id)?;
        let since = ends.duration_since(UNIX_EPOCH).ok()?;
        Some(since.as_millis() as u64)
    }

    /// Somebody did something on it, or watches it. True until its source heard of
    /// it, if nobody had for so long that it isn't kept any more.
    pub(crate) fn is_used(&mut self) -> bool {
        self.to_renew |= self.used.elapsed() >= IN_USE;
        self.used = Instant::now();
        self.to_renew
    }

    /// Its source knows it, and with `kept` it was just renewed.
    pub(crate) fn is_there(&mut self, kept: bool) {
        self.looked = Instant::now();
        self.unknown = None;
        self.to_renew &= !kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::Pool;
    use crate::source::Token;

    #[test]
    fn a_device_is_kept_while_it_is_used_and_no_longer_than_allowed() {
        let look = |open, used, looked| {
            let ago = [open, used, looked].map(Duration::from_secs);
            due(Duration::from_secs(7_200), (ago[0], ago[1], ago[2]))
        };
        assert_eq!(look(60, 60, 60), Due::Nothing);
        assert_eq!(look(600, 30, 120), Due::Renew);
        assert_eq!(look(3_000, 900, 120), Due::Check);
        assert_eq!(look(7_200, 1, 1), Due::GiveBack);
    }

    #[test]
    fn one_that_was_left_alone_is_renewed_until_that_went_through() {
        let pool = Pool::new("Mac", "http://127.0.0.1:1", Token::new("t".into()));
        let now = Instant::now();
        let mut held = Held {
            source: "mac".into(),
            client: Arc::new(Source::Pool(pool.unwrap())),
            lease: Lease {
                id: "a".into(),
                platform: "ios".into(),
                device: "iPhone 17 Pro".into(),
                os: String::new(),
                udid: None,
                label: None,
            },
            owner: None,
            opened: SystemTime::now(),
            used: now - IN_USE,
            looked: now,
            to_renew: false,
            unknown: None,
        };
        let due = |held: &Held| held.due(Duration::from_secs(7_200));
        assert!(held.is_used());
        // Its source didn't hear of it: the next call tries again, and so does
        // the next look, though the last one was a moment ago.
        assert!(held.is_used());
        assert_eq!(due(&held), Due::Renew);
        held.is_there(false);
        assert!(held.is_used(), "it was only looked at");
        held.is_there(true);
        assert!(!held.is_used());
        assert_eq!(due(&held), Due::Nothing);
    }

    #[test]
    fn an_agent_gets_its_chats_devices_and_a_persons() {
        let owner = |id: &str| Owner {
            id: id.into(),
            name: Some("Login".into()),
        };
        let chat = Who::Chat {
            id: "chat".into(),
            session: "sub-agent".into(),
        };
        assert!(chat.may_use(None).is_ok());
        assert!(chat.may_use(Some(&owner("chat"))).is_ok());
        assert!(chat.may_use(Some(&owner("sub-agent"))).is_ok());
        let refused = chat.may_use(Some(&owner("other"))).unwrap_err();
        assert!(refused.contains("'Login'"), "{refused}");
        assert!(Who::Anybody.may_use(Some(&owner("other"))).is_ok());

        assert!(chat.owns(Some(&owner("chat"))) && chat.owns(Some(&owner("sub-agent"))));
        assert!(!chat.owns(Some(&owner("other"))) && !chat.owns(None));
        assert!(!Who::Anybody.owns(None) && !Who::Anybody.owns(Some(&owner("chat"))));
    }
}
