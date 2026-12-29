//! What stands around [`decide`]: the two documents on disk, the timer, and
//! telling the consoles. What was decided is written before any of it is done,
//! so a restart neither rings again nor forgets.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify};

use crate::bus::{Bus, Event as Told};
use crate::decide::{Action, Event, Outcome, State, decide};
use crate::functions::{Changed, ON_CHANGED_FN};
use crate::refusal::{Refusal, UNAVAILABLE, UNKNOWN};
use crate::settings::Settings;
use crate::store::{Doc, Store};
use crate::wire::Notification;

/// How often a write is tried when another one came in between.
const TRIES: usize = 4;
/// The longest sleep until something is due: the clock may be changed, or the
/// machine asleep.
const LONGEST: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(5);

pub struct Desk {
    bus: Arc<dyn Bus>,
    store: Store,
    held: Mutex<Option<Held>>,
    /// Something may be due sooner than the timer thinks.
    changed: Notify,
}

struct Held {
    /// As it is on disk.
    raw: Value,
    state: State,
}

pub fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// What is stored, or nothing told yet: a document that cannot be read would
/// keep every notification from the person.
fn read<T: DeserializeOwned + Default>(raw: &Value) -> T {
    if raw.is_null() {
        return T::default();
    }
    T::deserialize(raw).unwrap_or_else(|error| {
        // Not the value: the words of a chat are in it.
        tracing::error!(
            line = error.line(),
            "what is stored cannot be read; starting anew"
        );
        T::default()
    })
}

fn written(value: &impl Serialize) -> Result<Value, Refusal> {
    serde_json::to_value(value)
        .map_err(|_| Refusal::new(UNAVAILABLE, "this could not be written down"))
}

fn crowded() -> Refusal {
    Refusal::new(
        UNAVAILABLE,
        "others changed it at the same moment, so nothing was done; try again",
    )
}

impl Desk {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            store: Store::new(bus.clone()),
            bus,
            held: Mutex::default(),
            changed: Notify::new(),
        }
    }

    async fn load(&self) -> Result<Held, Refusal> {
        let raw = self.store.get(Doc::Open).await?;
        // Its first step after a start says so to what is due.
        let (state, _, _) = decide(read(&raw), Event::Restarted, now_ms());
        Ok(Held { raw, state })
    }

    /// Decides, writes it down, and only then does it.
    pub async fn step(&self, event: Event) -> Result<Option<Outcome>, Refusal> {
        let mut guard = self.held.lock().await;
        for _ in 0..TRIES {
            let held = match guard.take() {
                Some(held) => held,
                None => self.load().await?,
            };
            let before = held.state.clone();
            let (state, actions, outcome) = decide(held.state, event.clone(), now_ms());
            let mut raw = held.raw;
            if !state.is_the_same_on_disk(&before) {
                let value = written(&state)?;
                match self.store.swap(Doc::Open, &raw, &value).await {
                    Ok(Ok(())) => raw = value,
                    // Somebody else wrote: what they wrote is what holds.
                    Ok(Err(_)) => {
                        let mut held = self.load().await?;
                        held.state = held.state.with_devices_of(before);
                        *guard = Some(held);
                        continue;
                    }
                    // It may be there: the next step reads what is.
                    Err(refusal) if refusal.code == UNKNOWN => {
                        let mut held = self.load().await.map_err(|_| refusal.clone())?;
                        held.state = held.state.with_devices_of(before);
                        *guard = Some(held);
                        return Err(refusal);
                    }
                    Err(refusal) => {
                        *guard = Some(Held { raw, state: before });
                        return Err(refusal);
                    }
                }
            }
            for action in actions {
                self.tell(action);
            }
            *guard = Some(Held { raw, state });
            self.changed.notify_one();
            return Ok(outcome);
        }
        Err(crowded())
    }

    fn tell(&self, action: Action) {
        let changed = match action {
            Action::Show {
                notification,
                ring,
                all,
            } => Changed::Show {
                notification,
                ring,
                all,
            },
            Action::TakeBack { id, revision } => Changed::TakeBack { id, revision },
        };
        self.bus.emit(Told {
            function_id: ON_CHANGED_FN,
            event: json!(changed),
            waits: true,
        });
    }

    pub async fn open(&self) -> Result<Vec<Notification>, Refusal> {
        self.look(State::open).await
    }

    /// Those that `device` shows.
    pub async fn open_on(&self, device: &str) -> Result<Vec<Notification>, Refusal> {
        self.look(|state| state.open_on(device)).await
    }

    async fn look<T>(&self, at: impl FnOnce(&State) -> T) -> Result<T, Refusal> {
        let mut guard = self.held.lock().await;
        let held = match guard.take() {
            Some(held) => held,
            None => self.load().await?,
        };
        Ok(at(&guard.insert(held).state))
    }

    /// Does what is due when it is due, for as long as this worker runs.
    pub async fn tend(&self) {
        loop {
            let due = {
                let held = self.held.lock().await;
                held.as_ref().map(|held| held.state.next_due())
            };
            let sleep = match due {
                // Nothing was read yet: what is due since before the start is.
                None => Duration::ZERO,
                Some(None) => LONGEST,
                Some(Some(due)) => {
                    let ms = u64::try_from(due - now_ms()).unwrap_or(0);
                    Duration::from_millis(ms).min(LONGEST)
                }
            };
            tokio::select! {
                () = tokio::time::sleep(sleep) => {}
                () = self.changed.notified() => continue,
            }
            if self.step(Event::Tick).await.is_err() {
                tokio::time::sleep(RETRY).await;
            }
        }
    }

    /// Read each time: a change is there for the next notification, whoever
    /// made it.
    pub async fn settings(&self) -> Result<Settings, Refusal> {
        Ok(Settings::read(&self.store.get(Doc::Settings).await?).0)
    }

    /// `change` answers whether it may be done, of what is stored then. With the
    /// answer, the doubt whether it was stored.
    pub async fn change_settings<T>(
        &self,
        change: impl Fn(&mut Settings) -> Result<T, Refusal>,
    ) -> Result<(T, Option<Refusal>), Refusal> {
        for _ in 0..TRIES {
            let raw = self.store.get(Doc::Settings).await?;
            let (mut settings, whole) = Settings::read(&raw);
            if !whole {
                return Err(Refusal::new(
                    UNAVAILABLE,
                    "a newer version of this worker wrote some of the settings, so this one \
                     changes none; update it",
                ));
            }
            let answer = change(&mut settings)?;
            let value = written(&settings)?;
            if value == raw {
                return Ok((answer, None));
            }
            match self.store.swap(Doc::Settings, &raw, &value).await {
                Ok(Ok(())) => return Ok((answer, None)),
                Ok(Err(_)) => {}
                Err(refusal) if refusal.code == UNKNOWN => return Ok((answer, Some(refusal))),
                Err(refusal) => return Err(refusal),
            }
        }
        Err(crowded())
    }
}
