//! What was done on each computer: one [`Act`] per action, told to whoever
//! observes `computer::on-acted` and kept for a few days.
//!
//! - **Never the text.** An act says how many characters were typed
//!   ([`crate::typed`]).
//! - **Whether the screen changed.** The picture before an act is the newest
//!   one anybody took since the act before it; the one after is taken while
//!   the screen settles, in the background: no caller waits for it. The two
//!   are compared byte by byte, so "nothing changed" is certain. With no
//!   picture to compare, `changed` is absent.
//! - **Pictures are of somebody's screen.** They stay in memory, at most
//!   [`MEMORY_BYTES`], the oldest leaving first, and go with the worker. On
//!   disk only once a person asks (`computer::journal::keep`), in files only
//!   the worker's user reads, for a number of days and megabytes; turned off,
//!   the files are deleted.
//! - **The acts themselves** go to `journal/acts.jsonl` under `data_dir`, for
//!   `journal_days`. With `journal` off, nothing is kept.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::SharedConfig;
use crate::driver::Shot;
use crate::events::{Emitter, EventKind};
use crate::session::{Session, digest, now_ms};

/// Most bytes of pictures in memory.
pub const MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Most acts kept, whatever their age.
const MAX_ACTS: usize = 20_000;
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

impl Conversation {
    /// The calling turn's conversation, from the baggage the harness stamps on
    /// it; `None` for a call no conversation made (a person's, a script's).
    /// Read it in the handler's own task.
    pub fn calling() -> Option<Self> {
        use opentelemetry::baggage::BaggageExt;
        let context = opentelemetry::Context::current();
        let read = |key: &'static str| {
            let value = context.baggage().get(key)?.to_string();
            let value: String = value.trim().chars().take(200).collect();
            (!value.is_empty()).then_some(value)
        };
        Some(Self {
            id: read("iii.session.id")?,
            name: read("iii.session.name"),
        })
    }
}

/// The element an act by ref was made on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    /// `button`, `text_field`, ...
    pub role: String,
    /// Its name, as the app gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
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

/// One action on a computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Act {
    /// Orders the acts of this worker; the same act keeps its id.
    pub id: String,
    pub session_id: String,
    /// Which computer it was: `computers` of `computer::journal::list` says
    /// more about it. A `session_id` can come back for another computer.
    pub computer: String,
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
    /// false), and when there was no picture to compare with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    /// The act is told twice: as it lands, and once the screen settled.
    pub settled: bool,
    /// The conversation it was made for; absent when no conversation did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Picture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Picture>,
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
    pub at: i64,
}

impl Seen {
    pub fn new(shot: Shot, at: i64) -> Self {
        Self {
            digest: digest(&shot.bytes),
            shot: Arc::new(shot),
            at,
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
    before: Option<Seen>,
    computer: Computer,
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

    /// Whether anything asks what an act did to the screen.
    fn looks(&self) -> bool {
        self.enabled() || self.emitter.observed(EventKind::Acted)
    }

    // ── acts ────────────────────────────────────────────────────────────

    /// An act is about to land on `session`. `act` holds what the caller
    /// asked; this fills in the rest.
    pub fn starts(&self, session: &Session, mut act: Act) -> Started {
        act.id = format!(
            "{:013}-{:06}",
            now_ms(),
            self.seq.fetch_add(1, Ordering::Relaxed) % 1_000_000
        );
        act.session_id = session.id.clone();
        act.computer = session.computer();
        act.timestamp = now_ms();
        Started {
            act,
            before: self.looks().then(|| session.seen_since_act()).flatten(),
            computer: Computer {
                computer: session.computer(),
                session_id: session.id.clone(),
                name: session.name(),
                endpoint: session.endpoint.clone(),
                os: session.os.clone(),
                width: session.screen.width,
                height: session.screen.height,
                created_ms: session.created_ms,
            },
        }
    }

    /// The act landed, or the computer refused it: told and kept now, and
    /// again in the background once the screen settled. `changed` is what the
    /// caller already knows (a run reads the app's tree).
    pub async fn ended(
        self: &Arc<Self>,
        session: &Arc<Session>,
        started: Started,
        ok: bool,
        changed: Option<bool>,
    ) {
        let Started {
            mut act,
            before,
            computer,
        } = started;
        session.acted();
        act.ok = ok;
        act.changed = changed.filter(|_| ok);
        let watch = ok && self.looks() && session.driver().coordinates().is_none();
        act.settled = !watch;
        act.before = before.as_ref().map(|seen| self.picture(session, seen));
        self.lock()
            .computers
            .insert(computer.computer.clone(), computer.clone());
        self.write(&[Line::Computer(computer)]);
        self.record(act.clone()).await;
        if !watch {
            return;
        }
        let (journal, session) = (self.clone(), session.clone());
        tokio::spawn(async move {
            let (after, ended) = look(&session, before.as_ref()).await;
            act.changed = match (&before, &after) {
                _ if act.changed == Some(true) => Some(true),
                (Some(before), Some(after)) if before.digest != after.digest => Some(true),
                // The same screen after every look. One cut short by the next
                // act says nothing.
                (Some(_), Some(_)) if ended => Some(false),
                _ => act.changed,
            };
            act.after = after.as_ref().map(|seen| journal.picture(&session, seen));
            act.settled = true;
            journal.record(act).await;
        });
    }

    async fn record(&self, act: Act) {
        self.emitter.emit(EventKind::Acted, &act).await;
        if !self.enabled() {
            return;
        }
        let settled = act.settled;
        {
            let mut store = self.lock();
            match store.acts.iter_mut().rev().find(|a| a.id == act.id) {
                Some(kept) => *kept = act.clone(),
                None => store.acts.push_back(act.clone()),
            }
            while store.acts.len() > MAX_ACTS {
                store.acts.pop_front();
            }
        }
        if settled {
            self.write(&[Line::Act(Box::new(act))]);
        }
    }

    /// The acts of `query`, the newest first; whether older ones are left; and
    /// the computers they were made on.
    pub fn list(&self, query: &Query) -> (Vec<Act>, bool, Vec<Computer>) {
        let store = self.lock();
        let since = query.since.unwrap_or(i64::MIN).max(cutoff(self.keeps().days));
        let mut found = store.acts.iter().rev().filter(|act| {
            act.timestamp >= since
                && query.until.is_none_or(|until| act.timestamp < until)
                && query.before.as_ref().is_none_or(|id| act.id < *id)
                && query
                    .session_id
                    .as_ref()
                    .is_none_or(|id| act.session_id == *id)
                && query.computer.as_ref().is_none_or(|id| act.computer == *id)
        });
        let acts: Vec<Act> = found
            .by_ref()
            .take(query.limit)
            .cloned()
            .map(|mut act| {
                act.before = act.before.filter(|p| store.holds(&p.id));
                act.after = act.after.filter(|p| store.holds(&p.id));
                act
            })
            .collect();
        let more = found.next().is_some();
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
        let id = format!("{}-{:016x}", session.computer(), seen.digest);
        let on_disk = self.enabled() && self.config.load().journal_picture_days > 0;
        {
            let mut store = self.lock();
            store
                .memory
                .put(&id, seen.shot.clone(), self.memory_limit);
            if on_disk
                && !store.files.contains_key(&id)
                && let Some(dir) = &self.dir
                && let Some(path) = picture_file(dir, &id)
            {
                match private_file(&path, false).and_then(|mut f| f.write_all(&seen.shot.bytes)) {
                    Ok(()) => {
                        let bytes = seen.shot.byte_len() as u64;
                        store.files.insert(id.clone(), (bytes, seen.at));
                    }
                    Err(e) => tracing::warn!(error = %e, "journal: a picture was not kept on disk"),
                }
            }
        }
        if on_disk {
            self.prune_pictures();
        }
        Picture {
            id,
            width: session.screen.width,
            height: session.screen.height,
            timestamp: seen.at,
        }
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
        // Each act writes its computer too: keep the file near what it holds.
        let rewrite = store.appended > 2 * (store.acts.len() + store.computers.len()) + 500;
        drop(store);
        if rewrite {
            self.prune();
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
                Ok(Line::Act(act)) => {
                    match store.acts.iter_mut().rev().find(|a| a.id == act.id) {
                        Some(kept) => *kept = *act,
                        None => store.acts.push_back(*act),
                    }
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

    /// Bring what is kept in line with the configuration: at boot, when it
    /// changes, and now and then.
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
            self.prune();
            self.prune_pictures();
        }
    }

    /// Forget the acts past their days, and rewrite the file with the rest.
    fn prune(&self) {
        let mut store = self.lock();
        let oldest = cutoff(self.keeps().days);
        while store
            .acts
            .front()
            .is_some_and(|act| act.timestamp < oldest)
        {
            store.acts.pop_front();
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
        let whole = path.with_extension("new");
        let written = private_file(&whole, false).and_then(|file| {
            let mut out = std::io::BufWriter::new(file);
            for computer in store.computers.values() {
                serde_json::to_writer(&mut out, &Line::Computer(computer.clone()))?;
                out.write_all(b"\n")?;
            }
            for act in store.acts.iter().filter(|act| act.settled) {
                serde_json::to_writer(&mut out, &Line::Act(Box::new(act.clone())))?;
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
    fn holds(&self, picture: &str) -> bool {
        self.memory.pictures.contains_key(picture) || self.files.contains_key(picture)
    }
}

/// Look at the screen until it differs from `before`, it had time to settle,
/// or another act begins. True when nothing cut it short.
async fn look(session: &Arc<Session>, before: Option<&Seen>) -> (Option<Seen>, bool) {
    let began = tokio::time::Instant::now();
    let mut newest = None;
    for wait in LOOKS {
        tokio::select! {
            _ = tokio::time::sleep_until(began + wait) => {}
            _ = session.next_act() => return (newest, false),
        }
        let Some(seen) = session.look().await else {
            return (newest, false);
        };
        let differs = before.is_none_or(|b| b.digest != seen.digest);
        newest = Some(seen);
        if differs {
            return (newest, true);
        }
    }
    (newest, true)
}

/// What to list.
#[derive(Debug, Default)]
pub struct Query {
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub before: Option<String>,
    pub session_id: Option<String>,
    pub computer: Option<String>,
    pub limit: usize,
}
