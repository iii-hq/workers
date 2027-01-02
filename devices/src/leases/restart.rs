//! What is written down of the devices, and taking them up again after a
//! restart.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::owed::{MAY_COME_FOR, Owed, UNKNOWN_FOR};
use super::{Leases, Notes, State};
use crate::file;
use crate::held::{Coming, Held, Owner, Stage};
use crate::models::Model;
use crate::source::{Failure, Lease, Source};

/// A wish the source never answered is asked again for so long. Later the source
/// would take it for a new one.
const ASKED_AGAIN_FOR: Duration = Duration::from_secs(10 * 60);

/// What is written down of a device. The rest the source knows.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Note {
    /// The source's id in the settings.
    pub(super) source: String,
    /// What the source calls the lease, or is to call it.
    lease: String,
    what: What,
    /// Since when the source, asked after the restart, knows no such lease.
    #[serde(skip)]
    missing: Option<Instant>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Held {
        owner: Option<Owner>,
        opened_ms: u64,
    },
    /// On its way.
    Coming {
        owner: Option<Owner>,
        asked_ms: u64,
        model: Model,
        request: Option<String>,
        /// Nobody waits any more: called off, or given back once it is there.
        #[serde(default)]
        unwanted: bool,
    },
    /// To be given back, whenever it comes.
    Owed,
}

impl Note {
    /// Somebody still wants it.
    fn is_wanted(&self) -> bool {
        match self.what {
            What::Held { .. } => true,
            What::Coming { unwanted, .. } => !unwanted,
            What::Owed => false,
        }
    }

    /// Whether it has to be taken for one that is there, or on its way: until its
    /// source was asked, and says it has no such thing.
    pub(super) fn takes_a_place(&self) -> bool {
        !matches!(self.what, What::Owed) && self.missing.is_none()
    }
}

/// A device's id is its source's id and the name we gave its lease.
pub(super) fn name_in(id: &str) -> &str {
    id.split_once('/').map_or(id, |(_, name)| name)
}

pub(super) fn source_in(id: &str) -> &str {
    id.split_once('/').map_or(id, |(source, _)| source)
}

pub(super) fn to_ms(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as u64
}

fn from_ms(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

pub(super) fn read(file: &Path) -> Notes {
    match file::read(file) {
        Ok(notes) => notes.unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "which chat had which device can't be read any more");
            Notes::default()
        }
    }
}

impl Leases {
    /// Write down what is there, on its way and owed.
    pub(super) fn note(&self, state: &State) -> Result<(), std::io::Error> {
        let mut notes = state.before.clone();
        let mut note = |id: String, source: &str, lease: &str, what: What| {
            let note = Note {
                source: source.to_string(),
                lease: lease.to_string(),
                what,
                missing: None,
            };
            notes.insert(id, note);
        };
        for (id, held) in &state.held {
            let what = What::Held {
                owner: held.owner.clone(),
                opened_ms: to_ms(held.opened),
            };
            note(id.clone(), &held.source, &held.lease.id, what);
        }
        for (id, coming) in &state.coming {
            let what = match coming.stage {
                // The source may have begun, or not: it is given back by its name.
                _ if coming.unwanted && coming.request.is_none() => What::Owed,
                Stage::Failed(_) if !coming.unwanted => continue,
                _ => What::Coming {
                    owner: coming.owner.clone(),
                    asked_ms: to_ms(coming.asked),
                    model: coming.model.clone(),
                    request: coming.request.clone(),
                    unwanted: coming.unwanted,
                },
            };
            note(id.clone(), &coming.source, name_in(id), what);
        }
        for owed in &state.owed {
            let id = format!("{}/{}", owed.source, owed.lease);
            note(id, &owed.source, &owed.lease, What::Owed);
        }
        file::write(&self.notes, &notes)
    }

    /// The same for what is so, noted or not.
    pub(super) fn write_down(&self, state: &State) {
        if let Err(error) = self.note(state) {
            tracing::warn!(%error, "could not write down which chat has which device");
        }
    }

    /// Whether a restart left something in this source that isn't taken up yet.
    pub fn may_find(&self, source_id: &str) -> bool {
        self.state().before.values().any(|n| n.source == source_id)
    }

    /// Take up again what this server had in a source before a restart. A lease it
    /// knows nothing of is somebody else's with the same token: left alone. When
    /// the source can't say, or knows none of ours yet, it is asked again later.
    pub async fn find_again(
        self: &Arc<Self>,
        source_id: &str,
        client: &Arc<Source>,
    ) -> Result<(), Failure> {
        let before: Vec<(String, Note)> = self
            .state()
            .before
            .iter()
            .filter(|(_, note)| note.source == source_id)
            .map(|(id, note)| (id.clone(), note.clone()))
            .collect();
        let there = client.held().await?;
        let mut unsure = None;
        for (id, mut note) in before {
            let is_there = there.contains(&note.lease);
            if is_there && !note.is_wanted() {
                // It came meanwhile.
                note.what = What::Owed;
            }
            let lease = if is_there && note.is_wanted() {
                match client.lease(&note.lease).await {
                    Ok(lease) => Some(lease),
                    // Over since the question before.
                    Err(Failure::LeaseEnded | Failure::Unknown) => None,
                    // The others are taken up all the same.
                    Err(failure) => {
                        unsure.get_or_insert(failure);
                        continue;
                    }
                }
            } else {
                None
            };
            self.take_up(&id, note, lease, client);
            (self.tell)(&id);
        }
        unsure.map_or(Ok(()), Err)
    }

    fn take_up(self: &Arc<Self>, id: &str, note: Note, lease: Option<Lease>, client: &Arc<Source>) {
        let now = Instant::now();
        let mut state = self.state();
        match (note.what, lease) {
            (What::Owed, _) => {
                let owed = Owed::new(&note.source, client, &note.lease, MAY_COME_FOR);
                state.owed.push(owed);
            }
            (
                What::Held {
                    owner,
                    opened_ms: since,
                }
                | What::Coming {
                    owner,
                    asked_ms: since,
                    ..
                },
                Some(lease),
            ) => {
                let held = Held {
                    source: note.source,
                    client: client.clone(),
                    lease,
                    owner,
                    opened: from_ms(since),
                    used: now,
                    looked: now,
                    to_renew: false,
                    unknown: None,
                };
                state.held.insert(id.to_string(), held);
            }
            (What::Held { .. }, None) => {
                if let Some(kept) = state.before.get_mut(id)
                    && kept.missing.get_or_insert(now).elapsed() < UNKNOWN_FOR
                {
                    return;
                }
            }
            (
                What::Coming {
                    owner,
                    asked_ms,
                    model,
                    request,
                    unwanted,
                },
                None,
            ) => {
                let asked = from_ms(asked_ms);
                let fresh = asked.elapsed().unwrap_or_default() < ASKED_AGAIN_FOR;
                if request.is_none() && (unwanted || !fresh) {
                    let owed = Owed::new(&note.source, client, &note.lease, MAY_COME_FOR);
                    state.owed.push(owed);
                } else {
                    // The source says how far it is, or takes it for the same wish.
                    // One nobody wants is called off, or goes back as what it came
                    // to be.
                    let coming = Coming {
                        source: note.source,
                        client: client.clone(),
                        model,
                        owner,
                        stage: Stage::Asking,
                        request,
                        again: true,
                        unwanted,
                        asked,
                        changed: now,
                    };
                    state.coming.insert(id.to_string(), coming);
                    tokio::spawn(self.clone().fetch(id.to_string()));
                }
            }
        }
        state.before.remove(id);
        self.write_down(&state);
    }
}
