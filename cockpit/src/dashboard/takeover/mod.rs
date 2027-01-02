//! Takes the Dashboard over from `home`, the name this worker had. One of the
//! two keeps it, never both: the engine gives a function to one worker at a
//! time, and whoever has `home::apply` is the one.
//!
//! While an older `home` runs, this worker has nothing of the Dashboard. When
//! nobody has those ids it registers them, moves what `home` kept
//! ([`records`]), registers its own and opens. From then on its own are there
//! whoever else runs; those of before are, as long as nobody else has them.
//! Before the move it waits a while for the older one to come back, unless
//! [`MOVED_FN`] is there.

pub mod records;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iii_renamed_functions::other_name;
use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use serde_json::json;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

use crate::dashboard::bus::{Bus, EngineBus, Outgoing};
use crate::dashboard::functions::{self, APPLY_FN, Home};
use crate::dashboard::records::{TIMEOUT, Unavailable};
use crate::dashboard::served::Names;
use crate::identity;
use records::{Found, Inheritance};

/// What only a `home` of 0.3 or later has, which serves nothing. The engine has
/// one worker of a name, so no older one can be on its way back. Neither the
/// version that the engine says, which may be of the one before, nor a `home`
/// without functions, as an older one is while it starts, tells as much.
pub const MOVED_FN: &str = "home::moved";
const OLDER: &str = "home";
/// An older `home` that is away for less is starting, or coming back.
const QUIET: Duration = Duration::from_secs(10);
/// After the engine or State did not answer, and while something is to be done.
const RETRY: Duration = Duration::from_secs(5);
/// With nothing to do. The engine says when a worker comes or goes: this is for
/// one that doesn't.
const SETTLED: Duration = Duration::from_secs(30);
/// Workers come many at a time.
const TOGETHER: Duration = Duration::from_millis(100);

/// The functions that are registered, by which of their ids.
#[derive(Default)]
pub struct Ids {
    now: Mutex<Vec<FunctionRef>>,
    before: Mutex<Vec<FunctionRef>>,
    /// Whether those of now are registered.
    here: watch::Sender<bool>,
}

fn withdraw(functions: &Mutex<Vec<FunctionRef>>) {
    let mut functions = functions.lock().unwrap_or_else(PoisonError::into_inner);
    for function in functions.drain(..) {
        function.unregister();
    }
}

impl Ids {
    pub fn here(&self) -> watch::Receiver<bool> {
        self.here.subscribe()
    }

    pub fn withdraw(&self) {
        self.here.send_replace(false);
        withdraw(&self.now);
        withdraw(&self.before);
    }
}

pub struct Takeover {
    iii: Arc<IIIClient>,
    home: Arc<Home>,
    bus: Arc<EngineBus>,
    records: Inheritance,
    ids: Arc<Ids>,
    /// Since when nobody else has the ids of before.
    free: Option<Instant>,
    /// Whether functions came since the engine last heard of this worker.
    came: bool,
}

/// Who serves each of the ids of before that somebody serves.
type Served = BTreeMap<String, String>;

impl Takeover {
    pub fn new(iii: Arc<IIIClient>, home: Arc<Home>, bus: Arc<EngineBus>, ids: Arc<Ids>) -> Self {
        home.gate.shut("the cockpit worker is starting");
        Self {
            records: Inheritance::new(bus.clone()),
            iii,
            home,
            bus,
            ids,
            free: None,
            came: false,
        }
    }

    /// Does not end: an older `home` may come after the move too.
    pub async fn tend(mut self, changed: Arc<Notify>) {
        loop {
            let mut wait = match self.step().await {
                Ok(wait) => wait,
                Err(error) => {
                    tracing::debug!(why = %error.why, "the Dashboard of `home` is not moved yet");
                    if !self.home.gate.is_open() {
                        self.home.gate.shut(error.why);
                    }
                    RETRY
                }
            };
            if self.came {
                match identity::again(&self.iii, identity::metadata()).await {
                    Ok(()) => self.came = false,
                    Err(error) => {
                        tracing::debug!(%error, "the apps are not told yet of the functions that came");
                        wait = wait.min(RETRY);
                    }
                }
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = changed.notified() => tokio::time::sleep(TOGETHER).await,
            }
        }
    }

    /// Does what can be done now, and answers when to look again.
    async fn step(&mut self) -> Result<Duration, Unavailable> {
        let mut served = match self.served().await {
            Ok(served) => served,
            Err(error) => {
                self.free = None;
                return Err(error);
            }
        };
        let own = identity::name();
        let apply = before(APPLY_FN);
        let older = served.get(&apply).is_some_and(|worker| *worker != own);
        let free = match older {
            true => None,
            false => self.free.or_else(|| Some(Instant::now())),
        };
        self.free = free;
        let found = match self.home.gate.is_open() {
            true => Ok(Found::Moved),
            false => self.records.found().await,
        };
        // What was begun is ended, or nobody would have a Dashboard.
        let ours = matches!(found, Ok(Found::Moved | Found::Begun));
        if older && !ours {
            self.ids.withdraw();
            self.home.gate.shut("an older `home` worker keeps it");
            return Ok(SETTLED);
        }

        let none_comes_back = served.get(MOVED_FN).is_some_and(|one| one == OLDER);
        let quiet = match none_comes_back {
            true => Duration::ZERO,
            false => free.map_or(QUIET, |since| QUIET.saturating_sub(since.elapsed())),
        };
        let at_once = ours || matches!(found, Ok(Found::Nothing));
        if !older && (at_once || quiet.is_zero()) && self.lacks(&served) {
            withdraw(&self.ids.before);
            self.register(Names::Before);
            served = self.served().await?;
        }
        let has = served.get(&apply).is_some_and(|worker| *worker == own);
        let held = served.into_iter().filter(|(_, worker)| *worker == own);
        self.bus
            .tells_before(held.map(|(function_id, _)| function_id).collect());

        match found {
            Ok(Found::Moved) => {}
            Ok(Found::Begun) => self.records.take().await?,
            Ok(Found::Something) if has => {
                self.records.take().await?;
                tracing::info!("the Dashboard that the worker `home` kept is here now");
            }
            Ok(Found::Nothing) if has => self.records.done().await?,
            Ok(_) => {
                self.home.gate.shut("it waits for an older `home` worker");
                return Ok(again(quiet));
            }
            // As without State later: the functions are there, and say so.
            Err(away) => {
                self.register(Names::Now);
                self.home.gate.shut(away.why);
                return Ok(again(quiet));
            }
        }
        self.register(Names::Now);
        self.home.gate.open();
        if older {
            self.records.fence_all().await?;
        }
        Ok(SETTLED)
    }

    /// Whether an id of before is free, which the engine does not offer again
    /// to who was refused it.
    fn lacks(&self, served: &Served) -> bool {
        let functions = self.ids.before.lock();
        let functions = functions.unwrap_or_else(PoisonError::into_inner);
        functions.is_empty() || functions.iter().any(|one| !served.contains_key(&one.id))
    }

    fn register(&mut self, names: Names) {
        let functions = match names {
            Names::Now => &self.ids.now,
            Names::Before => &self.ids.before,
        };
        let mut functions = functions.lock().unwrap_or_else(PoisonError::into_inner);
        if functions.is_empty() {
            *functions = functions::register(&self.iii, &self.home, names);
            self.came = true;
            if names == Names::Now {
                self.ids.here.send_replace(true);
            }
        }
    }

    async fn served(&self) -> Result<Served, Unavailable> {
        let ask = json!({ "prefix": "home::", "include_internal": true });
        let ask = Outgoing::new("engine::functions::list", ask, TIMEOUT);
        let answer = self.bus.call(ask).await?;
        let Some(functions) = answer["functions"].as_array() else {
            let why = "the engine does not say who serves `home`";
            return Err(Unavailable::nothing_done(why));
        };
        let own = self.iii.namespace();
        let own = own.as_deref().unwrap_or("default");
        let here = functions
            .iter()
            .filter(|function| function["namespace"].as_str().is_none_or(|one| one == own));
        let who = |key: &str, function: &serde_json::Value| {
            let said = function[key].as_str().unwrap_or_default();
            said.to_string()
        };
        let pairs = here.map(|one| (who("function_id", one), who("worker_name", one)));
        Ok(pairs.collect())
    }
}

/// When to look again, with so much left of the quiet. After it what is missing
/// is the engine's or State's to give, and asking all the time brings nothing.
fn again(quiet: Duration) -> Duration {
    match quiet.is_zero() {
        true => RETRY,
        false => quiet.clamp(TOGETHER, RETRY),
    }
}

fn before(function_id: &str) -> String {
    other_name(function_id).expect("a function that had another id")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_the_quiet_it_does_not_ask_all_the_time() {
        assert_eq!(again(Duration::ZERO), RETRY);
        assert_eq!(again(Duration::from_millis(1)), TOGETHER);
        assert_eq!(again(Duration::from_secs(3)), Duration::from_secs(3));
        assert_eq!(again(QUIET), RETRY);
    }
}
