//! What a person says of themselves, and who is at a machine now.
//!
//! Both are plain texts: the server keeps the first, and has the second only
//! in memory. Whoever reads them checks them, too.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::entry::{is_emoji, is_line, is_named_emoji};
use crate::{ChatError, Res, is_moment};

pub const MAX_STATUS: usize = 100;
pub const MAX_JOB: usize = 100;
/// The longest name of a time zone has 32.
const MAX_ZONE: usize = 64;
/// How long a machine counts as in use after it said so. It says so again before that.
pub const PRESENT_FOR_MS: i64 = 12 * 60 * 1000;

/// What somebody is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Doing {
    pub emoji: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// When it is over, milliseconds since 1970. None: when the person clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

/// What a person says of themselves to the team.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct About {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Doing>,
    /// What they do on the team.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The time zone of the machine they were at last, such as `America/Sao_Paulo`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub zone: String,
    /// Until when they are told of nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<i64>,
}

/// Asks for [`PeopleNow`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PeopleGet {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PeopleNow {
    /// Who is at one of their machines.
    pub active: BTreeSet<String>,
    /// Who said something of themselves that still holds.
    pub about: BTreeMap<String, About>,
}

/// Whether the calling machine is in use. Said again while it is, before [`PRESENT_FOR_MS`] are over.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PresenceSet {
    pub active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StatusSet {
    /// None clears it.
    #[serde(default)]
    pub status: Option<Doing>,
}

/// What is not said stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProfileSet {
    /// Empty takes it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// 0: not paused any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<i64>,
}

impl Doing {
    pub fn check(&self) -> Res<()> {
        // `:party:` is one of the team's own.
        let word = self.emoji.contains(|c: char| c.is_ascii_alphabetic());
        let emoji = is_emoji(&self.emoji) && is_line(&self.emoji, 16) && !word;
        if !emoji && !is_named_emoji(&self.emoji) {
            return Err(ChatError::invalid("A status begins with one emoji."));
        }
        if !is_line(&self.text, MAX_STATUS) {
            return Err(ChatError::invalid(
                "A status is one line of at most 100 characters.",
            ));
        }
        check_moment(self.until)
    }
}

/// Whether it can be the name of a time zone. Whether there is one of that name is for who has the list of them.
pub fn is_zone(zone: &str) -> bool {
    !zone.is_empty()
        && zone.len() <= MAX_ZONE
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
}

impl About {
    /// The same without what is over at `now`, and without what nobody could have said by these rules.
    pub fn at(&self, now: i64) -> Self {
        let holds = |until: Option<i64>| until.is_none_or(|until| until > now);
        let status = self.status.as_ref();
        Self {
            status: status
                .filter(|s| holds(s.until) && s.check().is_ok())
                .cloned(),
            title: Some(&self.title)
                .filter(|t| is_line(t, MAX_JOB))
                .cloned()
                .unwrap_or_default(),
            zone: Some(&self.zone)
                .filter(|z| is_zone(z))
                .cloned()
                .unwrap_or_default(),
            paused_until: self
                .paused_until
                .filter(|until| *until > now && is_moment(*until)),
        }
    }
}

impl ProfileSet {
    pub fn check(&self) -> Res<()> {
        if self.title.as_ref().is_some_and(|t| !is_line(t, MAX_JOB)) {
            return Err(ChatError::invalid(
                "A title is one line of at most 100 characters.",
            ));
        }
        if self
            .zone
            .as_ref()
            .is_some_and(|z| !z.is_empty() && !is_zone(z))
        {
            return Err(ChatError::invalid("this is not the name of a time zone"));
        }
        check_moment(self.paused_until)
    }
}

fn check_moment(at: Option<i64>) -> Res<()> {
    if at.is_some_and(|at| !is_moment(at)) {
        return Err(ChatError::invalid("this time is too far away"));
    }
    Ok(())
}
