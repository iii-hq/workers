//! A message that is passed on to another conversation.
//!
//! Its words stand in the text as a quote, under what the person says about
//! it, so a chat that does not know of forwarding shows them, too. Files
//! belong to one conversation, so they are sent again: the key of one never
//! leaves the conversation it is of.

use iii_chat_protocol::conversation::Conversation;
use iii_chat_protocol::entry::{Content, Forward, MAX_TEXT, Preview, Text};
use iii_chat_protocol::parts::{Voice, ending, said, spoken, with_ending};
use iii_chat_protocol::{ChatError, Res};

use crate::core::Core;
use crate::session::Session;
use crate::store::{Item, Message, More, Store, to_json};

/// How much of a message a quote in a field shows.
const QUOTE_LINES: usize = 12;
const QUOTE_CHARS: usize = 1_000;

/// Words as a quote in Markdown.
fn quote(words: &str) -> String {
    let line = |line: &str| match line {
        "" => ">".to_owned(),
        line => format!("> {line}"),
    };
    words.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// The first `most` characters, with a mark where something was left out.
pub(crate) fn first(words: &str, most: usize) -> String {
    if words.chars().count() <= most {
        return words.to_owned();
    }
    let kept: String = words.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// The text of a message that passes another one on: what is said about it, then its words. [`split`] parts them again.
pub fn compose(note: &str, words: &str) -> String {
    let (note, words) = (note.trim(), words.trim_end());
    let text = |words: &str| {
        let parts = [note.to_owned(), quote(words)];
        let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join("\n\n")
    };
    // So that a quote at the end of the note is not taken for the words.
    if words.is_empty() && note.lines().last().is_some_and(|l| l.starts_with('>')) {
        return format!("{note}\n\n>");
    }
    let whole = text(words);
    let over = whole.chars().count().saturating_sub(MAX_TEXT);
    if over == 0 {
        return whole;
    }
    // Nothing is lost for who can open the message itself.
    text(&first(words, words.chars().count().saturating_sub(over)))
}

/// What is said about a message that was passed on, and its words.
pub fn split(text: &str) -> (String, String) {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let words = lines.iter().rev().take_while(|line| line.starts_with('>'));
    let (note, words) = lines.split_at(lines.len() - words.count());
    let bare = |line: &&str| {
        let line = line.strip_prefix('>').unwrap_or(line);
        line.strip_prefix(' ').unwrap_or(line).to_owned()
    };
    let words: Vec<String> = words.iter().map(bare).collect();
    (note.join("\n").trim_end().to_owned(), words.join("\n"))
}

/// What a message says, without what somebody said when they passed it on.
fn words(message: &Message) -> String {
    match &message.more.forward {
        Some(_) => split(&message.text).1,
        None => message.text.clone(),
    }
}

/// The words of a message as they stand in the quote of who passes it on. Its question stays among them, before what
/// stands for the cards and the voice: only these go along, and are cut off again.
fn passed_on(message: &Message) -> String {
    let (words, more) = (words(message), &message.more);
    if more.ask.is_none() {
        return words;
    }
    let asked = with_ending(
        said(&words, &more.ending()),
        &spoken(more.ask.as_ref(), &[]),
    );
    with_ending(&asked, &ending(None, &more.things, more.voice.as_ref()))
}

/// A message for the field, to answer it by: its first words, or the names of its files, and the link to it.
pub fn quoted(message: &Message, link: &str) -> String {
    let mut words = words(message);
    // What is quoted is what this person said. The words they passed on are another's.
    let note = message
        .more
        .forward
        .as_ref()
        .map(|_| split(&message.text).0);
    if let Some(note) = note.filter(|note| !note.is_empty()) {
        words = note;
    }
    if words.trim().is_empty() {
        let names = message
            .files
            .iter()
            .map(|f| crate::session::file_name(&f.name));
        words = names.collect::<Vec<_>>().join(", ");
    }
    let lines: Vec<&str> = words.lines().collect();
    let mut few = lines[..lines.len().min(QUOTE_LINES)].join("\n");
    if lines.len() > QUOTE_LINES {
        few.push('…');
    }
    format!("{}\n{link}\n\n", quote(&first(&few, QUOTE_CHARS)))
}

impl Core {
    /// The text of a message as whoever reads it here should have it. Whoever can read what was passed on goes by it,
    /// and not by what the one who passed it on says it was. It is for this person's screen alone: the original may be
    /// of a private conversation, and say something else by now.
    pub(crate) fn text_of(&self, message: &Message) -> Res<String> {
        let Some(from) = &message.more.forward else {
            return Ok(message.text.clone());
        };
        Ok(match self.store.message(&from.message)? {
            Some(first) if first.deleted => split(&message.text).0,
            Some(first) => compose(&split(&message.text).0, &passed_on(&first)),
            None => message.text.clone(),
        })
    }
}

impl Store {
    /// The words and the files of a message that was deleted go from the messages here that passed it on, too. Answers
    /// those, each with its conversation.
    pub(crate) fn empty_copies(&self, original: &str) -> Res<Vec<(String, String)>> {
        let copies: Vec<String> = self.rows(
            "SELECT id FROM copies WHERE original = ?1",
            [original],
            |r| r.get(0),
        )?;
        let mut changed = Vec::new();
        for id in copies {
            let Some(copy) = self.message(&id)?.filter(|m| !m.deleted) else {
                continue;
            };
            let note = split(&copy.text).0;
            // The cards and the voice were of the message that is gone.
            let more = More {
                ask: None,
                things: Vec::new(),
                voice: None,
                ..copy.more.clone()
            };
            if note == copy.text && more == copy.more && copy.all_files().next().is_none() {
                continue;
            }
            self.run(
                "UPDATE messages SET text = ?2, more = ?3, files = '[]', previews = '[]' WHERE id = ?1",
                [&id, &note, &to_json(&more)?],
            )?;
            self.index(&id, &note, &[])?;
            self.drop_files(&copy);
            changed.push((copy.conversation, id));
        }
        Ok(changed)
    }

    /// Notes that a message, which just came or was changed, passes another on. When that was deleted, the same.
    pub(crate) fn note_copy(&self, copy: &Message) -> Res<()> {
        let Some(from) = &copy.more.forward else {
            return Ok(());
        };
        self.run(
            "INSERT OR IGNORE INTO copies (original, id) VALUES (?1, ?2)",
            [&from.message, &copy.id],
        )?;
        let gone = self.message(&from.message)?.is_some_and(|m| m.deleted);
        if gone {
            self.empty_copies(&from.message)?;
        }
        Ok(())
    }
}

impl Session {
    /// Who wrote a message first, and where. One that was passed on before keeps its first author.
    fn origin(&self, message: &Message, to: &Conversation) -> Res<Forward> {
        let own = |m: &Message| Forward {
            conversation: m.conversation.clone(),
            message: m.id.clone(),
            person: m.person.clone(),
            at: m.at,
        };
        let from = if let Some(first) = &message.more.forward {
            let here = self.core().store.message(&first.message)?;
            if here.as_ref().is_some_and(|m| m.deleted) {
                return Err(ChatError::new("NOT_FOUND", "The message was deleted."));
            }
            here.as_ref().map_or_else(|| first.clone(), own)
        } else {
            own(message)
        };
        // The id of a private conversation says who is in it to whoever tries the names.
        let open = self
            .conversation(&from.conversation)
            .is_ok_and(|c| !c.kind.sealed());
        let tells = open || from.conversation == to.id;
        Ok(Forward {
            conversation: if tells {
                from.conversation
            } else {
                String::new()
            },
            ..from
        })
    }

    /// Passes a message on to a conversation, with its files. `id` is the one it has there: with the same, it is sent
    /// once.
    pub async fn forward(
        &self,
        message: &Message,
        to: &str,
        id: String,
        note: &str,
        agent: bool,
        max_file: u64,
    ) -> Res<String> {
        if self.knows(&id)? {
            return Ok(id);
        }
        // Before anything is sent for it.
        let conversation = self.may_write(to)?;
        let from = self.origin(message, &conversation)?;
        let mut voice = message.more.voice.clone();
        let mut sent = Vec::new();
        let mut files = Vec::new();
        for file in &message.files {
            let again = self.send_again(message, &file.id, to, max_file).await?;
            // The sound has another id there.
            voice = voice.map(|voice| match voice.file == file.id {
                true => Voice {
                    file: again.id.clone(),
                    ..voice
                },
                false => voice,
            });
            sent.push(again.id.clone());
            files.push(again);
        }
        let mut previews = Vec::new();
        for preview in &message.previews {
            let image = match &preview.image {
                // It does without its picture.
                Some(image) => self.send_again(message, &image.id, to, max_file).await.ok(),
                None => None,
            };
            sent.extend(image.iter().map(|image| image.id.clone()));
            previews.push(Preview {
                image,
                ..preview.clone()
            });
        }
        let content = Content::Text(Text {
            text: compose(note, &passed_on(message)),
            previews,
            forward: Some(from),
            // Not its question: the answers are where it was asked. Its words are in the quote, as all the others are.
            things: message.more.things.clone(),
            voice,
            ..self.content(note, None, files, agent)
        });
        let id = self.queue_as(id, to, Item::Content { content })?;
        for file in &sent {
            self.core().store.drop_upload(file)?;
        }
        Ok(id)
    }

    async fn send_again(
        &self,
        message: &Message,
        file: &str,
        to: &str,
        max: u64,
    ) -> Res<iii_chat_protocol::entry::FileRef> {
        let (file, data) = self.get_file(&message.id, file).await?;
        let size = file.width.zip(file.height);
        self.put_file(to, &file.name, &file.mime, size, &data, max)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_come_back_as_they_were() {
        for (note, words) in [
            ("Good news.", "We can say yes to both.\n\n- one\n- two"),
            ("", "one line"),
            ("> a quote of my own", "> and one in the words\n\nafter it"),
            ("two\n\nparts", "```rust\nlet a = 1;\n\n    let b = 2;\n```"),
            ("only files", ""),
            ("see\n> a quote of my own", ""),
        ] {
            let text = compose(note, words);
            assert_eq!(split(&text), (note.to_owned(), words.to_owned()), "{text}");
        }
        assert_eq!(compose("See", "a\n\nb"), "See\n\n> a\n>\n> b");
    }

    #[test]
    fn what_does_not_fit_is_cut_and_says_so() {
        let text = compose("A note", &"word\n".repeat(MAX_TEXT / 5));
        assert!(text.chars().count() <= MAX_TEXT, "{}", text.chars().count());
        let (note, words) = split(&text);
        assert_eq!(note, "A note");
        assert!(words.ends_with('…'));
    }
}
