//! What stands around [`decide`]: the two documents on disk, the timer, and
//! telling the consoles. What was decided is written before any of it is done,
//! so a restart neither rings again nor forgets.

use std::collections::HashSet;
use std::sync::{Arc, Mutex as Calls, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc};

use crate::bus::{Bus, Event as Told};
use crate::decide::{Action, Event, Op, Outcome, State, ToWay, decide};
use crate::functions::{Changed, ON_CHANGED_FN};
use crate::refusal::{Refusal, UNAVAILABLE, UNKNOWN};
use crate::settings::Settings;
use crate::store::{Doc, Store};
use crate::ways::Ways;
use crate::wire::Notification;

/// How often a write is tried when another one came in between.
const TRIES: usize = 4;
/// The longest sleep until something is due: the clock may be changed, or the
/// machine asleep.
const LONGEST: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(5);

/// The time in epoch milliseconds. The tests bring their own.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub struct Desk {
    bus: Arc<dyn Bus>,
    clock: Clock,
    store: Store,
    held: Mutex<Option<Held>>,
    /// Something may be due sooner than the timer thinks.
    changed: Notify,
    /// What the person's way is to be told, for whoever makes the calls.
    to_way: mpsc::UnboundedSender<ToWay>,
    /// Those of them that have no answer yet.
    calls: Calls<HashSet<(String, Op, u64)>>,
}

struct Held {
    /// As it is on disk.
    raw: Value,
    state: State,
    /// As the person set them; `None` when that has to be read again. A call
    /// asks for them once more before it is made.
    ways: Option<Ways>,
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
    pub fn new(bus: Arc<dyn Bus>, to_way: mpsc::UnboundedSender<ToWay>, clock: Clock) -> Self {
        Self {
            clock,
            to_way,
            store: Store::new(bus.clone()),
            bus,
            held: Mutex::default(),
            changed: Notify::new(),
            calls: Calls::default(),
        }
    }

    async fn load(&self) -> Result<Held, Refusal> {
        let raw = self.store.get(Doc::Open).await?;
        // Its first step after a start says so to what is due. What it wants to
        // be done is done with the next one, which writes it down first.
        let mut state: State = read(&raw);
        state.begin((self.clock)());
        Ok(Held {
            raw,
            state,
            ways: None,
        })
    }

    /// What is stored now, for the same process: it knows its devices, and which
    /// calls it has made.
    async fn load_again(&self, before: State, ways: Option<Ways>) -> Result<Held, Refusal> {
        let raw = self.store.get(Doc::Open).await?;
        let mut state = read::<State>(&raw).with_devices_of(before);
        let calls = self.calls();
        let made = |id: &str, op: Op, revision: u64| calls.contains(&(id.into(), op, revision));
        state.only_made(made, (self.clock)());
        Ok(Held { raw, state, ways })
    }

    fn calls(&self) -> MutexGuard<'_, HashSet<(String, Op, u64)>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Decides, writes it down, and only then does it.
    pub async fn step(&self, event: Event) -> Result<Option<Outcome>, Refusal> {
        let mut guard = self.held.lock().await;
        if let Event::Way {
            id, op, revision, ..
        } = &event
        {
            self.calls().remove(&(id.clone(), *op, *revision));
        }
        for _ in 0..TRIES {
            let mut held = match guard.take() {
                Some(held) => held,
                None => self.load().await?,
            };
            let ways = match held.ways.take() {
                Some(ways) => ways,
                None => match self.ways().await {
                    Ok(ways) => ways,
                    Err(refusal) => {
                        *guard = Some(held);
                        return Err(refusal);
                    }
                },
            };
            let Held { mut raw, state, .. } = held;
            let before = state.clone();
            let now = (self.clock)();
            let (state, actions, outcome) = decide(state, event.clone(), &ways.rules(now), now);
            if !state.is_the_same_on_disk(&before) {
                let value = written(&state)?;
                match self.store.swap(Doc::Open, &raw, &value).await {
                    Ok(Ok(())) => raw = value,
                    // Somebody else wrote: what they wrote is what holds.
                    Ok(Err(_)) => {
                        *guard = Some(self.load_again(before, Some(ways)).await?);
                        continue;
                    }
                    // It may be there. If it is, it is done as it was decided.
                    Err(refusal) if refusal.code == UNKNOWN => {
                        match self.load_again(before.clone(), Some(ways.clone())).await {
                            Ok(held) if held.raw == value => raw = value,
                            Ok(held) => {
                                *guard = Some(held);
                                return Err(refusal);
                            }
                            // The next write finds what is there.
                            Err(_) => {
                                *guard = Some(Held {
                                    raw,
                                    state: before,
                                    ways: Some(ways),
                                });
                                return Err(refusal);
                            }
                        }
                    }
                    Err(refusal) => {
                        *guard = Some(Held {
                            raw,
                            state: before,
                            ways: Some(ways),
                        });
                        return Err(refusal);
                    }
                }
            }
            for action in actions {
                self.tell(action);
            }
            *guard = Some(Held {
                raw,
                state,
                ways: Some(ways),
            });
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
            Action::Way(call) => {
                let made = (call.id.clone(), call.op, call.revision);
                self.calls().insert(made);
                // Fails only when the worker is stopping.
                let _ = self.to_way.send(call);
                return;
            }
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

    pub fn now(&self) -> i64 {
        (self.clock)()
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
                    let ms = u64::try_from(due - (self.clock)()).unwrap_or(0);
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

    /// They were changed, or may have been: the next step reads them.
    async fn ways_changed(&self) {
        if let Some(held) = self.held.lock().await.as_mut() {
            held.ways = None;
        }
        // What was to go to the one before is dropped.
        self.changed.notify_one();
    }

    /// How the person is reached away from a console. One nobody can read is off.
    pub async fn ways(&self) -> Result<Ways, Refusal> {
        Ok(read(&self.store.get(Doc::Ways).await?))
    }

    /// The same as [`Self::change_settings`].
    pub async fn change_ways<T>(
        &self,
        change: impl Fn(&mut Ways) -> Result<T, Refusal>,
    ) -> Result<(T, Option<Refusal>), Refusal> {
        let whole = |raw: &Value| match raw {
            Value::Null => (Ways::default(), true),
            raw => match Ways::deserialize(raw) {
                Ok(ways) => (ways, true),
                Err(_) => (Ways::default(), false),
            },
        };
        let changed = self.change(Doc::Ways, whole, change).await;
        self.ways_changed().await;
        changed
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
        self.change(Doc::Settings, Settings::read, change).await
    }

    /// `read` says too whether it could read all of it.
    async fn change<D: Serialize, T>(
        &self,
        doc: Doc,
        read: impl Fn(&Value) -> (D, bool),
        change: impl Fn(&mut D) -> Result<T, Refusal>,
    ) -> Result<(T, Option<Refusal>), Refusal> {
        for _ in 0..TRIES {
            let raw = self.store.get(doc).await?;
            let (mut kept, whole) = read(&raw);
            if !whole {
                return Err(Refusal::new(
                    UNAVAILABLE,
                    "a newer version of this worker wrote some of the settings, so this one \
                     changes none; update it",
                ));
            }
            let answer = change(&mut kept)?;
            let value = written(&kept)?;
            if value == raw {
                return Ok((answer, None));
            }
            match self.store.swap(doc, &raw, &value).await {
                Ok(Ok(())) => return Ok((answer, None)),
                Ok(Err(_)) => {}
                Err(refusal) if refusal.code == UNKNOWN => return Ok((answer, Some(refusal))),
                Err(refusal) => return Err(refusal),
            }
        }
        Err(crowded())
    }
}
