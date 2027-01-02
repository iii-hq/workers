//! What was pushed to each widget, in a file of its own beside what is known of the
//! widget: a push is joined here, kept, and told.
//!
//! Whoever pushes once is answered when it is on the disk. What comes line after
//! line is written down at the latest [`LATER`] after it came, but that something
//! is done or failed at once. A call that finds another at the disk waits for it,
//! and then one writing is for all that came meanwhile.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{broadcast, watch};
use tokio::time::Instant;

use crate::widgets::error::{Refusal, Res, codes, disk, refuse};
use crate::widgets::pushed::{Push, Pushed};
use crate::widgets::shelf::{gone, now_ms, put};

const FILE: &str = "pushed.json";
/// Calls of a widget in a second.
const CALLS: usize = 20;
/// What a widget takes of the lines of its calls in a second, in bytes, and what a
/// line costs beside its own: short ones are work too. All of it is some 2 % of a
/// processor, for short lines and for long ones.
const BYTES: u32 = 4 << 20;
const A_LINE: u64 = 100;
/// How far apart a widget's pushes are told.
const APART: Duration = Duration::from_secs(1);
const LATER: Duration = Duration::from_secs(5);

/// What was pushed to a widget by now, for who shows it.
#[derive(Debug, Clone)]
pub struct News {
    pub widget_id: String,
    pub session_id: String,
    pub pushed: Arc<Pushed>,
}

/// One widget's.
pub struct Slot {
    widget_id: String,
    session_id: String,
    file: PathBuf,
    now: Mutex<Now>,
    /// The widget was removed.
    gone: watch::Sender<bool>,
    /// Who holds it is at the disk. Locked before `now`.
    writing: Mutex<()>,
    news: broadcast::Sender<News>,
}

#[derive(Default)]
struct Now {
    pushed: Arc<Pushed>,
    /// Pushes joined, and how many of them the file has.
    count: u64,
    written: u64,
    calls: VecDeque<Instant>,
    /// Until when the lines that came are paid for.
    paid: Option<Instant>,
    told: Option<Instant>,
    /// Somebody waits to tell, and to write.
    telling: bool,
    saving: bool,
}

impl Slot {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_gone(&self) -> bool {
        *self.gone.borrow()
    }

    /// Returns when the widget is removed, with what there is to say then.
    pub async fn removed(&self) -> Refusal {
        // It has the sender, so there is no other end.
        let _ = self.gone.subscribe().wait_for(|gone| *gone).await;
        gone(&self.widget_id)
    }

    /// Nothing, until something was pushed.
    pub fn pushed(&self) -> Option<Arc<Pushed>> {
        let now = self.now();
        (now.count > 0).then(|| now.pushed.clone())
    }

    /// One more call, whatever it pushes.
    pub fn call(&self) -> Res<()> {
        let mut now = self.now();
        let at = Instant::now();
        if now.calls.len() == CALLS {
            if at - now.calls[0] < Duration::from_secs(1) {
                return Err(refuse(
                    codes::TOO_OFTEN,
                    format!(
                        "a widget takes {CALLS} calls a second: push what comes faster with one call that reads `stdin`"
                    ),
                ));
            }
            now.calls.pop_front();
        }
        now.calls.push_back(at);
        Ok(())
    }

    /// Lines came, `bytes` together. How long to wait before more are read.
    pub fn pay(&self, lines: u64, bytes: usize) -> Duration {
        let mut now = self.now();
        let at = Instant::now();
        // What nobody used in the last second may go at once.
        let free = at.checked_sub(Duration::from_secs(1)).unwrap_or(at);
        let from = now.paid.map_or(free, |paid| paid.max(free));
        let cost = u32::try_from(bytes as u64 + lines * A_LINE).unwrap_or(u32::MAX);
        let paid = from + Duration::from_secs(1) * cost / BYTES;
        now.paid = Some(paid);
        paid.saturating_duration_since(at)
    }

    /// Joins a push to what there is. Until [`Slot::save`] it is here alone.
    pub fn join(&self, push: Push) -> Res<Joined> {
        let mut now = self.now();
        if self.is_gone() {
            return Err(gone(&self.widget_id));
        }
        let at_ms = now_ms();
        let next = now.pushed.and(push, at_ms)?;
        let ends = next.just_ended(&now.pushed);
        now.pushed = Arc::new(next);
        now.count += 1;
        Ok(Joined {
            at_ms,
            ends,
            nth: now.count,
        })
    }

    /// Returns with the push `nth` on the disk, and all that came before it. Waits
    /// for the disk.
    pub fn save(&self, nth: u64) -> Res<()> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let (pushed, count) = {
            let now = self.now();
            if self.is_gone() {
                return Err(gone(&self.widget_id));
            }
            if now.written >= nth {
                return Ok(());
            }
            (now.pushed.clone(), now.count)
        };
        let text = serde_json::to_string(&*pushed).expect("strings and numbers serialize");
        put(&self.file, &text).map_err(disk("what was pushed"))?;
        self.now().written = count;
        Ok(())
    }

    /// Tells what is there, at once or when the last telling is [`APART`] from it:
    /// then with all that came meanwhile.
    pub fn tell(self: &Arc<Self>) {
        let wait = {
            let mut now = self.now();
            if std::mem::replace(&mut now.telling, true) {
                return;
            }
            let since = now.told.map(|told| told.elapsed());
            since.map_or(Duration::ZERO, |since| APART.saturating_sub(since))
        };
        let slot = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let pushed = {
                let mut now = slot.now();
                now.telling = false;
                now.told = Some(Instant::now());
                if slot.is_gone() {
                    return;
                }
                now.pushed.clone()
            };
            // Nobody may be listening.
            let _ = slot.news.send(News {
                widget_id: slot.widget_id.clone(),
                session_id: slot.session_id.clone(),
                pushed,
            });
        });
    }

    /// Writes down what is there [`LATER`] from now, or earlier if somebody waits
    /// for that already.
    pub fn save_later(self: &Arc<Self>) {
        if std::mem::replace(&mut self.now().saving, true) {
            return;
        }
        let slot = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(LATER).await;
            let count = {
                let mut now = slot.now();
                now.saving = false;
                now.count
            };
            let id = slot.widget_id.clone();
            let saved = tokio::task::spawn_blocking(move || slot.save(count)).await;
            if let Ok(Err(refusal)) = saved
                && refusal.code != codes::NOT_FOUND
            {
                tracing::warn!(widget = %id, "what was pushed isn't on the disk: {refusal}");
            }
        });
    }
}

/// A push that was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joined {
    pub at_ms: i64,
    /// It says that something is done or failed, which wasn't yet.
    pub ends: bool,
    /// It is this one of all, for [`Slot::save`].
    pub nth: u64,
}

/// Those of every widget.
pub struct Pushes {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    news: broadcast::Sender<News>,
}

impl Default for Pushes {
    fn default() -> Self {
        Self {
            slots: Mutex::default(),
            news: broadcast::channel(1_024).0,
        }
    }
}

impl Pushes {
    fn slots(&self) -> MutexGuard<'_, HashMap<String, Arc<Slot>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn news(&self) -> broadcast::Receiver<News> {
        self.news.subscribe()
    }

    /// The widget `id` of a conversation is in `folder`, with what was pushed to it
    /// before.
    pub fn came(&self, id: &str, session_id: &str, folder: &Path) {
        let file = folder.join(FILE);
        let text = std::fs::read_to_string(&file).ok();
        let pushed = text.and_then(|text| {
            let read = serde_json::from_str::<Pushed>(&text);
            let wrong =
                |error| tracing::warn!(widget = id, %error, "what was pushed can't be read");
            read.map_err(wrong).ok()
        });
        let count = pushed.is_some().into();
        let now = Now {
            pushed: Arc::new(pushed.unwrap_or_default()),
            count,
            written: count,
            ..Now::default()
        };
        let slot = Slot {
            widget_id: id.to_string(),
            session_id: session_id.to_string(),
            file,
            now: Mutex::new(now),
            gone: watch::Sender::new(false),
            writing: Mutex::default(),
            news: self.news.clone(),
        };
        self.slots().insert(id.to_string(), Arc::new(slot));
    }

    pub fn of(&self, id: &str) -> Option<Arc<Slot>> {
        self.slots().get(id).cloned()
    }

    /// Does `remove`, which takes the folder of `id` away, while nobody writes in
    /// it. From then on nothing is pushed there.
    pub fn goes<T>(&self, id: &str, remove: impl FnOnce() -> Res<T>) -> Res<T> {
        let Some(slot) = self.of(id) else {
            return remove();
        };
        let _one = slot.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = remove()?;
        slot.gone.send_replace(true);
        self.slots().remove(id);
        Ok(removed)
    }

    /// Writes down all that isn't yet.
    pub fn save_all(&self) {
        let all: Vec<_> = self.slots().values().cloned().collect();
        for slot in all {
            let count = slot.now().count;
            if let Err(refusal) = slot.save(count) {
                tracing::warn!(widget = %slot.widget_id, "what was pushed isn't on the disk: {refusal}");
            }
        }
    }
}
