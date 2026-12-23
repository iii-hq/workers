//! What every session on the same desktop shares. One screen has one pointer,
//! one keyboard and one front window, however many sessions drive it: input on
//! it goes one at a time, and a person at its wheel has it from all of them.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::Duration;

use tokio::sync::Mutex;

use crate::clock::{now_ms, steady_ms};
use crate::driver::Screen;
use crate::events::What;
use crate::pointer::Pointer;
use crate::presence::{HOLD_SECONDS, Hold};
use crate::session::Session;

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

    /// Two names.
    fn is_another_name(&self, other: &Self) -> bool {
        self.host != other.host && !self.is_bare() && !other.is_bare()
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

/// A desktop somebody drives, or holds, and each way it was reached.
struct Known {
    places: Vec<Place>,
    desktop: Arc<Desktop>,
}

static KNOWN: StdMutex<Vec<Known>> = StdMutex::new(Vec::new());

/// The desktop at `place`: the one its other sessions have, when there are any.
/// A hold is the desktop's: opening it once more is no way around it.
///
/// A machine's number can stand for any desktop behind it. With one name of
/// that machine it is the same one; with two, whose wheel it shares can't be
/// told, so the third is refused.
pub fn at(place: Place) -> Result<Arc<Desktop>, String> {
    let mut known = lock(&KNOWN);
    known.retain(|k| Arc::strong_count(&k.desktop) > 1 || k.desktop.held().is_some());
    let mut here: Vec<&mut Known> = known
        .iter_mut()
        .filter(|k| k.places.iter().any(|there| there.same(&place)))
        .collect();
    if let Place::Remote(asked) = &place {
        let open: Vec<&Address> = here
            .iter()
            .flat_map(|k| &k.places)
            .filter_map(|there| match there {
                Place::Remote(address) => Some(address),
                _ => None,
            })
            .collect();
        if here.len() > 1 || open.iter().any(|there| there.is_another_name(asked)) {
            let mut open: Vec<_> = open.iter().map(|there| there.host.as_str()).collect();
            open.retain(|host| *host != asked.host);
            return Err(format!(
                "{} can't be told apart from {}, which lead to the same machine: close what is \
                 open there first",
                asked.host,
                open.join(" and "),
            ));
        }
    }
    if let Some(there) = here.first_mut() {
        let known = |known: &Place| match (known, &place) {
            (Place::Remote(known), Place::Remote(asked)) => known.host == asked.host,
            _ => true,
        };
        if !there.places.iter().any(known) {
            there.places.push(place);
        }
        return Ok(there.desktop.clone());
    }
    let desktop = Arc::new(Desktop::default());
    known.push(Known {
        places: vec![place],
        desktop: desktop.clone(),
    });
    Ok(desktop)
}

/// How long a size that did not come back waits to be tried again, and the most
/// it waits: twice as long each time.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1_000 });
const AGAIN_AT_MOST: Duration = Duration::from_secs(60);

/// The size a person gave the desktop, until they give it back.
struct Reshaped {
    /// Who did.
    holder: String,
    /// The size it goes back to.
    own: Screen,
    /// Whose driver does it.
    session: Weak<Session>,
}

#[derive(Default)]
pub struct Desktop {
    /// Serializes coordinate and semantic actions, so a coordinate action can
    /// never land between a semantic action's checks and its dispatch.
    pub act_lock: Mutex<()>,
    hold: StdMutex<Option<Hold>>,
    /// How often the wheel was taken.
    taken: AtomicU64,
    /// Where a finger that uses the picture as a trackpad left it.
    pub pointer: StdMutex<Pointer>,
    reshaped: StdMutex<Option<Reshaped>>,
    /// Its size did not come back, and somebody tries it again.
    trying: AtomicBool,
    sessions: StdMutex<Vec<Weak<Session>>>,
}

impl Desktop {
    /// `session` drives this desktop.
    pub(crate) fn joined(&self, session: &Arc<Session>) {
        let mut sessions = lock(&self.sessions);
        sessions.retain(|s| s.strong_count() > 0);
        sessions.push(Arc::downgrade(session));
    }

    /// `session` is closed. With no other one on this screen nobody is at its
    /// wheel any more, and the next one doesn't wait for a hold to end.
    pub(crate) fn closed(&self, session: &Session) {
        let mut sessions = lock(&self.sessions);
        sessions.retain(|s| {
            s.upgrade()
                .is_some_and(|s| !std::ptr::eq(Arc::as_ptr(&s), session))
        });
        if sessions.is_empty() {
            *lock(&self.hold) = None;
            *lock(&self.reshaped) = None;
        }
    }

    /// Whoever follows any of its sessions hears that the wheel changed hands,
    /// and what one person made of its size ends with them.
    fn tell(self: &Arc<Self>) {
        if lock(&self.reshaped).is_some() {
            let desktop = self.clone();
            tokio::spawn(async move { desktop.put_back().await });
        }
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
        lock(&self.hold).clone().filter(|h| h.until > steady_ms())
    }

    /// How often it was taken so far: the same number twice, and nobody had it
    /// in between unless they have it still.
    pub fn times_taken(&self) -> u64 {
        self.taken.load(Ordering::SeqCst)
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
        let now = steady_ms();
        let seconds = seconds.clamp(*HOLD_SECONDS.start(), *HOLD_SECONDS.end());
        let mut held = lock(&self.hold);
        let mine = |h: &Hold| h.until > now && h.holder == holder;
        if only_mine && !held.as_ref().is_some_and(|h| mine(h) && !h.leaving) {
            return None;
        }
        let kept = held.take_if(|h| mine(h)).map(|h| h.since_ms);
        let hold = Hold {
            since_ms: kept.unwrap_or_else(now_ms),
            until: now + seconds as i64 * 1_000,
            holder: holder.to_string(),
            leaving: false,
        };
        *held = Some(hold.clone());
        if kept.is_none() {
            self.taken.fetch_add(1, Ordering::SeqCst);
        }
        drop(held);
        if kept.is_none() {
            self.tell();
        }
        let (desktop, until) = (self.clone(), hold.until);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let ended = lock(&desktop.hold).take_if(|h| h.until == until);
            if ended.is_some() {
                desktop.tell();
            }
        });
        Some(hold)
    }

    /// Give back one's own hold at once; another's stays.
    #[cfg(test)]
    pub fn give_back(self: &Arc<Self>, holder: &str) {
        let given = lock(&self.hold).take_if(|h| h.holder == holder);
        if given.is_some() {
            self.tell();
        }
    }

    /// Give back one's own hold; another's stays. The desktop has its own size
    /// first, while the others still wait: nobody
    /// sees the desktop in the shape of a phone they don't have. Takes at most
    /// `wait`. Whoever takes it anew meanwhile, as when a page of the app opens
    /// in the place of another, has it.
    pub async fn leave(self: &Arc<Self>, holder: &str, wait: Duration) {
        match lock(&self.hold).as_mut() {
            Some(hold) if hold.holder == holder => hold.leaving = true,
            _ => return,
        }
        let desktop = self.clone();
        let back = tokio::spawn(async move { desktop.put_back().await });
        let _ = tokio::time::timeout(wait, back).await;
        let given = lock(&self.hold).take_if(|h| h.holder == holder && h.leaving);
        if given.is_some() {
            self.tell();
        }
    }

    // ── its size ────────────────────────────────────────────────────────

    /// Give the desktop the size `to`, or its own again with `None`, on behalf
    /// of `holder`, who has the wheel. The caller has the act lock.
    pub async fn reshape(
        &self,
        session: &Arc<Session>,
        holder: &str,
        to: Option<Screen>,
    ) -> Result<(), String> {
        let own = self.own_size(session);
        let to = to.unwrap_or(own);
        // Noted before: one that fails half way goes back too.
        let before = lock(&self.reshaped).replace(Reshaped {
            holder: holder.to_string(),
            own,
            session: Arc::downgrade(session),
        });
        // A hold that ended before it was noted found nothing to put back.
        if !self.held().is_some_and(|hold| hold.holder == holder) {
            *lock(&self.reshaped) = before;
            return Err("the wheel was given back meanwhile".to_string());
        }
        if to != session.screen() {
            session.resize(to).await?;
        }
        if to == own {
            *lock(&self.reshaped) = None;
        }
        Ok(())
    }

    /// The size it has when nobody asked for another.
    pub fn own_size(&self, session: &Session) -> Screen {
        lock(&self.reshaped)
            .as_ref()
            .map_or_else(|| session.screen(), |reshaped| reshaped.own)
    }

    /// Its own size again. One that doesn't come back is tried again until it
    /// does: an agent has no way to ask for it.
    async fn put_back(self: &Arc<Self>) {
        if self.is_back().await || self.trying.swap(true, Ordering::SeqCst) {
            return;
        }
        let desktop = self.clone();
        tokio::spawn(async move {
            let mut wait = AGAIN;
            loop {
                tokio::time::sleep(wait).await;
                if desktop.is_back().await {
                    break;
                }
                wait = (wait * 2).min(AGAIN_AT_MOST);
            }
            desktop.trying.store(false, Ordering::SeqCst);
        });
    }

    /// Gives it its own size, unless whoever gave it another one still has the
    /// wheel and is not leaving. Whether nothing is left to do.
    async fn is_back(&self) -> bool {
        if lock(&self.reshaped).is_none() {
            return true;
        }
        let _act = self.act_lock.lock().await;
        let Some((own, session)) = lock(&self.reshaped).as_ref().and_then(|reshaped| {
            let theirs = |hold: Hold| hold.holder == reshaped.holder && !hold.leaving;
            let stays = self.held().is_some_and(theirs);
            (!stays).then(|| (reshaped.own, reshaped.session.upgrade()))
        }) else {
            return true;
        };
        if let Some(session) = session
            && let Err(error) = session.resize(own).await
        {
            tracing::warn!(session = %session.id, %error, "the desktop did not get its size back");
            return false;
        }
        *lock(&self.reshaped) = None;
        true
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
        let at = |place| super::at(place).unwrap();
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

    /// Two names of one machine can be two desktops. Its number can be either:
    /// it is opened with one of them, or alone, never with both.
    #[test]
    fn a_number_shares_the_wheel_of_one_name_only() {
        let refused = |url: &str, peer: &str| at(there(url, peer)).err().unwrap();
        let open = |url: &str, peer: &str| at(there(url, peer)).unwrap();
        let peer = "10.0.7.5:8901";
        let (one, two) = (open("one.test:8901", peer), open("two.test:8901", peer));
        assert!(!Arc::ptr_eq(&one, &two));
        let why = refused("10.0.7.5:8901", peer);
        assert!(why.contains("one.test and two.test"), "{why}");
        drop(two);
        assert!(Arc::ptr_eq(&one, &open("10.0.7.5:8901", peer)));

        // The number first: the first name joins it, the second is refused.
        let peer = "10.0.8.5:8901";
        let bare = open("10.0.8.5:8901", peer);
        let three = open("three.test:8901", peer);
        assert!(Arc::ptr_eq(&bare, &three));
        let why = refused("four.test:8901", peer);
        assert!(why.starts_with("four.test can't be told apart"), "{why}");
        assert!(Arc::ptr_eq(&bare, &open("three.test:8901", peer)));
        drop((bare, three));
        open("four.test:8901", peer);
    }

    #[test]
    fn every_native_session_is_on_this_machines_desktop() {
        let at = |place| super::at(place).unwrap();
        let (a, b) = (at(Place::Native), at(Place::Native));
        assert!(Arc::ptr_eq(&a, &b));
        let sandbox = |id: &str| at(Place::Sandbox(id.into()));
        let (one, two) = (sandbox("one"), sandbox("two"));
        assert!(!Arc::ptr_eq(&a, &one) && !Arc::ptr_eq(&one, &two));
        assert!(Arc::ptr_eq(&one, &sandbox("one")));
    }

    /// Whoever closes the last computer on a screen leaves its wheel: the next
    /// one is anybody's at once, and not half a minute later.
    #[tokio::test]
    async fn closing_a_computer_gives_its_wheel_back() {
        use crate::test_support::session_sharing;
        let desktop = Arc::new(Desktop::default());
        let (one, _) = session_sharing("c1", &desktop, None);
        let (two, _) = session_sharing("c2", &desktop, None);
        desktop.hold(30, "phone");
        one.shutdown().await;
        assert!(desktop.held().is_some(), "they drive the other one");
        two.shutdown().await;
        assert!(desktop.held().is_none());
    }

    #[tokio::test]
    async fn a_hold_is_the_desktops_and_not_the_sessions() {
        let at = |place| super::at(place).unwrap();
        let place = || Place::Sandbox("held".into());
        at(place()).hold(60, "phone");
        assert!(at(place()).held().is_some());
        at(place()).give_back("phone");
        assert!(at(place()).held().is_none());
    }

    /// Somebody sets the machine's clock, or the network does.
    #[tokio::test]
    async fn a_clock_that_is_set_neither_ends_a_hold_nor_keeps_it() {
        let desktop = Arc::new(Desktop::default());
        let hold = desktop.hold(30, "phone");
        crate::clock::step(31_000);
        assert!(desktop.held().is_some(), "not over yet");
        // What is told goes by the clock the asker is told too.
        let left = |hold: &Hold| hold.told(None).until_ms - now_ms();
        assert!((25_000..=30_000).contains(&left(&hold)));
        crate::clock::step(-3_600_000);
        assert!((25_000..=30_000).contains(&left(&hold)));
        assert!(desktop.renew(1, "phone").is_some());
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        assert!(desktop.held().is_none(), "over in time");
        desktop.hold(30, "phone");
        assert!(desktop.held().is_some(), "taken anew");
    }

    #[tokio::test]
    async fn a_hold_ends_within_a_minute_and_is_renewed_by_its_holder_only() {
        let desktop = Arc::new(Desktop::default());
        let now = steady_ms();
        let hold = desktop.hold(86_400, "phone");
        assert!(hold.until <= now + 61_000, "a minute at most");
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
