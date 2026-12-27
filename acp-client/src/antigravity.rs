//! What Antigravity (`agy acp`) writes down about its own work. Its answer to
//! a prompt leaves out why a request failed, but it keeps each step of a
//! conversation in a SQLite database of its own, `conversations/<session>.db`.
//!
//! That is a private format with no promise, so a step only ever adds to what
//! the agent said: a database that is missing, locked, not where it is looked
//! for or of another shape changes nothing. It is opened read-only, for a
//! moment, before and after a prompt. The step types and where each thing
//! stands are T3 Code's (`AntigravityTurnOutcome.ts`).

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::timeout;

use crate::config::AgentEntry;
use crate::quota;
use crate::report::Failure;

use files::{Identity, Places};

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
}

impl Watch {
    pub(crate) async fn begin(entry: &AgentEntry, session: &str) -> Watch {
        let before = match Places::of(entry, session) {
            Some(places) => read(move || Before::now(places)).await,
            None => None,
        };
        Watch {
            agent: entry.name.clone(),
            before,
        }
    }

    /// The words and the report of a prompt that failed, from the reason it
    /// `stop`ped for. `agy` refuses a prompt only when the quota is used up.
    pub(crate) async fn failure(&self, stop: Option<&str>) -> Option<(String, Failure)> {
        if stop != Some("refusal") {
            return None;
        }
        let error = self.last_error().await;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now_ms = now.map_or(0, |now| now.as_millis() as u64);
        let resets = error.and_then(|text| errors::reset(&text, now_ms));
        Some(quota::used_up(&self.agent, resets))
    }

    /// The error the prompt ended with, when there is one to tell by.
    async fn last_error(&self) -> Option<String> {
        let before = self.before.clone()?;
        read(move || before.last_error()).await
    }
}

/// Runs `look` where it may block; nothing when it takes too long.
async fn read<T: Send + 'static>(look: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let look = tokio::task::spawn_blocking(look);
    timeout(READ, look).await.ok()?.ok()?
}

/// A session's steps as they were before a prompt.
#[derive(Clone)]
struct Before {
    places: Places,
    file: Option<(PathBuf, Identity)>,
    /// The index of the last one, -1 for none.
    step: i64,
}

impl Before {
    fn now(places: Places) -> Option<Before> {
        let file = places.find().ok()?;
        let step = match &file {
            Some((file, _)) => steps::last_index(file).ok()?,
            None => -1,
        };
        Some(Before { places, file, step })
    }

    fn last_error(&self) -> Option<String> {
        let now = self.places.find().ok()??;
        // Another file's steps don't follow on the ones from before.
        if self.file.as_ref().is_some_and(|before| *before != now) {
            return None;
        }
        steps::last_error(&now.0, self.step).ok()?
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

    fn resets(failure: Option<(String, Failure)>) -> Option<u64> {
        let (words, failure) = failure.expect("the limit");
        assert!(words.starts_with("Antigravity's usage limit is reached."));
        assert_eq!(failure.code, quota::USAGE_LIMIT_CODE);
        failure.details.unwrap().resets_at_ms
    }

    #[tokio::test]
    async fn a_refusal_is_the_limit_with_the_reset_of_this_prompts_error() {
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        // The first prompt makes the database.
        let watch = Watch::begin(&entry, SESSION).await;
        write(home.path(), "antigravity-cli", &[(14, b"hi"), (17, QUOTA)]);
        assert_eq!(resets(watch.failure(Some("refusal")).await), Some(RESET));
        for other in [Some("end_turn"), Some("cancelled"), None] {
            assert_eq!(watch.failure(other).await, None);
        }
        // That error is of the message before.
        let watch = Watch::begin(&entry, SESSION).await;
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        // What the model wrote is no error, whatever it says.
        write(home.path(), "antigravity-cli", &[(14, b"hi"), (15, QUOTA)]);
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
    }

    #[tokio::test]
    async fn a_database_that_cant_be_read_costs_only_the_time() {
        let limit = [(17, QUOTA)];
        // None at all.
        let home = tempfile::tempdir().unwrap();
        let missing = home.path().join("missing");
        let watch = Watch::begin(&agent(&missing, &["acp"]), SESSION).await;
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        // A name that is no file's.
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, "../other").await;
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        // Locked by a write.
        let watch = Watch::begin(&entry, SESSION).await;
        let file = write(home.path(), "antigravity-cli", &limit);
        let writer = Connection::open(&file).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        drop(writer);
        assert_eq!(resets(watch.failure(Some("refusal")).await), Some(RESET));
        // Two of one session.
        write(home.path(), "antigravity-acp", &limit);
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        // No database, and one with other tables.
        let home = tempfile::tempdir().unwrap();
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION).await;
        let file = write(home.path(), "antigravity-cli", &limit);
        std::fs::write(&file, "something else").unwrap();
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
        std::fs::remove_file(&file).unwrap();
        let database = Connection::open(&file).unwrap();
        database.execute("CREATE TABLE steps (a)", []).unwrap();
        drop(database);
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_another_database_is_not_followed() {
        let (home, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let entry = agent(home.path(), &["acp"]);
        let watch = Watch::begin(&entry, SESSION).await;
        write(other.path(), "antigravity-cli", &[(17, QUOTA)]);
        let link = |name: &str| {
            std::os::unix::fs::symlink(other.path().join(name), home.path().join(name)).unwrap();
        };
        link("antigravity-cli");
        assert_eq!(resets(watch.failure(Some("refusal")).await), None);
    }
}
