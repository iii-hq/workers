//! What is asked of Slack's search, and which of its matches count.
//!
//! `search.messages` takes one question at a time and has no "or", so what is
//! for a person takes two, asked in turns: where they take part (direct
//! messages, group DMs and threads), and where they are mentioned. Slack
//! documents `with:` for its search field and its newer search
//! (<https://docs.slack.dev/reference/methods/assistant.search.context/>) and
//! nothing about searching for a mention, so every match is checked. Whether
//! the person takes part in a thread, only the thread itself can tell.

use serde_json::Value;

use super::look::text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// What this user writes.
    By(String),
    /// What others write where the person behind the user token takes part.
    WithMe,
    /// What others write that mentions them.
    MentionsMe,
}

/// What is for the person where a match was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Theirs {
    /// Only what mentions them.
    Mentions,
    /// All of a thread, if they take part in it.
    IfTheyTakePart,
    /// All of a direct conversation.
    All,
}

impl Question {
    /// `me` is the person behind the user token.
    pub fn query(&self, me: &str) -> String {
        match self {
            Self::By(user) => format!("from:<@{user}>"),
            Self::WithMe => format!("with:<@{me}> -from:<@{me}>"),
            Self::MentionsMe => format!("<@{me}> -from:<@{me}>"),
        }
    }

    /// Whether the match `found` answers the question. None when only its
    /// thread can tell.
    pub fn is_answered_by(&self, found: &Value, me: &str) -> Option<bool> {
        if matches!(self, Self::By(_)) || mentions(found, me) {
            return Some(true);
        }
        match self.theirs(found) {
            Theirs::All => Some(true),
            Theirs::IfTheyTakePart => None,
            Theirs::Mentions => Some(false),
        }
    }

    /// What is for the person where `found` was written.
    pub fn theirs(&self, found: &Value) -> Theirs {
        let channel = &found["channel"];
        let direct = channel["is_im"] == true
            || channel["is_mpim"] == true
            || text(channel, "id").is_some_and(|id| id.starts_with('D'));
        match self {
            Self::WithMe if direct => Theirs::All,
            Self::WithMe if thread_of(found).is_some() => Theirs::IfTheyTakePart,
            _ => Theirs::Mentions,
        }
    }
}

/// Whether `user` wrote the first message of a thread or an answer in it.
/// Slack names at most five of those who answered, so the answers count too.
pub fn takes_part(thread: &[Value], user: &str) -> bool {
    thread.iter().any(|message| {
        let mut named = message["reply_users"].as_array().into_iter().flatten();
        text(message, "user") == Some(user) || named.any(|name| name == user)
    })
}

/// Whether a message mentions `user` by name; `@here`, `@channel` and user
/// groups do not.
pub fn mentions(message: &Value, user: &str) -> bool {
    let words = text(message, "text").unwrap_or_default();
    // Some clients write the name into the mention.
    words.contains(&format!("<@{user}>")) || words.contains(&format!("<@{user}|"))
}

/// The thread a message answers in. A match names it only in its link.
pub fn thread_of(message: &Value) -> Option<&str> {
    let in_link = || {
        let link = text(message, "permalink")?;
        link.split_once("thread_ts=")?.1.split('&').next()
    };
    text(message, "thread_ts")
        .or_else(in_link)
        .filter(|thread| Some(*thread) != text(message, "ts"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_match_counts_only_when_it_is_for_the_person() {
        let with = |found: Value| Question::WithMe.is_answered_by(&found, "UME");
        let dm = json!({ "channel": { "id": "D1" }, "ts": "10.1" });
        assert_eq!(with(dm), Some(true));
        let group = json!({ "channel": { "id": "G1", "is_mpim": true }, "ts": "10.1" });
        assert_eq!(with(group), Some(true));
        let link = "https://acme.slack.com/archives/C1/p102?thread_ts=10.1&cid=C1";
        let mut reply = json!({ "channel": { "id": "C1" }, "ts": "10.2", "permalink": link });
        assert_eq!(with(reply.clone()), None, "the thread has to tell");
        reply["text"] = json!("<@UME> look");
        assert_eq!(with(reply), Some(true));
        let hello = json!({ "channel": { "id": "C1" }, "ts": "10.1", "text": "hello" });
        assert_eq!(
            with(hello),
            Some(false),
            "a message in a channel is for everybody"
        );

        let mention = |words: &str| {
            let found = json!({ "channel": { "id": "C1" }, "ts": "10.1", "text": words });
            Question::MentionsMe.is_answered_by(&found, "UME") == Some(true)
        };
        assert!(mention("<@UME> look") && mention("ask <@UME|me>"));
        assert!(!mention("UME") && !mention("<@UMEL> look") && !mention("<!here>"));
    }

    #[test]
    fn a_mention_in_a_thread_does_not_make_the_thread_theirs() {
        let found = json!({ "channel": { "id": "C1" }, "ts": "10.2", "thread_ts": "10.1", "text": "<@UME>" });
        assert_eq!(Question::WithMe.theirs(&found), Theirs::IfTheyTakePart);
        assert_eq!(Question::MentionsMe.theirs(&found), Theirs::Mentions);
    }

    #[test]
    fn who_wrote_in_a_thread_takes_part_in_it() {
        let by = |user: &str| json!({ "user": user, "ts": "10.1", "text": "<@UME>" });
        assert!(takes_part(&[by("UME"), by("U1")], "UME"));
        assert!(takes_part(&[by("U1"), by("U2"), by("UME")], "UME"));
        let mut first = by("U1");
        first["reply_users"] = json!(["U2", "UME"]);
        assert!(takes_part(&[first], "UME"));
        assert!(
            !takes_part(&[by("U1"), by("U2")], "UME"),
            "a mention is not enough"
        );
    }
}
