//! What Antigravity (`agy acp`) writes down about its own work. Its answer to
//! a prompt leaves out why a request failed, but it keeps each step of a
//! conversation in a SQLite database of its own, `conversations/<session>.db`.
//!
//! That is a private format with no promise, so a step only ever adds to what
//! the agent said: a database that is missing, locked, not where it is looked
//! for or of another shape changes nothing. It is opened read-only, for a
//! moment, before and after a prompt, and while an answer that is there has
//! not ended its prompt. The step types and where each thing
//! stands are T3 Code's (`AntigravityTurnOutcome.ts`).

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::time::{Instant, timeout};

use crate::config::AgentEntry;
use crate::habits;
use crate::quota;
use crate::report::Failure;
use crate::rpc::Inbound;

pub(crate) use checklist::Checklist;
use files::{Identity, Places};

mod checklist;
mod errors;
mod files;
mod steps;

/// What a read may take in all, on a slow disk.
const READ: Duration = Duration::from_secs(2);

/// One prompt of a session, from before it was sent.
pub(crate) struct Watch {
    agent: String,
    /// None when the steps could not be read then: nobody can tell later which
    /// ones are this prompt's.
    before: Option<Before>,
    /// How long after a reply its prompt may stay open before a look.
    grace: Duration,
    /// When to look whether the prompt is over: set by the end of a reply.
    look_at: Option<Instant>,
    /// The log has why a read of this prompt's failed: once is enough.
    told: AtomicBool,
}

impl Watch {
    /// `since` is where the steps of the running process begin, set at its
    /// first prompt: nothing of a process that ended is at work.
    pub(crate) async fn begin(
        entry: &AgentEntry,
        session: &str,
        grace: Duration,
        since: &mut Option<i64>,
    ) -> Watch {
        let known = *since;
        let before = match Places::of(entry, session) {
            Some(places) => read(move || Before::now(places, known)).await,
            None => Err("nothing names its folder".into()),
        };
        let mut watch = Watch {
            agent: entry.name.clone(),
            before: None,
            grace,
            look_at: None,
            told: AtomicBool::new(false),
        };
        watch.before = watch.or_log("before a prompt", before);
        // Not known at the first prompt: every step counts from then on.
        since.get_or_insert(watch.before.as_ref().map_or(-1, |before| before.step));
        watch
    }

    /// What was read. Why it was not goes to the log, never what the steps
    /// say: without them the reset's time and the early end are missing, and
    /// nothing else would tell that `agy` keeps them another way now.
    fn or_log<T>(&self, when: &str, read: Result<T, String>) -> Option<T> {
        match read {
            Ok(read) => Some(read),
            Err(error) => {
                if !self.told.swap(true, Ordering::Relaxed) {
                    tracing::warn!(agent = %self.agent, %when, %error, "could not read the agent's own steps, so the turn goes by its answer alone");
                }
                None
            }
        }
    }

    /// A reply to the first prompt can still arrive after a steer. Wait for
    /// the steps of every message before taking a reply for the last one.
    pub(crate) fn steered(&mut self) {
        self.look_at = None;
        if let Some(before) = &mut self.before {
            before.prompts += 1;
        }
    }

    /// When [`Watch::finished`] is due, if it is.
    pub(crate) fn look_at(&self) -> Option<Instant> {
        self.look_at
    }

    /// What the agent sent while the prompt of `session` is open. A
    /// `usage_update` ends each reply of the model's; work after it, a request
    /// or a word from a sub-agent says that the turn goes on.
    pub(crate) fn heard(&mut self, message: &Inbound, session: &str) {
        let params = match message {
            Inbound::Notification { method, params } if method == "session/update" => params,
            Inbound::Request { .. } => {
                self.look_at = None;
                return;
            }
            _ => return,
        };
        let own = params["sessionId"] == session;
        let kind = params["update"]["sessionUpdate"].as_str();
        if own && kind == Some("usage_update") {
            self.look_at = Some(Instant::now() + self.grace);
        } else if !own || habits::begun(message, session) {
            self.look_at = None;
        }
    }

    /// True only when the steps show the whole answer and nothing at work.
    /// Else the next look is as far off again.
    pub(crate) async fn finished(&mut self) -> bool {
        self.look_at = Some(Instant::now() + self.grace);
        let Some(before) = self.before.clone() else {
            self.look_at = None;
            return false;
        };
        let finished = read(move || before.finished()).await;
        self.or_log("after a reply", finished) == Some(true)
    }

    /// The words and the report of a prompt that failed, from the `answer` it
    /// got. `agy` answers `refusal` for nothing but a used-up quota, as T3 Code
    /// found, so that alone says so, unless the error kept with it names
    /// something else. It ends a prompt whose request failed like any other,
    /// with an error as its last step.
    pub(crate) async fn failure(&self, answer: &Value) -> Option<(String, Option<Failure>)> {
        let stop = answer["stopReason"].as_str();
        let refused = stop == Some("refusal");
        if !refused && stop != Some("end_turn") {
            return None;
        }
        let error = self.last_error().await;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now_ms = now.map_or(0, |now| now.as_millis() as u64);
        let resets = match error {
            Some(text) if errors::is_limit(&text, refused, now_ms) => errors::reset(&text, now_ms),
            Some(text) => {
                let says = errors::sentence(&text).map(|says| format!(": {says}"));
                let says = says.unwrap_or_else(|| ".".into());
                let words = format!("{} stopped because of an error{says}", self.agent);
                return Some((words, None));
            }
            None if refused => None,
            None => return None,
        };
        let (words, failure) = quota::used_up(&self.agent, resets);
        Some((words, Some(failure)))
    }

    /// The error the prompt ended with, when there is one to tell by.
    async fn last_error(&self) -> Option<String> {
        let before = self.before.clone()?;
        let error = read(move || before.last_error()).await;
        self.or_log("after a prompt", error)?
    }
}

/// SQLite's own words, but for a file it can't open: there they have its path.
fn cause(error: rusqlite::Error) -> io::Error {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::CannotOpen) => io::Error::other("its database can't be opened"),
        _ => io::Error::other(error),
    }
}

/// Runs `look` where it may block; an error too when it takes too long.
async fn read<T: Send + 'static>(
    look: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    let look = tokio::task::spawn_blocking(look);
    let read = timeout(READ, look).await;
    let read = read.map_err(|_| format!("no answer within {} s", READ.as_secs()))?;
    read.map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

/// A session's steps as they were before a prompt.
#[derive(Clone)]
struct Before {
    places: Places,
    file: Option<(PathBuf, Identity)>,
    /// The index of the last one, -1 for none.
    step: i64,
    prompts: i64,
    /// That of the last one before the running process.
    since: i64,
}

impl Before {
    fn now(places: Places, since: Option<i64>) -> io::Result<Before> {
        let file = places.find()?;
        let step = match &file {
            Some((file, _)) => steps::last_index(file).map_err(cause)?,
            None => -1,
        };
        Ok(Before {
            places,
            file,
            step,
            prompts: 1,
            since: since.unwrap_or(step),
        })
    }

    fn last_error(&self) -> io::Result<Option<String>> {
        steps::last_error(&self.file()?, self.step).map_err(cause)
    }

    fn finished(&self) -> io::Result<bool> {
        let file = self.file()?;
        let done = steps::finished(&file, self.step, self.since, self.prompts).map_err(cause)?;
        Ok(done && !files::has_others(&file))
    }

    /// The database, when its steps follow on the ones from before.
    fn file(&self) -> io::Result<PathBuf> {
        let now = self.places.find()?;
        let now = now.ok_or_else(|| io::Error::other("no database of this session"))?;
        match self.file.as_ref().is_none_or(|before| *before == now) {
            true => Ok(now.0),
            false => Err(io::Error::other("another file in its place")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rusqlite::{Connection, params};
    use serde_json::json;

    use super::*;

    const SESSION: &str = "e6aba774-5472-4277-b6ee-27b2e05570a7";
    const QUOTA: &[u8] =
        b"\x0a\x24failed: metadata:map[quotaResetTimeStamp:2099-11-09T01:05:00Z] reason:QUOTA_EXHAUSTED]]";
    const RESET: u64 = 4_097_869_500_000;

    /// `agy` with a folder of its own, and one with `args`.
    fn agent(home: &Path, args: &[&str]) -> AgentEntry {
        let raw = json!({"agents": {"agy": {"name": "Antigravity", "command": "agy",
            "args": args, "env": {"GEMINI_HOME": home}}}});
        let raw = crate::config::RawConfig::from_value(&raw);
        crate::config::parse(&raw).agents["agy"].clone()
    }

    /// The session's database in `folder`, with `steps` added.
    fn write(home: &Path, folder: &str, steps: &[(i64, &[u8])]) -> PathBuf {
        let folder = home.join(folder).join("conversations");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{SESSION}.db"));
        let database = Connection::open(&file).unwrap();
        let table = "CREATE TABLE IF NOT EXISTS steps \
            (idx INTEGER PRIMARY KEY, step_type INTEGER, step_payload BLOB)";
        database.execute(table, []).unwrap();
        for (kind, payload) in steps {
            let add = "INSERT INTO steps (step_type, step_payload) VALUES (?1, ?2)";
            database.execute(add, params![kind, payload]).unwrap();
        }
        file
    }

    fn refusal() -> Value {
        json!({"stopReason": "refusal"})
    }

    fn resets(failure: Option<(String, Option<Failure>)>) -> Option<u64> {
        let (words, failure) = failure.expect("the limit");
        assert!(words.starts_with("Antigravity's usage limit is reached."));
        let failure = failure.expect("its report");
        assert_eq!(failure.code, quota::USAGE_LIMIT_CODE);
        failure.details.unwrap().resets_at_ms
    }

    #[tokio::test]
    async fn a_refusal_is_the_limit_with_the_reset_of_this_prompts_error() {
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        // The first prompt makes the database.
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        write(home.path(), "antigravity-cli", &[(14, b"hi"), (17, QUOTA)]);
        assert_eq!(resets(watch.failure(&refusal()).await), Some(RESET));
        for other in ["cancelled", "max_tokens"] {
            assert_eq!(watch.failure(&json!({"stopReason": other})).await, None);
        }
        // That error is of the message before.
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        // What the model wrote is no error, whatever it says.
        write(home.path(), "antigravity-cli", &[(14, b"hi"), (15, QUOTA)]);
        assert_eq!(resets(watch.failure(&refusal()).await), None);
    }

    #[tokio::test]
    async fn a_refusal_whose_error_is_another_one_is_not_the_limit() {
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        let blocked = b"Error 403, Message: Not allowed here., Status: PERMISSION_DENIED";
        write(
            home.path(),
            "antigravity-cli",
            &[(14, b"hi"), (17, blocked)],
        );
        let words = "Antigravity stopped because of an error: Not allowed here.";
        let failure = watch.failure(&refusal()).await;
        assert_eq!(failure, Some((words.into(), None)));
    }

    #[tokio::test]
    async fn a_database_that_cant_be_read_costs_only_the_time() {
        let limit = [(17, QUOTA)];
        // None at all.
        let home = tempfile::tempdir().unwrap();
        let missing = home.path().join("missing");
        let watch = Watch::begin(&agent(&missing, &["acp"]), SESSION, READ, &mut None).await;
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        // A name that is no file's.
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, "../other", READ, &mut None).await;
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        // Locked by a write.
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        let file = write(home.path(), "antigravity-cli", &limit);
        let writer = Connection::open(&file).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        drop(writer);
        assert_eq!(resets(watch.failure(&refusal()).await), Some(RESET));
        // Two of one session.
        write(home.path(), "antigravity-acp", &limit);
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        // No database, and one with other tables.
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        let file = write(home.path(), "antigravity-cli", &limit);
        std::fs::write(&file, "something else").unwrap();
        assert_eq!(resets(watch.failure(&refusal()).await), None);
        std::fs::remove_file(&file).unwrap();
        let database = Connection::open(&file).unwrap();
        database.execute("CREATE TABLE steps (a)", []).unwrap();
        drop(database);
        assert_eq!(resets(watch.failure(&refusal()).await), None);
    }

    /// What the log gets: the cause, and nothing of the steps.
    #[tokio::test]
    async fn a_read_that_fails_says_why() {
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        let why = |watch: &Watch| {
            let before = watch.before.as_ref().unwrap();
            before.last_error().unwrap_err().to_string()
        };
        assert_eq!(why(&watch), "no database of this session");
        let file = write(home.path(), "antigravity-cli", &[]);
        let database = Connection::open(&file).unwrap();
        database.execute("DROP TABLE steps", []).unwrap();
        assert!(why(&watch).contains("no such table"), "{}", why(&watch));
        // Not the path, which has the person's name in it.
        let file = home.path().join("not-there.db");
        let error = cause(steps::last_error(&file, -1).unwrap_err()).to_string();
        assert_eq!(error, "its database can't be opened");
        // Told once for each prompt.
        assert!(!watch.told.load(Ordering::Relaxed));
        assert_eq!(
            watch.failure(&json!({"stopReason": "end_turn"})).await,
            None
        );
        assert!(watch.told.load(Ordering::Relaxed));
        let slow = || {
            std::thread::sleep(READ * 2);
            Ok(())
        };
        assert_eq!(read(slow).await, Err("no answer within 2 s".to_string()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_another_database_is_not_followed() {
        let (home, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        write(other.path(), "antigravity-cli", &[(17, QUOTA)]);
        let link = |name: &str| {
            std::os::unix::fs::symlink(other.path().join(name), home.path().join(name)).unwrap();
        };
        link("antigravity-cli");
        assert_eq!(resets(watch.failure(&refusal()).await), None);
    }

    #[tokio::test]
    async fn a_look_is_due_after_a_reply_and_not_while_work_goes_on() {
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        let mut watch = Watch::begin(&entry, SESSION, READ, &mut None).await;
        let update = |session: &str, kind: &str| Inbound::Notification {
            method: "session/update".into(),
            params: json!({"sessionId": session, "update": {"sessionUpdate": kind}}),
        };
        let asks = Inbound::Request {
            id: json!(1),
            method: "session/request_permission".into(),
            params: json!({"sessionId": SESSION}),
        };
        watch.heard(&update(SESSION, "agent_message_chunk"), SESSION);
        assert_eq!(watch.look_at(), None);
        for goes_on in [
            update(SESSION, "agent_thought_chunk"),
            update(SESSION, "tool_call"),
            update("a-child", "usage_update"),
            asks,
        ] {
            watch.heard(&update(SESSION, "usage_update"), SESSION);
            // What says nothing about work changes nothing.
            watch.heard(&update(SESSION, "session_info_update"), SESSION);
            assert!(watch.look_at().is_some());
            watch.heard(&goes_on, SESSION);
            assert_eq!(watch.look_at(), None, "{goes_on:?}");
        }
    }
}
