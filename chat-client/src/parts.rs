//! A question, the cards of other workers, and what somebody said aloud: how a message with them is written, read and
//! answered here. What they are is in [`iii_chat_protocol::parts`].
//!
//! Their words stand at the end of the text, where search, an agent and a quote find them. Who shows the parts goes by
//! [`Core::said`], which is the text without that ending.

use iii_chat_protocol::conversation::{Conversation, Kind};
use iii_chat_protocol::entry::{Content, Text, line};
use iii_chat_protocol::parts::{Ask, Thing, Voice, answer, answered, ending, said, with_ending};
use iii_chat_protocol::{ChatError, Res};

use crate::core::Core;
use crate::forward;
use crate::session::Session;
use crate::store::{Item, Message, Outgoing};
use crate::view;

/// What a message carries, as whoever reads it here should have it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    pub ask: Option<Ask>,
    pub things: Vec<Thing>,
    pub voice: Option<Voice>,
}

impl Parts {
    /// What a message brings itself.
    fn of(message: &Message) -> Self {
        let more = &message.more;
        Self {
            ask: more.ask.clone(),
            things: more.things.clone(),
            voice: more.voice.clone(),
        }
    }

    pub fn ending(&self) -> String {
        ending(self.ask.as_ref(), &self.things, self.voice.as_ref())
    }

    /// The text of a message without what stands for its parts. In one that was passed on they stand in the quote.
    pub fn said(&self, text: &str, passed_on: bool) -> String {
        let ending = self.ending();
        if !passed_on || ending.is_empty() {
            return said(text, &ending).to_owned();
        }
        let (note, words) = forward::split(text);
        match said(&words, &ending) {
            whole if whole == words => text.to_owned(),
            words => forward::compose(&note, words),
        }
    }

    /// What a message says where there is room for one line of it: `said`, or else what it asks, shows or sounds like.
    pub fn brief(&self, said: &str) -> String {
        if !said.trim().is_empty() {
            return said.to_owned();
        }
        if let Some(ask) = &self.ask {
            return ask.question.clone();
        }
        if let Some(thing) = self.things.first() {
            return format!("{} {}", thing.key, thing.title)
                .trim_start()
                .to_owned();
        }
        match &self.voice {
            Some(voice) if voice.words.is_empty() => voice.length(),
            Some(voice) => format!("🎤 {}", voice.words),
            None => String::new(),
        }
    }
}

/// An answer to a question: who gave it, which option it is, counted from 0, and its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub person: String,
    pub option: usize,
    pub number: Option<u32>,
}

/// The answers among the reactions of a message, in the order they came, and the reactions that are none. A person's
/// last one counts: to each option when they may choose several.
pub fn answers(ask: &Ask, given: Vec<(String, String)>) -> (Vec<Answer>, Vec<(String, String)>) {
    let mut answers: Vec<Answer> = Vec::new();
    let mut others = Vec::new();
    for (emoji, person) in given {
        let Some((option, number)) = answered(&emoji).filter(|(at, _)| *at < ask.options.len())
        else {
            others.push((emoji, person));
            continue;
        };
        answers.retain(|a| a.person != person || ask.several && a.option != option);
        answers.push(Answer {
            person,
            option,
            number: number.filter(|_| ask.count),
        });
    }
    (answers, others)
}

/// Who was asked: whoever the message names, or everybody else of a direct message. Nobody when it asks nobody in
/// particular.
pub fn asked(core: &Core, conversation: &Conversation, message: (&str, &[String])) -> Vec<String> {
    let (author, mentions) = message;
    let mut asked: Vec<String> = mentions.iter().filter(|m| *m != "*").cloned().collect();
    if asked.is_empty() && conversation.kind == Kind::Direct {
        asked = conversation.members.iter().cloned().collect();
    }
    let left = |name: &str| core.team.iter().any(|m| m.name == name && !m.active);
    asked.retain(|name| name != author && !left(name));
    asked
}

/// The words of a message, without what stands in its text for its parts, by the message alone: for what goes on from
/// here. [`Core::said`] is for this person's screen, where an original that was passed on says what it says now.
pub(crate) fn said_itself(message: &Message) -> (String, Parts) {
    let parts = Parts::of(message);
    let said = parts.said(&message.text, message.more.forward.is_some());
    (said, parts)
}

impl Core {
    /// What a message carries. Of one that was passed on, whoever can read the original goes by it, as with its words:
    /// the one who passed it on could say anything.
    pub(crate) fn parts_of(&self, message: &Message) -> Res<Parts> {
        let own = Parts::of(message);
        let Some(from) = &message.more.forward else {
            return Ok(own);
        };
        Ok(match self.store.message(&from.message)? {
            Some(first) if first.deleted => Parts::default(),
            Some(first) => Parts {
                ask: None,
                things: first.more.things,
                // The sound is a file of this message.
                voice: own.voice.zip(first.more.voice).map(|(here, first)| Voice {
                    file: here.file,
                    ..first
                }),
            },
            None => own,
        })
    }

    /// The words of a message, without what stands in its text for its parts.
    pub(crate) fn said(&self, message: &Message) -> Res<(String, Parts)> {
        let parts = self.parts_of(message)?;
        let text = self.text_of(message)?;
        Ok((parts.said(&text, message.more.forward.is_some()), parts))
    }

    /// The reactions of a message with what waits in the outbox already done, in the order they came.
    pub(crate) fn given(&self, message: &str, outbox: &[Outgoing]) -> Res<Vec<(String, String)>> {
        let mut given = self.store.given(message)?;
        for out in outbox.iter().filter(|out| out.error.is_none()) {
            let Item::Content {
                content: Content::React { target, emoji, on },
            } = &out.item
            else {
                continue;
            };
            if target != message {
                continue;
            }
            let own = |(e, person): &(String, String)| e == emoji && *person == self.me;
            match (given.iter().any(own), on) {
                (false, true) => given.push((emoji.clone(), self.me.clone())),
                (true, false) => given.retain(|one| !own(one)),
                _ => {}
            }
        }
        Ok(given)
    }
}

impl Session {
    /// One line as it is sent, whatever was typed around it. It is not cut: what is too long is refused, and said.
    fn one_line(&self, text: &str) -> String {
        line(&self.with_emoji(text), usize::MAX)
    }

    /// A message with what it carries, and with their words in its text. Whom the question names is asked.
    pub fn with_parts(&self, mut text: Text, parts: Parts) -> Text {
        text.ask = parts.ask.map(|ask| Ask {
            question: self.one_line(&ask.question),
            options: ask.options.iter().map(|o| self.one_line(o)).collect(),
            ..ask
        });
        text.things = parts.things;
        text.voice = parts.voice;
        if let Some(ask) = &text.ask {
            let all = format!("{}\n{}", text.text, ask.question);
            text.mentions = view::mentions(&self.core(), &all);
            text.here = view::names_only_who_is_here(&all);
        }
        text.say_parts();
        text
    }

    /// Other words for a message, with the same ending, and whom they name.
    pub(crate) fn words_again(&self, message: &Message, words: &str) -> (String, Vec<String>) {
        let words = words.trim_end();
        if message.more.forward.is_some() {
            // What was passed on is another's, and stays as it is.
            let (note, words) = forward::split(words);
            let text = forward::compose(&self.with_emoji(&note), &words);
            let mentions = view::mentions(&self.core(), &text);
            return (text, mentions);
        }
        let ending = message.more.ending();
        let words = self.with_emoji(said(words, &ending).trim_end());
        let question = message.more.ask.as_ref().map(|ask| ask.question.as_str());
        let named = format!("{words}\n{}", question.unwrap_or_default());
        let mentions = view::mentions(&self.core(), &named);
        (with_ending(&words, &ending), mentions)
    }

    /// Queues this person's answer to a question, or takes it back. The answer goes before what it takes the place of,
    /// so that nobody sees them without one; the last one counts. Where one answer counts, taking it back leaves none.
    pub fn answer(
        &self,
        message: &Message,
        option: usize,
        on: bool,
        number: Option<u32>,
    ) -> Res<()> {
        let ask = message.more.ask.as_ref();
        let ask = ask.ok_or_else(|| ChatError::invalid("This message asks nothing."))?;
        if option >= ask.options.len() {
            return Err(ChatError::invalid(
                "This question has no such answer. The first one is 0.",
            ));
        }
        if number.is_some() && !ask.count {
            return Err(ChatError::invalid("This question does not ask how many."));
        }
        // Without one it would take the place of the number that this person said before.
        let missing = on && ask.count && number.is_none();
        let numbers = 1..=iii_chat_protocol::parts::MAX_NUMBER;
        if missing || number.is_some_and(|n| !numbers.contains(&n)) {
            return Err(ChatError::invalid("Say how many: 1 to 999."));
        }
        let new = answer(option, number);
        let mine: Vec<String> = {
            let core = self.core();
            let given = core.given(&message.id, &core.store.outbox()?)?;
            let mine = given.into_iter().filter(|(_, person)| *person == core.me);
            mine.map(|(emoji, _)| emoji).collect()
        };
        let at = |emoji: &String| {
            let at = answered(emoji).map(|(at, _)| at);
            at.filter(|at| *at < ask.options.len())
        };
        // Another machine may have given one at the same time, which shows as soon as the one that counts is gone.
        let counts = mine.iter().rev().find_map(at) == Some(option);
        let all = !ask.several && (on || counts);
        let mut goes = mine.iter().filter(|emoji| {
            let replaced = at(emoji).is_some_and(|at| at == option || all);
            replaced && !(on && **emoji == new)
        });
        let react = |emoji: &str, on: bool| {
            let content = Content::React {
                target: message.id.clone(),
                emoji: emoji.to_owned(),
                on,
            };
            self.queue(&message.conversation, Item::Content { content })
        };
        if on && !mine.contains(&new) {
            react(&new, true)?;
        }
        goes.try_for_each(|emoji| react(emoji, false).map(drop))
    }
}
