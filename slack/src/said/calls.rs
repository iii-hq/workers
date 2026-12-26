//! What each call says to the person who is asked about it.

use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::content::{Content, OF_A_MESSAGE, hides_the_sender, is_on};
use super::line::{Line, whole};
use super::look::Wants;
use super::say::Say;
use super::words::{is_conversation, is_person, is_ts};
use crate::functions::chat::PostMessageReq;
use crate::functions::reactions::{self, ReactionReq};

/// A request of a function that a person may be asked about.
pub trait Asks: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static {
    /// Slack's parameters that the request has no field for and the line knows of.
    /// Any other one is refused: nobody could say what it changes.
    const ALSO: &'static [&'static str] = &[];

    /// What to leave out of a call whose line is too long for a person to read.
    const SHORTER: &'static str;

    /// Why the call is refused whatever the person answers.
    fn refused(&self) -> Option<&'static str>;
    /// What Slack has to be asked about.
    fn wants(&self) -> Wants;
    /// The line, after `Slack: `.
    fn line(&self, id: &str, say: &Say) -> Line;
}

pub const NO_ID: &str = "The conversation has to be named by its id, such as C0123ABC: Slack can't be asked about any other name.";
pub const NO_PERSON: &str = "It names a person and no conversation. Use the D… id of the direct conversation with them: slack::conversations::list with types \"im\" has it beside their id.";
pub const NO_TS: &str = "The message has to be named by its ts, such as 1405894322.002768.";

/// Why `id` is no conversation that a line can name.
pub fn misnamed(id: &str) -> Option<&'static str> {
    match id {
        id if is_conversation(id) => None,
        id if is_person(id) => Some(NO_PERSON),
        _ => Some(NO_ID),
    }
}

impl PostMessageReq {
    fn content(&self) -> Content<'_> {
        Content {
            text: self.text.as_deref(),
            markdown: self.markdown_text.as_deref(),
            blocks: self.blocks.as_ref(),
            also: &self.extra,
        }
    }
}

impl Asks for PostMessageReq {
    const ALSO: &'static [&'static str] = &{
        let mut all = ["reply_broadcast"; OF_A_MESSAGE.len() + 1];
        let mut n = 0;
        while n < OF_A_MESSAGE.len() {
            all[n] = OF_A_MESSAGE[n];
            n += 1;
        }
        all
    };

    const SHORTER: &'static str =
        "Shorten the text to a few words, or leave out username, reply_broadcast or mentions.";

    fn refused(&self) -> Option<&'static str> {
        if let Some(why) = misnamed(&self.channel) {
            return Some(why);
        }
        if self.thread_ts.as_deref().is_some_and(|ts| !is_ts(ts)) {
            return Some(NO_TS);
        }
        hides_the_sender(&self.extra).or_else(|| self.content().refused())
    }

    fn wants(&self) -> Wants {
        Wants {
            channel: Some(self.channel.clone()),
            people: self.content().people().collect(),
            message: self.thread_ts.clone(),
        }
    }

    fn line(&self, _: &str, say: &Say) -> Line {
        let line = match &self.thread_ts {
            None => Line::default().own(format!(
                "send a message to {}",
                say.place(&self.channel, true)
            )),
            Some(_) => {
                let line = Line::default().own("answer ").and(say.message());
                let line = line.own(format!(" in {}", say.place(&self.channel, false)));
                match is_on(self.extra.get("reply_broadcast")) {
                    true => line.own(say.broadcast()),
                    false => line,
                }
            }
        };
        line.and(say.acting()).and(self.content().line(say))
    }
}

impl Asks for ReactionReq {
    const SHORTER: &'static str =
        "Nothing in the call can be left out: the person can do it in Slack.";

    fn refused(&self) -> Option<&'static str> {
        misnamed(&self.channel).or_else(|| (!is_ts(&self.timestamp)).then_some(NO_TS))
    }

    fn wants(&self) -> Wants {
        Wants {
            channel: Some(self.channel.clone()),
            people: Vec::new(),
            message: Some(self.timestamp.clone()),
        }
    }

    fn line(&self, id: &str, say: &Say) -> Line {
        let does = match id {
            reactions::REMOVE_ID => "take the reaction",
            _ => "put the reaction",
        };
        let on = match id {
            reactions::REMOVE_ID => "off",
            _ => "on",
        };
        Line::default()
            .own(format!("{does} {} {on} ", whole(&self.name)))
            .and(say.message())
            .own(format!(" in {}", say.place(&self.channel, false)))
            .and(say.acting())
    }
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
