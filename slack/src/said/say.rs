//! The names of a line, in words that are always the same.

use super::line::{Line, started, whole};
use super::look::{Channel, Facts, Kind, Person};
use super::words::Told;
use crate::clients::slack::{Route, TokenKind};

/// As many of the people a text names as are looked up for the line.
pub const NAMED: usize = 8;
/// The room for a workspace's name, whatever else the line holds: two of them are
/// told apart by it.
const WORKSPACE: usize = 40;

/// What the line says of the names, in words that are always the same.
pub struct Say<'a> {
    pub facts: &'a Facts,
    pub route: &'a Route,
    /// Without what only helps, where the other line has no room.
    pub brief: bool,
    /// Whether an id stands somewhere in place of its name.
    pub lacks: bool,
}

impl Say<'_> {
    /// In which workspace, and as whom.
    pub fn acting(&self) -> Line {
        let room = |name: &str| started(name, WORKSPACE).0;
        let place = match (&self.facts.team, self.brief) {
            (Some(team), _) => format!(", in the workspace {}", room(&team.name)),
            (None, true) => format!(", in the workspace {} (not read)", room(self.configured())),
            (None, false) => format!(
                ", in the workspace configured as {} (its name couldn't be read)",
                room(self.configured())
            ),
        };
        let user = self.facts.team.as_ref().map(|team| whole(&team.user));
        let by = match (self.facts.sender, user) {
            (None, _) if self.brief && self.lacks => ", sender and names not read".into(),
            (None, _) if self.brief => ", sender not read".into(),
            (None, _) => ", as whom couldn't be read".into(),
            (Some(TokenKind::Bot), _) if self.brief => ", as its bot".into(),
            (Some(TokenKind::User), _) if self.brief => ", as its user".into(),
            (Some(TokenKind::Bot), Some(user)) => format!(", as the bot {user}"),
            (Some(TokenKind::User), Some(user)) => format!(", as {user}"),
            (Some(TokenKind::Bot), None) => ", as the bot".into(),
            (Some(TokenKind::User), None) => ", as the signed-in person".into(),
        };
        let line = Line::default().own(place).own(by);
        match self.brief && self.lacks && self.facts.sender.is_some() {
            true => line.own(", names not read"),
            false => line,
        }
    }

    fn configured(&self) -> &str {
        self.route.workspace.as_deref().unwrap_or("default")
    }

    /// A person by name, and what is unusual about them.
    pub fn who(&self, id: &str) -> String {
        let Some(person) = self.facts.people.get(id) else {
            return self.unread(id);
        };
        let mut notes: Vec<String> = Vec::new();
        if let Some(full) = person.full.as_ref().filter(|_| !self.brief) {
            notes.push(whole(full));
        }
        let unusual = [
            (person.bot, "a bot"),
            (person.guest, "a guest"),
            (self.is_outside(person), "of another organisation"),
            (person.gone, "deactivated"),
        ];
        let unusual = unusual.into_iter().filter(|(is, _)| *is);
        notes.extend(unusual.map(|(_, what)| what.to_string()));
        match notes.is_empty() {
            true => whole(&person.name),
            false => format!("{} ({})", whole(&person.name), notes.join(", ")),
        }
    }

    /// The short line says once for all of them that names are missing.
    fn unread(&self, id: &str) -> String {
        match self.brief {
            true => id.to_string(),
            false => format!("{id} (whose name couldn't be read)"),
        }
    }

    fn is_outside(&self, person: &Person) -> bool {
        let (Some(here), Some(theirs)) = (&self.facts.team, &person.team) else {
            return false;
        };
        let is_ours = here.enterprise.is_some() && here.enterprise == person.enterprise;
        here.id != *theirs && !is_ours
    }

    /// Where something goes. `to`: it is sent there, and not only done there.
    pub fn place(&self, id: &str, to: bool) -> String {
        let Some(channel) = &self.facts.channel else {
            return match self.brief {
                true => id.to_string(),
                false => format!("the conversation {}", self.unread(id)),
            };
        };
        let Channel {
            kind,
            name,
            outside,
        } = channel;
        let place = match kind {
            Kind::Direct(other) if to => format!("{} directly", self.who(other)),
            Kind::Direct(other) => format!("the direct conversation with {}", self.who(other)),
            Kind::Public => format!("the channel {}", whole(name)),
            Kind::Private => format!("the private channel {}", whole(name)),
            Kind::Group => format!("the group conversation {}", whole(name)),
        };
        match outside {
            true => format!("{place} (shared with another organisation)"),
            false => place,
        }
    }

    /// The message a call is about: its first words, and who wrote it.
    pub fn message(&self) -> Line {
        let Some(message) = &self.facts.message else {
            return Line::default().own(match self.brief {
                true => "a message (not read)",
                false => "a message (which couldn't be read)",
            });
        };
        let line = match message.text.trim() {
            "" => Line::default().own("a message without text"),
            text => Line::default().own("the message ").start(plain(text), 60),
        };
        // An app may give itself any name.
        match (&message.by, &message.app) {
            (Some(by), Some(app)) => line
                .own(format!(" by {} through the app ", self.who(by)))
                .start(app, 40),
            (Some(by), None) => line.own(format!(" by {}", self.who(by))),
            (None, Some(app)) => line.own(" by the app ").start(app, 40),
            (None, None) => line.own(" (Slack doesn't say by whom)"),
        }
    }

    /// That an answer is not in its thread alone.
    pub fn broadcast(&self) -> &'static str {
        match self.brief {
            true => ", and to the channel",
            false => ", shown outside the thread too",
        }
    }

    /// `line`, and whom a text tells: everybody at once in any case, people and
    /// groups as far as there is room. Nobody looked for a name past [`NAMED`], so
    /// these are only counted.
    pub fn telling(&self, line: Line, all: &[Told]) -> Line {
        let (mut always, mut names, mut more) = (Vec::new(), Vec::new(), 0);
        let mut people = 0;
        for told in all {
            match told {
                Told::All(name) => always.push(format!("@{name}")),
                Told::Group(id) => names.push(format!("the user group {id}")),
                Told::Person(_) if people == NAMED => more += 1,
                Told::Person(id) => {
                    people += 1;
                    names.push(self.who(id));
                }
            }
        }
        line.telling(always, names, more)
    }
}

/// A text from Slack, which gives three letters in another form.
pub fn plain(text: &str) -> String {
    let text = text.replace("&lt;", "<").replace("&gt;", ">");
    text.replace("&amp;", "&")
}
