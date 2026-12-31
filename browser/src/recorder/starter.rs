//! Who began a recording: a person at one of the worker's screens, or the agent
//! of a conversation, as `crate::caller` knows them.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::caller::{Caller, Conversation};
use crate::holder::Who;
use crate::recorder::library::RecordingInfo;
use crate::session::Sessions;

/// Who began a recording, or stops one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Starter {
    Person,
    /// None: of a conversation that nothing names.
    Agent(Who),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StarterKind {
    Person,
    Agent,
}

/// Who began a recording, for the person who reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartedBy {
    pub kind: StarterKind,
    /// The agent's. Not there for a person, or when nothing names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
}

impl Sessions {
    /// Who calls `browser::recording::start` or `stop` for a tab.
    pub fn starter(&self, caller: &Caller, tab: &str) -> Starter {
        match caller.person {
            true => Starter::Person,
            false => Starter::Agent(self.agent_of(caller, tab)),
        }
    }

    /// A sub-agent is one with the conversation that it is part of.
    pub(super) fn is_same_starter(&self, one: &Starter, other: &Starter) -> bool {
        let shown = |id: &str| self.names().of(id).id;
        match (one, other) {
            (Starter::Agent(Some(one)), Starter::Agent(Some(other))) => shown(one) == shown(other),
            _ => one == other,
        }
    }

    pub(super) fn shown_starter(&self, by: &Starter) -> StartedBy {
        match by {
            Starter::Person => StartedBy {
                kind: StarterKind::Person,
                conversation: None,
            },
            Starter::Agent(who) => StartedBy {
                kind: StarterKind::Agent,
                conversation: who.as_deref().map(|id| self.names().of(id)),
            },
        }
    }

    /// Find out the name of the conversation that began a recording, which has to
    /// be known after the worker started again too. Nobody waits for it.
    pub(super) fn learn_starter(self: &Arc<Self>, info: &RecordingInfo) {
        let (sessions, info) = (self.clone(), info.clone());
        tokio::spawn(async move {
            let mut infos = [info];
            sessions.name_starters(&mut infos).await;
            let [info] = infos;
            sessions.recordings.began_by(&info);
        });
    }

    /// The conversations of these recordings by their names of now, or by the
    /// last ones that were known.
    pub async fn name_starters(&self, infos: &mut [RecordingInfo]) {
        let mut named: Vec<&mut Conversation> = infos
            .iter_mut()
            .filter_map(|info| info.started_by.as_mut()?.conversation.as_mut())
            .collect();
        if named.is_empty() {
            return;
        }
        let ids = named.iter().map(|one| one.id.clone()).collect();
        self.names().look_up(&self.iii, ids).await;
        for one in &mut named {
            let now = self.names().of(&one.id);
            // The one that a sub-agent is part of may have no name.
            if now.name.is_some() || now.id != one.id {
                **one = now;
            }
        }
    }
}
