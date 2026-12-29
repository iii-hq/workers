//! What was picked last, kept in the State worker: the same on every device,
//! after a restart too. Without State it lasts as long as this worker runs.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::bus::{Bus, absent};

/// More than a palette shows: what one device offers another may not.
const KEPT: usize = 60;
const SCOPE: &str = "palette";
const KEY: &str = "recents";
/// The palette waits for it as it opens.
const READ: Duration = Duration::from_millis(500);
const WRITE: Duration = Duration::from_secs(5);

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
    /// Held by whoever writes, so that the last write is of the last pick. A
    /// palette that opens does not wait for it.
    writing: Mutex<()>,
}

impl Recents {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            picks: Mutex::default(),
            writing: Mutex::default(),
        }
    }

    /// The ids of what was picked, the last one first.
    pub async fn ids(&self) -> Vec<String> {
        let mut picks = self.picks.lock().await;
        self.read(&mut picks).await;
        picks.picks.iter().map(|pick| pick.id.clone()).collect()
    }

    /// Puts `id` first. Whether State has it.
    pub async fn pick(&self, id: String, at: i64) -> bool {
        {
            let mut picks = self.picks.lock().await;
            self.read(&mut picks).await;
            picks.picks.retain(|pick| pick.id != id);
            picks.picks.insert(0, Pick { id, at });
            picks.picks.truncate(KEPT);
            if !picks.read {
                // What State has is not known: writing would lose it.
                return false;
            }
        }
        let _writing = self.writing.lock().await;
        let value = json!({ "v": 1, "picks": self.picks.lock().await.picks });
        let write = json!({ "scope": SCOPE, "key": KEY, "value": value });
        match self.bus.call("state::set", write, WRITE).await {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "what was picked is not kept");
                false
            }
        }
    }

    /// Reads what State has, once it answers.
    async fn read(&self, picks: &mut Picks) {
        if picks.read {
            return;
        }
        let ask = json!({ "scope": SCOPE, "key": KEY });
        match self.bus.call("state::get", ask, READ).await {
            Ok(stored) => {
                let known = std::mem::take(&mut picks.picks);
                picks.picks = joined(known, stored);
                picks.read = true;
            }
            Err(error) if absent(&error) => {}
            Err(error) => tracing::warn!(%error, "what was picked is not read yet"),
        }
    }
}

/// What was picked before State answered, and what it has.
fn joined(known: Vec<Pick>, mut stored: Value) -> Vec<Pick> {
    let stored: Vec<Pick> = serde_json::from_value(stored["picks"].take()).unwrap_or_default();
    let mut picks = known;
    for pick in stored {
        if !picks.iter().any(|known| known.id == pick.id) {
            picks.push(pick);
        }
    }
    picks.sort_by_key(|pick| std::cmp::Reverse(pick.at));
    picks.truncate(KEPT);
    picks
}
