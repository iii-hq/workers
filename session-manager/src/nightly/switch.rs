//! Whether the nightly deletion is on, as kept in [`FILE_NAME`] in the data
//! folder, beside the sessions. Whatever is not a clear yes is a no: a file that
//! is missing, that this version cannot read, or that was written for another
//! number of the [`RULES`] or other [`LIMITS`].

use std::path::Path;

use iii_sdk::Caller;
use serde::{Deserialize, Serialize};

use crate::cleanup::{DAY_MS, LIMITS, Limits, RULES};
use crate::functions::tool_output_report::ToEnable;
use crate::store::{StoreError, write_atomically};

/// The files of sessions and attachments are named after ids and end in
/// `.jsonl`, `.json` or `.bin`, their copies in `.tmp`, `.trim` or `.cut`. So no
/// id makes this name, and this file is never listed, trimmed or deleted as a
/// session.
pub const FILE_NAME: &str = "tool-output-deletion.switch";

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    pub on: bool,
    /// When it was switched to that, epoch ms.
    pub switched_at: i64,
    /// The [`RULES`] and the [`LIMITS`] it was switched for.
    pub rules: u32,
    pub limits: Limits,
    /// The numbers it was switched on with, there while it is on. They are no
    /// limit: each night whatever is old enough by then goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counted: Option<ToEnable>,
    /// An enabled record must name the connection that switched it on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_name: Option<String>,
}

pub(crate) fn has_connection(worker_id: Option<&str>) -> bool {
    worker_id.is_some_and(|id| !id.trim().is_empty())
}

impl Switch {
    fn is_consistent(&self) -> bool {
        if self.rules != RULES || self.limits != LIMITS {
            return false;
        }
        match (self.on, &self.counted) {
            (false, None) => true,
            (true, Some(count)) => {
                has_connection(self.worker_id.as_deref())
                    && !count.counted_at.trim().is_empty()
                    && count.since_compacted_days == LIMITS.compacted_ms / DAY_MS
                    && count.unused_days == LIMITS.idle_ms / DAY_MS
                    && count.unused_days_sub_agents == LIMITS.subagent_idle_ms / DAY_MS
                    && count.chats <= count.results
                    && (count.chats == 0) == (count.results == 0)
                    && (count.megabytes == 0) == (count.results == 0)
            }
            _ => false,
        }
    }
}

/// What the file in `dir` says now; `None` when it does not count.
pub fn read(dir: &Path) -> Option<Switch> {
    let path = dir.join(FILE_NAME);
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!(file = %path.display(), error = %e, "the nightly deletion is off: its switch cannot be read");
            return None;
        }
    };
    // A list would parse as the fields in order.
    if raw.starts_with(b"{")
        && let Ok(switch) = serde_json::from_slice::<Switch>(&raw)
        && switch.is_consistent()
    {
        return Some(switch);
    }
    tracing::warn!(file = %path.display(), "the nightly deletion is off: its switch is unclear, or for other rules");
    None
}

/// Whether the file in `dir` says yes now. No folder is a no.
pub fn is_on(dir: Option<&Path>) -> bool {
    dir.and_then(read).is_some_and(|switch| switch.on)
}

/// Write the file in `dir`, whole or not at all: on with the numbers `counted`,
/// or off without. `by` is who called.
pub fn write(
    dir: &Path,
    counted: Option<ToEnable>,
    switched_at: i64,
    by: &Caller,
) -> Result<(), StoreError> {
    let switch = Switch {
        on: counted.is_some(),
        switched_at,
        rules: RULES,
        limits: LIMITS,
        counted,
        worker_id: by.worker_id.clone(),
        worker_name: by.worker_name.clone(),
    };
    if !switch.is_consistent() {
        return Err(StoreError(format!("incomplete record for {FILE_NAME}")));
    }
    let json = serde_json::to_vec_pretty(&switch)
        .map_err(|e| StoreError(format!("write {FILE_NAME}: {e}")))?;
    write_atomically(&dir.join(FILE_NAME), &json)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::configuration::tests::session;
    use crate::functions::tool_output_report::ToolOutputReportResponse;
    use crate::store::{FsStore, SessionStore};

    fn count() -> ToEnable {
        let mut report = ToolOutputReportResponse::default();
        report.finish(0);
        report.to_enable
    }

    /// Prevents: a deletion nobody switched on.
    #[test]
    fn without_a_file_it_is_off() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        assert!(!is_on(Some(dir.path())));
        assert!(!is_on(None));
    }

    /// Prevents: a file that does not say who switched it and when, or a part
    /// of one left beside it.
    #[test]
    fn what_was_written_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let by = Caller {
            worker_id: Some("w_1".into()),
            worker_name: Some("console".into()),
            ..Caller::default()
        };
        for (on, by) in [(true, by), (false, Caller::default())] {
            let counted = on.then(count);
            write(dir.path(), counted.clone(), 7, &by).unwrap();
            let expected = Switch {
                on,
                switched_at: 7,
                rules: RULES,
                limits: LIMITS,
                counted,
                worker_id: by.worker_id,
                worker_name: by.worker_name,
            };
            assert_eq!(read(dir.path()), Some(expected));
            assert_eq!(is_on(Some(dir.path())), on);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    fn clear_yes() -> Value {
        json!({ "on": true, "switched_at": 7, "rules": RULES, "limits": LIMITS,
            "counted": count(), "worker_id": "w_1" })
    }

    fn with(field: &str, value: Value) -> String {
        let mut switch = clear_yes();
        switch[field] = value;
        switch.to_string()
    }

    fn without(field: &str) -> String {
        let mut switch = clear_yes();
        switch.as_object_mut().unwrap().remove(field);
        switch.to_string()
    }

    fn reads_as_on(text: &str) -> bool {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), text).unwrap();
        is_on(Some(dir.path()))
    }

    /// Prevents: a file that is not clear counting as a yes.
    #[test]
    fn a_file_that_is_not_clear_is_off() {
        let yes = clear_yes().to_string();
        assert!(reads_as_on(&yes), "the form the others differ from");
        for unclear in [
            String::new(),
            "null".to_string(),
            "true".to_string(),
            "{}".to_string(),
            yes[..yes.len() - 1].to_string(),
            format!("{yes}}}"),
            format!("[{yes}]"),
            json!([true, 7, RULES, LIMITS, ToEnable::default(), null, null]).to_string(),
            yes.replacen('{', r#"{"on":true,"#, 1),
            with("on", json!("true")),
            with("on", json!(1)),
            with("on", Value::Null),
            with("switched_at", json!("7")),
            with("rules", json!(RULES.to_string())),
            with("limits", Value::Null),
            with("counted", Value::Null),
            with("counted", json!({ "chats": 1 })),
            with("worker_id", json!(1)),
            with("worker_id", Value::Null),
            with("worker_id", json!("  ")),
            without("worker_id"),
            with("counted", json!(ToEnable::default())),
            with(
                "counted",
                json!(ToEnable {
                    unused_days: 99,
                    ..count()
                }),
            ),
            with(
                "counted",
                json!(ToEnable {
                    chats: 1,
                    ..count()
                }),
            ),
            // A version with more to say may mean something else.
            with("a_later_field", json!(1)),
            without("on"),
            without("switched_at"),
            without("rules"),
            without("limits"),
            without("counted"),
        ] {
            assert!(!reads_as_on(&unclear), "{unclear}");
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(FILE_NAME)).unwrap();
        assert!(!is_on(Some(dir.path())), "a file that cannot be read");
    }

    /// Prevents: a yes to today's rules deleting by tomorrow's.
    #[test]
    fn a_yes_to_other_rules_is_off() {
        for rules in [RULES - 1, RULES + 1] {
            assert!(!reads_as_on(&with("rules", json!(rules))), "{rules}");
        }
        let limits = json!(LIMITS);
        for (limit, value) in limits.as_object().unwrap() {
            let mut other = limits.clone();
            other[limit] = json!(value.as_i64().unwrap() + 1);
            assert!(!reads_as_on(&with("limits", other)), "{limit}");
        }
    }

    /// Prevents: the file showing up as a chat, or going with one.
    #[tokio::test]
    async fn the_file_is_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let by = Caller {
            worker_id: Some("w_1".into()),
            ..Caller::default()
        };
        write(dir.path(), Some(count()), 7, &by).unwrap();
        // The first store on a folder clears what a crash left there.
        let store = FsStore::open(dir.path()).unwrap();
        assert!(store.list_metas().await.unwrap().is_empty());
        for session_id in [FILE_NAME, "tool-output-deletion"] {
            store.put_meta(&session(session_id, None)).await.unwrap();
            assert_eq!(store.list_metas().await.unwrap().len(), 1);
            store.delete_entries(session_id).await.unwrap();
            store.delete_attachments(session_id).await.unwrap();
            store.delete_meta(session_id).await.unwrap();
            assert!(store.list_metas().await.unwrap().is_empty());
        }
        assert!(is_on(Some(dir.path())));
    }
}
