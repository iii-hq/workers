//! What an agent changes on the screen, on its way to a window: the agent's
//! call (`ade::themes::set`, `ade::chat-rows::arrange`) begins a change and
//! waits, a window that has the asking chat open reads it and takes it, and the
//! call answers what the window said.
//!
//! One for looks and rows, so that both together change the screen only so
//! often, one after the other.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use super::{chat_rows, themes};

/// How often agents can change the screen, all of them together: a chat's name
/// proves nothing, so a number for each chat would be none.
pub(super) const MOST_CHANGES: usize = 4;
pub(super) const CHANGES_IN: Duration = Duration::from_secs(60);
/// How long a change waits for a window with the asking chat. A window that
/// opens the chat later doesn't get it.
pub(super) const SHOW_WITHIN: Duration = Duration::from_secs(4);
/// How long a change waits for the ones before it: less than whoever called
/// waits for the answer, or the screen would change after they gave up.
const TURN_WITHIN: Duration = Duration::from_secs(10);

/// What an agent wants to show.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum What {
    /// The theme with this id.
    Look(String),
    Rows(chat_rows::Rearrange),
}

/// On its way to the windows that show the asking chat.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Change {
    /// Names this change, not what it shows.
    pub(super) id: String,
    pub(super) session_id: String,
    pub(super) what: What,
}

/// What a window says about the change it took.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Seen {
    Look(themes::Seen),
    Rows(chat_rows::Seen),
}

impl Seen {
    /// Whether it answers this kind of change: the id of a row change means
    /// nothing to `ade::themes::shown`, and the other way round.
    fn answers(&self, what: &What) -> bool {
        matches!(
            (self, what),
            (Self::Look(_), What::Look(_)) | (Self::Rows(_), What::Rows(_))
        )
    }

    /// Whether the window can't do it, and changes nothing.
    fn refuses(&self) -> bool {
        matches!(self, Self::Rows(seen) if seen.unplaced.is_some())
    }
}

/// A change windows can still take, and what the first that did says about it.
#[derive(Debug)]
struct Open {
    change: Change,
    since: Instant,
    seen: Option<Seen>,
}

impl Open {
    fn is_in_time(&self) -> bool {
        self.since.elapsed() < SHOW_WITHIN
    }
}

/// What is on its way, and what the windows said to it.
#[derive(Debug)]
pub(super) struct Showing {
    /// Oldest first: the newest look alone, since it replaces the one before,
    /// and every change of the rows, since each builds on the one before and a
    /// window that was slow would miss it.
    open: Mutex<Vec<Open>>,
    /// Rings when a window took one.
    taken: watch::Sender<()>,
    recent: Mutex<VecDeque<Instant>>,
    /// One change after the other, each until a window took it or it is too
    /// late: two at once could both find room for one.
    turn: tokio::sync::Mutex<()>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Showing {
    pub(super) fn new() -> Self {
        Self {
            open: Mutex::new(Vec::new()),
            taken: watch::Sender::new(()),
            recent: Mutex::new(VecDeque::new()),
            turn: tokio::sync::Mutex::new(()),
        }
    }

    /// Wait for the changes before this one; if there is no room for it, or not
    /// in time, what to tell the agent.
    pub(super) async fn turn(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, String> {
        let Ok(turn) = tokio::time::timeout(TURN_WITHIN, self.turn.lock()).await else {
            return Err(
                "other changes of the look or the chat rows are still on their way; nothing was \
                 changed, try again in a few seconds"
                    .to_string(),
            );
        };
        self.room()?;
        Ok(turn)
    }

    /// Whether there is room for one more change; if not, what to tell the agent.
    pub(super) fn room(&self) -> Result<(), String> {
        let now = Instant::now();
        let mut recent = held(&self.recent);
        while recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= CHANGES_IN)
        {
            recent.pop_front();
        }
        if recent.len() >= MOST_CHANGES {
            let wait = CHANGES_IN - now.duration_since(recent[0]);
            return Err(format!(
                "agents changed the look or the chat rows {MOST_CHANGES} times in the last \
                 minute, which is the most; nothing was changed, try again in {} s",
                wait.as_secs() + 1
            ));
        }
        Ok(())
    }

    /// Something changed: a window took it, or a theme was saved.
    pub(super) fn count(&self) {
        held(&self.recent).push_back(Instant::now());
    }

    /// The changes windows can still take, oldest first.
    pub(super) fn open(&self) -> Vec<Change> {
        let open = held(&self.open);
        let can_be_taken =
            |one: &&Open| one.is_in_time() && !one.seen.as_ref().is_some_and(Seen::refuses);
        let still = open.iter().filter(can_be_taken);
        still.map(|one| one.change.clone()).collect()
    }

    /// Only with the turn: nobody waits for what this drops.
    pub(super) fn begin(&self, session_id: &str, what: What) -> Change {
        let change = Change {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            what,
        };
        let is_look = |change: &Change| matches!(change.what, What::Look(_));
        let mut open = held(&self.open);
        open.retain(|one| one.is_in_time() && !(is_look(&change) && is_look(&one.change)));
        open.push(Open {
            change: change.clone(),
            since: Instant::now(),
            seen: None,
        });
        change
    }

    /// A window is about to show `id`; false if it is too late for that, or if a
    /// window refused it: the agent heard that nothing changed.
    pub(super) fn take(&self, id: &str, seen: Seen) -> bool {
        let mut open = held(&self.open);
        let Some(one) = open
            .iter_mut()
            .find(|one| one.change.id == id && seen.answers(&one.change.what) && one.is_in_time())
        else {
            return false;
        };
        // The agent hears the first; a second window may have other rows.
        let shows = !one.seen.get_or_insert(seen).refuses();
        drop(open);
        self.taken.send_replace(());
        shows
    }

    /// Wait until a window took `change`; `None` if there is no such window.
    pub(super) async fn wait(&self, change: &Change) -> Option<Seen> {
        let mut taken = self.taken.subscribe();
        let answer = || {
            let open = held(&self.open);
            let one = open.iter().find(|one| one.change.id == change.id)?;
            one.seen.clone()
        };
        let waited = tokio::time::timeout(SHOW_WITHIN, async {
            loop {
                if let Some(seen) = answer() {
                    return Some(seen);
                }
                taken.changed().await.ok()?;
            }
        })
        .await;
        // Once more: a window may have been told that it is in time at the last
        // moment. From here on `take` refuses, since the change began before.
        waited.ok().flatten().or_else(answer)
    }
}
