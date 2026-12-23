//! What was done on each computer: one [`Act`] per action, told to whoever
//! observes `computer::on-acted` and kept for a few days.
//!
//! - **Never the text.** An act says how many characters were typed
//!   ([`crate::typed`]).
//! - **Whether the screen changed.** The picture before an act is from right
//!   before it, taken for it when nobody has one; those after are taken while
//!   the screen settles, in the background: no caller waits for them. Any
//!   difference counts, however far from the finger, but for what was moving
//!   before the act and moves on ([`crate::motion`]). Where that leaves nothing
//!   to go by, or with no picture to compare, `changed` is absent.
//! - **Pictures are of somebody's screen.** They stay in memory, at most
//!   [`MEMORY_BYTES`], the oldest leaving first, and go with the worker. On
//!   disk only once a person asks (`computer::journal::keep`), in files only
//!   the worker's user reads, for a number of days and megabytes; turned off,
//!   the files are deleted.
//! - **The acts themselves** go to `journal/acts.jsonl` under `data_dir`, for
//!   `journal_days`, without what the app wrote on the elements (that is the
//!   screen's content too, and follows the pictures). With `journal` off,
//!   nothing is kept and no picture is taken: `changed` is absent then.
//! - **A gesture is one act.** What a person types or scrolls at the wheel
//!   comes in many calls; those that follow each other are one entry.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clock::{self, now_ms, steady_ms};
use crate::config::SharedConfig;
use crate::driver::Shot;
use crate::events::{Emitter, EventKind};
use crate::motion::Motion;
use crate::semantic::Target;
use crate::session::{Session, digest};

/// Most bytes of pictures in memory.
pub const MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Most acts kept, whatever their age.
const MAX_ACTS: usize = 20_000;
/// Typing or scrolling that goes on within this is the same act (ms).
const SAME_GESTURE_MS: i64 = 3_000;
/// When the screen is looked at after an act, counted from the act: the first
/// look that differs ends it.
#[cfg(not(test))]
const LOOKS: [Duration; 3] = [
    Duration::from_millis(300),
    Duration::from_millis(900),
    Duration::from_millis(2_000),
];
#[cfg(test)]
const LOOKS: [Duration; 3] = [
    Duration::from_millis(5),
    Duration::from_millis(15),
    Duration::from_millis(30),
];

/// The conversation an act was made for, as the caller's turn carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Conversation {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Where a call the harness makes for a session by itself names it, as for an
/// agent's observer: its baggage is empty, or of whoever caused the event
/// (`harness/src/clients/engine.rs`).
const SESSION_STAMP: &str = "__harness_session";

impl Conversation {
    /// The conversation this call is made for, as the harness says: on the
    /// call itself, or in the baggage of a turn. `None` for a call no
    /// conversation made (a person's, a script's). Read it in the handler's own
    /// task.
    pub fn calling() -> Option<Self> {
        use opentelemetry::baggage::BaggageExt;
        let context = opentelemetry::Context::current();
        let short = |value: &str| -> Option<String> {
            let value: String = value.trim().chars().take(200).collect();
            (!value.is_empty()).then_some(value)
        };
        let read = |key: &'static str| short(context.baggage().get(key)?.as_ref());
        let stamped = iii_sdk::current_invocation()
            .and_then(|call| short(call.metadata?.get(SESSION_STAMP)?.as_str()?));
        let turn = read("iii.session.id");
        let name = || read("iii.session.name");
        match stamped {
            Some(id) => Some(Self {
                name: name().filter(|_| turn.as_ref() == Some(&id)),
                id,
            }),
            None => Some(Self {
                id: turn?,
                name: name(),
            }),
        }
    }
}

/// A picture of a screen. Its bytes come from `computer::journal::picture`
/// while it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Picture {
    /// The same id is the same picture, always.
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub timestamp: i64,
}

/// Why nobody can say whether an act changed the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unsure {
    /// Another one came before the screen could show it.
    NextAct,
    /// Too much of the screen moves by itself, or the place it was made on.
    Moving,
}

/// One action on a computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Act {
    /// Orders the acts of this worker; the same act keeps its id.
    pub id: String,
    pub session_id: String,
    /// Which computer it was: `computers` of `computer::journal::list` says
    /// more about it. A `session_id` can come back for another computer.
    pub computer: String,
    /// When it was made; of a gesture in many calls, the last one.
    pub timestamp: i64,
    /// `computer::act`, or `computer::run` for one step of a run.
    pub function: String,
    /// `click`, `right_click`, `double_click`, `move`, `drag`, `scroll`,
    /// `type`, `press`, `invoke`, `set_value`, `toggle` or `select`.
    pub action: String,
    /// Where, in the pixels of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i64>,
    /// Where a drag ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_x: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_y: Option<i64>,
    /// Wheel notches of a scroll: positive goes down, and right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_x: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_y: Option<i64>,
    /// The keys of a shortcut or a named key. A character is never named: see
    /// `characters`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
    /// How many characters were typed. Which ones is never told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// The run this step belongs to, and the app it drives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// False when the computer refused it.
    pub ok: bool,
    /// Whether the screen changed. Absent while it settles (`settled` is
    /// false), when there was no picture to compare with, and when it can't be
    /// told (`unsure` says why). What moved by itself before is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsure: Option<Unsure>,
    /// An act is told twice, with the same id: as it lands, and once the
    /// screen settled.
    pub settled: bool,
    /// The conversation it was made for; absent when no conversation did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Picture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Picture>,
}

impl Act {
    pub(crate) fn at(x: i64, y: i64) -> Self {
        Self {
            x: Some(x),
            y: Some(y),
            ..Self::default()
        }
    }

    pub(crate) fn typed(characters: usize) -> Self {
        Self {
            characters: Some(characters),
            ..Self::default()
        }
    }
}

/// A computer the journal speaks of, open or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Computer {
    /// What [`Act::computer`] holds.
    pub computer: String,
    pub session_id: String,
    /// The name somebody gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub endpoint: String,
    pub os: String,
    pub width: u32,
    pub height: u32,
    pub created_ms: i64,
}

/// What the journal keeps, and for how long.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Keeps {
    /// False when nothing is kept.
    pub enabled: bool,
    /// Days the acts are kept.
    pub days: u64,
    /// Days the pictures are kept on disk; 0 keeps them in memory only, until
    /// the worker stops or newer ones take their place.
    pub picture_days: u64,
    /// The most the pictures take on disk (MB).
    pub picture_mb: u64,
}

/// One line of `acts.jsonl`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Computer(Computer),
    Act(Box<Act>),
}

/// The newest picture of a session's screen.
#[derive(Clone)]
pub struct Seen {
    pub shot: Arc<Shot>,
    pub digest: u64,
    /// When its capture began ([`steady_ms`]).
    pub at: i64,
}

impl Seen {
    pub fn new(shot: Arc<Shot>, at: i64) -> Self {
        Self {
            digest: digest(&shot.bytes),
            shot,
            at,
        }
    }

    /// The picture of `session`'s screen this is: the same id for the same
    /// picture.
    pub fn picture(&self, session: &Session) -> Picture {
        let screen = self.shot.size.unwrap_or_else(|| session.screen());
        Picture {
            id: format!("{}-{:016x}", session.computer(), self.digest),
            width: screen.width,
            height: screen.height,
            timestamp: clock::told(self.at),
        }
    }
}

#[derive(Default)]
struct Memory {
    pictures: HashMap<String, Arc<Shot>>,
    /// Ids from the oldest to the newest used.
    order: VecDeque<String>,
    bytes: usize,
}

impl Memory {
    fn put(&mut self, id: &str, shot: Arc<Shot>, limit: usize) {
        if self.pictures.contains_key(id) {
            self.order.retain(|other| other != id);
        } else {
            self.bytes += shot.byte_len();
            self.pictures.insert(id.to_string(), shot);
        }
        self.order.push_back(id.to_string());
        while self.bytes > limit && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.pictures.remove(&oldest) {
                self.bytes -= gone.byte_len();
            }
        }
    }
}

#[derive(Default)]
struct Store {
    acts: VecDeque<Act>,
    computers: HashMap<String, Computer>,
    memory: Memory,
    /// Pictures on disk: id, bytes, when.
    files: HashMap<String, (u64, i64)>,
    /// Lines written since the file was last rewritten.
    appended: usize,
}

pub struct Journal {
    config: SharedConfig,
    emitter: Arc<Emitter>,
    /// `<data_dir>/journal`; `None` keeps everything in memory (tests).
    dir: Option<PathBuf>,
    store: Mutex<Store>,
    seq: AtomicU64,
    memory_limit: usize,
}

/// An act under way: what is known before it lands.
pub struct Started {
    act: Act,
    /// The same act by itself, when `act` goes on with a gesture: what it is
    /// if the computer refuses it.
    alone: Option<Act>,
    /// The screen at rest before it.
    rest: Vec<Arc<Shot>>,
    computer: Computer,
}

impl Started {
    /// The element it was made on, known once it landed.
    pub fn on(mut self, target: Target) -> Self {
        self.act.target = Some(target);
        self
    }
}

/// `more` goes on with the gesture `last` holds.
fn goes_on(last: &Act, more: &Act) -> bool {
    let typing =
        |act: &Act| act.characters.is_some() && matches!(act.action.as_str(), "type" | "press");
    let scrolling = |act: &Act| act.scroll_y.is_some();
    last.ok
        && last.run.is_none()
        && more.run.is_none()
        && last.conversation == more.conversation
        && more.timestamp - last.timestamp <= SAME_GESTURE_MS
        && ((typing(last) && typing(more)) || (scrolling(last) && scrolling(more)))
}

/// Acts older than this are gone.
fn cutoff(days: u64) -> i64 {
    now_ms() - (days.max(1) as i64) * 86_400_000
}

/// Create `dir` for this user alone.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Open `path` for this user alone.
fn private_file(path: &Path, append: bool) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// A picture's file: its id is `<computer>-<hex>`, never a path.
fn picture_file(dir: &Path, id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    plain.then(|| dir.join("pictures").join(format!("{id}.img")))
}

impl Journal {
    pub fn new(config: SharedConfig, emitter: Arc<Emitter>, dir: Option<PathBuf>) -> Arc<Self> {
        Self::with_memory(config, emitter, dir, MEMORY_BYTES)
    }

    fn with_memory(
        config: SharedConfig,
        emitter: Arc<Emitter>,
        dir: Option<PathBuf>,
        memory_limit: usize,
    ) -> Arc<Self> {
        let journal = Arc::new(Self {
            config,
            emitter,
            dir,
            store: Mutex::default(),
            seq: AtomicU64::new(0),
            memory_limit,
        });
        journal.load();
        journal.apply();
        journal
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn keeps(&self) -> Keeps {
        let config = self.config.load();
        Keeps {
            enabled: config.journal,
            days: config.journal_days.max(1),
            picture_days: config.journal_picture_days,
            picture_mb: config.journal_picture_mb,
        }
    }

    fn enabled(&self) -> bool {
        self.config.load().journal
    }

    /// Whether a picture of a screen may stay after it was used.
    pub fn sees(&self) -> bool {
        self.enabled()
    }

    pub(crate) fn emitter(&self) -> &Arc<Emitter> {
        &self.emitter
    }

    /// Nothing kept on disk, nobody told: tests.
    #[cfg(test)]
    pub(crate) fn detached(config: SharedConfig) -> Arc<Self> {
        Self::new(config, Arc::new(Emitter::silent()), None)
    }

    // ── acts ────────────────────────────────────────────────────────────

    /// An act is about to land on `session`. `act` holds what the caller
    /// asked; this fills in the rest. Call it with the act lock held.
    pub async fn starts(&self, session: &Session, mut act: Act) -> Started {
        let (before, rest) = session.before().await;
        act.session_id = session.id.clone();
        act.computer = session.computer();
        act.timestamp = now_ms();
        act.id = format!(
            "{:013}-{:06}",
            act.timestamp,
            self.seq.fetch_add(1, Ordering::Relaxed) % 1_000_000
        );
        act.before = before
            .filter(|_| self.enabled())
            .map(|seen| self.picture(session, &seen));
        let screen = session.screen();
        let last = self
            .lock()
            .acts
            .iter()
            .rev()
            .find(|last| last.computer == act.computer)
            .filter(|last| goes_on(last, &act))
            .cloned();
        let alone = last.map(|last| {
            let alone = act.clone();
            act.id = last.id;
            act.before = last.before;
            act.characters = add(act.characters, last.characters);
            act.scroll_x = add(act.scroll_x, last.scroll_x);
            act.scroll_y = add(act.scroll_y, last.scroll_y);
            alone
        });
        session.act_begins();
        Started {
            act,
            alone,
            rest,
            computer: Computer {
                computer: session.computer(),
                session_id: session.id.clone(),
                name: session.name(),
                endpoint: session.endpoint.clone(),
                os: session.os.clone(),
                width: screen.width,
                height: screen.height,
                created_ms: session.created_ms,
            },
        }
    }

    /// The act landed, or the computer refused it. It is in the list when this
    /// returns; the telling, the writing and the look at the screen go on in
    /// the background. `changed` is what the caller already knows (a run reads
    /// the app's tree).
    pub fn ended(
        self: &Arc<Self>,
        session: &Arc<Session>,
        started: Started,
        ok: bool,
        changed: Option<bool>,
    ) {
        let Started {
            act,
            alone,
            rest,
            computer,
        } = started;
        let mut act = alone.filter(|_| !ok).unwrap_or(act);
        session.act_ended();
        act.ok = ok;
        act.changed = changed;
        let enabled = self.enabled();
        let looks = enabled && session.driver().coordinates().is_none();
        act.settled = !looks;
        let mut lines = Vec::new();
        if enabled {
            let mut store = self.lock();
            if store.computers.get(&computer.computer) != Some(&computer) {
                store
                    .computers
                    .insert(computer.computer.clone(), computer.clone());
                lines.push(Line::Computer(computer));
            }
            store.keep(act.clone());
        }
        // Subscribed before the caller lets the next act begin.
        let mut next_act = session.next_act();
        let (journal, session) = (self.clone(), session.clone());
        tokio::spawn(async move {
            journal.tell(&act, lines).await;
            if !looks {
                return;
            }
            let told = act.clone();
            let began = tokio::time::Instant::now();
            let before = act.before.as_ref().map(|p| p.id.clone());
            let compare = Compare {
                shot: before.as_ref().and_then(|id| journal.shot(id)),
                before,
                rest: rest.into(),
                point: act.x.zip(act.y),
            };
            let looked = look(&session, compare, began, &mut next_act).await;
            let after = looked.after.map(|seen| journal.picture(&session, &seen));
            // A run reads the app's tree: what it saw change did.
            if act.changed != Some(true) {
                (act.changed, act.unsure) = match looked.changed {
                    Ok(Some(changed)) => (Some(changed), None),
                    Ok(None) => (act.changed, None),
                    Err(why) => (act.changed, act.changed.is_none().then_some(why)),
                };
            }
            act.after = after;
            act.settled = true;
            let before_it;
            {
                let mut store = journal.lock();
                // The gesture went on (what follows tells the rest), or the
                // journal was turned off.
                if store.acts.iter().rev().find(|kept| kept.id == act.id) != Some(&told) {
                    return;
                }
                store.keep(act.clone());
                before_it = store.also_nothing(&act);
            }
            for act in std::iter::once(act).chain(before_it) {
                journal.tell(&act, Vec::new()).await;
            }
            // The screen at rest from this one: the next act's is held against
            // it, to know what moves by itself. The live screen has it anyway.
            tokio::select! {
                _ = tokio::time::sleep_until(began + LOOKS[LOOKS.len() - 1]) => {}
                _ = next_act.changed() => return,
            }
            if session
                .seen_since_act()
                .is_none_or(|seen| seen.at < steady_ms() - 100)
                && !session.screencast_active()
            {
                let _ = session.shoot().await;
            }
        });
    }

    /// Tell the observers of an act, and write it down.
    async fn tell(&self, act: &Act, mut lines: Vec<Line>) {
        self.emitter.emit(EventKind::Acted, act).await;
        let mut act = act.clone();
        // What the app wrote on an element is the screen's content.
        if self.keeps().picture_days == 0
            && let Some(target) = &mut act.target
        {
            target.name = None;
        }
        lines.push(Line::Act(Box::new(act)));
        self.write(&lines);
    }

    /// The acts of `query`, the newest first; whether older ones are left; and
    /// the computers they were made on.
    pub fn list(&self, query: &Query) -> (Vec<Act>, bool, Vec<Computer>) {
        let store = self.lock();
        let since = query
            .since
            .unwrap_or(i64::MIN)
            .max(cutoff(self.keeps().days));
        let wanted = |act: &&Act| {
            act.timestamp >= since
                && query.until.is_none_or(|until| act.timestamp < until)
                && query.before.as_ref().is_none_or(|id| act.id < *id)
                && query.after.as_ref().is_none_or(|id| act.id > *id)
                && query
                    .session_id
                    .as_ref()
                    .is_none_or(|id| act.session_id == *id)
                && query.computer.as_ref().is_none_or(|id| act.computer == *id)
        };
        // One more than asked for says that there are more.
        let most = query.limit + 1;
        let mut found: Vec<&Act> = if query.after.is_some() {
            let mut found: Vec<_> = store.acts.iter().filter(wanted).take(most).collect();
            found.reverse();
            found
        } else {
            store.acts.iter().rev().filter(wanted).take(most).collect()
        };
        let more = found.len() == most;
        if more {
            // The one that is farthest from where the page begins.
            found.remove(if query.after.is_some() {
                0
            } else {
                query.limit
            });
        }
        let acts: Vec<Act> = found
            .into_iter()
            .cloned()
            .map(|mut act| {
                act.before = act.before.filter(|p| store.holds(&p.id));
                act.after = act.after.filter(|p| store.holds(&p.id));
                act
            })
            .collect();
        let mut computers: Vec<Computer> = store
            .computers
            .values()
            .filter(|c| acts.iter().any(|act| act.computer == c.computer))
            .cloned()
            .collect();
        computers.sort_by_key(|c| c.created_ms);
        (acts, more, computers)
    }

    /// Somebody named the computer: its acts say so too.
    pub fn renamed(&self, session: &Session) {
        let mut store = self.lock();
        let Some(computer) = store.computers.get_mut(&session.computer()) else {
            return;
        };
        computer.name = session.name();
        let computer = computer.clone();
        drop(store);
        self.write(&[Line::Computer(computer)]);
    }

    // ── pictures ────────────────────────────────────────────────────────

    /// Keep `seen`, a picture of `session`'s screen, and say how to ask for it.
    pub fn picture(&self, session: &Session, seen: &Seen) -> Picture {
        let picture = seen.picture(session);
        let id = &picture.id;
        let on_disk = self.enabled() && self.config.load().journal_picture_days > 0;
        {
            let mut store = self.lock();
            store.memory.put(id, seen.shot.clone(), self.memory_limit);
            if on_disk
                && !store.files.contains_key(id)
                && let Some(dir) = &self.dir
                && let Some(path) = picture_file(dir, id)
            {
                match private_file(&path, false).and_then(|mut f| f.write_all(&seen.shot.bytes)) {
                    Ok(()) => {
                        let bytes = seen.shot.byte_len() as u64;
                        store.files.insert(id.clone(), (bytes, picture.timestamp));
                    }
                    Err(e) => tracing::warn!(error = %e, "journal: a picture was not kept on disk"),
                }
            }
        }
        if on_disk {
            self.prune_pictures();
        }
        picture
    }

    /// The bytes of a kept picture.
    pub fn shot(&self, id: &str) -> Option<Arc<Shot>> {
        let store = self.lock();
        if let Some(shot) = store.memory.pictures.get(id) {
            return Some(shot.clone());
        }
        if !store.files.contains_key(id) {
            return None;
        }
        let path = picture_file(self.dir.as_ref()?, id)?;
        drop(store);
        std::fs::read(path).ok().map(|b| Arc::new(Shot::new(b)))
    }

    // ── disk ────────────────────────────────────────────────────────────

    fn acts_file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join("acts.jsonl"))
    }

    fn write(&self, lines: &[Line]) {
        let Some(path) = self.acts_file().filter(|_| self.enabled()) else {
            return;
        };
        let mut store = self.lock();
        let written = private_file(&path, true).and_then(|mut file| {
            for line in lines {
                let mut line = serde_json::to_vec(line)?;
                line.push(b'\n');
                file.write_all(&line)?;
            }
            Ok(())
        });
        if let Err(e) = written {
            tracing::warn!(error = %e, "journal: acts were not written");
        }
        store.appended += lines.len();
        // An act is written twice: keep the file near what it holds.
        let rewrite = store.appended > 2 * (store.acts.len() + store.computers.len()) + 500;
        drop(store);
        if rewrite {
            self.prune(true);
        }
    }

    /// Read what an earlier worker kept.
    fn load(&self) {
        let Some(path) = self.acts_file() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let mut store = self.lock();
        for line in text.lines() {
            match serde_json::from_str(line) {
                Ok(Line::Computer(computer)) => {
                    store.computers.insert(computer.computer.clone(), computer);
                }
                Ok(Line::Act(mut act)) => {
                    // Whatever it waited for, nobody looks any more.
                    act.settled = true;
                    store.keep(*act);
                }
                // A line cut by a kill.
                Err(_) => continue,
            }
        }
        let pictures = self.dir.as_ref().map(|dir| dir.join("pictures"));
        for file in pictures
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = file.file_name().to_string_lossy().into_owned();
            let (Some(id), Ok(meta)) = (name.strip_suffix(".img"), file.metadata()) else {
                continue;
            };
            let at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            store.files.insert(id.to_string(), (meta.len(), at));
        }
    }

    /// Bring what is kept in line with the configuration: at boot, and when
    /// it changes.
    pub fn apply(&self) {
        let keeps = self.keeps();
        if let Some(dir) = &self.dir
            && keeps.enabled
        {
            let pictures = dir.join("pictures");
            let made = private_dir(dir).and_then(|()| {
                if keeps.picture_days > 0 {
                    private_dir(&pictures)
                } else {
                    Ok(())
                }
            });
            if let Err(e) = made {
                tracing::warn!(dir = %dir.display(), error = %e, "journal: no folder to keep acts in");
            }
        }
        if !keeps.enabled {
            {
                let mut store = self.lock();
                store.acts.clear();
                store.computers.clear();
                store.memory = Memory::default();
            }
            if let Some(path) = self.acts_file() {
                let _ = std::fs::remove_file(path);
            }
        }
        if !keeps.enabled || keeps.picture_days == 0 {
            self.lock().files.clear();
            if let Some(dir) = &self.dir {
                let _ = std::fs::remove_dir_all(dir.join("pictures"));
            }
        }
        if keeps.enabled {
            self.prune(true);
            self.prune_pictures();
        }
    }

    /// Forget what is past its days: now and then.
    pub fn tidy(&self) {
        if self.enabled() {
            self.prune(false);
            self.prune_pictures();
        }
    }

    /// Forget the acts past their days, and rewrite the file with the rest
    /// when it holds more than them (or `anyway`).
    fn prune(&self, anyway: bool) {
        let mut store = self.lock();
        let oldest = cutoff(self.keeps().days);
        let before = store.acts.len();
        while store.acts.front().is_some_and(|act| act.timestamp < oldest) {
            store.acts.pop_front();
        }
        if !anyway && store.appended == 0 && store.acts.len() == before {
            return;
        }
        let used: std::collections::HashSet<String> =
            store.acts.iter().map(|a| a.computer.clone()).collect();
        store.computers.retain(|id, _| used.contains(id));
        store.appended = 0;
        let Some(path) = self.acts_file() else {
            return;
        };
        if store.acts.is_empty() && !path.exists() {
            return;
        }
        let names = self.keeps().picture_days > 0;
        let whole = path.with_extension("new");
        let written = private_file(&whole, false).and_then(|file| {
            let mut out = std::io::BufWriter::new(file);
            for computer in store.computers.values() {
                serde_json::to_writer(&mut out, &Line::Computer(computer.clone()))?;
                out.write_all(b"\n")?;
            }
            for act in &store.acts {
                let mut act = act.clone();
                if !names && let Some(target) = &mut act.target {
                    target.name = None;
                }
                serde_json::to_writer(&mut out, &Line::Act(Box::new(act)))?;
                out.write_all(b"\n")?;
            }
            out.flush()?;
            std::fs::rename(&whole, &path)
        });
        if let Err(e) = written {
            tracing::warn!(error = %e, "journal: the acts file was not rewritten");
        }
    }

    /// Delete the picture files past their days, then the oldest ones over the
    /// limit.
    fn prune_pictures(&self) {
        let keeps = self.keeps();
        let Some(dir) = self.dir.as_ref().filter(|_| keeps.picture_days > 0) else {
            return;
        };
        let oldest = cutoff(keeps.picture_days);
        let limit = keeps.picture_mb * 1024 * 1024;
        let mut store = self.lock();
        let mut files: Vec<(String, u64, i64)> = store
            .files
            .iter()
            .map(|(id, (bytes, at))| (id.clone(), *bytes, *at))
            .collect();
        files.sort_by_key(|(_, _, at)| *at);
        let mut total: u64 = files.iter().map(|(_, bytes, _)| bytes).sum();
        for (id, bytes, at) in files {
            if at >= oldest && total <= limit {
                break;
            }
            total -= bytes;
            store.files.remove(&id);
            if let Some(path) = picture_file(dir, &id) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

impl Store {
    /// Add `act`, or replace what was kept of it.
    fn keep(&mut self, act: Act) {
        match self.acts.iter_mut().rev().find(|kept| kept.id == act.id) {
            Some(kept) => *kept = act,
            None => self.acts.push_back(act),
        }
        while self.acts.len() > MAX_ACTS {
            self.acts.pop_front();
        }
    }

    /// `act` changed nothing: neither did the ones right before it on the same
    /// screen, whose own look it cut short. Those, now known.
    fn also_nothing(&mut self, act: &Act) -> Vec<Act> {
        if act.changed != Some(false) {
            return Vec::new();
        }
        let screen = act.before.as_ref().map(|p| p.id.clone());
        let same = |p: &Option<Picture>| p.as_ref().map(|p| &p.id) == screen.as_ref();
        self.acts
            .iter_mut()
            .rev()
            .skip_while(|kept| kept.id != act.id)
            .skip(1)
            .filter(|kept| kept.computer == act.computer)
            .take_while(|kept| {
                kept.settled
                    && kept.changed.is_none()
                    && same(&kept.before)
                    && (kept.after.is_none() || same(&kept.after))
            })
            .map(|kept| {
                kept.changed = Some(false);
                kept.unsure = None;
                kept.after = kept.before.clone();
                kept.clone()
            })
            .collect()
    }

    fn holds(&self, picture: &str) -> bool {
        self.memory.pictures.contains_key(picture) || self.files.contains_key(picture)
    }
}

/// What the looks after an act are held against.
struct Compare {
    /// The picture before it, and its bytes while they are kept.
    before: Option<String>,
    shot: Option<Arc<Shot>>,
    rest: Arc<[Arc<Shot>]>,
    /// Where it was made.
    point: Option<(i64, i64)>,
}

/// What the looks after an act say.
struct Looked {
    after: Option<Seen>,
    /// `Ok(None)`: there is nothing to compare.
    changed: Result<Option<bool>, Unsure>,
}

/// Look at the screen until the act shows, the screen had time to settle, or
/// another act begins.
async fn look(
    session: &Arc<Session>,
    compare: Compare,
    began: tokio::time::Instant,
    next_act: &mut tokio::sync::watch::Receiver<u64>,
) -> Looked {
    let after = steady_ms();
    let mut newest: Option<Seen> = None;
    let mut looks: Vec<Arc<Shot>> = Vec::new();
    // Read only once something differs: a screen at rest costs nothing.
    let mut motion: Option<Motion> = None;
    let said = |after, changed| Looked { after, changed };
    for wait in LOOKS {
        tokio::select! {
            _ = tokio::time::sleep_until(began + wait) => {}
            _ = next_act.changed() => return said(newest, Err(Unsure::NextAct)),
        }
        let Some(seen) = session.look(after).await else {
            continue;
        };
        if next_act.has_changed().unwrap_or(true) {
            return said(newest, Err(Unsure::NextAct));
        }
        let Some(before) = &compare.before else {
            return said(Some(seen), Ok(None));
        };
        let same = *before == seen.picture(session).id;
        newest = Some(seen.clone());
        looks.push(seen.shot);
        if same && motion.is_none() {
            continue;
        }
        // Pictures are opened away from the threads that serve calls.
        let (known, shot, rest) = (motion.take(), compare.shot.clone(), compare.rest.clone());
        let taken = looks.clone();
        let judged = tokio::task::spawn_blocking(move || {
            let (mut motion, from) = match known {
                Some(motion) => (motion, taken.len() - 1),
                None => (Motion::new(&rest, shot.as_deref()?)?, 0),
            };
            let changed = taken[from..].iter().any(|look| motion.look(look));
            (!changed).then_some(motion)
        });
        motion = judged.await.unwrap_or_default();
        if motion.is_none() {
            return said(newest, Ok(Some(true)));
        }
    }
    let changed = match (&motion, newest.is_some()) {
        (_, false) => Ok(None),
        (None, true) => Ok(Some(false)),
        (Some(motion), true) => motion
            .end(compare.point, session.screen())
            .map(Some)
            .ok_or(Unsure::Moving),
    };
    said(newest, changed)
}

fn add<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

/// What to list.
#[derive(Debug, Default)]
pub struct Query {
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub before: Option<String>,
    /// The ones right after this act, instead of the newest.
    pub after: Option<String>,
    pub session_id: Option<String>,
    pub computer: Option<String>,
    pub limit: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::act;
    use crate::semantic::{SemanticSession, fake::FakeTree};
    use crate::session::AT_REST_MS;
    use crate::test_support::{as_conversation, painted, session_kept};
    use serde_json::{Value, json};

    fn folder(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "computer-journal-{what}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    async fn act(session: &Arc<Session>, req: Value) {
        let mut req = req;
        req["session_id"] = "c1".into();
        act::handle(session, serde_json::from_value(req).unwrap())
            .await
            .unwrap();
    }

    fn all(journal: &Journal) -> Vec<Act> {
        journal
            .list(&Query {
                limit: 100,
                ..Query::default()
            })
            .0
    }

    async fn settled(session: &Arc<Session>) -> Act {
        for _ in 0..200 {
            let acts = all(session.journal());
            if acts.first().is_some_and(|act| act.settled) {
                return acts[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the screen never settled");
    }

    /// The bytes of every file under `dir`, and how many there are.
    fn on_disk(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    dirs.push(entry.path());
                } else {
                    found.push((entry.path(), std::fs::read(entry.path()).unwrap()));
                }
            }
        }
        found
    }

    /// The harness may rename it: whoever it calls for has to be known.
    #[test]
    fn the_stamp_on_a_call_is_the_harness_own() {
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/src/clients/engine.rs"
        );
        let harness = std::fs::read_to_string(source).expect("the harness, beside this worker");
        let stamp = format!("pub const SESSION_STAMP: &str = \"{SESSION_STAMP}\";");
        assert!(harness.contains(&stamp), "no `{stamp}` in {source}");
    }

    #[tokio::test]
    async fn an_act_says_whether_the_screen_changed() {
        let (s, desktop, told) = session_kept(WorkerConfig::default(), None, None);
        desktop.still.store(true, Ordering::SeqCst);
        // It could not be seen before it: nothing is claimed, and what came is
        // kept.
        desktop.fail.store(true, Ordering::SeqCst);
        act(&s, json!({ "action": "click", "x": 10, "y": 20 })).await;
        desktop.fail.store(false, Ordering::SeqCst);
        let first = settled(&s).await;
        assert_eq!((first.changed, first.before), (None, None));
        assert!(first.after.is_some());
        // The same screen before and after: nothing changed, for sure.
        act(&s, json!({ "action": "click", "x": 10, "y": 20 })).await;
        let second = settled(&s).await;
        assert_eq!(second.changed, Some(false));
        assert!(second.before.unwrap().timestamp >= first.after.unwrap().timestamp);
        desktop.still.store(false, Ordering::SeqCst);
        act(&s, json!({ "action": "click", "x": 10, "y": 20 })).await;
        let third = settled(&s).await;
        assert_eq!(third.changed, Some(true));
        assert_ne!(third.before, third.after);

        // Told twice each, with one id: as it lands, and settled.
        let told = told.0.lock().unwrap();
        let acts: Vec<&Value> = told
            .iter()
            .filter(|(id, _)| id == crate::events::ON_ACTED_FN)
            .map(|(_, act)| act)
            .collect();
        assert_eq!(acts.len(), 6);
        assert_eq!(acts[4]["id"], acts[5]["id"]);
        assert_eq!(
            (&acts[4]["settled"], &acts[5]["settled"]),
            (&json!(false), &json!(true))
        );
        assert_eq!(acts[5]["changed"], true);
        assert!(acts[5].get("conversation").is_none(), "a person did it");
    }

    /// Somebody sets the clock between two acts. The screen has changed by
    /// itself since the first one: the second one's picture from before is a
    /// new one, and nothing that it did.
    #[tokio::test]
    async fn a_clock_that_is_set_is_no_effect_of_an_act() {
        for by in [-600_000, 1_200_000] {
            let (s, desktop, _) = session_kept(WorkerConfig::default(), None, None);
            let click = || act(&s, json!({ "action": "click", "x": 10, "y": 20 }));
            *desktop.screen.lock().unwrap() = Some(painted(&[]));
            click().await;
            settled(&s).await;
            crate::clock::step(by);
            *desktop.screen.lock().unwrap() = Some(painted(&[(0, 0, 640, 400)]));
            tokio::time::sleep(Duration::from_millis(1_050)).await;
            click().await;
            assert_eq!(settled(&s).await.changed, Some(false), "{by}");
        }
    }

    #[tokio::test]
    async fn what_the_next_act_cut_short_is_known_when_that_one_ends_on_the_same_screen() {
        let (s, desktop, _) = session_kept(WorkerConfig::default(), None, None);
        desktop.still.store(true, Ordering::SeqCst);
        act(&s, json!({ "action": "click", "x": 1, "y": 1 })).await;
        settled(&s).await;
        for x in 2..5 {
            act(&s, json!({ "action": "click", "x": x, "y": 1 })).await;
            // One look of three, and the next one is there.
            while s.seen_since_act().is_none() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        settled(&s).await;
        let changed = || {
            let (acts, ..) = s.journal().list(&Query {
                limit: 10,
                ..Query::default()
            });
            acts.iter().map(|a| a.changed).collect::<Vec<_>>()
        };
        assert_eq!(changed(), [Some(false); 4]);
        // One that led somewhere says nothing of those before it.
        desktop.still.store(false, Ordering::SeqCst);
        act(&s, json!({ "action": "click", "x": 9, "y": 1 })).await;
        settled(&s).await;
        assert_eq!(
            changed(),
            [
                Some(true),
                Some(false),
                Some(false),
                Some(false),
                Some(false)
            ]
        );
    }

    #[tokio::test]
    async fn a_conversation_is_named_and_a_gesture_is_one_act() {
        let (s, _, _) = session_kept(WorkerConfig::default(), None, None);
        as_conversation("s-1", act(&s, json!({ "action": "type", "text": "tally" }))).await;
        for text in ["C", "-", "14"] {
            act(&s, json!({ "action": "type", "text": text })).await;
        }
        act(&s, json!({ "action": "press", "keys": ["x"] })).await;
        act(&s, json!({ "action": "press", "keys": ["enter"] })).await;
        for _ in 0..4 {
            act(
                &s,
                json!({ "action": "scroll", "x": 5.7, "y": 9, "scroll_px": [0, 53] }),
            )
            .await;
        }
        let acts = all(s.journal());
        let said: Vec<(&str, Option<usize>, Option<i64>)> = acts
            .iter()
            .map(|a| (a.action.as_str(), a.characters, a.scroll_y))
            .collect();
        assert_eq!(
            said,
            [
                ("scroll", None, Some(4)),
                ("press", None, None),
                ("press", Some(5), None),
                ("type", Some(5), None),
            ]
        );
        assert_eq!((acts[0].x, acts[0].y), (Some(5), Some(9)));
        assert_eq!(acts[1].keys.as_deref(), Some(&["enter".to_string()][..]));
        let who = acts[3].conversation.as_ref().unwrap();
        assert_eq!(who.id, "s-1");
        assert_eq!(who.name.as_deref(), Some("Missing deliveries"));
        assert!(acts[2].conversation.is_none());
    }

    #[tokio::test]
    async fn a_refused_gesture_stands_alone() {
        let (s, desktop, _) = session_kept(WorkerConfig::default(), None, None);
        act(&s, json!({ "action": "type", "text": "abc" })).await;
        desktop.fail_input.store(true, Ordering::SeqCst);
        let req =
            serde_json::from_value(json!({ "session_id": "c1", "action": "type", "text": "de" }));
        assert!(act::handle(&s, req.unwrap()).await.is_err());
        let acts = all(s.journal());
        assert_eq!(
            acts.iter()
                .map(|a| (a.ok, a.characters))
                .collect::<Vec<_>>(),
            [(false, Some(2)), (true, Some(3))]
        );
    }

    #[tokio::test]
    async fn pictures_stay_in_memory_until_a_person_says_otherwise() {
        let dir = folder("keep");
        let tree = FakeTree::new("Tally", 1);
        let window = tree.add(0, xa11y_core::Role::Window, "W");
        tree.add(window, xa11y_core::Role::TextField, "Shelf");
        let tree = Arc::new(tree);
        let layer = SemanticSession::new(tree.factory());
        let (s, _, told) = session_kept(WorkerConfig::default(), Some(dir.clone()), Some(layer));
        let journal = s.journal().clone();

        act(&s, json!({ "action": "type", "text": "hunter2" })).await;
        let query = crate::functions::observe::TreeScope {
            app_name: Some("Tally".into()),
            ..Default::default()
        }
        .query(None)
        .unwrap();
        let rows = s.semantic.as_ref().unwrap().snapshot(query, true).await;
        let field = rows.unwrap().rows.pop().unwrap().r#ref;
        act(
            &s,
            json!({ "action": "set_value", "ref": field, "text": "C-14" }),
        )
        .await;
        let last = settled(&s).await;
        assert_eq!(last.target.as_ref().unwrap().name.as_deref(), Some("Shelf"));
        assert_eq!(last.characters, Some(4));

        let picture = last.after.clone().unwrap().id;
        assert!(journal.shot(&picture).is_some());
        let files = on_disk(&dir);
        assert_eq!(files.len(), 1, "the acts, and no picture: {files:?}");
        let text = String::from_utf8(files[0].1.clone()).unwrap();
        for secret in ["hunter2", "C-14", "Shelf"] {
            assert!(!text.contains(secret), "{secret} is on disk: {text}");
        }
        let events = serde_json::to_string(&*told.0.lock().unwrap()).unwrap();
        assert!(!events.contains("hunter2") && !events.contains("C-14"));

        // Three days, a person says: from now on, in files only they read.
        let mut cfg = WorkerConfig {
            journal_picture_days: 3,
            ..WorkerConfig::default()
        };
        s_config(&journal, &cfg);
        act(&s, json!({ "action": "click", "x": 1, "y": 1 })).await;
        settled(&s).await;
        let files = on_disk(&dir);
        assert!(files.iter().any(|(path, _)| path.ends_with("acts.jsonl")));
        assert!(
            files
                .iter()
                .any(|(path, _)| path.extension().unwrap() == "img")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert!(
                files.iter().all(|(path, _)| mode(path) == 0o600),
                "{files:?}"
            );
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join("pictures")), 0o700);
        }

        // And no more: the files go at once, the ones in memory stay.
        cfg.journal_picture_days = 0;
        s_config(&journal, &cfg);
        let files = on_disk(&dir);
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(
            !String::from_utf8(files[0].1.clone())
                .unwrap()
                .contains("Shelf")
        );
        assert!(journal.shot(&picture).is_some());

        // Off: nothing is remembered, and nothing new is.
        cfg.journal = false;
        s_config(&journal, &cfg);
        assert!(all(&journal).is_empty() && on_disk(&dir).is_empty());
        act(&s, json!({ "action": "click", "x": 1, "y": 1 })).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(all(&journal).is_empty() && on_disk(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn s_config(journal: &Journal, cfg: &WorkerConfig) {
        journal.config.store(Arc::new(cfg.clone()));
        journal.apply();
    }

    #[tokio::test]
    async fn a_new_worker_reads_what_the_one_before_wrote() {
        let dir = folder("reload");
        let cfg = WorkerConfig {
            journal_picture_days: 1,
            ..WorkerConfig::default()
        };
        let (s, _, _) = session_kept(cfg.clone(), Some(dir.clone()), None);
        s.set_name(Some("Sandbox".into()));
        act(&s, json!({ "action": "click", "x": 640, "y": 700 })).await;
        let before = settled(&s).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        // A kill cut the last line.
        let mut file = private_file(&dir.join("acts.jsonl"), true).unwrap();
        file.write_all(b"{\"act\":{\"id\":").unwrap();

        let emitter = Arc::new(Emitter::silent());
        let journal = Journal::new(cfg.into_shared(), emitter, Some(dir.clone()));
        let (acts, more, computers) = journal.list(&Query {
            limit: 1,
            ..Query::default()
        });
        assert_eq!(acts, std::slice::from_ref(&before));
        assert!(!more);
        assert_eq!(computers[0].name.as_deref(), Some("Sandbox"));
        let shot = journal.shot(&before.after.unwrap().id).unwrap();
        assert_eq!(shot.mime, "image/jpeg");
        assert!(journal.shot("../acts").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn the_oldest_pictures_leave_first() {
        let cfg = WorkerConfig::default().into_shared();
        let emitter = Arc::new(Emitter::silent());
        let journal = Journal::with_memory(cfg, emitter, None, 200);
        let (s, _, _) = session_kept(WorkerConfig::default(), None, None);
        let ids: Vec<String> = (0u8..4)
            .map(|n| {
                let shot = Arc::new(Shot::new(vec![n; 80]));
                journal.picture(&s, &Seen::new(shot, 0)).id
            })
            .collect();
        let kept: Vec<bool> = ids.iter().map(|id| journal.shot(id).is_some()).collect();
        assert_eq!(kept, [false, false, true, true]);
    }

    #[tokio::test]
    async fn a_page_goes_on_where_the_one_before_ended() {
        let (s, _, _) = session_kept(WorkerConfig::default(), None, None);
        for x in 0..5 {
            act(&s, json!({ "action": "click", "x": x, "y": 0 })).await;
        }
        let page = |before: Option<String>| {
            let (acts, more, _) = s.journal().list(&Query {
                before,
                limit: 2,
                ..Query::default()
            });
            (acts, more)
        };
        let (first, more) = page(None);
        assert_eq!(
            first.iter().map(|a| a.x.unwrap()).collect::<Vec<_>>(),
            [4, 3]
        );
        assert!(more);
        let (second, more) = page(Some(first[1].id.clone()));
        assert_eq!(
            second.iter().map(|a| a.x.unwrap()).collect::<Vec<_>>(),
            [2, 1]
        );
        assert!(more);
        let (last, more) = page(Some(second[1].id.clone()));
        assert_eq!((last.len(), more), (1, false));
        // And back.
        let back = |after: &Act| {
            let (acts, more, _) = s.journal().list(&Query {
                after: Some(after.id.clone()),
                limit: 2,
                ..Query::default()
            });
            (acts.iter().map(|a| a.x.unwrap()).collect::<Vec<_>>(), more)
        };
        assert_eq!(back(&last[0]), (vec![2, 1], true));
        assert_eq!(back(&second[0]), (vec![4, 3], false));
        assert_eq!(back(&first[0]), (vec![], false));
    }

    /// A clock in the corner that never stands still.
    async fn with_a_clock<T>(
        desktop: &crate::test_support::FakeDesktop,
        more: &std::sync::Mutex<Vec<(u32, u32, u32, u32)>>,
        work: impl Future<Output = T>,
    ) -> T {
        let ticks = async {
            for n in 0u32.. {
                let mut boxes = more.lock().unwrap().clone();
                boxes.push((1_200 + n * 7 % 40, 8, 8, 14));
                *desktop.screen.lock().unwrap() = Some(crate::test_support::painted(&boxes));
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
            unreachable!()
        };
        tokio::select! {
            done = work => done,
            () = ticks => unreachable!(),
        }
    }

    #[tokio::test]
    async fn a_clock_that_ticks_is_no_effect_of_a_click() {
        let (s, desktop, _) = session_kept(WorkerConfig::default(), None, None);
        let button = (600, 400, 120, 40);
        let shows = std::sync::Mutex::new(vec![button]);
        let click = || act(&s, json!({ "action": "click", "x": 640, "y": 420 }));
        with_a_clock(&desktop, &shows, async {
            for _ in 0..3 {
                // The screen at rest from the act before, twice.
                for _ in 0..3 {
                    tokio::time::sleep(Duration::from_millis(AT_REST_MS as u64)).await;
                    s.shoot().await.unwrap();
                }
                click().await;
                let act = settled(&s).await;
                assert_eq!((act.changed, act.unsure), (Some(false), None));
            }
            // A line far from the finger does count.
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(AT_REST_MS as u64)).await;
                s.shoot().await.unwrap();
            }
            click().await;
            shows.lock().unwrap().push((40, 760, 90, 12));
            assert_eq!(settled(&s).await.changed, Some(true));
            // On the clock itself nobody can say, nor when the next act is there
            // before the screen was looked at.
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(AT_REST_MS as u64)).await;
                s.shoot().await.unwrap();
            }
            act(&s, json!({ "action": "click", "x": 1_215, "y": 12 })).await;
            let on_it = settled(&s).await;
            assert_eq!((on_it.changed, on_it.unsure), (None, Some(Unsure::Moving)));
            click().await;
            // Nothing is awaited in between, so no look comes first.
            s.act_begins();
            let cut = settled(&s).await;
            assert_eq!((cut.changed, cut.unsure), (None, Some(Unsure::NextAct)));
        })
        .await;
    }

    #[tokio::test]
    async fn the_picture_before_an_act_is_from_right_before_it() {
        let (s, desktop, _) = session_kept(WorkerConfig::default(), None, None);
        let paint = |boxes: &[(u32, u32, u32, u32)]| {
            *desktop.screen.lock().unwrap() = Some(crate::test_support::painted(boxes));
        };
        paint(&[(600, 400, 120, 40)]);
        s.shoot().await.unwrap();
        // It changed since, and nobody looked for longer than a second.
        paint(&[(100, 100, 300, 300)]);
        tokio::time::sleep(Duration::from_millis(1_050)).await;
        act(&s, json!({ "action": "click", "x": 640, "y": 420 })).await;
        let act = settled(&s).await;
        assert!(act.timestamp - act.before.as_ref().unwrap().timestamp < 1_000);
        assert_eq!(act.changed, Some(false), "it was so before the click");
    }
}
