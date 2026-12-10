//! Everything the main loop reacts to, funnelled through one channel.

use serde_json::Value;

use crate::images::PastedImage;
use crate::model::{
    AgentInfo, Approval, Entry, SessionMeta, SkillInfo, StatusReport, TailPage, TreeNode,
};
use crate::traces::{SpanNode, TraceSummary};

/// Which observer delivered a live event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    ModelCatalogChanged,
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

/// The outcome of one numbered `approval::set-mode` write.
#[derive(Debug)]
pub struct ModeWrite {
    /// From one counter for every write: only the latest write of a
    /// session may set the mode the status line shows.
    pub seq: u64,
    /// The mode now in force.
    pub result: Outcome<String>,
}

/// The answer to a call the app started in the background.
#[derive(Debug)]
pub enum Reply {
    /// A `session::list` read, issued when the status epoch was `epoch`.
    Browser(crate::app::browse::Response),
    Draft(crate::app::drafts::Response),
    Sessions {
        epoch: u64,
        result: Outcome<Vec<SessionMeta>>,
    },
    Tail {
        session_id: String,
        older: bool,
        generation: u64,
        result: Outcome<TailPage>,
    },
    Range {
        session_id: String,
        /// The entries asked for: they stop being in flight either way.
        ids: Vec<String>,
        result: Outcome<Vec<Entry>>,
    },
    /// The first phase of a send answered: its `/skill` tokens resolved and
    /// folded into `request`. The app sends it; with `needs_mode`, only once
    /// the conversation's latest chosen mode is confirmed.
    Prepared {
        session_id: String,
        message_id: String,
        text: String,
        request: Value,
        needs_mode: bool,
        result: Outcome<()>,
    },
    /// `harness::send` answered. `text` is what was sent, so a failure can
    /// give it back.
    Sent {
        session_id: String,
        message_id: String,
        text: String,
        result: Outcome<()>,
    },
    /// An explicit `approval::set-mode` write answered.
    ModeSet {
        session_id: String,
        write: ModeWrite,
    },
    /// `harness::edit_queued` answered for the text the composer held.
    QueueEdited {
        session_id: String,
        entry_id: String,
        text: String,
        result: Outcome<()>,
    },
    /// `harness::unqueue` answered.
    Unqueued {
        session_id: String,
        entry_id: String,
        result: Outcome<()>,
    },
    Status {
        session_id: String,
        /// Only the latest request's answer applies.
        generation: u64,
        result: Outcome<StatusReport>,
    },
    Catalog {
        ticket: u64,
        result: Outcome<crate::app::connect::Catalog>,
        logins: Vec<String>,
    },
    Connected {
        ticket: u64,
        provider: String,
        result: Outcome<crate::app::connect::Catalog>,
    },
    Agents(Outcome<Vec<AgentInfo>>),
    Skills(Outcome<Vec<SkillInfo>>),
    Tree {
        root: String,
        result: Outcome<Vec<TreeNode>>,
    },
    Files {
        generation: u64,
        query: String,
        result: Outcome<Vec<String>>,
    },
    /// An `approval::list-pending` snapshot; only the latest generation
    /// applies.
    Approvals {
        generation: u64,
        result: Outcome<Vec<Approval>>,
    },
    /// An approval decision answered; `Ok` carries the notice to show.
    Decided {
        session_id: String,
        function_call_id: String,
        result: Outcome<String>,
    },
    Traces {
        generation: u64,
        result: Outcome<Vec<TraceSummary>>,
    },
    TraceTree {
        trace_id: String,
        generation: u64,
        result: Outcome<Vec<SpanNode>>,
    },
    /// Approval-gate discovery; only the latest request's answer applies.
    Functions {
        generation: u64,
        result: Outcome<Vec<String>>,
    },
    /// How many observers the current session owns.
    Observers {
        session_id: String,
        result: Outcome<usize>,
    },
    /// The session's approval-gate permission mode.
    Settings {
        session_id: String,
        /// Applies only if no later read or confirmed write superseded it.
        generation: u64,
        result: Outcome<String>,
    },
    /// Pasted images read and prepared off the UI thread, in paste order,
    /// and the notice for what could not be attached.
    Images {
        /// The field generation the paste started in: its placeholders go
        /// only into that field.
        generation: u64,
        images: Vec<PastedImage>,
        problem: Option<String>,
    },
    /// `session::fork` answered with the new session's id.
    Forked {
        navigation: u64,
        result: Outcome<String>,
    },
    /// A one-off action finished; `Ok` carries the notice to show.
    Done(Outcome<String>),
}

#[derive(Debug)]
pub enum AppEvent {
    Input(crossterm::event::Event),
    KittyGraphics,
    Tick,
    Engine(Topic, Value),
    Reply(Reply),
    /// The terminal could not be read: the main loop ends with this error.
    InputError(String),
}
