//! What was picked last, kept in the State worker: the same on every device,
//! after a restart too. Without State it lasts as long as this worker runs.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::bus::{Bus, absent};
use crate::turns::Turns;

/// More than a palette shows: what one device offers another may not.
const KEPT: usize = 60;
const SCOPE: &str = "palette";
const KEY: &str = "recents";
/// How long palettes wait for State in all, counted from the first that opens,
/// and how long each one after that.
const FIRST: Duration = Duration::from_millis(500);
const LATER: Duration = Duration::from_millis(50);
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Pick {
    id: String,
    /// Epoch ms.
    at: i64,
}

#[derive(Default)]
struct Picks {
    /// The last one first.
    picks: Vec<Pick>,
    /// State said what it has.
    read: bool,
}

pub struct Recents {
    bus: Arc<dyn Bus>,
    picks: Mutex<Picks>,
    /// When a palette asked for them the first time.
    asked: OnceLock<Instant>,
    reading: Turns,
    /// Held by whoever writes, so that the last write is of the last pick.
    writing: tokio::sync::Mutex<()>,
}

impl Recents {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            picks: Mutex::default(),
            asked: OnceLock::new(),
            reading: Turns::default(),
            writing: tokio::sync::Mutex::default(),
        }
    }

    fn picks(&self) -> MutexGuard<'_, Picks> {
        self.picks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The ids of what was picked, the last one first. With a State that is
    /// slow, the ones known by now: a later palette has the rest.
    pub async fn ids(self: &Arc<Self>) -> Vec<String> {
        if !self.picks().read {
            let asked = self.asked.get_or_init(Instant::now);
            let wait = FIRST.saturating_sub(asked.elapsed()).max(LATER);
            let recents = self.clone();
            let reading = tokio::spawn(async move { recents.read().await });
            let _ = tokio::time::timeout(wait, reading).await;
        }
        let known = self.picks();
        known.picks.iter().map(|pick| pick.id.clone()).collect()
    }

    /// Puts `id` first. Whether State has it.
    pub async fn pick(&self, id: String, at: i64) -> bool {
        {
            let mut known = self.picks();
            known.picks.retain(|pick| pick.id != id);
            known.picks.insert(0, Pick { id, at });
            known.picks.truncate(KEPT);
        }
        self.read().await;
        let _writing = self.writing.lock().await;
        let value = {
            let known = self.picks();
            if !known.read {
                // What State has is not known: writing would lose it.
                return false;
            }
            json!({ "v": 1, "picks": known.picks })
        };
        let write = json!({ "scope": SCOPE, "key": KEY, "value": value });
        match self.bus.call("state::set", write, TIMEOUT).await {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "what was picked is not kept");
                false
            }
        }
    }

    /// Reads what State has, once it answers.
    async fn read(&self) {
        let read = async {
            if self.picks().read {
                return;
            }
            let ask = json!({ "scope": SCOPE, "key": KEY });
            match self.bus.call("state::get", ask, TIMEOUT).await {
                Ok(stored) => {
                    let stored = stored_picks(stored);
                    let mut known = self.picks();
                    known.picks = joined(std::mem::take(&mut known.picks), stored);
                    known.read = true;
                }
                Err(error) if absent(&error) => {}
                Err(error) => tracing::warn!(%error, "what was picked is not read yet"),
            }
        };
        self.reading.share(read).await;
    }
}

/// None for what this worker did not write.
fn stored_picks(mut stored: Value) -> Vec<Pick> {
    let picks = stored.get_mut("picks").map(Value::take);
    let picks = picks.and_then(|picks| serde_json::from_value(picks).ok());
    picks.unwrap_or_default()
}

/// What was picked before State answered, and after it what State has: in this
/// order whatever the clock said, which may have been set back.
fn joined(known: Vec<Pick>, stored: Vec<Pick>) -> Vec<Pick> {
    let mut picks = known;
    for pick in stored {
        if !picks.iter().any(|known| known.id == pick.id) {
            picks.push(pick);
        }
    }
    picks.truncate(KEPT);
    picks
}
