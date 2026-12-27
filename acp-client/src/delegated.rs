//! A conversation an iii agent started as its sub-agent (`harness::spawn
//! { harness: "acp-<key>" }`, chat-harnesses H32). The harness marks each of
//! its turns with `parent_session_id`; the conversation stays delegated from
//! its first turn on (`SessionRow::delegated`, saved). `capabilities.delegation`
//! promises that its agent asks the person before it leaves its sandbox, so
//! only an agent with Codex's modes declares it ([`runs`]), and:
//!
//! - It runs in `read-only`, or in `workspace-write` once the person picked
//!   that in its chat, whatever the entry's `mode`, `auto_allow` or the chat's
//!   permission mode say ([`clamped`]). An agent that does not take that mode
//!   gets no prompt, and one that leaves it by itself is stopped ([`Live::left_mode`]).
//! - Each of its permission requests is a card, which only the person answers,
//!   once at a time: no "don't ask again" of the agent's. What the person's own
//!   rules in the agent already allow asks nobody, there as anywhere.
//!   The limits of its parent's conversation (`limits.rs`) may refuse one, and
//!   allow none.
//! - It works in the folder the harness checked, links resolved: one that
//!   changed since is refused ([`folder_refusal`]).
//! - It is never a conversation the person started ([`TAKEN`]).

use std::path::Path;

use serde_json::json;

use crate::allow::ChatFolder;
use crate::cache::AgentCache;
use crate::options::{self, AgentOption, ChatRecord, OptionValue};
use crate::runtime::Live;

/// The mode a sub-agent starts in.
const START: &str = "read-only";
/// The modes it may run in: in each other one nobody asks the person.
const MODES: [&str; 2] = [START, "workspace-write"];

/// Why a sub-agent's turn is refused in a chat that ran without being one.
pub(crate) const TAKEN: &str =
    "This chat was not started as an agent's sub-agent, so an agent cannot give it a task.";
/// Ends the sentence of a turn that failed over the mode.
pub(crate) const NO_OTHER_MODE: &str = " An agent's sub-agent runs in \"read-only\", or in \"workspace-write\" when you pick that, and in no other mode.";
/// Why `<ns>::task` gives a sub-agent no task: it could name another folder.
pub(crate) const TASK_BY_SPAWN: &str = "This session is an agent's sub-agent. The agent that started it gives it another task with harness::spawn, naming its session_id.";

/// Whether the agent can keep the promise of `capabilities.delegation`, by
/// the modes it last listed: not known before its first probe.
pub(crate) fn runs(cache: Option<&AgentCache>) -> bool {
    let Some((cache, id)) = cache.and_then(|c| Some((c, c.mode_id()?))) else {
        return false;
    };
    (cache.chat_options().iter())
        .any(|o| o.id == id && options::follows(o) && o.offers(&OptionValue::Text(START.into())))
}

pub(crate) fn may_run_in(mode: &OptionValue) -> bool {
    matches!(mode, OptionValue::Text(mode) if MODES.contains(&mode.as_str()))
}

/// The chat's `record` as a sub-agent's turn takes it: the option `mode` is
/// the one the person picked where a sub-agent may run in it, else `START`.
/// It counts as picked, so nothing else decides it, and a turn whose agent
/// does not take it fails.
pub(crate) fn clamped(record: &ChatRecord, mode: &str) -> ChatRecord {
    let mut record = record.clone();
    let picked = record.picks.contains(mode);
    let kept = (record.values.get(mode)).is_some_and(|value| picked && may_run_in(value));
    if !kept {
        let start = OptionValue::Text(START.into());
        record.values.insert(mode.to_string(), start);
    }
    record.picks.insert(mode.to_string());
    record
}

/// Why the person's pick of `mode` in a sub-agent's chat is refused.
pub(crate) fn refused_pick(name: &str, mode: &OptionValue) -> String {
    format!(
        "{name} may act without asking you in {}.{NO_OTHER_MODE}",
        json!(mode)
    )
}

/// Why a sub-agent does not work in `cwd`, which leads to `folder` now: the
/// harness checked the folder and gave it with its links resolved, so one
/// that leads elsewhere changed since, or is gone.
pub(crate) fn folder_refusal(
    name: &str,
    cwd: &Path,
    folder: Option<&ChatFolder>,
) -> Option<String> {
    let cwd_shown = cwd.display();
    match folder.map(ChatFolder::path) {
        Some(real) if real == cwd => None,
        Some(real) => Some(format!(
            "The sub-agent's folder {cwd_shown} now leads to {}: it changed after the harness checked it, so {name} does not work there.",
            real.display()
        )),
        None => Some(format!(
            "The sub-agent's folder {cwd_shown} cannot be opened, so {name} does not work there."
        )),
    }
}

impl Live {
    /// The chat's options the agent may change by itself in the chat's
    /// record: not a sub-agent's mode, which only the person picks.
    pub(crate) fn agents_own(&self) -> Vec<AgentOption> {
        let mut options = self.values.chat_options();
        if self.delegated {
            let mode = self.values.mode_id();
            options.retain(|o| Some(&o.id) != mode.as_ref());
        }
        options
    }

    /// Why a sub-agent's process must stop: its agent, `name`, says it left
    /// the mode its turn gave it for one that is not stricter, or no longer
    /// says which it is in.
    pub(crate) fn left_mode(&self, name: &str) -> Option<String> {
        let (id, given) = self.given_mode.as_ref()?;
        let now = self.values.reported(id).and_then(|(_, now)| now);
        let start = OptionValue::Text(START.into());
        if now
            .as_ref()
            .is_some_and(|now| now == given || *now == start)
        {
            return None;
        }
        Some(format!(
            "{name} left the mode {} by itself: it reports {}, so acp-client stopped it.{NO_OTHER_MODE}",
            json!(given),
            json!(now)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn text(mode: &str) -> OptionValue {
        OptionValue::Text(mode.into())
    }

    /// The person's or the agent's own value of the mode.
    fn record(value: &str, picked: bool) -> ChatRecord {
        let mut record = ChatRecord::default();
        record.values.insert("mode".into(), text(value));
        if picked {
            record.picks.insert("mode".into());
        }
        record
    }

    // Prevents: a sub-agent run in a mode nobody picked, or in one the person
    // picked that asks nobody.
    #[test]
    fn a_sub_agent_runs_read_only_or_where_the_person_let_it_write() {
        for (record, wanted) in [
            (ChatRecord::default(), "read-only"),
            (record("workspace-write", true), "workspace-write"),
            (record("workspace-write", false), "read-only"),
            (record("agent", true), "read-only"),
            (record("agent-full-access", true), "read-only"),
            (record("permission-profile:mine", true), "read-only"),
        ] {
            let clamped = clamped(&record, "mode");
            assert_eq!(clamped.values["mode"], text(wanted), "{record:?}");
            assert!(clamped.picks.contains("mode"));
        }
    }

    // Prevents: a sub-agent started in a folder a link moved after the
    // harness checked it.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_changed_since_the_check_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (work, link) = (base.join("work"), base.join("link"));
        std::fs::create_dir(&work).unwrap();
        std::os::unix::fs::symlink(&work, &link).unwrap();
        let refusal = |cwd: &Path| folder_refusal("Codex", cwd, ChatFolder::at(cwd).as_ref());
        assert_eq!(refusal(&work), None);
        assert!(refusal(&link).unwrap().contains("now leads to"));
        assert!(
            refusal(&base.join("gone"))
                .unwrap()
                .contains("cannot be opened")
        );
    }

    fn cache(id: &str, modes: &[&str]) -> AgentCache {
        let options: Vec<Value> = (modes.iter())
            .map(|m| json!({"value": m, "name": m}))
            .collect();
        let mut cache = AgentCache::new("f");
        cache.absorb_session(&json!({"configOptions": [
            {"id": id, "name": "Mode", "category": "mode", "type": "select",
             "currentValue": modes[0], "options": options},
        ]}));
        cache
    }

    // Prevents: a sub-agent handed to an agent nobody knows to ask before it
    // leaves its sandbox, or to one not probed yet.
    #[test]
    fn only_an_agent_with_codexs_modes_runs_a_sub_agent() {
        assert!(!runs(None));
        assert!(!runs(Some(&AgentCache::new("f"))));
        let codex = ["agent", "read-only", "workspace-write", "agent-full-access"];
        assert!(runs(Some(&cache("mode", &codex))));
        assert!(runs(Some(&cache("approvals", &codex))));
        for modes in [
            &["default", "auto"][..],
            &["read-only", "workspace-write"],
            &["read-only", "agent"],
            // It could not start one.
            &["workspace-write", "agent"],
        ] {
            assert!(!runs(Some(&cache("mode", modes))), "{modes:?}");
        }
    }
}
