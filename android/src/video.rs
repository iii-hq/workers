//! One scrcpy server per emulator, from the first viewer to the last.

mod guard;
mod pictures;
mod recovery;
mod server;
mod touch;

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use iii_device_control::Act;
use iii_device_control::android::scrcpy::{Act as Action, Hand, SHA256, silence};
use iii_sdk::InputStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::{Mutex, watch};
use tokio::time::timeout;

use crate::adb::Adb;
use crate::config::LiveView;
use crate::emulators::Emulators;
use crate::reading::{Activity, Running};
use guard::Guard;
use pictures::{Pictures, Size};
use server::Server;

const NOT_RUNNING: &str = "open the live view with video before rotating the device";
pub(crate) const ENDED: &str = "the video ended";
/// Ended on purpose: whoever watches starts anew at once, and nothing broke.
pub(crate) const AGAIN: &str = "again: control changed";
/// The ends a viewer is told, by how they begin. After any other the stream just stops.
const TOLD: [&str; 2] = ["locked:", "again:"];

#[derive(Default)]
pub(crate) struct Videos(StdMutex<Registry>);

#[derive(Default)]
struct Registry {
    sessions: HashMap<String, Arc<Session>>,
    // A video can start while a finger is down in the shell. Finish it there.
    in_shell: HashMap<String, u64>,
    // The turn that took control, once the previous fingers are up.
    ready: HashMap<String, u64>,
    leaving: bool,
}

struct Session {
    turn: u64,
    guard: Guard,
    pictures: Pictures,
    hand: Mutex<Option<Fingers>>,
    end: watch::Sender<Option<String>>,
    done: watch::Receiver<()>,
}

struct Fingers {
    hand: Hand<OwnedWriteHalf>,
    size: Size,
    activity: Arc<Activity>,
    down: [Option<Running>; 2],
}

impl Videos {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn showing(&self, udid: &str) -> bool {
        self.lock()
            .sessions
            .get(udid)
            .is_some_and(|s| s.end.borrow().is_none())
    }

    pub fn ready(&self, udid: &str, turn: u64) {
        let mut registry = self.lock();
        let ready = registry.ready.entry(udid.into()).or_default();
        *ready = (*ready).max(turn);
    }

    /// A delayed expiry must leave the next viewer and their fingers alone.
    pub async fn stop(&self, udid: &str, over: u64, why: &str) {
        let session = {
            let mut registry = self.lock();
            registry.finish_shell_touch(udid, over);
            if registry.ready.get(udid).is_some_and(|turn| *turn <= over) {
                registry.ready.remove(udid);
            }
            registry
                .sessions
                .get(udid)
                .filter(|s| s.turn <= over)
                .cloned()
        };
        if let Some(session) = session {
            session.stop(why).await;
        }
    }

    pub async fn leave(&self) {
        let sessions: Vec<_> = {
            let mut registry = self.lock();
            registry.leaving = true;
            registry.sessions.values().cloned().collect()
        };
        for session in &sessions {
            session.finish(ENDED.into());
        }
        for session in sessions {
            session.stop(ENDED).await;
        }
    }

    pub async fn rotate(&self, udid: &str, act: &Act) -> Result<(), String> {
        let session = self.lock().sessions.get(udid).cloned().ok_or(NOT_RUNNING)?;
        let mut hand = session.hand.lock().await;
        let fingers = hand.as_mut().ok_or(NOT_RUNNING)?;
        session.send(fingers, act, Action::Rotate).await
    }
}

impl Emulators {
    pub(crate) async fn recover_video(&self, udid: &str, adb: &Adb, port: u16) {
        let note = recovery::note(&self.config.load().data_root(), udid);
        let _ = recovery::clear(&note, adb, port).await;
    }

    pub(crate) async fn video(
        self: &Arc<Self>,
        udid: &str,
        act: Act,
    ) -> Result<InputStream, String> {
        self.view(udid, act, SHA256).await
    }

    async fn view(
        self: &Arc<Self>,
        udid: &str,
        act: Act,
        expected: &'static str,
    ) -> Result<InputStream, String> {
        if act.chat().is_some() {
            return Err("video is for a person at a console, not for a chat".into());
        }
        if self.config.load().live_view != LiveView::Video {
            return Err("live_view is set to pictures".into());
        }
        let (adb, port) = self.reach(udid)?;
        let guard = Guard { adb, port };
        guard.open().await?;
        let viewer = {
            let mut registry = self.videos.lock();
            if registry.leaving {
                return Err(ENDED.into());
            }
            act.check()?;
            if !self.runs_at(udid, port) {
                return Err(ENDED.into());
            }
            if let Some(session) = registry.sessions.get(udid) {
                session.pictures.join(session.end.subscribe())
            } else {
                let server = Server::new(guard.adb.clone(), port)?;
                let (finished, done) = watch::channel(());
                let (end, stop) = watch::channel(None);
                let session = Arc::new(Session {
                    turn: act.turn(),
                    guard,
                    pictures: Pictures::new(),
                    hand: Mutex::default(),
                    end,
                    done,
                });
                let viewer = session.pictures.join(session.end.subscribe());
                registry.sessions.insert(udid.into(), session.clone());
                let (e, udid) = (self.clone(), udid.to_string());
                tokio::spawn(async move {
                    session.run(&e, &udid, server, expected, stop).await;
                    e.videos.lock().sessions.remove(&udid);
                    drop(finished);
                });
                viewer
            }
        };
        // Waiting for the first picture must never hold up a control change.
        drop(act);
        timeout(Duration::from_secs(25), viewer.picture())
            .await
            .map_err(|_| "no whole picture arrived in 25 seconds")?
    }
}

impl Session {
    fn finish(&self, reason: String) {
        self.end.send_if_modified(|end| {
            if end.is_some() {
                return false;
            }
            *end = Some(reason);
            true
        });
    }

    async fn stop(&self, why: &str) {
        self.finish(why.into());
        let _ = self.done.clone().changed().await;
    }

    async fn run(
        &self,
        e: &Emulators,
        udid: &str,
        mut server: Server,
        expected: &str,
        mut stop: watch::Receiver<Option<String>>,
    ) {
        let expired = async {
            let key = Emulators::key(udid);
            while e.config.load().live_view == LiveView::Video {
                e.controls.seen(&key);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        };
        let result = tokio::select! {
            biased;
            _ = stop.changed() => Ok(()),
            _ = self.pictures.empty() => Ok(()),
            _ = expired => Ok(()),
            answer = self.guard.events() => answer,
            answer = self.guard.watch(&self.pictures) => answer,
            answer = self.show(e, udid, &mut server, expected) => answer,
        };
        self.finish(result.err().unwrap_or_else(|| ENDED.into()));
        let locked = self
            .end
            .borrow()
            .as_deref()
            .is_some_and(|why| why.starts_with("locked:"));
        if let Some(mut fingers) = self.hand.lock().await.take()
            && !locked
            && fingers.down.iter().any(Option::is_some)
            && self.guard.open().await.is_ok()
        {
            let _ = fingers.lift().await;
        }
        server.clean().await;
    }

    async fn show(
        &self,
        e: &Emulators,
        udid: &str,
        server: &mut Server,
        expected: &str,
    ) -> Result<(), String> {
        let root = e.config.load().data_root();
        let socket = server.open(&root, udid, expected).await?;
        let (mut reader, writer) = socket.into_split();
        let mut incoming = Some(Hand::new(writer));
        let video = server.video.as_mut().ok_or(ENDED)?;
        loop {
            let packet = tokio::select! {
                biased;
                why = silence(&mut reader) => return Err(why.into()),
                result = video.next() => result.map_err(|_| "could not read the video")?,
            };
            let Some(packet) = packet else { return Ok(()) };
            // Hold the hand across publication so a touch on the new picture
            // always carries its size.
            let mut hand = self.hand.lock().await;
            if let Some(size) = self.pictures.send(packet)? {
                if let Some(first) = incoming.take() {
                    *hand = Some(Fingers {
                        hand: first,
                        size,
                        activity: e.readings.activity(udid),
                        down: [None, None],
                    });
                } else if let Some(fingers) = hand.as_mut() {
                    fingers.size = size;
                    if fingers.down.iter().any(Option::is_some) {
                        self.guard.open().await?;
                        fingers.lift().await?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
