//! What `slack::message::watch` does with its `watch_id`: a new one, or one it
//! knows ("Calling `watch` again" in docs/sops/events-and-watches.md). No
//! engine and no Slack: the caller has asked how the thing stands.

use chrono::{DateTime, Utc};

use super::rules::Watch;
use super::standing::Standing;
use super::types::{StoppedBecause, Thing};
use crate::messages::MessageArrived;

/// A checked request.
pub struct Asked {
    pub watch_id: String,
    pub thing: Thing,
    pub as_person: bool,
    pub expires_at: DateTime<Utc>,
    /// When it was asked, as a Slack `ts`: what is written later is news.
    pub since: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// The watch runs as it did.
    Nothing,
    /// It runs on, read with the other token from now on.
    ReadsAsAnother,
    /// It follows the thing from now on.
    Starts,
    /// The thing is done. One that ran ends, one that had ended stays so.
    IsDone,
}

#[derive(Debug)]
pub struct Outcome {
    pub does: Does,
    pub watch: Watch,
    /// What the ended watch had found and told nobody, and how many more.
    pub untold: (Vec<MessageArrived>, u32),
}

/// A `watch_id` stands for one thing, also after its watch ended.
pub fn same(known: &Watch, thing: &Thing) -> Result<(), String> {
    if known.thing == *thing {
        return Ok(());
    }
    Err(format!(
        "watch_id {} already stands for something else; choose another one",
        known.watch_id
    ))
}

/// `known` is the watch this id stands for so far. It is left as it is: only
/// the outcome's watch has changed, so a refusal, or a `state` that is not
/// there, changes nothing.
pub fn call(
    known: Option<&Watch>,
    asked: Asked,
    standing: Standing,
    now: i64,
) -> Result<Outcome, String> {
    if let Some(known) = known {
        same(known, &asked.thing)?;
    }
    let outcome = |does, watch| Outcome {
        does,
        watch,
        untold: Default::default(),
    };
    let running = known.filter(|watch| watch.live());
    if let Some(running) = running.filter(|watch| watch.as_person == asked.as_person) {
        return Ok(outcome(Does::Nothing, running.clone()));
    }
    match standing {
        Standing::Done(why) => {
            let Some(known) = known else {
                return Err(why);
            };
            let mut watch = known.clone();
            if watch.stopped_because != Some(StoppedBecause::Done) {
                watch.end(StoppedBecause::Done, now);
            }
            if running.is_some() {
                // Like any end: its last event tells what is held.
                return Ok(outcome(Does::IsDone, watch));
            }
            watch.last_error = Some(why);
            let untold = watch.take_untold();
            return Ok(Outcome {
                does: Does::IsDone,
                watch,
                untold,
            });
        }
        Standing::Unclear(why) if running.is_some() && !asked.as_person => {
            return Err(format!(
                "without use_user_token the bot would read it, and Slack does not say whether it can ({why}); the watch goes on as the person"
            ));
        }
        Standing::Unclear(why) | Standing::Readable(why)
            if known.is_some_and(|known| known.stopped_because == Some(StoppedBecause::Done)) =>
        {
            return Err(format!(
                "this was over (archived or deleted), and Slack does not say whether it still is ({why}); try again later, or give the token the scope channels:read (groups:read for a private channel) if that is missing"
            ));
        }
        Standing::Unclear(_) | Standing::Readable(_) | Standing::Open { .. } => {}
    }
    if let Some(running) = running {
        let mut watch = running.clone();
        watch.as_person = asked.as_person;
        return Ok(outcome(Does::ReadsAsAnother, watch));
    }
    let mut watch = Watch::new(
        asked.watch_id,
        asked.thing,
        asked.as_person,
        asked.expires_at,
        &asked.since,
    );
    let mut untold = Default::default();
    if let Some(ended) = known {
        watch.seen = ended.seen.clone();
        untold = ended.clone().take_untold();
    }
    Ok(Outcome {
        does: Does::Starts,
        watch,
        untold,
    })
}

#[cfg(test)]
#[path = "again_tests.rs"]
mod tests;
