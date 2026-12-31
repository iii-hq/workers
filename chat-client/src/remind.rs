//! Tells the person what they wanted to be reminded of, once on each machine that is on.
//!
//! Beside the connection: a reminder is told without one, too. One that is late may have been done on another machine
//! while this one was off or asleep, so the server is asked first. One that is due while the person takes no notices
//! waits until they do.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use iii_chat_protocol::Res;
use rusqlite::params;

use crate::chat::Chat;
use crate::core::Core;
use crate::events::ChatEvent;
use crate::notify;
use crate::now_ms;
use crate::personal::{REMIND, Reminder};
use crate::saved;
use crate::session::{Session, Stage};
use crate::store::Store;
use crate::when::Clock;

const EVERY: Duration = Duration::from_secs(1);
/// From then on it counts as late.
const LATE_MS: i64 = 60_000;
/// One that is older only stands in Later.
const OLD_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a late one waits for the server.
const ALONE: Duration = Duration::from_secs(20);

impl Store {
    /// The reminders that this machine still has to tell, now or later. One that was moved is told again.
    fn untold_reminders(&self, now: i64) -> Res<Vec<(String, Reminder)>> {
        let mut open = Vec::new();
        for (id, reminder) in self.personals_as::<Reminder>(REMIND)? {
            if reminder.done || reminder.at <= now - OLD_MS {
                continue;
            }
            let sql = "SELECT 1 FROM reminded WHERE id = ?1 AND at = ?2";
            let told = self.row(sql, params![id, reminder.at], |_| Ok(()))?;
            if told.is_none() {
                open.push((id, reminder));
            }
        }
        Ok(open)
    }

    fn reminded(&self, id: &str, at: i64, now: i64) -> Res<()> {
        self.run("DELETE FROM reminded WHERE at < ?1", [now - 2 * OLD_MS])?;
        self.run(
            "INSERT OR REPLACE INTO reminded (id, at) VALUES (?1, ?2)",
            params![id, at],
        )
        .map(drop)
    }

    /// Another number when something was written since.
    fn changes(&self) -> Res<i64> {
        let changes = self.row("SELECT total_changes()", [], |r| r.get(0))?;
        Ok(changes.unwrap_or_default())
    }
}

/// Knows when there is something to look for, so that most looks cost nothing.
#[derive(Default)]
pub struct Reminders {
    looked: Option<i64>,
    next: Option<i64>,
    /// How many wait for the end of a pause.
    held: usize,
}

impl Reminders {
    /// What is due by now and is told by this. `alone`: the server was not there for a while.
    pub async fn due(&mut self, session: &Session, now: i64, alone: bool) -> Res<Vec<ChatEvent>> {
        if session.stage() != Stage::Ready || !self.may_be_due(&session.core(), now)? {
            return Ok(Vec::new());
        }
        let look = || {
            let mut open = session.core().store.untold_reminders(now)?;
            open.retain(|(_, reminder)| reminder.is_due(now));
            Ok(open)
        };
        let mut due = look()?;
        let late = |(_, r): &(String, Reminder)| r.at < now - LATE_MS;
        if due.iter().any(late) && !alone {
            if session.online() {
                // Whether it answers or not: the person is told.
                let _ = tokio::time::timeout(ALONE, session.sync()).await;
                due = look()?;
            } else {
                due.retain(|one| !late(one));
                self.looked = None;
            }
        }
        let core = session.core();
        let prefs = notify::prefs(&core);
        if !due.is_empty() && notify::is_quiet(&core, &prefs, now) {
            // Nobody is told, and yet they are due: the lists count them.
            let known = std::mem::replace(&mut self.held, due.len());
            return Ok(match known == due.len() {
                true => Vec::new(),
                false => vec![ChatEvent::Lists],
            });
        }
        self.held = 0;
        // How a time is said is the page's: here it is only there to read a reminder.
        let clock = Clock::new(now, "UTC", false)?;
        let mut events = Vec::new();
        for (id, reminder) in due {
            core.store.reminded(&id, reminder.at, now)?;
            if let Some(it) = saved::one(&core, &clock, &id)? {
                events.push(ChatEvent::Reminded {
                    item: Box::new(it),
                    sound: prefs.sound.unwrap_or(true),
                });
            }
        }
        Ok(events)
    }

    fn may_be_due(&mut self, core: &Core, now: i64) -> Res<bool> {
        let changes = core.store.changes()?;
        if self.looked != Some(changes) {
            let open = core.store.untold_reminders(now)?;
            self.next = open.iter().map(|(_, r)| r.at).min();
            self.looked = Some(changes);
        }
        Ok(self.next.is_some_and(|at| at <= now))
    }
}

/// Tells them for as long as the session is open.
pub async fn keep(chat: Arc<Chat>, session: Weak<Session>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut reminders = Reminders::default();
    let mut gone = Instant::now();
    loop {
        tick.tick().await;
        let Some(session) = session.upgrade() else {
            return;
        };
        if session.online() {
            gone = Instant::now();
        }
        let alone = gone.elapsed() >= ALONE;
        match reminders.due(&session, now_ms(), alone).await {
            Ok(events) => {
                drop(session);
                for event in events {
                    chat.emit(event).await;
                }
            }
            Err(error) => tracing::warn!(%error, "a reminder is told later"),
        }
    }
}
