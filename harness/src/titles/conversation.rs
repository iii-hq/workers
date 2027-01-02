//! The part of a conversation that says what it is about, for a new title.
//!
//! Adapted from T3 Code (`threadTitleContext.ts`), Copyright (c) 2026 T3 Tools
//! Inc., MIT License; see NOTICE. What the person asked counts most: the first
//! message always, the later ones with an even share, then the latest replies.

use crate::clients::session::LoadedEntry;
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// What `router::title` reads of a conversation.
const MAX_CHARS: usize = 8_000;
const MAX_MESSAGE: usize = 2_000;
const MIN_LATER_MESSAGE: usize = 160;
/// Kept back from the person's messages, for the replies.
const FOR_REPLIES: usize = 2_000;
const OMITTED: &str = "[Earlier content truncated]\n\n";
const CUT: &str = "\n[Content truncated]\n";

struct Section {
    prefix: &'static str,
    text: String,
    /// What is shown of it; empty while it is left out.
    shown: String,
}

impl Section {
    fn new(prefix: &'static str, content: &[ContentBlock]) -> Option<Self> {
        let mut text = words(content).trim().to_string();
        let files: Vec<&str> = content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::File { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        if !files.is_empty() {
            let gap = if text.is_empty() { "" } else { "\n" };
            text.push_str(&format!("{gap}[Attachments: {}]", files.join(", ")));
        }
        (!text.is_empty()).then(|| Self {
            prefix,
            text,
            shown: String::new(),
        })
    }

    fn is_user(&self) -> bool {
        self.prefix == USER
    }

    /// Show up to `budget` characters, heading and gap included, and take them
    /// from `left`. A section already shown stays as it is.
    fn show(&mut self, budget: usize, left: &mut usize) {
        let around = self.prefix.len() + 2;
        let limit = budget.min(*left).saturating_sub(around);
        if self.shown.is_empty() && limit > CUT.len() {
            self.shown = without_middle(&self.text, limit);
            *left -= self.shown.chars().count() + around;
        }
    }

    /// Show more of a section that was cut, as far as there is room.
    fn grow(&mut self, left: &mut usize) {
        if !self.shown.is_empty() {
            let before = self.shown.chars().count();
            self.shown = without_middle(&self.text, before + *left);
            *left -= self.shown.chars().count() - before;
        }
    }
}

const USER: &str = "USER:\n";
const ASSISTANT: &str = "ASSISTANT:\n";

/// `None` when nobody said anything.
pub fn text_of(entries: &[LoadedEntry]) -> Option<String> {
    let mut sections: Vec<Section> = entries.iter().filter_map(section).collect();
    let mut left = MAX_CHARS - OMITTED.len();

    if let Some(first) = sections.iter_mut().find(|section| section.is_user()) {
        first.show(MAX_MESSAGE, &mut left);
    }
    let later = sections
        .iter()
        .filter(|section| section.is_user() && section.shown.is_empty())
        .count();
    let share = (left.saturating_sub(FOR_REPLIES) / later.max(1)).max(MIN_LATER_MESSAGE);
    for section in sections
        .iter_mut()
        .rev()
        .filter(|section| section.is_user())
    {
        let budget = MAX_MESSAGE.min(share).min(left.saturating_sub(FOR_REPLIES));
        section.show(budget, &mut left);
    }
    for section in sections
        .iter_mut()
        .rev()
        .filter(|section| !section.is_user())
    {
        section.show(MAX_MESSAGE, &mut left);
    }
    for users in [true, false] {
        for section in sections
            .iter_mut()
            .rev()
            .filter(|section| section.is_user() == users)
        {
            section.grow(&mut left);
        }
    }

    let whole = sections.iter().all(|section| section.shown == section.text);
    let shown: Vec<String> = sections
        .iter()
        .filter(|section| !section.shown.is_empty())
        .map(|section| format!("{}{}", section.prefix, section.shown))
        .collect();
    let omitted = if whole { "" } else { OMITTED };
    (!shown.is_empty()).then(|| format!("{omitted}{}", shown.join("\n\n")))
}

/// The last `count` messages in full, as far as each fits: what a next message
/// would answer. `None` when nobody said anything.
pub fn last_words(entries: &[LoadedEntry], count: usize) -> Option<String> {
    let mut shown: Vec<String> = entries
        .iter()
        .rev()
        // Another chat's agent can name this chat, but its words aren't the person's.
        .filter(|entry| entry.sender.is_none())
        .filter_map(section)
        .take(count)
        .map(|section| {
            let text = without_middle(&section.text, MAX_MESSAGE);
            format!("{}{text}", section.prefix)
        })
        .collect();
    shown.reverse();
    (!shown.is_empty()).then(|| shown.join("\n\n"))
}

/// An observer's notification, a child's report or another session's message:
/// not what the person asked.
pub(super) fn notified(entry: &LoadedEntry) -> bool {
    entry
        .origin
        .as_ref()
        .is_some_and(|origin| origin["notification"] == true)
}

fn section(entry: &LoadedEntry) -> Option<Section> {
    match entry.message.as_ref()? {
        AgentMessage::User(user) if !notified(entry) => Section::new(USER, &user.content)
            .filter(|section| crate::compaction::parse(&section.text).is_none()),
        AgentMessage::Assistant(assistant) => Section::new(ASSISTANT, &assistant.content),
        _ => None,
    }
}

/// `text` in at most `max` characters, its middle cut out.
fn without_middle(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.into();
    }
    let kept = max.saturating_sub(CUT.len());
    let tail = kept / 2;
    let head: String = text.chars().take(kept - tail).collect();
    let tail: String = text.chars().skip(count - tail).collect();
    format!("{head}{CUT}{tail}")
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn said(role: &str, text: &str) -> Value {
        let mut message = json!({ "role": role, "timestamp": 1,
            "content": [{ "type": "text", "text": text }] });
        if role == "assistant" {
            message["stop_reason"] = json!("end");
            message["model"] = json!("m");
            message["provider"] = json!("p");
        }
        json!({ "entry_id": "e", "message": message })
    }

    fn text(entries: Vec<Value>) -> Option<String> {
        let entries: Vec<LoadedEntry> = entries
            .into_iter()
            .map(|entry| serde_json::from_value(entry).unwrap())
            .collect();
        text_of(&entries)
    }

    #[test]
    fn a_short_conversation_is_whole() {
        let mut notified = said("user", "The build is ready");
        notified["origin"] = json!({ "notification": true });
        let mut file = said("user", "");
        file["message"]["content"] = json!([{ "type": "file", "attachment_id": "a",
            "name": "plan.pdf", "mime": "application/pdf", "size": 1 }]);
        assert_eq!(
            text(vec![
                said("user", "Fix the login"),
                notified,
                said("assistant", "Done."),
                said("user", "/compact"),
                file,
            ])
            .as_deref(),
            Some("USER:\nFix the login\n\nASSISTANT:\nDone.\n\nUSER:\n[Attachments: plan.pdf]")
        );
        assert_eq!(text(vec![said("user", " ")]), None);
        // Where the words mention a file, they have its name.
        let mut mention = said("user", "");
        mention["message"]["content"] = json!([
            { "type": "text", "text": "Sum up @attachment(id=\"a\")" },
            { "type": "file", "attachment_id": "a",
                "name": "plan.pdf", "mime": "application/pdf", "size": 1 }]);
        assert_eq!(
            text(vec![mention]).as_deref(),
            Some("USER:\nSum up plan.pdf\n[Attachments: plan.pdf]")
        );
    }

    #[test]
    fn a_long_one_keeps_every_request_and_fits() {
        let mut entries = vec![said("user", &format!("FIRST {}", "é".repeat(9_000)))];
        for n in 0..10 {
            entries.push(said("assistant", &"r".repeat(5_000)));
            entries.push(said("user", &format!("ASK{n} {}", "a".repeat(3_000))));
        }
        let text = text(entries).unwrap();
        assert!(text.starts_with("[Earlier content truncated]\n\nUSER:\nFIRST"));
        for n in 0..10 {
            assert!(text.contains(&format!("ASK{n} ")), "{n}");
        }
        assert!(text.contains("ASSISTANT:\nr"));
        assert!(
            text.chars().count() <= MAX_CHARS,
            "{}",
            text.chars().count()
        );
    }

    #[test]
    fn one_long_message_uses_the_room_there_is() {
        let text = text(vec![said("user", &"x".repeat(20_000))]).unwrap();
        let count = text.chars().count();
        assert!((MAX_CHARS - 10..=MAX_CHARS).contains(&count), "{count}");
    }
}
