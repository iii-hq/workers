//! The live side chat of the Chat: a person and an agent talk, and this
//! worker runs the loop. The app has the microphone, the speaker and the
//! screen; the conversation is a side chat of the harness.
//!
//! - [`machine`] decides, with no clock and no iii of its own.
//! - [`driver`] runs one machine a call: it listens, sends, reads aloud.
//! - [`sentences`] cuts a growing reply into what can be said.
//!
//! An approval is never given here: it leaves in the event, the person
//! answers it by touch, and while one waits nothing said reaches the agent.

pub mod driver;
pub mod machine;
pub mod sentences;
pub mod tap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use sentences::CodeRef;

/// Who has the floor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CallState {
    /// Nobody: say something.
    #[default]
    Listening,
    /// The person speaks, or their last sentence is being written.
    Hearing,
    /// The agent has the message and has said nothing yet.
    Thinking,
    /// A function runs and nothing is being said.
    Tool,
    /// Sentences are queued or playing.
    Speaking,
    /// Something waits for a tap.
    NeedsApproval,
    /// The last event.
    Ended,
}

/// Why a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EndReason {
    /// `voice::call::stop`, or somebody switched voice chat off.
    Stopped,
    /// Nobody spoke and the agent had nothing to do. A waiting approval
    /// counts as silence.
    Silence,
    /// No audio came, not even an empty chunk.
    AppGone,
    /// The longest a call may take.
    TimeLimit,
    /// Another call started on the same side chat.
    Replaced,
    /// The side chat is gone.
    ChatGone,
    /// The worker is stopping.
    Shutdown,
    /// Something broke in the worker. The talk so far is kept.
    Failed,
}

/// What the person says.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Words {
    pub text: String,
    /// `false` replaces the words in progress; `true` is what was heard.
    #[serde(rename = "final")]
    pub is_final: bool,
    /// The message of the side chat it became. Absent when it was not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// With `final` and no `entry_id`: why the agent did not get these words.
    /// Nobody sends them later but the person, by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_sent: Option<NotSent>,
    /// With `not_sent`, when an earlier event gave these words an `entry_id`:
    /// that one. The agent had not read the message, and it is not in the side
    /// chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes_back: Option<String>,
}

/// Why words of the person were not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NotSent {
    /// They were said while something waited for a tap, also when the tap came
    /// before they were written.
    WaitedForTap,
    /// The call ended before they were written, or before their turn to be
    /// sent came.
    CallEnded,
}

/// A sentence of the agent, for the end of the speaker's queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SaidSentence {
    /// Rises over the whole call.
    pub index: u64,
    /// The message of the side chat it belongs to. For the call's own sentence,
    /// that something needs a tap, the message before it.
    pub entry_id: String,
    /// Exactly what the sound says.
    pub text: String,
    /// The places in the code it names, which the voice skips.
    #[serde(default)]
    pub refs: Vec<CodeRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Only in the caller's own function, never in `voice::on-call`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

/// A function the agent runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolUse {
    pub function_id: String,
    pub function_call_id: String,
    /// `false` once it ended.
    pub running: bool,
}

/// Something of the agent waits for the person, who answers it by touch: an
/// item of `harness::needs-you::list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Approval {
    pub item_id: String,
    /// `approval`, `permission`, `question`, ... as the harness names it.
    pub kind: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub risk: String,
    /// The session that asks: the side chat or a sub-agent of it.
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_call_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    You,
    Agent,
    Tool,
}

/// One turn of what was said and done in a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallTurn {
    pub who: Who,
    /// Seconds since the call started.
    pub at_secs: f64,
    pub duration_secs: f64,
    /// The words of the person, what was heard of the agent, or the function.
    pub text: String,
    /// Its message in the side chat. Absent for words that were not sent, and
    /// for the call's own sentence, that something needs a tap. Words of the
    /// person with neither this nor `not_sent` may have arrived or not: their
    /// send failed, or was not answered in time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// Why the agent did not get these words of the person, as in `words`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_sent: Option<NotSent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_call_id: Option<String>,
    /// The agent was cut off here: `text` ends where the person stopped
    /// hearing it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// What the speaker is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
pub struct Playing {
    /// `index` of the sentence that plays.
    pub sentence: u64,
    /// How far into it, in milliseconds. A fraction is fine.
    #[serde(deserialize_with = "whole")]
    #[schemars(with = "f64")]
    pub ms: u64,
}

/// A clock seldom counts whole milliseconds, and the sound that comes with it
/// must not be lost over that.
fn whole<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    // Before the start is the start.
    f64::deserialize(deserializer).map(|ms| ms.round() as u64)
}

/// `voice::on-call`: one step of a call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallEvent {
    pub call_id: String,
    /// The side chat.
    pub session_id: String,
    /// Rises by one an event; deliveries may arrive out of order.
    pub seq: u64,
    pub state: CallState,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Words>,
    /// The person talks over the agent: pause the speaker, keep its queue.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupts: bool,
    /// It was a noise: the speaker goes on from where it paused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume: bool,
    /// Empty the speaker's queue: the rest of it will not be said.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discard: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence: Option<SaidSentence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolUse>,
    /// What waits for the person. Nothing said answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// How many others wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_approvals: Option<usize>,
    /// Something failed and the call goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The same as an object, when there is something the person can do about
    /// it: a service that failed, a model that is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<crate::problem::Problem>,
    /// With `error`: the message of the agent that could not be read aloud, as
    /// in `sentence`. The rest of it is not read either. Without it the error
    /// is about something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// With `ended`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<EndReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    /// With `ended`: what was said and done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<Vec<CallTurn>>,
    /// With `ended`: `turns` has every message that was sent, so words that are
    /// not there did not reach the agent. It is `true` also when the last words
    /// were said and never written: they are not in `turns`, and were not sent.
    /// Whether a message arrived is in its turn. `false` when the call broke: a
    /// message may be missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
}

impl CallEvent {
    /// The event for everybody who observes `voice::on-call`: no sound.
    pub fn without_sound(mut self) -> Self {
        if let Some(sentence) = &mut self.sentence {
            sentence.audio_base64 = None;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaker_may_count_in_fractions() {
        for (ms, whole) in [("1200.5", 1_201), ("1200", 1_200), ("-3.2", 0)] {
            let playing: Playing =
                serde_json::from_str(&format!("{{\"sentence\":2,\"ms\":{ms}}}")).unwrap();
            assert_eq!((playing.sentence, playing.ms), (2, whole));
        }
    }
}
