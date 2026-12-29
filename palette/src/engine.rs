//! What the engine has to open: its workers, their functions and the chats.
//!
//! Each is read by itself, so that one that is slow or away costs only its own
//! rows. A palette asks at each key: what was read is kept, and read again when
//! a palette opens or once it is old, without making the key wait.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::bus::{Bus, absent};
use crate::row::{Kind, Row};

/// How long a palette that opens waits for what is new, before it shows what
/// was there the last time.
const OPENING: Duration = Duration::from_millis(400);
/// How long the first answer of all is waited for.
const FIRST: Duration = Duration::from_secs(2);
/// One that is older is read again.
const OLD: Duration = Duration::from_secs(10);
/// Two palettes that open together read once.
const NEW: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(10);
/// The most recent ones; older ones are found by what was said in them.
const CHATS: usize = 300;

/// What does not answer is named to whoever asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Chats,
    Workers,
    Functions,
}

impl Source {
    const ALL: [Source; 3] = [Source::Chats, Source::Workers, Source::Functions];

    pub fn name(self) -> &'static str {
        match self {
            Source::Chats => "chats",
            Source::Workers => "workers",
            Source::Functions => "functions",
        }
    }

    fn call(self) -> (&'static str, Value) {
        match self {
            Source::Chats => (
                "session::list",
                json!({
                    "limit": CHATS,
                    "order": "updated_desc",
                    "kinds": ["user"],
                    "roots": true,
                    "archived": "exclude",
                }),
            ),
            Source::Workers => ("engine::workers::list", json!({})),
            Source::Functions => ("engine::functions::list", json!({})),
        }
    }

    fn rows(self, answer: &Value) -> Vec<Row> {
        let list = |key: &str| answer[key].as_array().cloned().unwrap_or_default();
        match self {
            Source::Chats => list("sessions").iter().filter_map(chat).collect(),
            Source::Workers => list("workers").iter().filter_map(worker).collect(),
            Source::Functions => list("functions").iter().filter_map(function).collect(),
        }
    }
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// A chat the person has in their list: not a side chat, which opens from its
/// own, nor Home's.
fn chat(session: &Value) -> Option<Row> {
    let of = &session["metadata"];
    if text(&of["side_chat_of"]).is_some() || !of["home"].is_null() {
        return None;
    }
    let id = text(&session["session_id"])?;
    Some(Row {
        detail: text(&session["description"]),
        ..chat_row(&id, &session["title"], &session["updated_at"])
    })
}

pub fn chat_row(id: &str, title: &Value, updated_at: &Value) -> Row {
    let title = text(title).unwrap_or_else(|| "Untitled".into());
    Row {
        updated_at: updated_at.as_i64(),
        ..Row::new(format!("chat:{id}"), Kind::Chat, title)
    }
}

fn worker(worker: &Value) -> Option<Row> {
    let name = text(&worker["name"])?;
    if passes_by(&name) {
        return None;
    }
    let detail = match worker["function_count"].as_u64().unwrap_or_default() {
        1 => "1 function".to_string(),
        many => format!("{many} functions"),
    };
    Some(Row {
        detail: Some(detail),
        version: text(&worker["version"]),
        ..Row::new(format!("worker:{name}"), Kind::Worker, name)
    })
}

/// A command line that is calling now, or a device with the iii app
/// (`iii-desktop-eacffa83`): on the engine's list, and nothing to open.
fn passes_by(name: &str) -> bool {
    let of_a_device = |rest: &str| {
        let id = rest.rsplit('-').next().unwrap_or_default();
        id != rest && id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit())
    };
    name.starts_with("iii-cli:") || name.strip_prefix("iii-").is_some_and(of_a_device)
}

fn function(function: &Value) -> Option<Row> {
    let id = text(&function["function_id"])?;
    // Only their own worker calls them.
    if function["private"] == true {
        return None;
    }
    let worker = text(&function["worker_name"]);
    Some(Row {
        detail: text(&function["description"]),
        keywords: worker.iter().cloned().collect(),
        worker,
        ..Row::new(format!("function:{id}"), Kind::Function, id)
    })
}

/// What was read of one source, and when it was asked for.
#[derive(Clone)]
struct Read {
    at: Instant,
    rows: Arc<Vec<Row>>,
    /// It did not answer, and `rows` are of the time before.
    failed: bool,
}

struct Kept {
    source: Source,
    bus: Arc<dyn Bus>,
    /// When it was asked for the first time.
    asked: OnceLock<Instant>,
    last: Mutex<Option<Read>>,
    /// Held by whoever reads: the others wait for the same answer.
    reading: tokio::sync::Mutex<()>,
}

impl Kept {
    fn last(&self) -> Option<Read> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What there is, `opens` for a palette that opens.
    async fn get(self: &Arc<Self>, opens: bool) -> Option<Read> {
        let last = self.last();
        let (old, wait) = match &last {
            // Once: with a source that hangs, the keys after the first go on.
            None => {
                let asked = self.asked.get_or_init(Instant::now);
                (Duration::ZERO, FIRST.saturating_sub(asked.elapsed()))
            }
            Some(_) if opens => (NEW, OPENING),
            Some(read) if read.failed => (NEW, Duration::ZERO),
            Some(_) => (OLD, Duration::ZERO),
        };
        if last.is_some_and(|read| read.at.elapsed() < old) {
            return self.last();
        }
        // Goes on after this call stops waiting.
        let kept = self.clone();
        let reading = tokio::spawn(async move { kept.read().await });
        let _ = tokio::time::timeout(wait, reading).await;
        self.last()
    }

    async fn read(&self) {
        let asked = Instant::now();
        let _reading = self.reading.lock().await;
        if self.last().is_some_and(|read| read.at >= asked) {
            return;
        }
        let at = Instant::now();
        let (function_id, payload) = self.source.call();
        let answer = self.bus.call(function_id, payload, TIMEOUT).await;
        let read = match answer {
            Ok(answer) => Read {
                at,
                rows: Arc::new(self.source.rows(&answer)),
                failed: false,
            },
            Err(error) if absent(&error) => Read {
                at,
                rows: Arc::default(),
                failed: false,
            },
            Err(error) => {
                tracing::warn!(function_id, %error, "not read");
                let rows = self.last().map(|read| read.rows).unwrap_or_default();
                Read {
                    at,
                    rows,
                    failed: true,
                }
            }
        };
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(read);
    }
}

pub struct Engine {
    kept: [Arc<Kept>; 3],
}

impl Engine {
    pub fn new(bus: &Arc<dyn Bus>) -> Self {
        Self {
            kept: Source::ALL.map(|source| {
                Arc::new(Kept {
                    source,
                    bus: bus.clone(),
                    asked: OnceLock::new(),
                    last: Mutex::default(),
                    reading: tokio::sync::Mutex::default(),
                })
            }),
        }
    }

    /// Its rows, the chats first, and the sources that did not answer.
    pub async fn rows(&self, opens: bool) -> (Vec<Row>, Vec<&'static str>) {
        let [chats, workers, functions] = &self.kept;
        let read = tokio::join!(chats.get(opens), workers.get(opens), functions.get(opens));
        let (mut rows, mut missing) = (Vec::new(), Vec::new());
        for (source, read) in Source::ALL.into_iter().zip([read.0, read.1, read.2]) {
            if read.as_ref().is_none_or(|read| read.failed) {
                missing.push(source.name());
            }
            rows.extend(read.iter().flat_map(|read| read.rows.iter().cloned()));
        }
        (rows, missing)
    }
}
