//! What an agent may do without asking once a chat of iii's own was handed
//! over to it.
//!
//! In iii the approval gate asks by the chat's permission mode, which the
//! person sees and can change. The new agent goes by its own settings, so it
//! may ask less than the chat did. Then the person has to say yes first
//! ([`Rights::question`]).
//!
//! The mode is read before anything changes, and once more right before that.
//! What nobody can say counts as unknown, never as a no.

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::harnesses::{HarnessEntry, III};
use super::switch::is_gone;
use super::switch_iii::GATE_ENTRY;
use crate::deps::Deps;
use crate::standing_approvals::{GATE_RECORDS, GET_SETTINGS_FN};

/// The chat's permission mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Manual,
    Auto,
    Full,
    /// The engine has no approval gate: there is no mode to follow.
    NoGate,
    /// It has one that is not running, and only that one knows the mode.
    GateStopped,
}

impl Mode {
    /// How much a chat on it asks, among the modes a gate has.
    fn strictness(self) -> Option<u8> {
        match self {
            Mode::Full => Some(0),
            Mode::Auto => Some(1),
            Mode::Manual => Some(2),
            Mode::NoGate | Mode::GateStopped => None,
        }
    }
}

/// What the person has to say yes to before the chat moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NeedsYes {
    /// The yes is this id, sent as `confirmed`. Another chat, harness,
    /// permission mode or sentence has another one.
    pub id: String,
    /// What the person says yes to.
    pub sentence: String,
}

/// How much a chat of iii's own asks before a handover, and who gets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rights {
    session_id: String,
    to: String,
    to_name: String,
    mode: Mode,
}

impl Rights {
    /// Changes nothing. `Err`: the gate is there and did not say the mode.
    pub(super) async fn read(
        deps: &Deps,
        session_id: &str,
        to: &HarnessEntry,
    ) -> Result<Self, String> {
        Ok(Self {
            session_id: session_id.into(),
            to: to.id.clone(),
            to_name: to.name.clone(),
            mode: read_mode(deps, session_id).await?,
        })
    }

    /// The harness the chat goes to.
    pub(super) fn to(&self) -> &str {
        &self.to
    }

    /// Why the chat may ask less with the new agent, for the person to read;
    /// none when it asked nothing by itself.
    pub(super) fn sentence(&self) -> Option<String> {
        let to = &self.to_name;
        let why = match self.mode {
            Mode::Full | Mode::NoGate => return None,
            Mode::GateStopped => format!(
                "The approval gate isn't running, so nobody can say which permission mode this chat has or hold {to} to it"
            ),
            Mode::Auto => format!("{to} doesn't follow this chat's Auto"),
            Mode::Manual => format!("{to} doesn't follow this chat's Manual"),
        };
        Some(format!(
            "{why}: what it does without asking is up to its own settings."
        ))
    }

    /// The question the person has to answer before the chat moves.
    pub(super) fn question(&self) -> Option<NeedsYes> {
        let sentence = self.sentence()?;
        let mode = format!("{:?}", self.mode);
        let asked = [self.session_id.as_str(), III, &self.to, &mode, &sentence];
        let digest = format!("{:x}", Sha256::digest(asked.join("\n").as_bytes()));
        Some(NeedsYes {
            id: format!("yes_{}", &digest[..16]),
            sentence,
        })
    }

    /// The question, unless the person said `yes` to this very one.
    pub(super) fn unanswered(&self, yes: Option<&str>) -> Option<NeedsYes> {
        self.question()
            .filter(|question| yes != Some(question.id.as_str()))
    }

    /// Read the mode once more, right before the chat moves. True when it is
    /// stricter than the one that was judged, which counts from now on; the
    /// person may set it freer.
    pub(super) async fn is_stricter_now(&mut self, deps: &Deps) -> Result<bool, String> {
        let now = read_mode(deps, &self.session_id).await?;
        let stricter = match (self.mode.strictness(), now.strictness()) {
            _ if self.mode == now => false,
            (Some(judged), Some(now)) => now > judged,
            _ => return Err("the approval gate came or went meanwhile".into()),
        };
        if stricter {
            self.mode = now;
        }
        Ok(stricter)
    }
}

async fn read_mode(deps: &Deps, session_id: &str) -> Result<Mode, String> {
    let payload = json!({ "session_id": session_id });
    let timeout = deps.cfg().await.session_timeout_ms;
    match call(deps, GET_SETTINGS_FN, payload, timeout).await {
        Ok(answer) => match answer["settings"]["mode"].as_str() {
            Some("manual") => Ok(Mode::Manual),
            Some("auto") => Ok(Mode::Auto),
            Some("full") => Ok(Mode::Full),
            _ => Err("the approval gate answered without a mode it is known to have".into()),
        },
        Err(error) if is_gone(&error) => Ok(if is_gate_stopped(deps, session_id).await {
            Mode::GateStopped
        } else {
            Mode::NoGate
        }),
        Err(error) => Err(error),
    }
}

/// Whether a gate that nobody registers left something behind: its record of
/// the chat, or its configuration. What cannot be read counts as there.
async fn is_gate_stopped(deps: &Deps, session_id: &str) -> bool {
    let timeout = deps.cfg().await.session_timeout_ms;
    let record = crate::state::state_get(&deps.iii, GATE_RECORDS, session_id, timeout).await;
    if !matches!(record, Ok(Value::Null)) {
        return true;
    }
    let payload = json!({ "id": GATE_ENTRY, "raw": true });
    match call(deps, "configuration::get", payload, timeout).await {
        Ok(_) => true,
        Err(error) => !crate::configuration::is_not_found(&error),
    }
}

async fn call(
    deps: &Deps,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    let request = CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    };
    let answer = deps.iii.call(request).await;
    answer.map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "handover_rights_iii_tests.rs"]
mod iii_tests;
