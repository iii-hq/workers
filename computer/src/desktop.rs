//! What every session on the same desktop shares. One screen has one pointer,
//! one keyboard and one front window, however many sessions drive it: input on
//! it goes one at a time, and a person at its wheel has it from all of them.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::Duration;

use tokio::sync::Mutex;

use crate::events::What;
use crate::presence::{HOLD_SECONDS, Hold};
use crate::session::{Session, now_ms};

/// Which desktop a session drives.
#[derive(Debug, Clone)]
pub enum Place {
    /// This machine's own, whatever the monitor.
    Native,
    /// A microVM, by its id.
    Sandbox(String),
    Remote(Address),
}

/// Where a remote desktop is, without what an address can carry besides:
/// credentials, and a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// As `url` writes it: lower case, and an IP address in one spelling only.
    pub host: String,
    pub port: u16,
    pub path: String,
    /// Who answered there.
    pub peer: Option<SocketAddr>,
}

impl Address {
    /// An IP address, or this machine: no name that tells two desktops behind
    /// one door apart.
    fn is_bare(&self) -> bool {
        let host = self.host.trim_matches(['[', ']']);
        host == "localhost" || host.parse::<std::net::IpAddr>().is_ok()
    }

    /// The same desktop: the same name, or the same machine answered and one
    /// of the two was asked for by its number. Two names on one machine can be
    /// two desktops behind one door, and stay two.
    fn same(&self, other: &Self) -> bool {
        let answers = |a: &Self| {
            a.peer.map(|peer| {
                let ip = peer.ip().to_canonical();
                (!ip.is_loopback()).then_some(ip)
            })
        };
        self.port == other.port
            && self.path == other.path
            && (self.host == other.host
                || ((self.is_bare() || other.is_bare())
                    && self.peer.is_some()
                    && answers(self) == answers(other)))
    }
}

impl Place {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Native, Self::Native) => true,
            (Self::Sandbox(a), Self::Sandbox(b)) => a == b,
            (Self::Remote(a), Self::Remote(b)) => a.same(b),
            _ => false,
        }
    }
}

/// The desktops somebody drives, or holds.
static KNOWN: StdMutex<Vec<(Place, Arc<Desktop>)>> = StdMutex::new(Vec::new());

/// The desktop at `place`: the one its other sessions have, when there are any.
/// A hold outlives the session it was taken on, so stopping one and starting
/// another is no way around it.
pub fn at(place: Place) -> Arc<Desktop> {
    let mut known = lock(&KNOWN);
    known.retain(|(_, desktop)| Arc::strong_count(desktop) > 1 || desktop.held().is_some());
    if let Some((_, desktop)) = known.iter().find(|(there, _)| there.same(&place)) {
        return desktop.clone();
    }
    let desktop = Arc::new(Desktop::default());
    known.push((place, desktop.clone()));
    desktop
}

#[derive(Default)]
pub struct Desktop {
    /// Serializes coordinate and semantic actions, so a coordinate action can
    /// never land between a semantic action's checks and its dispatch.
    pub act_lock: Mutex<()>,
    hold: StdMutex<Option<Hold>>,
    sessions: StdMutex<Vec<Weak<Session>>>,
}

impl Desktop {
    /// `session` drives this desktop.
    pub(crate) fn joined(&self, session: &Arc<Session>) {
        let mut sessions = lock(&self.sessions);
        sessions.retain(|s| s.strong_count() > 0);
        sessions.push(Arc::downgrade(session));
    }

    /// Whoever follows any of its sessions hears that the wheel changed hands.
    fn tell(&self) {
        let sessions: Vec<_> = lock(&self.sessions)
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for session in sessions {
            session.changed(What::Hold);
        }
    }

    /// The person at the wheel now.
    pub fn held(&self) -> Option<Hold> {
        lock(&self.hold).clone().filter(|h| h.until_ms > now_ms())
    }

    /// Take the wheel for `seconds`, whoever had it, or go on with one's own.
    /// It is given back by itself when they end.
    pub fn hold(self: &Arc<Self>, seconds: u64, holder: &str) -> Hold {
        self.set(seconds, holder, false)
            .expect("taking asks nobody")
    }

    /// Go on with a hold that is still `holder`'s; `None` when it is not, and
    /// nothing changed.
    pub fn renew(self: &Arc<Self>, seconds: u64, holder: &str) -> Option<Hold> {
        self.set(seconds, holder, true)
    }

    fn set(self: &Arc<Self>, seconds: u64, holder: &str, only_mine: bool) -> Option<Hold> {
        let now = now_ms();
        let seconds = seconds.clamp(*HOLD_SECONDS.start(), *HOLD_SECONDS.end());
        let mut held = lock(&self.hold);
        let kept = held
            .take_if(|h| h.until_ms > now && h.holder == holder)
            .map(|h| h.since_ms);
        if only_mine && kept.is_none() {
            return None;
        }
        let hold = Hold {
            since_ms: kept.unwrap_or(now),
            until_ms: now + seconds as i64 * 1_000,
            holder: holder.to_string(),
        };
        *held = Some(hold.clone());
        drop(held);
        if kept.is_none() {
            self.tell();
        }
        let (desktop, until) = (self.clone(), hold.until_ms);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let ended = lock(&desktop.hold).take_if(|h| h.until_ms == until);
            if ended.is_some() {
                desktop.tell();
            }
        });
        Some(hold)
    }

    /// Give back one's own hold; another's stays.
    pub fn give_back(&self, holder: &str) {
        let given = lock(&self.hold).take_if(|h| h.holder == holder);
        if given.is_some() {
            self.tell();
        }
    }
}

fn lock<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An address, and who answers there.
    fn there(url: &str, peer: &str) -> Place {
        Place::Remote(
            crate::driver::remote::Endpoint::parse(url)
                .unwrap()
                .address(peer.parse().ok()),
        )
    }

    #[test]
    fn one_desktop_has_one_wheel_however_it_is_reached() {
        let desk = at(there("ws://Desk.acme.test:8901/ws", "10.0.0.5:8901"));
        for same in [
            "http://desk.acme.test:8901",
            "desk.acme.test:8901/",
            "ws://mira:pa55@desk.acme.test:8901/ws",
            "ws://desk.acme.test:8901/ws?token=1",
            "ws://10.0.0.5:8901",
        ] {
            let other = at(there(same, "10.0.0.5:8901"));
            assert!(Arc::ptr_eq(&desk, &other), "{same}");
        }
        for (other, peer) in [
            ("ws://desk.acme.test:8902", "10.0.0.5:8902"),
            ("ws://desk.acme.test:8901/two", "10.0.0.5:8901"),
            ("ws://10.0.0.6:8901", "10.0.0.6:8901"),
            // Another name behind the same door.
            ("ws://till.acme.test:8901", "10.0.0.5:8901"),
        ] {
            let other_desk = at(there(other, peer));
            assert!(!Arc::ptr_eq(&desk, &other_desk), "{other}");
        }
        // This machine, by each of its names.
        let here = at(there("localhost:8903", "127.0.0.1:8903"));
        for same in ["127.0.0.1:8903", "127.1:8903", "[::1]:8903", "0.0.0.0:8903"] {
            let peer = if same.starts_with('[') {
                "[::1]:8903"
            } else {
                "127.0.0.1:8903"
            };
            assert!(Arc::ptr_eq(&here, &at(there(same, peer))), "{same}");
        }
    }

    #[test]
    fn every_native_session_is_on_this_machines_desktop() {
        let (a, b) = (at(Place::Native), at(Place::Native));
        assert!(Arc::ptr_eq(&a, &b));
        let sandbox = |id: &str| at(Place::Sandbox(id.into()));
        let (one, two) = (sandbox("one"), sandbox("two"));
        assert!(!Arc::ptr_eq(&a, &one) && !Arc::ptr_eq(&one, &two));
        assert!(Arc::ptr_eq(&one, &sandbox("one")));
    }

    #[tokio::test]
    async fn a_hold_outlives_the_session_it_was_taken_on() {
        let place = || Place::Sandbox("held".into());
        at(place()).hold(60, "phone");
        assert!(at(place()).held().is_some());
        at(place()).give_back("phone");
        assert!(at(place()).held().is_none());
    }

    #[tokio::test]
    async fn a_hold_ends_within_a_minute_and_is_renewed_by_its_holder_only() {
        let desktop = Arc::new(Desktop::default());
        let now = now_ms();
        let hold = desktop.hold(86_400, "phone");
        assert!(hold.until_ms <= now + 61_000, "a minute at most");
        assert!(desktop.renew(30, "tablet").is_none(), "not theirs");
        assert_eq!(desktop.held().unwrap().holder, "phone");
        let again = desktop.renew(30, "phone").unwrap();
        assert_eq!(again.since_ms, hold.since_ms);
        // Another person takes it: the first can't go on with it.
        desktop.hold(30, "tablet");
        assert!(desktop.renew(30, "phone").is_none());
        desktop.give_back("phone");
        assert_eq!(desktop.held().unwrap().holder, "tablet");
        desktop.give_back("tablet");
        assert!(desktop.renew(30, "tablet").is_none(), "nobody has it");
        assert!(desktop.held().is_none());
    }
}
