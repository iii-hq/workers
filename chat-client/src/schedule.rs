//! Messages that go out by themselves at a time.
//!
//! They wait among what the person keeps for themselves, so any of their machines that is on sends them: the server
//! holds nothing it could send, nor read. The id a message waits under is the one it will have, which is why two
//! machines that are on send it once.

use std::sync::Arc;

use iii_chat_protocol::entry::Content;
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::personal::{LATER, Later};
use crate::session::{Session, Stage, new_id, offline, passing};
use crate::view::{self, Place};
use crate::when::Clock;

const DAY: i64 = 24 * 60 * 60 * 1000;
/// Later than this after its time, a message does not go by itself any more: what it says may be over.
const LATE: i64 = DAY;
const FARTHEST: i64 = 366 * DAY;
/// So many can wait.
const MOST: usize = 100;

/// A message that waits for its time, or that did not go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Scheduled {
    /// The one the message will have.
    pub id: String,
    /// Where it goes. Null when that is not to be read here any more.
    pub place: Option<Place>,
    pub text: String,
    /// When it goes, in milliseconds.
    pub at: i64,
    /// The same in the person's zone, as a date and time field takes it.
    pub local: String,
    /// The same as in a sentence: "tomorrow at 9:00".
    pub words: String,
    /// Why it did not go, as a sentence. It waits for the person then.
    pub problem: Option<String>,
}

/// What one says that is to be sent later.
#[derive(Debug, Clone, Default)]
pub struct NewLater {
    pub conversation: String,
    pub thread: Option<String>,
    pub text: String,
    pub at: i64,
    pub agent: bool,
}

fn key(id: &str) -> String {
    format!("{LATER}{id}")
}

fn missing() -> ChatError {
    ChatError::new("NOT_FOUND", "This message is not waiting any more.")
}

fn view(core: &Core, clock: &Clock, id: String, later: Later) -> Res<Scheduled> {
    let moment = clock.moment(later.at);
    let late = clock.now - later.at > LATE;
    let problem = match later.error {
        Some(error) => Some(format!("Not sent: {}", without_dot(&error))),
        None if late => Some(format!(
            "Not sent: no machine of yours was on {}",
            moment.words
        )),
        None => None,
    };
    Ok(Scheduled {
        id,
        place: view::place(core, &later.conversation, later.thread.as_deref())?,
        text: later.text,
        at: later.at,
        local: moment.local,
        words: moment.words,
        problem: problem.map(|problem| format!("{problem}.")),
    })
}

/// A reason in the middle of a sentence.
fn without_dot(error: &str) -> String {
    let mut chars = error.trim_end_matches('.').chars();
    let first = chars.next().map(|c| c.to_lowercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

/// What did not go first, then in the order they go.
pub fn list(core: &Core, clock: &Clock) -> Res<Vec<Scheduled>> {
    let mut all = Vec::new();
    for (id, later) in core.store.personals_as::<Later>(LATER)? {
        all.push(view(core, clock, id, later)?);
    }
    all.sort_by_key(|later| (later.problem.is_none(), later.at));
    Ok(all)
}

impl Session {
    pub fn scheduled(&self, id: &str, clock: &Clock) -> Res<Scheduled> {
        let core = self.core();
        let later = core.store.personal_as(&key(id))?.ok_or_else(missing)?;
        view(&core, clock, id.to_owned(), later)
    }

    fn check_time(&self, at: i64) -> Res<()> {
        let ahead = at - self.now();
        if ahead <= 0 {
            return Err(ChatError::invalid("That time has passed."));
        }
        if ahead > FARTHEST {
            return Err(ChatError::invalid("A message can wait for up to a year."));
        }
        Ok(())
    }

    /// Lets a message wait for its time. Answers its id.
    pub fn send_at(&self, new: NewLater) -> Res<String> {
        self.need_ready()?;
        self.check_time(new.at)?;
        self.may_write(&new.conversation)?;
        if self.core().store.personals(LATER)?.len() >= MOST {
            return Err(ChatError::new(
                "TOO_MANY",
                format!("{MOST} messages wait already. Delete one first."),
            ));
        }
        let mut later = Later {
            conversation: new.conversation,
            thread: new.thread,
            at: new.at,
            agent: new.agent,
            ..Later::default()
        };
        self.write_later(&mut later, &new.text)?;
        let id = new_id();
        self.personal().put(&key(&id), &later)?;
        Ok(id)
    }

    fn write_later(&self, later: &mut Later, text: &str) -> Res<()> {
        let content = self.content(text, later.thread.clone(), Vec::new(), later.agent);
        content.check()?;
        let Content::Text(content) = content else {
            unreachable!("it is made of a text");
        };
        (later.text, later.mentions, later.here) = (content.text, content.mentions, content.here);
        Ok(())
    }

    /// Another text or another time. One that did not go waits again with a new time. The words are of who wrote them
    /// last, the person or an `agent`.
    pub fn change_later(
        &self,
        id: &str,
        text: Option<&str>,
        at: Option<i64>,
        agent: bool,
    ) -> Res<()> {
        let later: Option<Later> = self.core().store.personal_as(&key(id))?;
        let mut later = later.ok_or_else(missing)?;
        if let Some(text) = text {
            later.agent = agent;
            self.write_later(&mut later, text)?;
        }
        if let Some(at) = at {
            self.check_time(at)?;
            self.may_write(&later.conversation)?;
            (later.at, later.error) = (at, None);
        }
        self.personal().put(&key(id), &later)
    }

    /// It does not go any more.
    pub fn drop_later(&self, id: &str) -> Res<()> {
        self.personal().set(&key(id), None)
    }

    /// Sends it now, whatever its time was.
    pub async fn send_later_now(self: &Arc<Self>, id: &str) -> Res<()> {
        let _one = self.later.lock().await;
        let later: Option<Later> = self.core().store.personal_as(&key(id))?;
        self.send_later(id, &later.ok_or_else(missing)?).await?;
        self.drop_later(id)
    }

    /// Sends what is due. Called now and then while the server is there, and does nothing when it is at it already.
    pub async fn send_due(self: &Arc<Self>) -> Res<()> {
        // A machine that is not let in yet, or not any more, has nothing to say.
        if self.stage() != Stage::Ready {
            return Ok(());
        }
        let Ok(_one) = self.later.try_lock() else {
            return Ok(());
        };
        let now = self.now();
        let mut due: Vec<(String, Later)> = {
            let all = self.core().store.personals_as::<Later>(LATER)?;
            let is_due = |l: &Later| l.error.is_none() && l.at <= now && now - l.at <= LATE;
            all.into_iter().filter(|(_, l)| is_due(l)).collect()
        };
        due.sort_by_key(|(_, later)| later.at);
        for (id, later) in due {
            match self.send_later(&id, &later).await {
                Ok(()) => self.drop_later(&id)?,
                Err(error) if passing(&error) => return Err(error),
                Err(error) => {
                    // It waits for the person, on all their machines, with the reason.
                    let later = Later {
                        error: Some(error.message),
                        ..later
                    };
                    self.personal().put(&key(&id), &later)?;
                }
            }
        }
        Ok(())
    }

    /// Sends one and waits until the server has it. When it does not take it, nothing of it stays among what is sent.
    async fn send_later(self: &Arc<Self>, id: &str, later: &Later) -> Res<()> {
        let active = |name: &String| {
            let core = self.core();
            name == "*" || core.team.iter().any(|m| m.name == *name && m.active)
        };
        let mut content = self.content(&later.text, later.thread.clone(), Vec::new(), later.agent);
        if let Content::Text(text) = &mut content {
            // Who left the team meanwhile is not named any more, and who came by a name written before is not either.
            text.mentions = later
                .mentions
                .iter()
                .filter(|m| active(m))
                .cloned()
                .collect();
            text.here = later.here && !text.mentions.is_empty();
        }
        self.say(Some(id.to_owned()), &later.conversation, content)
            .await?;
        let sent = self.send_waiting().await;
        let waits = self.core().store.outbox()?;
        let Some(left) = waits.into_iter().find(|out| out.id == id) else {
            return Ok(());
        };
        match &left.error {
            Some(reason) => {
                self.core().store.sent(id)?;
                self.note_of(&left);
                Err(ChatError::new("REFUSED", reason.clone()))
            }
            None => Err(sent.err().filter(passing).unwrap_or_else(offline)),
        }
    }
}
