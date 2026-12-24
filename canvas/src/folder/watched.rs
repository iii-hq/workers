//! What is open on each canvas, known without going to its folder: who looks
//! after the rounds asks every two seconds.

use std::collections::HashMap;

use super::model::{Kind, Round, Status};
use super::{Canvas, Event, Store, What, lock};

const MINUTE: i64 = 60_000;
/// What was heard of a conversation is taken as true for this long.
const FRESH: i64 = 90_000;
/// When a person should be told that no answer came.
const UNREAD: i64 = 2 * MINUTE;
/// And when they should know that their agent is at something else.
const ELSEWHERE: i64 = 10 * MINUTE;
const STILL: i64 = 15 * MINUTE;

/// What a conversation is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Talk {
    /// Nobody can tell.
    #[default]
    Unknown,
    /// It is in the middle of a turn.
    Busy,
    /// Its turn ended, and it waits for the person.
    Idle,
    /// There is no such conversation any more.
    Gone,
}

impl Talk {
    /// It writes nothing by itself any more.
    pub fn is_over(self) -> bool {
        matches!(self, Self::Idle | Self::Gone)
    }
}

/// How the conversations of a canvas are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Heard {
    /// The one that hears the notes.
    pub agent: Talk,
    /// Since when that one is busy, as far as anybody saw. In milliseconds
    /// since 1970.
    pub busy_since: Option<i64>,
    /// The one that draws the open round.
    pub drawer: Talk,
}

/// A canvas on which something is going on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Open {
    pub canvas_id: String,
    pub agent: Option<String>,
    /// What that one is called.
    pub agent_title: Option<String>,
    /// A conversation that draws here and isn't the one that hears the notes.
    pub stranger: Option<String>,
    pub drawing: Option<Drawing>,
    pub unread: Option<Unread>,
}

impl Open {
    fn is_quiet(&self) -> bool {
        self.drawing.is_none() && self.unread.is_none() && self.stranger.is_none()
    }
}

/// The round being drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawing {
    pub round: u32,
    /// Somebody said that it began, and will say that it ends.
    pub announced: bool,
    pub session: Option<String>,
    pub last_sign: i64,
}

/// Notes that were sent and not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub round: u32,
    pub sent_at: i64,
    /// Since when nothing else is in their way.
    pub since: i64,
    pub told_at: Option<i64>,
    pub reminded: bool,
}

#[derive(Default)]
pub(super) struct Table(HashMap<String, Row>);

#[derive(Default)]
struct Row {
    open: Open,
    heard: Heard,
    /// When it was heard.
    at: i64,
}

/// Why nothing comes of a round for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody has the canvas.
    NoAgent,
    /// Who had it is no more.
    AgentGone,
    /// It was told, and didn't read.
    NotRead,
    /// It is busy with something else, at least since then.
    Elsewhere(i64),
    /// Who was drawing is no more.
    DrawerGone,
    /// Who was drawing stopped, and didn't say so.
    Stopped,
}

impl Trouble {
    /// In a sentence for the person.
    pub fn words(self, now: i64) -> String {
        match self {
            Self::NoAgent => "No agent has this canvas. Give it to one.".to_string(),
            Self::AgentGone => {
                "The conversation that had this canvas is gone. Give it to another agent."
                    .to_string()
            }
            Self::NotRead => "Its agent was told, and didn't read the notes.".to_string(),
            Self::Elsewhere(since) => format!(
                "Its agent has been busy with something else for {}. It reads the notes when that ends.",
                how_long(now - since)
            ),
            Self::DrawerGone => {
                "The conversation that was drawing is gone. Give the canvas to another agent."
                    .to_string()
            }
            Self::Stopped => "Its agent stopped and didn't say that it ended.".to_string(),
        }
    }

    /// Since when its agent is busy with something else.
    pub fn busy_since(self) -> Option<i64> {
        match self {
            Self::Elsewhere(since) => Some(since),
            _ => None,
        }
    }
}

fn how_long(ms: i64) -> String {
    let several = |count: i64, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    match ms / MINUTE {
        minutes @ ..60 => several(minutes.max(1), "minute"),
        minutes @ 60..2_880 => several(minutes / 60, "hour"),
        minutes => several(minutes / 1_440, "day"),
    }
}

/// What tells whether a round got stuck.
#[derive(Debug, Clone, Copy)]
pub struct Watch {
    now: i64,
    heard: Heard,
    has_agent: bool,
    drawing: bool,
}

impl Watch {
    fn is_late(&self, since: i64, limit: i64) -> bool {
        self.now - since > limit
    }

    /// Notes sent, and not read since then.
    fn of_sent(&self, since: i64) -> Option<Trouble> {
        match self.heard.agent {
            Talk::Gone => Some(Trouble::AgentGone),
            // It draws the round before, and that is no other thing.
            _ if self.drawing => None,
            // It reads them when it ends what it does: nothing is lost, and
            // the person may still want to know what they wait for.
            Talk::Busy => self
                .is_late(since, ELSEWHERE)
                .then_some(Trouble::Elsewhere(self.heard.busy_since.unwrap_or(since))),
            _ if !self.is_late(since, UNREAD) => None,
            _ if !self.has_agent => Some(Trouble::NoAgent),
            _ => Some(Trouble::NotRead),
        }
    }

    fn of_drawing(&self, last_sign: i64) -> Option<Trouble> {
        match self.heard.drawer {
            Talk::Gone => Some(Trouble::DrawerGone),
            Talk::Busy => None,
            _ if !self.is_late(last_sign, STILL) => None,
            _ => Some(Trouble::Stopped),
        }
    }

    /// When it is.
    pub fn now(&self) -> i64 {
        self.now
    }
}

impl Round {
    /// Why the person has no answer yet, once it is time to say so.
    pub fn trouble(&self, watch: Watch) -> Option<Trouble> {
        match self.status {
            Status::Sent => watch.of_sent(self.told_at.unwrap_or(self.created_at)),
            Status::Drawing => watch.of_drawing(self.last_sign()),
            _ => None,
        }
    }
}

impl Open {
    /// The same for each round that is open, without going to its folder.
    pub fn troubles(&self, heard: Heard, now: i64) -> Vec<(u32, Option<Trouble>)> {
        let drawing = self.drawing.as_ref();
        let watch = Watch {
            now,
            heard,
            has_agent: self.agent.is_some(),
            drawing: drawing.is_some(),
        };
        let of_drawing = drawing.map(|open| (open.round, watch.of_drawing(open.last_sign)));
        let sent = self
            .unread
            .as_ref()
            .filter(|unread| drawing.is_none_or(|drawing| drawing.round != unread.round));
        let of_sent = sent.map(|unread| {
            let since = unread.told_at.unwrap_or(unread.sent_at);
            (unread.round, watch.of_sent(since))
        });
        of_drawing.into_iter().chain(of_sent).collect()
    }
}

impl Canvas<'_> {
    pub fn watch(&self) -> Watch {
        Watch {
            now: self.now,
            heard: self.heard,
            has_agent: self.file.agent.is_some(),
            drawing: self.drawing().is_some(),
        }
    }

    /// The notes no agent read, even if somebody draws in their round already.
    pub fn unread(&self) -> Option<&Round> {
        let drawing = || {
            let begun = self.drawing()?;
            (begun.kind == Kind::Notes && begun.read_at.is_none()).then_some(begun)
        };
        self.waiting().or_else(drawing)
    }

    fn open_now(&self) -> Open {
        let agent = self
            .file
            .agent
            .as_ref()
            .map(|agent| agent.session_id.clone());
        Open {
            canvas_id: self.id.clone(),
            agent_title: self
                .file
                .agent
                .as_ref()
                .and_then(|agent| agent.title.clone()),
            stranger: self
                .hand
                .clone()
                .filter(|hand| Some(hand) != agent.as_ref()),
            drawing: self.drawing().map(|round| Drawing {
                round: round.n,
                announced: round.kind != Kind::Conversation,
                session: round.session.clone().or_else(|| agent.clone()),
                last_sign: round.last_sign(),
            }),
            unread: self.unread().map(|round| Unread {
                round: round.n,
                sent_at: round.created_at,
                since: round.free_at.unwrap_or(round.created_at),
                told_at: round.told_at,
                reminded: round.reminded_at.is_some(),
            }),
            agent,
        }
    }
}

impl Store {
    /// What is known of the conversations of a canvas now.
    pub(super) fn heard_of(&self, id: &str) -> Heard {
        let table = lock(&self.open);
        let row = table.0.get(id).filter(|row| self.now() - row.at < FRESH);
        row.map(|row| row.heard).unwrap_or_default()
    }

    /// Remembers what is open on a canvas, each time somebody leaves it.
    pub(super) fn leave(&self, canvas: &Canvas) {
        let mut open = canvas.open_now();
        let mut table = lock(&self.open);
        let row = table.0.entry(canvas.id.clone()).or_default();
        if open.stranger.is_none() {
            let before = row.open.stranger.take();
            open.stranger = before.filter(|before| Some(before) != open.agent.as_ref());
        }
        // What was heard was of other conversations.
        if row.open.agent != open.agent {
            row.at = 0;
        }
        let quiet = open.is_quiet();
        row.open = open;
        if quiet {
            table.0.remove(&canvas.id);
        }
    }

    pub(super) fn forget(&self, id: &str) {
        lock(&self.open).0.remove(id);
    }

    /// The canvases on which something is going on.
    pub fn open_ones(&self) -> Vec<Open> {
        let table = lock(&self.open);
        let mut open: Vec<Open> = table.0.values().map(|row| row.open.clone()).collect();
        open.sort_by(|a, b| a.canvas_id.cmp(&b.canvas_id));
        open
    }

    /// Says how the conversations of a canvas are.
    pub fn hear(&self, id: &str, heard: Heard) {
        let now = self.now();
        if let Some(row) = lock(&self.open).0.get_mut(id) {
            (row.heard, row.at) = (heard, now);
        }
    }

    /// The one who draws on a canvas was looked at: there is no more to do
    /// about it.
    pub fn judged(&self, id: &str) {
        let mut table = lock(&self.open);
        if let Some(row) = table.0.get_mut(id) {
            row.open.stranger = None;
            if row.open.is_quiet() {
                table.0.remove(id);
            }
        }
    }

    /// Says that a round looks different, though nothing was written.
    pub fn round_looks_different(&self, id: &str, round: Option<u32>) {
        self.tell(vec![Event::Changed {
            canvas_id: id.to_string(),
            round,
            what: What::Round,
        }]);
    }
}
