//! A theme an agent sets, on its way to a window: `ade::themes::set` begins a
//! change and waits, a window that has the asking chat open reads it and takes
//! it, and `set` answers what the window said.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use tokio::sync::watch;
use tokio::time::Instant;

/// How often agents can change the look, all of them together: a chat's name
/// proves nothing, so a number for each chat would be none.
pub(super) const MOST_CHANGES: usize = 4;
pub(super) const CHANGES_IN: Duration = Duration::from_secs(60);
/// How long a change waits for a window with the asking chat. A window that
/// opens the chat later doesn't get it.
const SHOW_WITHIN: Duration = Duration::from_secs(4);

/// A theme on its way to the windows that show the asking chat.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Change {
    /// Names this change, not the theme.
    pub id: String,
    pub session_id: String,
    pub theme_id: String,
}

/// The change some window took, and what it says about it.
#[derive(Debug, Default)]
struct Taken {
    change: String,
    seen: Seen,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Seen {
    /// The colours the window had to move.
    pub(super) adjusted: Vec<String>,
    /// False when the window is light and the theme only dark, or the other
    /// way round.
    pub(super) visible: bool,
}

impl Taken {
    fn of(&self, change: &Change) -> Option<Seen> {
        (self.change == change.id).then(|| self.seen.clone())
    }
}

/// The newest change, and what the windows said to it.
#[derive(Debug)]
pub(super) struct Showing {
    now: Mutex<Option<(Change, Instant)>>,
    taken: watch::Sender<Taken>,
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
            taken: watch::Sender::new(Taken::default()),
            recent: Mutex::new(VecDeque::new()),
            turn: tokio::sync::Mutex::new(()),
        }
    }

    /// Whether there is room for one more change, or in how many seconds.
    pub(super) fn room(&self) -> Result<(), u64> {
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
            return Err(wait.as_secs() + 1);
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

    pub(super) fn begin(&self, session_id: &str, theme_id: &str) -> Change {
        let change = Change {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            theme_id: theme_id.to_string(),
        };
        *held(&self.now) = Some((change.clone(), Instant::now()));
        change
    }

    /// A window is about to show `id`; false if it is too late for that.
    pub(super) fn take(&self, id: &str, seen: Seen) -> bool {
        // Held until it is said, so that `wait` can't give up in between.
        let now = held(&self.now);
        let current = now
            .as_ref()
            .is_some_and(|(change, since)| change.id == id && since.elapsed() < SHOW_WITHIN);
        if current {
            self.taken.send_replace(Taken {
                change: id.to_string(),
                seen,
            });
        }
        current
    }

    /// Wait until a window took `change`; `None` if there is no such window.
    pub(super) async fn wait(&self, change: &Change) -> Option<Seen> {
        let mut taken = self.taken.subscribe();
        let waited = tokio::time::timeout(
            SHOW_WITHIN,
            taken.wait_for(|taken| taken.change == change.id),
        )
        .await;
        if let Ok(Ok(taken)) = waited {
            return taken.of(change);
        }
        let mut now = held(&self.now);
        let late = self.taken.borrow().of(change);
        if late.is_none() && now.as_ref().is_some_and(|(one, _)| one.id == change.id) {
            *now = None;
        }
        late
    }
}
