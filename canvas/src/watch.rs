//! Looks after the rounds that wait for an agent. An event is delivered once
//! at most: this makes sure that no note a person sent is lost, and that none
//! costs a turn more than it has to.

use std::collections::HashMap;
use std::sync::Arc;

use crate::agent::Seen;
use crate::error::{Res, codes};
use crate::folder::Canvas;
use crate::folder::notes::Reminder;
use crate::folder::watched::{Heard, Open, Talk, Trouble};
use crate::worker::Worker;

/// A conversation between two turns looks idle for a moment: it is so once it
/// was for this long.
const STEADY: i64 = 1_500;
/// How long an agent has to read what it was told, once it is idle.
const PATIENCE: i64 = 20_000;
/// Notes that waited for a round to end are told of after this long, when
/// nobody can tell whether the turn it was drawn in ended.
const MINUTE: i64 = 60_000;
/// What didn't work is tried again after this long.
const AGAIN: i64 = 30_000;
/// Looks between two at a canvas where nothing is about to happen.
const SELDOM: u32 = 15;

/// What to do about a canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    /// The conversation that draws hears the notes too: nobody else does.
    TakeUp(String),
    /// The turn is over, and so is what was drawn in it.
    End(u32),
    /// The turn is over, and the notes that came meanwhile weren't read.
    Tell(u32),
    /// It was told, and read nothing.
    Remind(u32),
}

fn decide(open: &Open, heard: Heard, now: i64) -> Vec<Act> {
    let mut acts = Vec::new();
    if let Some(stranger) = &open.stranger
        && (open.agent.is_none() || heard.agent == Talk::Gone)
    {
        acts.push(Act::TakeUp(stranger.clone()));
    }
    if let Some(drawing) = &open.drawing
        && !drawing.announced
        && heard.drawer.is_over()
    {
        acts.push(Act::End(drawing.round));
        return acts;
    }
    if let Some(unread) = &open.unread {
        // One that was announced and never ended is in nobody's way.
        let drawing = open.drawing.as_ref();
        let free = drawing.is_none_or(|drawing| drawing.announced && heard.drawer.is_over());
        match (unread.told_at, heard.agent) {
            (None, Talk::Idle) if free => acts.push(Act::Tell(unread.round)),
            (None, Talk::Unknown) if drawing.is_none() && now - unread.since >= MINUTE => {
                acts.push(Act::Tell(unread.round));
            }
            (Some(at), Talk::Idle) if !unread.reminded && now - at >= PATIENCE => {
                acts.push(Act::Remind(unread.round));
            }
            _ => {}
        }
    }
    acts
}

/// Whether something may be about to happen there.
fn is_eager(open: &Open) -> bool {
    let ends = open
        .drawing
        .as_ref()
        .is_some_and(|drawing| !drawing.announced);
    let waits = open.unread.as_ref();
    ends || waits.is_some_and(|unread| !unread.reminded) || open.stranger.is_some()
}

/// A conversation, as it was at the last look.
struct Known {
    talk: Talk,
    since: i64,
    title: Option<String>,
}

pub struct Watch {
    worker: Arc<Worker>,
    known: HashMap<String, Known>,
    /// What didn't work, by canvas, and when it is tried again.
    later: HashMap<(String, &'static str), i64>,
    /// What the screens know of the rounds that got stuck.
    trouble: HashMap<(String, u32), Option<Trouble>>,
    looks: u32,
}

impl Watch {
    pub fn new(worker: Arc<Worker>) -> Self {
        Self {
            worker,
            known: HashMap::new(),
            later: HashMap::new(),
            trouble: HashMap::new(),
            looks: 0,
        }
    }

    /// Looks once at every canvas on which something is going on.
    pub async fn look(&mut self) {
        let all = self.looks.is_multiple_of(SELDOM);
        self.looks = self.looks.wrapping_add(1);
        let open = self.worker.store.open_ones();
        let is_open = |id: &str| open.iter().any(|open| open.canvas_id == id);
        self.trouble.retain(|(id, _), _| is_open(id));
        self.later.retain(|(id, _), _| is_open(id));
        // Each conversation is asked about once, whatever it draws.
        let mut asked: HashMap<String, Talk> = HashMap::new();
        for open in open.iter().filter(|open| all || is_eager(open)) {
            let mut heard = Heard::default();
            if let Some(agent) = &open.agent {
                heard.agent = self.ask(&mut asked, agent).await;
                let known = self.known.get(agent).map(|known| known.since);
                heard.busy_since = known.filter(|_| heard.agent == Talk::Busy);
            }
            if let Some(session) = open.drawing.as_ref().and_then(|open| open.session.as_ref()) {
                heard.drawer = self.ask(&mut asked, session).await;
            }
            self.worker.store.hear(&open.canvas_id, heard);
            self.retitle(open).await;
            for act in decide(open, heard, self.worker.store.now()) {
                self.act(open, act).await;
            }
            if matches!(heard.agent, Talk::Busy | Talk::Idle) {
                self.worker.store.judged(&open.canvas_id);
            }
            self.say_trouble(open, heard);
        }
        if all {
            self.known.retain(|session, _| asked.contains_key(session));
        }
    }

    async fn ask(&mut self, asked: &mut HashMap<String, Talk>, session: &str) -> Talk {
        if let Some(talk) = asked.get(session) {
            return *talk;
        }
        let talk = self.talk(session).await;
        asked.insert(session.to_string(), talk);
        talk
    }

    /// What a conversation is doing, once it is sure.
    async fn talk(&mut self, session: &str) -> Talk {
        let seen = self.worker.agents.look(session).await;
        let Seen { talk, title } = seen.unwrap_or_else(|refusal| {
            tracing::debug!(session, "nobody can tell what it does: {refusal}");
            Seen::default()
        });
        let now = self.worker.store.now();
        let before = self.known.get(session).filter(|known| known.talk == talk);
        let since = before.map_or(now, |known| known.since);
        self.known
            .insert(session.to_string(), Known { talk, since, title });
        match talk.is_over() && now - since < STEADY {
            // Idle or gone, but only just: it may be between two turns.
            true => Talk::Busy,
            false => talk,
        }
    }

    /// A conversation gets its title once it is under way.
    async fn retitle(&self, open: &Open) {
        let Some(session) = open.agent.clone() else {
            return;
        };
        let title = self
            .known
            .get(&session)
            .and_then(|known| known.title.clone());
        let Some(title) = title.filter(|title| open.agent_title.as_ref() != Some(title)) else {
            return;
        };
        let retitle = move |canvas: &mut Canvas| {
            canvas.retitle_agent(&session, &title);
            Ok(())
        };
        if let Err(refusal) = self.worker.on(&open.canvas_id, retitle).await {
            tracing::debug!(canvas = %open.canvas_id, "{refusal}");
        }
    }

    async fn act(&mut self, open: &Open, act: Act) {
        let id = open.canvas_id.as_str();
        let what = match act {
            Act::TakeUp(_) => "take_up",
            Act::End(_) => "end",
            Act::Tell(_) => "tell",
            Act::Remind(_) => "remind",
        };
        let key = (id.to_string(), what);
        let now = self.worker.store.now();
        if self.later.get(&key).is_some_and(|when| *when > now) {
            return;
        }
        let done = match act {
            Act::End(n) => {
                self.on(id, move |canvas| canvas.end_unannounced(n).map(|_| ()))
                    .await
            }
            Act::Tell(n) => {
                self.on(id, move |canvas| canvas.tell_held(n).map(|_| ()))
                    .await
            }
            Act::TakeUp(session) => self.take_up(open, &session).await,
            Act::Remind(n) => self.remind(id, n).await,
        };
        match done {
            Ok(()) => drop(self.later.remove(&key)),
            Err(refusal) => {
                tracing::warn!(canvas = %id, what, "{refusal}");
                self.later.insert(key, now + AGAIN);
            }
        }
    }

    async fn on(
        &self,
        id: &str,
        work: impl FnOnce(&mut Canvas) -> Res<()> + Send + 'static,
    ) -> Res<()> {
        self.worker.on(id, work).await
    }

    async fn take_up(&self, open: &Open, session: &str) -> Res<()> {
        let id = open.canvas_id.as_str();
        let agent = match self.worker.agents.listen(id, session).await {
            Ok(agent) => agent,
            Err(refusal) if refusal.code == codes::NOT_FOUND => {
                // Whoever said so isn't a conversation of this engine.
                self.worker.store.judged(id);
                return Ok(());
            }
            Err(refusal) => return Err(refusal),
        };
        let gone = open.agent.clone();
        let tie = {
            let agent = agent.clone();
            move |canvas: &mut Canvas| {
                let now = canvas.file.agent.as_ref().map(|agent| &agent.session_id);
                // A person may have given it to another one meanwhile.
                let free = now == gone.as_ref();
                if free {
                    canvas.tie(agent);
                }
                Ok(free)
            }
        };
        if !self.worker.on(id, tie).await? {
            self.worker.agents.leave(&agent).await;
        }
        Ok(())
    }

    /// Puts the observer back if it is gone, and says it in the conversation.
    async fn remind(&self, id: &str, n: u32) -> Res<()> {
        let Some(reminder) = self
            .worker
            .on(id, move |canvas| Ok(canvas.reminder(n)))
            .await?
        else {
            return Ok(());
        };
        let Reminder {
            session_id,
            text,
            key,
        } = reminder;
        let agent = self.worker.agents.listen(id, &session_id).await?;
        self.worker.agents.say(&session_id, &text, &key).await?;
        let said = move |canvas: &mut Canvas| {
            let same = canvas
                .file
                .agent
                .as_ref()
                .is_some_and(|now| now.session_id == agent.session_id);
            if same {
                canvas.tie(agent);
                canvas.reminded(n)?;
            }
            Ok(())
        };
        self.worker.on(id, said).await
    }

    /// Tells the screens when a round gets stuck, or goes on: nothing on disk
    /// says so.
    fn say_trouble(&mut self, open: &Open, heard: Heard) {
        for (round, trouble) in open.troubles(heard, self.worker.store.now()) {
            let key = (open.canvas_id.clone(), round);
            if self.trouble.get(&key).copied().flatten() != trouble {
                self.trouble.insert(key, trouble);
                let drawing = open.drawing.as_ref().map(|drawing| drawing.round);
                self.worker
                    .store
                    .round_looks_different(&open.canvas_id, drawing);
            }
        }
    }
}
