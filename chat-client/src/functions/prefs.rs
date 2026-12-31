//! What the person wants to be told of, and whether they are at this machine.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Empty, add};
use crate::chat::Chat;
use crate::notify;
use crate::now_ms;
use crate::personal::{Level, Prefs, Quiet};
use iii_chat_protocol::{ChatError, Res};

const MOST_KEYWORDS: usize = 50;
const LONGEST_KEYWORD: usize = 60;

/// The person's preferences, those they never set as they are then.
#[derive(Debug, Serialize, JsonSchema)]
struct PrefsView {
    /// Of which new messages they are told, where a conversation has no level of its own. `mentions`: direct messages,
    /// too.
    level: Level,
    /// Told as a mention when somebody writes one of them.
    keywords: Vec<String>,
    /// When they are told of nothing. Null: they never set it; `off`: not now.
    quiet: Option<Quiet>,
    /// They paused their notices until then, in milliseconds.
    paused_until: Option<i64>,
    /// They are shown as away whatever they do.
    away: bool,
    /// Notices make a sound.
    sound: bool,
    /// The links they send bring a title and a picture.
    previews: bool,
    /// How they sort their list; its pages know the names.
    sort: Option<String>,
    unread_only: bool,
}

impl From<Prefs> for PrefsView {
    fn from(prefs: Prefs) -> Self {
        Self {
            level: prefs.level.unwrap_or(Level::Mentions),
            keywords: prefs.keywords,
            quiet: prefs.quiet,
            paused_until: prefs.paused_until.filter(|until| *until > now_ms()),
            away: prefs.away,
            sound: prefs.sound.unwrap_or(true),
            previews: prefs.previews.unwrap_or(true),
            sort: prefs.sort,
            unread_only: prefs.unread_only.unwrap_or_default(),
        }
    }
}

/// What is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
struct PrefsInput {
    #[serde(default)]
    level: Option<Level>,
    /// All of them; an empty list takes them away.
    #[serde(default)]
    keywords: Option<Vec<String>>,
    /// Days 1 (Monday) to 7, and `22:00` to `08:00`, which can be on the next day. `off` keeps them for later.
    #[serde(default)]
    quiet: Option<Quiet>,
    /// In milliseconds; 0 takes notices again.
    #[serde(default)]
    paused_until: Option<i64>,
    #[serde(default)]
    away: Option<bool>,
    #[serde(default)]
    sound: Option<bool>,
    #[serde(default)]
    previews: Option<bool>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    unread_only: Option<bool>,
}

/// Each once, without what is only space.
fn keywords(all: &[String]) -> Res<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    for word in all {
        let word = iii_chat_protocol::entry::line(word, usize::MAX);
        if word.chars().count() > LONGEST_KEYWORD {
            return Err(ChatError::invalid(format!(
                "A keyword has at most {LONGEST_KEYWORD} characters."
            )));
        }
        let same = |k: &String| k.to_lowercase() == word.to_lowercase();
        if !word.is_empty() && !kept.iter().any(same) {
            kept.push(word);
        }
    }
    if kept.len() > MOST_KEYWORDS {
        return Err(ChatError::invalid(format!(
            "At most {MOST_KEYWORDS} keywords."
        )));
    }
    Ok(kept)
}

fn hours(mut quiet: Quiet) -> Res<Quiet> {
    let time = |text: &str| chrono::NaiveTime::parse_from_str(text, "%H:%M").is_ok();
    if !time(&quiet.from) || !time(&quiet.to) {
        return Err(ChatError::invalid("A time is like 22:00."));
    }
    if quiet.zone.parse::<chrono_tz::Tz>().is_err() {
        return Err(ChatError::invalid(format!(
            "\"{}\" is not a time zone",
            quiet.zone
        )));
    }
    quiet.days.retain(|day| (1..=7).contains(day));
    quiet.days.sort_unstable();
    quiet.days.dedup();
    Ok(quiet)
}

async fn set(chat: Arc<Chat>, input: PrefsInput) -> Res<PrefsView> {
    let session = chat.session()?;
    let words = input.keywords.as_deref().map(keywords).transpose()?;
    let quiet = input.quiet.map(hours).transpose()?;
    if input
        .paused_until
        .is_some_and(|until| until != 0 && until <= now_ms())
    {
        return Err(ChatError::invalid("That time has passed."));
    }
    let prefs = session.set_prefs(|prefs| {
        prefs.level = input.level.or(prefs.level);
        prefs.keywords = words.unwrap_or(std::mem::take(&mut prefs.keywords));
        prefs.quiet = quiet.or(prefs.quiet.take());
        prefs.paused_until = input
            .paused_until
            .or(prefs.paused_until)
            .filter(|until| *until > now_ms());
        prefs.away = input.away.unwrap_or(prefs.away);
        prefs.sound = input.sound.or(prefs.sound);
        prefs.previews = input.previews.or(prefs.previews);
        prefs.sort = input.sort.or(prefs.sort.take());
        prefs.unread_only = input.unread_only.or(prefs.unread_only);
    })?;
    Ok(prefs.into())
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UsedInput {
    /// Where the page is, such as `America/Sao_Paulo`.
    #[serde(default)]
    zone: Option<String>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::prefs::get",
        Some("See your chat preferences"),
        "What this person wants to be told of: their level, keywords and quiet hours, whether they paused their notices or show themselves as away. They are the same on all of their machines, and the team's server cannot read them.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let prefs = notify::prefs(&session.core());
            Ok(PrefsView::from(prefs))
        },
    );
    add(
        chat,
        "chat-client::prefs::set",
        Some("Change your chat preferences"),
        "Change what this person is told of, pause their notices (`paused_until`, 0 to take them again) or show them as away. What is left out stays as it is.",
        set,
    );
    add(
        chat,
        "chat-client::presence::set",
        None,
        "Internal: the person uses the ADE, or Team chat in the iii app, on this machine. The page says so at most once a minute; the team sees them as active for ten.",
        async |chat: Arc<Chat>, input: UsedInput| {
            chat.session()?.used(input.zone.as_deref(), now_ms())?;
            Ok(DONE)
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_are_kept_once_each() {
        let all = [" billing ", "", "Billing", "on  call"].map(String::from);
        assert_eq!(keywords(&all).unwrap(), ["billing", "on call"]);
        assert!(keywords(&["x".repeat(61)]).is_err());
        let many: Vec<String> = (0..51).map(|n| n.to_string()).collect();
        assert!(keywords(&many).is_err());
    }

    #[test]
    fn hours_are_checked() {
        let quiet = |from: &str, zone: &str| Quiet {
            days: vec![7, 9, 1, 1],
            from: from.into(),
            to: "08:00".into(),
            zone: zone.into(),
            off: false,
        };
        assert_eq!(hours(quiet("22:00", "Europe/Lisbon")).unwrap().days, [1, 7]);
        assert!(hours(quiet("22", "Europe/Lisbon")).is_err());
        assert!(hours(quiet("22:00", "Mars/Olympus")).is_err());
    }
}
