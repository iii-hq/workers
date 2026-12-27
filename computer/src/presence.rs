//! Who is at a computer besides the call being served: the viewers of its
//! live screen, the person at the wheel, and the run that drives it. Plain
//! state; [`crate::session::Session`] holds it and tells who follows.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::journal::Conversation;

/// How long a viewer's lease may last, and how long it does when it says
/// nothing (ms).
pub const LEASE_MS: std::ops::RangeInclusive<u64> = 5_000..=120_000;
pub const DEFAULT_LEASE_MS: u64 = 20_000;
/// How long one hold may last (seconds): whoever holds renews it, and one who
/// went away lets go within a minute.
pub const HOLD_SECONDS: std::ops::RangeInclusive<u64> = 1..=60;
/// How long a run that stopped to ask keeps its inputs, in memory.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(30 * 60);

/// The longest texts told of a run, in characters: they come from an app or a
/// caller, and a phone lays out every one of them. The run itself keeps them
/// whole.
pub const APP_CHARS: usize = 80;
pub const FIELD_CHARS: usize = 120;
pub const GOAL_CHARS: usize = 600;
pub const REASON_CHARS: usize = 400;
/// The most input fields told of a run.
pub const FIELDS: usize = 40;

/// `text`, or its first `most` characters and that there is more.
pub fn short(text: &str, most: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// The viewers of a session's live screen. One with an id holds a lease it
/// renews; one without joins and leaves (a console page).
#[derive(Default)]
pub struct Viewers {
    pub anonymous: usize,
    leased: HashMap<String, Instant>,
}

impl Viewers {
    pub fn none(&self) -> bool {
        self.anonymous == 0 && self.leased.is_empty()
    }

    pub fn leased(&self) -> bool {
        !self.leased.is_empty()
    }

    /// Join, or renew.
    pub fn lease(&mut self, id: String, for_ms: u64) {
        let ends = Instant::now() + Duration::from_millis(for_ms);
        self.leased.insert(id, ends);
    }

    pub fn leave(&mut self, id: &str) -> bool {
        self.leased.remove(id).is_some()
    }

    /// Drop the leases that ended; true when one did.
    pub fn lapse(&mut self) -> bool {
        let (now, before) = (Instant::now(), self.leased.len());
        self.leased.retain(|_, ends| *ends > now);
        self.leased.len() != before
    }

    pub fn clear(&mut self) {
        self.anonymous = 0;
        self.leased.clear();
    }
}

/// A person at the wheel: until it ends, nobody else does anything there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    /// When it was taken, by the clock people see.
    pub since_ms: i64,
    /// When it ends ([`clock::steady_ms`]): no clock that is set ends it, or keeps it.
    pub until: i64,
    /// What the holder calls itself. Whoever says it acts as them: it is
    /// compared, and never told.
    pub holder: String,
    /// They are giving it back: it is not renewed any more, only taken anew.
    pub leaving: bool,
}

/// A hold as it is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HoldTold {
    pub since_ms: i64,
    /// It ends then, unless it is renewed.
    pub until_ms: i64,
    /// It is the hold of the `holder` who asks.
    pub yours: bool,
}

impl Hold {
    pub fn told(&self, asker: Option<&str>) -> HoldTold {
        HoldTold {
            since_ms: self.since_ms,
            until_ms: clock::told(self.until),
            yours: asker == Some(self.holder.as_str()),
        }
    }
}

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Running,
    /// It stopped at a field no input was given for: somebody has to say.
    Asking,
    Ended,
}

/// A run as `computer::sessions::list` tells it: no goal, no inputs.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RunBrief {
    /// The run's id (`run` of its acts).
    pub run: String,
    /// The app it drives.
    pub app: String,
    pub stage: Stage,
    /// The conversation it works for. Absent when a person started it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    pub started_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<i64>,
}

/// The last run of a session, while it is remembered.
#[derive(Clone)]
pub struct Task {
    pub brief: RunBrief,
    pub goal: String,
    pub app_name: Option<String>,
    pub app_pid: Option<u32>,
    /// What it may type. Kept only while it runs or asks, in memory.
    pub inputs: std::collections::BTreeMap<String, String>,
    /// How it ended (`done`, `blocked`, ...), and why.
    pub status: Option<crate::functions::run::RunStatus>,
    pub reason: Option<String>,
    /// The field it asks for, and whether that hides what is typed in it.
    pub asks: Option<String>,
    pub asks_secret: bool,
    pub asked: Option<Instant>,
    /// Somebody asked it to end.
    pub stop: Arc<AtomicBool>,
}

impl Task {
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Who may go on with it, or end it: a person, or the conversation it
    /// works for.
    pub fn answers_to(&self, who: Option<&Conversation>) -> bool {
        who.is_none_or(|who| {
            self.brief
                .conversation
                .as_ref()
                .is_some_and(|its| its.id == who.id)
        })
    }

    /// Its answer can still come: the inputs are there.
    pub fn answerable(&self) -> bool {
        self.brief.stage == Stage::Asking
            && self.asked.is_some_and(|at| at.elapsed() < ANSWER_WITHIN)
    }
}
