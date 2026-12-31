//! What a person types after a `/`: `/remind me call Bia tomorrow at 9`.
//!
//! One list for the page in the ADE and the app: they show it, and send the line here when it is complete.

use std::sync::Arc;

use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::{Content, Text};
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::functions::{conversation, person};
use crate::people::set_status;
use crate::personal::Reminder;
use crate::query;
use crate::schedule::NewLater;
use crate::search;
use crate::session::Session;
use crate::view::{self, PersonStatus};
use crate::when::Clock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandView {
    /// Without the `/`.
    pub name: String,
    /// The name with what may come after it, as an example.
    pub shown: String,
    /// What it is for, in a line.
    pub about: String,
    /// How many words come after the name at least. With fewer the line is not complete.
    pub least: u32,
    /// It does something where the person writes: a direct message has no topic.
    pub here: bool,
}

/// What came of one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Ran {
    /// To say to the person, when nothing on the screen shows it.
    pub say: Option<String>,
    /// A conversation to open.
    pub open: Option<String>,
    /// The message that was written.
    pub message: Option<String>,
    /// The person wants to leave this channel. Nothing is done yet: the page asks first, as it always does.
    pub leave: bool,
}

struct Command {
    name: &'static str,
    shown: &'static str,
    about: &'static str,
    least: u32,
    /// Only a channel has a topic, and people who come and go.
    channel: bool,
}

const fn command(
    name: &'static str,
    shown: &'static str,
    about: &'static str,
    least: u32,
) -> Command {
    Command {
        name,
        shown,
        about,
        least,
        channel: false,
    }
}

const COMMANDS: &[Command] = &[
    command("me", "/me", "Say what you do, in one line in italics", 1),
    command("msg", "/msg @ana", "Write to one person", 1),
    Command {
        channel: true,
        ..command("invite", "/invite @ana", "Add somebody to this channel", 1)
    },
    Command {
        channel: true,
        ..command("topic", "/topic", "Say what this channel is for", 1)
    },
    command(
        "remind",
        "/remind me",
        "words in 20 minutes, or tomorrow at 9",
        3,
    ),
    command("status", "/status :palm_tree:", "Set your status", 1),
    command("pause", "/pause 1h", "Pause notifications", 1),
    command("mute", "/mute", "No notices from this conversation", 0),
    Command {
        channel: true,
        ..command("leave", "/leave", "Leave this channel", 0)
    },
];

/// The name and the rest of a line that is a command. A path, `/usr/bin`, is none.
pub fn read(text: &str) -> Option<(&str, &str)> {
    let line = text.strip_prefix('/')?;
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    let fits = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-');
    fits.then_some((name, rest.trim()))
}

fn hint(text: &str) -> ChatError {
    ChatError::invalid(text)
}

fn first_word(text: &str) -> (&str, &str) {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], text[end..].trim())
}

/// Who a command is for, and the words after it. A name that is typed in full is all of it: `@Bia Ramos at 9`.
fn first_name<'a>(session: &Session, text: &'a str) -> (&'a str, &'a str) {
    let full = text
        .starts_with('@')
        .then(|| query::in_full(text, &search::full_names(&session.core())))
        .flatten();
    full.map_or_else(
        || first_word(text),
        |end| (&text[..end], text[end..].trim()),
    )
}

/// Every command, and whether it fits where the person writes.
pub fn list(session: &Session, conversation: &str) -> Res<Vec<CommandView>> {
    let known = session.conversation(conversation)?;
    let direct = known.kind == iii_chat_protocol::conversation::Kind::Direct;
    Ok(COMMANDS
        .iter()
        .map(|c| CommandView {
            name: c.name.into(),
            shown: c.shown.into(),
            about: c.about.into(),
            least: c.least,
            here: !(c.channel && direct) && !(c.name == "leave" && known.main),
        })
        .collect())
}

/// A line, and where it was written.
pub struct Line<'a> {
    /// The conversation, by its id.
    pub conversation: &'a str,
    pub thread: Option<String>,
    pub text: &'a str,
    /// For the message it makes, if it makes one.
    pub id: Option<String>,
}

impl Session {
    /// Does what a line says. Messages it makes are queued; whoever calls this sends them.
    pub async fn run_command(self: &Arc<Self>, line: Line<'_>, clock: &Clock) -> Res<Ran> {
        self.need_ready()?;
        let (name, rest) =
            read(line.text.trim()).ok_or_else(|| hint("A command begins with /."))?;
        let known = list(self, line.conversation)?;
        let name = name.to_lowercase();
        let Some(command) = known.iter().find(|c| c.name == name) else {
            let say = format!("No command is called /{name}.");
            return Err(ChatError::new("NO_COMMAND", say));
        };
        if !command.here {
            let say = format!("/{name} does nothing here.");
            return Err(ChatError::new("NOT_ALLOWED", say));
        }
        let here = line.conversation;
        match name.as_str() {
            "me" => self.say_me(line, rest).await,
            "msg" => self.write_to(rest, line.id).await,
            "invite" => self.invite(here, rest).await,
            "topic" if rest.is_empty() => Err(hint("Write the topic after /topic.")),
            "topic" => {
                let topic = rest.to_owned();
                let change = Op::Topic { topic };
                self.change_conversation(here, change).await?;
                Ok(Ran::default())
            }
            "remind" => self.remind_of(rest, clock).await,
            "status" => self.say_status_is(rest).await,
            "pause" => self.pause(rest, clock),
            "mute" => self.mute_or_not(here).await,
            _ => Ok(Ran {
                leave: true,
                ..Ran::default()
            }),
        }
    }

    async fn say_me(self: &Arc<Self>, line: Line<'_>, words: &str) -> Res<Ran> {
        if words.is_empty() {
            return Err(hint(
                "Write what you do after /me, like: /me is on the way.",
            ));
        }
        let text = Text {
            me: true,
            ..self.content(words, line.thread, Vec::new(), false)
        };
        let message = self
            .say(line.id, line.conversation, Content::Text(text))
            .await?;
        Ok(Ran {
            message: Some(message),
            ..Ran::default()
        })
    }

    async fn write_to(self: &Arc<Self>, rest: &str, id: Option<String>) -> Res<Ran> {
        let (name, words) = first_name(self, rest);
        if name.is_empty() {
            return Err(hint("Say to whom, like: /msg @ana."));
        }
        let name = person(self, name)?;
        self.need_in_chat(std::slice::from_ref(&name))?;
        let to = self.open_direct(&[name]).await?;
        self.note_opened(&to)?;
        let message = if words.is_empty() {
            None
        } else {
            let text = self.content(words, None, Vec::new(), false);
            Some(self.say(id, &to, Content::Text(text)).await?)
        };
        Ok(Ran {
            open: Some(to),
            message,
            ..Ran::default()
        })
    }

    async fn invite(&self, to: &str, rest: &str) -> Res<Ran> {
        let mut people = Vec::new();
        let rest = rest.replace(',', " ");
        let mut rest = rest.trim();
        while !rest.is_empty() {
            let (name, others) = first_name(self, rest);
            let name = person(self, name)?;
            rest = others;
            if !people.contains(&name) {
                people.push(name);
            }
        }
        if people.is_empty() {
            return Err(hint("Say whom, like: /invite @ana."));
        }
        let known = self.conversation(to)?;
        let new: Vec<String> = people
            .iter()
            .filter(|p| !known.members.contains(*p))
            .cloned()
            .collect();
        if new.is_empty() {
            let who = self.core().display_name(&people[0]);
            let say = match people.len() {
                1 => format!("{who} is in this channel already."),
                _ => "They are in this channel already.".to_owned(),
            };
            return Ok(Ran {
                say: Some(say),
                ..Ran::default()
            });
        }
        self.add_people(to, &new).await?;
        Ok(Ran::default())
    }

    async fn remind_of(self: &Arc<Self>, rest: &str, clock: &Clock) -> Res<Ran> {
        const SAY_WHAT: &str = "Say of what and when, like: /remind me call Bia tomorrow at 9.";
        let (whom, words) = first_name(self, rest);
        let other = whom.starts_with(['@', '#']) && whom.len() > 1;
        // "/remind call Bia at 9" can only mean oneself.
        let words = if other || whom.eq_ignore_ascii_case("me") {
            words
        } else {
            rest
        };
        if words.is_empty() {
            return Err(hint(SAY_WHAT));
        }
        let (words, at) = clock.find(words)?;
        let words = unquoted(&words).to_owned();
        if words.is_empty() {
            return Err(hint(SAY_WHAT));
        }
        let when = clock.words(at);
        let to = match other {
            true => conversation(self, whom, true).await?,
            false => String::new(),
        };
        let myself = !other || self.is_with_oneself(&to)?;
        if myself {
            let reminder = Reminder {
                text: Some(words),
                at,
                ..Reminder::default()
            };
            self.remind(reminder, None)?;
            return Ok(Ran {
                say: Some(format!("You are reminded {when}.")),
                ..Ran::default()
            });
        }
        let title = view::place(&self.core(), &to, None)?.map_or_else(String::new, |p| p.title);
        self.send_at(NewLater {
            conversation: to,
            text: format!("Reminder: {words}"),
            at,
            ..NewLater::default()
        })?;
        let to = if whom.starts_with('#') {
            format!("#{title}")
        } else {
            title
        };
        Ok(Ran {
            say: Some(format!("The reminder goes to {to} {when}.")),
            ..Ran::default()
        })
    }

    fn is_with_oneself(&self, conversation: &str) -> Res<bool> {
        let known = self.conversation(conversation)?;
        let direct = known.kind == iii_chat_protocol::conversation::Kind::Direct;
        Ok(direct && known.members.len() == 1)
    }

    async fn say_status_is(&self, rest: &str) -> Res<Ran> {
        if rest.is_empty() {
            return Err(hint(
                "Say what your status is, like: /status :palm_tree: On holiday. /status clear takes it away.",
            ));
        }
        if matches!(rest.to_lowercase().as_str(), "clear" | "off") {
            set_status(self, None).await?;
            return Ok(Ran {
                say: Some("Your status is cleared.".into()),
                ..Ran::default()
            });
        }
        let (first, words) = first_word(rest);
        let (emoji, text) = match emoji_of(self, first)? {
            Some(emoji) => (emoji, words),
            None => ("💬".to_owned(), rest),
        };
        let status = PersonStatus {
            emoji,
            text: text.to_owned(),
            until: None,
        };
        set_status(self, Some(status)).await?;
        Ok(Ran {
            say: Some("Your status is set.".into()),
            ..Ran::default()
        })
    }

    fn pause(&self, rest: &str, clock: &Clock) -> Res<Ran> {
        let over = matches!(rest.to_lowercase().as_str(), "off" | "stop" | "resume");
        let until = match over {
            true => None,
            false => Some(clock.read_until(rest)?),
        };
        self.set_prefs(|prefs| prefs.paused_until = until)?;
        let say = match until {
            Some(until) => {
                format!("Notifications are paused until {}.", clock.until(until))
            }
            None => "You get notifications again.".into(),
        };
        Ok(Ran {
            say: Some(say),
            ..Ran::default()
        })
    }

    async fn mute_or_not(&self, id: &str) -> Res<Ran> {
        let muted = self.core().store.talk(id)?.is_some_and(|talk| talk.muted);
        self.mute(id, !muted).await?;
        let say = match muted {
            true => "You get notices from here again.",
            false => "This conversation is muted. A mention still counts. /mute again undoes it.",
        };
        Ok(Ran {
            say: Some(say.into()),
            ..Ran::default()
        })
    }
}

/// Words without the quotes around them.
fn unquoted(words: &str) -> &str {
    let inside = |open, close| words.strip_prefix(open)?.strip_suffix(close);
    inside('"', '"')
        .or_else(|| inside('“', '”'))
        .map_or(words, str::trim)
}

/// The first word of a status when it is a picture: an emoji as it is or by its name, or one of the team's by its name.
fn emoji_of(session: &Session, word: &str) -> Res<Option<String>> {
    if let Some(name) = word.strip_prefix(':').and_then(|w| w.strip_suffix(':'))
        && !name.is_empty()
    {
        let known = session.core().store.emoji()?;
        if known.iter().any(|(own, ..)| own == name) {
            return Ok(Some(word.to_owned()));
        }
        let emoji = crate::emoji::named(name).map(str::to_owned);
        return emoji
            .map(Some)
            .ok_or_else(|| hint(&format!("There is no emoji :{name}:.")));
    }
    let picture = !word.is_empty()
        && word.chars().count() <= 12
        && !word
            .chars()
            .any(|c| c.is_alphanumeric() && !c.is_ascii_digit())
        && word.chars().any(|c| c as u32 >= 0x2190);
    Ok(picture.then(|| word.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_told_from_a_path() {
        assert_eq!(read("/me  is late "), Some(("me", "is late")));
        assert_eq!(read("/shrug"), Some(("shrug", "")));
        assert_eq!(read("/remind\nme"), Some(("remind", "me")));
        for text in [
            "/usr/bin", "/", "/ me", "/1", "me", " /me", "//", "/a.txt", "/ação",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
