//! Everything the main loop reacts to, funnelled through one channel.

use serde_json::Value;

use crate::model::{
    AgentInfo, Approval, Entry, ModelInfo, ProviderInfo, SessionMeta, SkillInfo, StatusReport,
    TailPage, TreeNode,
};
use crate::traces::{SpanNode, TraceSummary};

/// Which observer delivered a live event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    SessionCreated,
    SessionMeta,
    SessionStatus,
    SessionDeleted,
    MessageAdded,
    MessageUpdated,
    MessageQueued,
    ObserversChanged,
    ApprovalCreated,
    ApprovalResolved,
}

/// Errors travel as display strings: the app only ever shows them.
pub type Outcome<T> = Result<T, String>;

/// The answer to a call the app started in the background.
#[derive(Debug)]
pub enum Reply {
    Sessions(Outcome<Vec<SessionMeta>>),
    Tail {
        session_id: String,
        older: bool,
        result: Outcome<TailPage>,
    },
    Range {
        session_id: String,
        result: Outcome<Vec<Entry>>,
    },
    Sent {
        session_id: String,
        result: Outcome<()>,
    },
    Status {
        session_id: String,
        result: Outcome<StatusReport>,
    },
    Models(Outcome<Vec<ModelInfo>>),
    Providers(Outcome<Vec<ProviderInfo>>),
    Agents(Outcome<Vec<AgentInfo>>),
    Skills(Outcome<Vec<SkillInfo>>),
    Tree {
        root: String,
        result: Outcome<Vec<TreeNode>>,
    },
    Files {
        query: String,
        result: Outcome<Vec<String>>,
    },
    Approvals(Outcome<Vec<Approval>>),
    Traces {
        generation: u64,
        result: Outcome<Vec<TraceSummary>>,
    },
    TraceTree {
        trace_id: String,
        result: Outcome<Vec<SpanNode>>,
    },
    Functions(Outcome<Vec<String>>),
    /// How many observers the current session owns.
    Observers {
        session_id: String,
        result: Outcome<usize>,
    },
    /// The session's approval-gate permission mode.
    Settings {
        session_id: String,
        result: Outcome<String>,
    },
    /// `session::fork` answered with the new session's id.
    Forked(Outcome<String>),
    /// A one-off action finished; `Ok` carries the notice to show.
    Done(Outcome<String>),
}

#[derive(Debug)]
pub enum AppEvent {
    Input(crossterm::event::Event),
    Tick,
    Engine(Topic, Value),
    Reply(Reply),
    /// The terminal could not be read: the main loop ends with this error.
    InputError(String),
}
