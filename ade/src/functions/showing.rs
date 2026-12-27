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
const SHOW_WITHIN: Duration = Duration::from_secs(4);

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
}

/// The change some window took, and what it says about it.
#[derive(Debug)]
struct Taken {
    change: String,
    seen: Seen,
}

/// The newest change, and what the windows said to it.
#[derive(Debug)]
pub(super) struct Showing {
    now: Mutex<Option<(Change, Instant)>>,
    taken: watch::Sender<Option<Taken>>,
    recent: Mutex<VecDeque<Instant>>,
    /// One change after the other, each until a window took it or it is too
    /// late: two at once would hide each other.
    pub(super) turn: tokio::sync::Mutex<()>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Showing {
    pub(super) fn new() -> Self {
        Self {
            now: Mutex::new(None),
            taken: watch::Sender::new(None),
            recent: Mutex::new(VecDeque::new()),
            turn: tokio::sync::Mutex::new(()),
        }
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

    pub(super) fn count(&self) {
        held(&self.recent).push_back(Instant::now());
    }

    /// The change windows can still take.
    pub(super) fn current(&self) -> Option<Change> {
        let now = held(&self.now);
        let (change, since) = now.as_ref()?;
        (since.elapsed() < SHOW_WITHIN).then(|| change.clone())
    }

    pub(super) fn begin(&self, session_id: &str, what: What) -> Change {
        let change = Change {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            what,
        };
        *held(&self.now) = Some((change.clone(), Instant::now()));
        change
    }

    /// A window is about to show `id`; false if it is too late for that.
    pub(super) fn take(&self, id: &str, seen: Seen) -> bool {
        // Held until it is said, so that `wait` can't give up in between.
        let now = held(&self.now);
        let current = now.as_ref().is_some_and(|(change, since)| {
            change.id == id && seen.answers(&change.what) && since.elapsed() < SHOW_WITHIN
        });
        if current {
            self.taken.send_replace(Some(Taken {
                change: id.to_string(),
                seen,
            }));
        }
        current
    }

    /// Wait until a window took `change`; `None` if there is no such window.
    pub(super) async fn wait(&self, change: &Change) -> Option<Seen> {
        let of = |taken: &Option<Taken>| {
            let taken = taken.as_ref().filter(|taken| taken.change == change.id);
            taken.map(|taken| taken.seen.clone())
        };
        let mut taken = self.taken.subscribe();
        let taken = taken.wait_for(|taken| of(taken).is_some());
        if let Ok(Ok(taken)) = tokio::time::timeout(SHOW_WITHIN, taken).await {
            return of(&taken);
        }
        let mut now = held(&self.now);
        let late = of(&self.taken.borrow());
        if late.is_none() && now.as_ref().is_some_and(|(one, _)| one.id == change.id) {
            *now = None;
        }
        late
    }
}
