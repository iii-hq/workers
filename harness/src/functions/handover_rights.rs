//! What an agent may do without asking once a chat was handed over to it.
//!
//! One thing decides: the chat's permission mode in the approval gate, which
//! the person sees and can change. A handover never leaves the chat freer than
//! it was, unless the person says so:
//!
//! - An old agent that asked for more than the mode says takes the chat to
//!   Manual with it ([`Rights::set_manual`]).
//! - iii's own agent asks about more on Manual and on Auto than another one that
//!   follows the mode, and a new agent that does not follow it may ask less than
//!   the chat did. On Auto or Full the old agent's settings may be unknown.
//!   The gate confirms these moves ([`Rights::question`]).
//!
//! The old agent can also say at release that it asked for more. One that
//! follows the mode and has no options says it only there, so nothing is asked
//! before. The gate is read again right before the chat moves. What nobody can
//! say counts as unknown, never as a no.

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::harnesses::{HarnessEntry, III, OPTIONS_SUFFIXES, registered};
use super::switch::is_gone;
use super::switch_iii::GATE_ENTRY;
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::standing_approvals::{GATE_RECORDS, GET_SETTINGS_FN};

#[path = "move_confirmation.rs"]
mod confirmation;
pub(super) use confirmation::{GATE_STOPPED, Timing};

/// The one way of writing the mode that counts as chosen.
const SET_MODE_FN: &str = "approval::set-mode";
/// `<ns>::harness::options::get`.
const OPTIONS_GET_SUFFIX: &str = OPTIONS_SUFFIXES[0];
/// The old agent's worker is asked under the chat's lock.
const OPTIONS_TIMEOUT_MS: u64 = 5_000;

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

/// Whether the old agent asked for more than the chat's mode says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    More,
    NoMore,
    /// Its worker says it when it lets the chat go ([`Rights::released`]).
    AtRelease,
    Unknown,
}

/// What the person has to say yes to before the chat moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NeedsYes {
    /// The question_id for approval::confirm-move.
    pub id: String,
    /// What the person says yes to.
    pub sentence: String,
    /// The chat's mode when asked.
    #[serde(default)]
    pub mode: String,
    /// Add this to the current time in milliseconds for until.
    #[serde(default)]
    pub valid_for_ms: i64,
}

/// How much a chat asks before and after a handover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rights {
    session_id: String,
    from: String,
    from_name: String,
    to: String,
    to_name: String,
    /// The new agent asks as the chat's mode says.
    follows: bool,
    mode: Mode,
    asks: Asks,
    valid_for_ms: i64,
}

impl Rights {
    /// Changes nothing. `Err`: the gate is there and did not say the mode.
    pub(super) async fn read(
        deps: &Deps,
        session_id: &str,
        (from, from_name): (&str, &str),
        from_follows: bool,
        to: &HarnessEntry,
        snapshot: &FunctionsSnapshot,
        timing: Timing<'_>,
    ) -> Result<Self, String> {
        let mode = read_mode(deps, session_id).await?;
        let options_get = format!("{from}{OPTIONS_GET_SUFFIX}");
        let asks = if from == III {
            // The gate holds its calls, by the chat's mode.
            Asks::NoMore
        } else if mode != Mode::Manual && registered(snapshot, &options_get) {
            read_asks(deps, session_id, options_get, mode).await
        } else if from_follows && matches!(mode, Mode::Auto | Mode::Full) {
            Asks::AtRelease
        } else {
            Asks::Unknown
        };
        Ok(Self {
            session_id: session_id.into(),
            from: from.into(),
            from_name: from_name.into(),
            to: to.id.clone(),
            to_name: to.name.clone(),
            follows: to.follows_chat_mode,
            mode,
            asks,
            valid_for_ms: timing.valid_for_ms(),
        })
    }

    /// What the old agent's worker said when it let the chat go; `None` also when
    /// nobody was there to say it. A no counts only where the answer was waited
    /// for: it does not take back what the person has read by then, that the chat
    /// goes to Manual, and an older worker says nothing.
    pub(super) fn released(&mut self, asks: Option<bool>) {
        self.asks = match (self.asks, asks) {
            (_, Some(true)) => Asks::More,
            (Asks::AtRelease, Some(false)) => Asks::NoMore,
            (Asks::AtRelease, None) => Asks::Unknown,
            (known, _) => known,
        };
    }

    /// The harness the chat goes to.
    pub(super) fn to(&self) -> &str {
        &self.to
    }

    /// Whether the chat has to be set to Manual before it moves. Also one that
    /// is on Manual by default: from now on that is chosen.
    pub(super) fn sets_manual(&self) -> bool {
        self.asks == Asks::More && self.mode != Mode::NoGate
    }

    /// Without a gate the sentence is information for the transcript.
    pub(super) fn information(&self) -> Option<String> {
        if self.mode == Mode::NoGate {
            self.sentence()
        } else {
            None
        }
    }

    /// The sentence that says so; none when the chat is on Manual already.
    pub(super) fn change(&self) -> Option<String> {
        let mode = match self.mode {
            Mode::Auto => "Auto",
            Mode::Full => "Full",
            _ => return None,
        };
        self.sets_manual().then(|| {
            format!(
                "This chat goes to Manual, because {} asked for more than {mode}.",
                self.from_name
            )
        })
    }

    /// Why the chat may ask less with the new agent.
    fn loose(&self) -> Option<String> {
        let (from, to) = (&self.from_name, &self.to_name);
        let why = match (self.mode, self.asks) {
            (Mode::GateStopped, _) => return None,
            (Mode::NoGate, Asks::NoMore | Asks::AtRelease) => return None,
            (Mode::NoGate, Asks::More) => format!(
                "{from} asked you first in this chat, and without an approval gate nothing holds {to} to that"
            ),
            (Mode::NoGate, Asks::Unknown) => format!(
                "Nobody can say how much {from} asked you in this chat, and without an approval gate nothing holds {to} to it"
            ),
            (Mode::Full, Asks::Unknown) if self.follows => {
                return Some(format!(
                    "Nobody can say whether {from} asked for more than this chat's Full. {to} follows the chat's mode, and Full lets it act without asking."
                ));
            }
            (Mode::Auto, Asks::Unknown) if self.follows => {
                return Some(format!(
                    "Nobody can say whether {from} asked for more than this chat's Auto. {to} follows the chat's mode, and on Auto it may act without asking."
                ));
            }
            // The gate holds every call of iii's own agent. Another one has tools of its
            // own, and says itself which of them ask.
            (Mode::Manual | Mode::Auto, _) if self.follows && self.from == III => {
                let mode = if self.mode == Mode::Manual {
                    "Manual"
                } else {
                    "Auto"
                };
                return Some(format!(
                    "{to} asks you on {mode} too, but not about everything {from} asks about."
                ));
            }
            _ if self.follows => return None,
            (Mode::Full, Asks::NoMore | Asks::AtRelease) => return None,
            (Mode::Full, Asks::Unknown) => format!(
                "Nobody can say whether {from} asked for more than this chat's Full, and {to} doesn't follow the chat's mode"
            ),
            (Mode::Auto, Asks::NoMore | Asks::AtRelease | Asks::Unknown) => {
                format!("{to} doesn't follow this chat's Auto")
            }
            // The one it goes to, too.
            (Mode::Manual, _) | (Mode::Auto | Mode::Full, Asks::More) => {
                format!("{to} doesn't follow this chat's Manual")
            }
        };
        Some(format!(
            "{why}: what it does without asking is up to its own settings."
        ))
    }

    /// What the handover changes about what is asked, for the person to read;
    /// none when it changes nothing.
    pub(super) fn sentence(&self) -> Option<String> {
        match (self.change(), self.loose()) {
            (Some(change), Some(loose)) => Some(format!("{change} {loose}")),
            (change, loose) => change.or(loose),
        }
    }

    /// The question the person has to answer before the chat moves.
    pub(super) fn question(&self) -> Option<NeedsYes> {
        let name = match self.mode {
            Mode::Manual => "manual",
            Mode::Auto => "auto",
            Mode::Full => "full",
            Mode::NoGate | Mode::GateStopped => return None,
        };
        self.loose()?;
        let sentence = self.sentence()?;
        let mode = format!("{:?}", self.mode);
        let asked = [&self.session_id, &self.from, &self.to, &mode, &sentence];
        let text = asked.map(String::as_str).join("\n");
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        Some(NeedsYes {
            id: format!("yes_{}", &digest[..16]),
            sentence,
            mode: name.into(),
            valid_for_ms: self.valid_for_ms,
        })
    }

    /// A release or a change of mode can raise a different question.
    pub(super) fn unanswered(&self, taken: Option<&NeedsYes>) -> Option<NeedsYes> {
        self.question().filter(|question| taken != Some(question))
    }

    /// The question `id` was asked after a release, which said that the old agent
    /// asked for more, or nothing. The next one may say less, as the agent's session
    /// is gone by then: without this, the question before a release and the one
    /// after it would take turns for ever.
    fn recall(&mut self, id: Option<&str>) {
        if self.from == III || id.is_none() {
            return;
        }
        let asks = |rights: &Self| rights.question().is_some_and(|q| Some(q.id.as_str()) == id);
        if asks(self) {
            return;
        }
        let waited = self.asks == Asks::AtRelease;
        for said in [Asks::More, Asks::Unknown] {
            let told = Self {
                asks: said,
                ..self.clone()
            };
            if (said == Asks::More || waited) && asks(&told) {
                self.asks = said;
                return;
            }
        }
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

    /// Set the chat to Manual, as the person would.
    pub(super) async fn set_manual(&mut self, deps: &Deps) -> Result<(), String> {
        let payload = json!({ "session_id": self.session_id, "mode": "manual" });
        let timeout = deps.cfg().await.session_timeout_ms;
        let answer = call(deps, SET_MODE_FN, payload, timeout).await?;
        if answer["settings"]["mode"] != "manual" {
            return Err(format!("{SET_MODE_FN} did not answer with that mode"));
        }
        self.mode = Mode::Manual;
        Ok(())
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
    if deps.functions().await.gate_seen || deps.hooks.approval_gate_bound() {
        return true;
    }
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

/// What the old agent's worker says of the chat's options, which changes
/// nothing there. An agent is known to ask for no more when its every request is
/// allowed without a card, and on Auto also when the chat's mode is what decides
/// about them (`chat`). `edits` still asks before a command.
async fn read_asks(deps: &Deps, session_id: &str, options_get: String, mode: Mode) -> Asks {
    let payload = json!({ "session_id": session_id });
    let view = match call(deps, &options_get, payload, OPTIONS_TIMEOUT_MS).await {
        Ok(view) => view,
        Err(error) => {
            tracing::debug!(session_id, %error, "whether the old agent asked for more is not known");
            return Asks::Unknown;
        }
    };
    let level = &view["auto_allow_level"];
    let as_the_mode_says = *level == "chat" && (mode == Mode::Auto || view["auto_allow"] == true);
    let allows_all = *level == true && view["auto_allow"] == true;
    let asks = view["asks_more"]
        .as_bool()
        .or_else(|| view["asks"].as_bool());
    match asks {
        Some(true) => Asks::More,
        // A full-access pick shows cards for requests but asks for no more.
        Some(false) if view["asks"] == true || as_the_mode_says || allows_all => Asks::NoMore,
        _ => Asks::Unknown,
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
#[path = "handover_rights_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "handover_rights_iii_tests.rs"]
mod iii_tests;

#[cfg(test)]
#[path = "handover_pairs_tests.rs"]
mod pairs;

#[cfg(test)]
#[path = "move_confirmation_tests.rs"]
mod confirmation_tests;
