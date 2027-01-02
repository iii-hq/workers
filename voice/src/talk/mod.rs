//! A person talks, in real time, about a conversation that another program
//! has: the side chat of a Claude Code conversation.
//!
//! A model that hears and speaks at once does the talking (`router::talk`,
//! GPT-Live). It knows how the conversation began and its last messages. What it cannot answer it
//! hands over, and the side chat's own agent looks it up under the
//! conversation's permissions: the words go to the harness, and its answer
//! comes back to be said.
//!
//! - [`machine`] decides, with no clock and no iii of its own.
//! - [`mouth`] leaves the silence between two speeches out of the sound.
//! - [`driver`] runs one machine a talk, between the app, the link and the
//!   harness.
//! - [`prompt`] is what the model that talks is told.
//! - [`trouble`] is what a person is told when something of it does not work.
//!
//! The person's own chat of a screen (the Dashboard's) is talked in too, in itself and
//! without a side chat: [`Conversation`]. Its agent gets words only once they
//! are whole.
//!
//! Nothing here approves anything: what waits for the person waits for a tap,
//! and what they say meanwhile reaches nobody.

pub mod driver;
pub mod machine;
pub mod mouth;
pub mod prompt;
pub mod trouble;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::call::Approval;
use crate::problem::Problem;

/// A conversation that is talked in itself, and not in a side chat of it: whose
/// it is gives it whole (`cockpit::dashboard::chat::talk`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Conversation {
    /// What `harness::send` takes for a message in it, all but the message: the
    /// conversation, its harness, model and options.
    pub send: serde_json::Map<String, serde_json::Value>,
    /// What the voice knows when the talk begins, 8 KB at most.
    pub brief: String,
    /// What `brief` tells, as the person is asked about it: "what the Dashboard
    /// shows".
    pub about: String,
    /// What the person calls it: "the Dashboard".
    pub name: String,
    /// Who does what is asked for there: "Claude Code".
    pub harness_name: String,
    /// It changes things without asking the person first.
    #[serde(default)]
    pub acts_alone: bool,
}

/// What goes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TalkState {
    /// The link opens, or opens again: nothing said is heard yet.
    #[default]
    Connecting,
    /// Say something.
    Listening,
    /// The side chat looks something up, or does it. The person can go on
    /// talking.
    LookingUp,
    Speaking,
    /// Something waits for a tap. What is said meanwhile reaches nobody.
    NeedsTap,
    /// The last one: the link is closed and nothing is charged.
    Ended,
}

/// Why a talk ended. After `idle` and `time-limit` a new talk with
/// `continues` goes on from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TalkOver {
    /// `voice::talk::stop`, or somebody switched voice chat off.
    Stopped,
    /// Nobody spoke and nothing was looked up.
    Idle,
    TimeLimit,
    /// No sound came, not even an empty chunk.
    AppGone,
    /// The service closed it, or the connection was lost, and another did not
    /// open.
    Lost,
    /// The service's safety filter ended it.
    Refused,
    /// Another talk started on this engine, in this side chat or another:
    /// only one is paid for at a time.
    Replaced,
    /// The side chat is gone.
    ChatGone,
    /// The worker is stopping.
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Speaker {
    Person,
    Voice,
}

/// Words of one of the two, as they are said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    pub who: Speaker,
    /// The same id comes again with all the words so far.
    pub id: String,
    pub text: String,
    /// They reached nobody: something waited for a tap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_delivered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LookUpStep {
    /// The words went to the side chat's agent.
    Started,
    /// The person went on talking: what it began is undone, and nothing it
    /// would have done was. The whole phrase goes again.
    TakenBack,
    Answered,
    Failed,
}

/// Something the side chat's agent looks up or does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LookUp {
    pub step: LookUpStep,
    /// Its message in the side chat. The turn it starts is there too.
    pub entry_id: String,
    /// The `id`s of the words it has.
    pub words: Vec<String>,
}

/// What the talk costs so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bill {
    /// Seconds the link was open, by the service's count when it told one. With
    /// those of the talk it goes on from.
    pub seconds: f64,
    /// Of those seconds, in US dollars. What is looked up is billed apart.
    /// Absent: the provider does not say its price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// The service said that nothing more comes.
    #[serde(default)]
    pub settled: bool,
}

/// One step of a talk, for the app that has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TalkEvent {
    pub talk_id: String,
    /// The side chat.
    pub session_id: String,
    /// Rises by one an event; deliveries may arrive out of order.
    pub seq: u64,
    pub state: TalkState,
    pub timestamp_ms: i64,
    /// The voice, for the end of the speaker's queue: mono 16-bit
    /// little-endian PCM at the talk's `sample_rate`. It may come faster than
    /// it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_up: Option<LookUp>,
    /// What waits for the person's tap. Nothing said answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// How many others wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_approvals: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bill: Option<Bill>,
    /// The talk ends in this many seconds. `more` in a push gives it as long
    /// again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_in_secs: Option<u32>,
    /// Something failed. With `ended`, it is why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// With `ended`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<TalkOver>,
}
