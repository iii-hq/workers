//! Who began a recording: a person at one of the worker's screens, or the agent
//! of a conversation, as `crate::caller` knows them.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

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
    /// be known after the worker started again too, and with it which earlier ones
    /// are theirs. Nobody waits for it.
    pub(super) fn learn_starter(
        self: &Arc<Self>,
        info: &RecordingInfo,
        by: &Starter,
    ) -> JoinHandle<()> {
        let (sessions, info, by) = (self.clone(), info.clone(), by.clone());
        tokio::spawn(async move {
            let mut infos = [info];
            sessions.name_starters(&mut infos).await;
            let [info] = infos;
            sessions.recordings.began_by(&info);
            let is_theirs = |starter: &Starter| sessions.is_same_starter(starter, &by);
            sessions.recordings.replaces(&info, is_theirs);
        })
    }

    /// The conversations of these recordings by their names of now, or by the
    /// last ones that were known.
    pub async fn name_starters(&self, infos: &mut [RecordingInfo]) {
        // A late stop may still have a copy of the result from before the tab closed.
        let forget_private = |info: &mut RecordingInfo| {
            if info.incognito && self.tab(&info.session_id).is_none() {
                info.started_by = None;
            }
        };
        infos.iter_mut().for_each(forget_private);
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
        infos.iter_mut().for_each(forget_private);
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::watch;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::Emitter;
    use crate::recorder::library::tests::recording;

    /// A registry that no engine and no browser is there for, and no folder.
    fn registry() -> Arc<Sessions> {
        let name = format!("iii-browser-test-starter-{}", uuid::Uuid::new_v4());
        let cfg = WorkerConfig {
            data_dir: std::env::temp_dir().join(name).display().to_string(),
            ..WorkerConfig::default()
        };
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"));
        let emitter = Arc::new(Emitter::for_iii(iii.clone()));
        Sessions::new(cfg.into_shared(), emitter, iii)
    }

    fn agent(conversation: &str) -> Starter {
        Starter::Agent(Some(conversation.to_string()))
    }

    /// A recording of the tab `b1` that is over.
    fn records(sessions: &Sessions, id: &str, by: &Starter) -> RecordingInfo {
        let info = recording(id, 1_000, 1);
        let (_, outcome) = watch::channel(Some(Ok(info.clone())));
        sessions.recordings.follow(&info, by, outcome);
        info
    }

    /// What each stop of that tab has, until one has nothing.
    async fn stops(sessions: &Sessions, by: &Starter) -> Vec<String> {
        let mut had = Vec::new();
        while let Some(stopped) = sessions.stop_recording("b1", by).await {
            had.push(stopped.expect("a whole video").recording_id);
        }
        had
    }

    // Prevents: an old film for an agent that asks for the last one, as another of
    // its conversation began that.
    #[tokio::test]
    async fn a_recording_takes_the_place_of_one_that_a_sub_agent_began() {
        for (first, second) in [("s_1_a", "s_1"), ("s_1", "s_1_a")] {
            let sessions = registry();
            let shown = Conversation {
                id: "s_1".to_string(),
                name: None,
            };
            sessions.names().is_seen_as("s_1_a", shown);
            let began =
                [("first", first), ("others", "s_2"), ("second", second)].map(|(id, by)| {
                    let info = records(&sessions, id, &agent(by));
                    sessions.recordings.told(id, false);
                    (info, agent(by))
                });
            // The first one's name may be there late, and the second is no older one.
            for (info, by) in &began {
                sessions.learn_starter(info, by).await.unwrap();
            }
            assert_eq!(stops(&sessions, &agent("s_1")).await, ["second"]);
            assert_eq!(stops(&sessions, &agent("s_2")).await, ["others"]);
        }
    }

    // Prevents: a stop that gives an older recording than the one that just closed
    // with its tab.
    #[tokio::test]
    async fn a_person_has_what_ended_last_and_an_agent_its_own() {
        let (person, agent) = (Starter::Person, agent("s_1"));
        // Who began each, and whether somebody else stopped it.
        let (mine, closed) = ((&person, true), (&person, false));
        let (its, its_closed) = ((&agent, true), (&agent, false));
        for (owed, asks, had) in [
            (vec![mine, its_closed], &person, vec!["1", "0"]),
            (vec![closed], &person, vec!["0"]),
            (vec![its_closed, mine], &person, vec!["1", "0"]),
            (vec![its, closed], &person, vec!["1"]),
            (vec![its, closed], &agent, vec!["0", "1"]),
        ] {
            let sessions = registry();
            for (id, (by, is_told)) in owed.into_iter().enumerate() {
                records(&sessions, &id.to_string(), by);
                if is_told {
                    sessions.recordings.told(&id.to_string(), false);
                }
            }
            assert_eq!(stops(&sessions, asks).await, had);
        }
    }
}
