//! An emulator's screen as text with refs, and a tap on one of them. What the
//! text looks like and when a ref still counts, the shared crate says.
//!
//! The text is never in a log line, an event or an error of this worker: it can
//! hold whatever an app shows.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_device_control::Act;
use iii_device_control::android::lock::{self, Lock};
use iii_device_control::android::reading::{NotSeen, Reading, Seen};
use tokio::sync::Mutex;

use crate::emulators::{Emulators, blocking};

/// Longer than an agent needs from reading a screen to its last tap there.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// So many callers' readings of one device; then the oldest goes.
const MOST_KEPT: usize = 16;
/// A caller waits 30 seconds by default. One who gave up must not see the
/// device tapped afterwards.
const TAPS_WITHIN: Duration = Duration::from_secs(25);

/// What is done on a device that may change its screen: gestures, typing, apps.
#[derive(Default)]
pub struct Activity {
    begun: AtomicU64,
    running: AtomicU64,
}

impl Activity {
    /// Keep what this gives for as long as the action lasts.
    pub fn begin(self: &Arc<Self>) -> Running {
        self.running.fetch_add(1, Ordering::SeqCst);
        self.begun.fetch_add(1, Ordering::SeqCst);
        Running(self.clone())
    }

    /// How much was begun so far, or `None` while something still runs.
    fn at_rest(&self) -> Option<u64> {
        let begun = self.begun.load(Ordering::SeqCst);
        (self.running.load(Ordering::SeqCst) == 0).then_some(begun)
    }
}

/// An action that goes on until this is dropped, however it ends.
pub struct Running(Arc<Activity>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Kept {
    seen: Arc<Seen>,
    at: Instant,
}

#[derive(Default)]
struct OfDevice {
    /// The newest reading of each caller.
    kept: HashMap<String, Kept>,
    /// Android reads one screen at a time, and nothing else of ours comes
    /// between the reading for a tap and the tap.
    turn: Arc<Mutex<()>>,
    activity: Arc<Activity>,
}

/// The readings refs were taken from.
#[derive(Default)]
pub struct Readings(StdMutex<HashMap<String, OfDevice>>);

impl Readings {
    fn devices(&self) -> MutexGuard<'_, HashMap<String, OfDevice>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn turn(&self, udid: &str) -> Arc<Mutex<()>> {
        let mut devices = self.devices();
        devices.entry(udid.to_string()).or_default().turn.clone()
    }

    pub fn activity(&self, udid: &str) -> Arc<Activity> {
        let mut devices = self.devices();
        devices
            .entry(udid.to_string())
            .or_default()
            .activity
            .clone()
    }

    fn keep(&self, udid: &str, who: &str, seen: Arc<Seen>) {
        let mut devices = self.devices();
        let kept = &mut devices.entry(udid.to_string()).or_default().kept;
        kept.retain(|_, k| k.at.elapsed() < KEPT_FOR);
        kept.remove(who);
        if kept.len() >= MOST_KEPT {
            let oldest = kept.iter().min_by_key(|(_, k)| k.at);
            if let Some(oldest) = oldest.map(|(who, _)| who.clone()) {
                kept.remove(&oldest);
            }
        }
        let at = Instant::now();
        kept.insert(who.to_string(), Kept { seen, at });
    }

    fn of(&self, udid: &str, who: &str) -> Option<Arc<Seen>> {
        let devices = self.devices();
        let kept = devices.get(udid)?.kept.get(who)?;
        (kept.at.elapsed() < KEPT_FOR).then(|| kept.seen.clone())
    }

    /// The device is gone, and every screen of it.
    pub fn forget(&self, udid: &str) {
        if let Some(device) = self.devices().get_mut(udid) {
            device.kept.clear();
        }
    }
}

/// New for every reading, so that no app can have it on its screen.
fn mark() -> String {
    let half = || RandomState::new().hash_one(0u8);
    format!("iii{:016x}{:016x}", half(), half())
}

fn nothing_tapped(why: &str) -> String {
    format!("nothing was tapped: {why}")
}

impl Emulators {
    /// Read the screen as text. The refs in it are good for `who` alone.
    pub async fn observe(&self, udid: &str, who: &str, act: &Act) -> Result<Arc<Seen>, String> {
        self.reach(udid)?;
        let turn = self.readings.turn(udid);
        let _mine = turn.lock().await;
        let seen = Arc::new(self.read_screen(udid, act).await?);
        // Somebody may have taken control in the seconds it took.
        act.check()?;
        self.readings.keep(udid, who, seen.clone());
        Ok(seen)
    }

    /// Tap what `r` stands for in the newest reading of `who`, if the screen
    /// still says the same.
    pub async fn tap(&self, udid: &str, who: &str, r: &str, act: &Act) -> Result<(), String> {
        let began = Instant::now();
        let (adb, port) = self.reach(udid)?;
        let turn = self.readings.turn(udid);
        let _mine = turn.lock().await;
        act.check()?;
        let Some(seen) = self.readings.of(udid, who) else {
            return Err(nothing_tapped(
                "you have no reading of this screen, or it is older than 10 minutes; read it \
                 with android::observe and take a ref from there",
            ));
        };
        let activity = self.readings.activity(udid);
        let Some(begun) = activity.at_rest() else {
            return Err(nothing_tapped(
                "something else is being done on this device right now; try again when it has \
                 ended",
            ));
        };
        let now = self.read_screen(udid, act).await;
        let now = now.map_err(|why| nothing_tapped(&why))?;
        let (x, y) = seen.point(r, &now).map_err(|why| why.to_string())?;
        adb.meet(port).await?;
        if activity.at_rest() != Some(begun) {
            return Err(nothing_tapped(
                "something else was done on this device meanwhile; read the screen again",
            ));
        }
        if began.elapsed() > TAPS_WITHIN {
            return Err(nothing_tapped(
                "Android took too long to read the screen; try again, or take a screenshot and \
                 tap by coordinate",
            ));
        }
        act.check()?;
        let line = format!(
            "{}{}",
            lock::DEFINE_IS_OPEN,
            lock::only_if_open(
                &format!("input tap {x} {y} </dev/null >/dev/null 2>&1 && echo tapped"),
                &format!("echo {}", lock::SHUT),
            )
        );
        match adb.quietly_after_meet(port, &line).await?.trim() {
            "tapped" => Ok(()),
            lock::SHUT => Err(nothing_tapped(&self.why_shut(udid).await)),
            _ => Err("Android refused the tap".into()),
        }
    }

    async fn read_screen(&self, udid: &str, act: &Act) -> Result<Seen, String> {
        let (adb, port) = self.reach(udid)?;
        act.check()?;
        let reading = Reading::new(mark());
        let out = adb.quietly(port, &reading.line()).await?;
        match blocking(move || Ok(reading.read(&out))).await? {
            Ok(seen) => Ok(seen),
            Err(NotSeen::Shut) => Err(self.why_shut(udid).await),
            Err(NotSeen::Unread(why)) => Err(why.to_string()),
        }
    }

    /// Why the screen is neither read nor tapped by ref, for the agent.
    async fn why_shut(&self, udid: &str) -> String {
        let said = match self.reach(udid) {
            Ok((adb, port)) => adb.quietly(port, lock::ASK).await,
            Err(gone) => Err(gone),
        };
        let why = match said.as_deref().map(lock::read) {
            Ok(Lock::Locked) => {
                "the device is locked, and a locked screen is not read as text; take a \
                 screenshot to see it"
            }
            Ok(Lock::Dark) => "the device's screen is off; android::button with `lock` turns it on",
            Ok(Lock::Open) => "the device was locked for a moment; try again",
            Ok(Lock::Unsure) => {
                "Android doesn't say whether the device is locked, so its screen is not read as \
                 text; take a screenshot instead"
            }
            Err(gone) => gone.as_str(),
        };
        why.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_new_each_time_and_one_word_for_the_shell() {
        let marks = [mark(), mark(), mark()];
        assert!(marks[0] != marks[1] && marks[1] != marks[2]);
        for mark in marks {
            assert!(mark.chars().all(|c| c.is_ascii_alphanumeric()), "{mark}");
        }
    }
}
