//! A skill of the person's, handed to Claude Code as one of its own.
//!
//! In a message of the Chat a skill is a text block with all of its text. When
//! Claude Code has that very skill, it loads it better itself: it fills in the
//! arguments and knows the skill's folder. It does so only for a `/name` that
//! starts the **last** text block (tried on 2.1.357; in front of another block
//! it reads the name as plain words and says nothing). So the message goes
//! first, whole, and the command after it, as T3 Code does.
//!
//! Loaded that way a skill can do more than its text says, without a question
//! to the person: `allowed-tools` lets Claude use tools unasked, `hooks` and
//! `` !`command` `` run programs. Such a skill keeps going as text.
//!
//! Pure: who calls it reads the files.

use serde_json::{Value, json};
use serde_yaml_ng::{Mapping, Value as Yaml};

/// A skill as Claude Code has it. Of a name that several folders have, all of
/// them: which one Claude Code takes is its own affair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// What is typed after the `/`: the name of the skill's folder.
    pub name: String,
    /// Its `SKILL.md`, whole.
    pub file: String,
}

/// What Claude Code only shows or passes over. A field that isn't here could
/// do something, also one a later version adds.
const HARMLESS: [&str; 18] = [
    "name",
    "title",
    "description",
    "when_to_use",
    "argument-hint",
    "arguments",
    "disable-model-invocation",
    "user-invocable",
    "metadata",
    "license",
    "compatibility",
    "version",
    "author",
    "tags",
    "type",
    "function_id",
    "triggers",
    "requires",
];

const SKILL_OPENS: &str = "<skill id=\"";
/// How the words name a skill picked from the menu.
const MENTION: &str = "/skill:";

/// The blocks to send for a message with a skill Claude Code has itself, the
/// command last. `None`: the message goes as it is. Of several skills the last
/// one it can load becomes the command, the others stay text.
pub fn blocks(content: &[Value], known: &[Known]) -> Option<Vec<Value>> {
    let texts: Vec<(usize, &str)> = content
        .iter()
        .enumerate()
        .filter(|(_, block)| block["type"] == "text")
        .filter_map(|(at, block)| Some((at, block["text"].as_str()?)))
        .collect();
    let (skill_at, id, name) = texts.iter().rev().find_map(|&(at, text)| {
        let (id, body) = read(text)?;
        let name = name_of(id);
        is_the_same(known, name, body).then_some((at, id, name))
    })?;
    // The person's words, not what the Chat put beside them (`<skill …>`).
    let words: Vec<(usize, &str)> = texts
        .into_iter()
        .filter(|(_, text)| !text.trim().is_empty() && !text.starts_with('<'))
        .collect();
    // A command of the person's own would be plain words in front of this one.
    if words
        .iter()
        .any(|(_, text)| is_command(text) && !text.trim_start().starts_with(MENTION))
    {
        return None;
    }

    let mention = format!("{MENTION}{id}");
    let named = words.iter().find_map(|&(at, text)| {
        let start = find_mention(text, &mention)?;
        Some((at, &text[..start], &text[start + mention.len()..]))
    });
    let arguments = match (named, words.first()) {
        (Some((_, _, after)), _) => after,
        // Asked for in words of their own: all of them are the arguments.
        (None, Some(&(_, text))) => text,
        (None, None) => "",
    };
    let command = with_arguments(name, arguments);

    let mut sent = Vec::with_capacity(content.len());
    for (at, block) in content.iter().enumerate() {
        match named {
            _ if at == skill_at => {}
            // The command says all of it.
            Some((named_at, before, _)) if named_at == at && before.trim().is_empty() => {}
            Some((named_at, before, after)) if named_at == at => {
                let text = format!("{before}/{name}{after}");
                sent.push(json!({ "type": "text", "text": text }));
            }
            _ => sent.push(block.clone()),
        }
    }
    sent.push(json!({ "type": "text", "text": command }));
    Some(sent)
}

/// Whether the message ends in a command. Claude Code runs one as a turn of its
/// own, so it can't join a turn that runs.
pub fn needs_own_turn(content: &[Value]) -> bool {
    let is_text = |block: &&Value| block["type"] == "text";
    let last = content.iter().rev().find(is_text);
    last.and_then(|block| block["text"].as_str())
        .is_some_and(is_command)
}

/// A path is none: `/Users/ada/notes.md is wrong`.
fn is_command(text: &str) -> bool {
    let word = text.split_whitespace().next().unwrap_or_default();
    word.strip_prefix('/').is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_alphabetic()) && !name.contains('/')
    })
}

/// A skill's block: its id and its own text, without what the client wrote
/// around it. A block that only says that the skill was loaded before has none.
fn read(block: &str) -> Option<(&str, &str)> {
    let (id, rest) = block.strip_prefix(SKILL_OPENS)?.split_once("\">")?;
    let inner = rest.trim_end().strip_suffix("</skill>")?.trim();
    let (lead, body) = inner.split_once("\n\n")?;
    if !lead.starts_with("This skill is already loaded.") {
        return None;
    }
    let body = match body.rfind("\n\nSkill base directory: ") {
        Some(end) => &body[..end],
        None => body,
    };
    Some((id, body))
}

/// The folder a skill's id names: `babysit-pr` of `team/babysit-pr/index`.
fn name_of(id: &str) -> &str {
    let id = id.strip_suffix("/index").unwrap_or(id);
    id.rsplit('/').next().unwrap_or(id)
}

/// Whether every skill Claude Code has by this name is the one of the message,
/// and does nothing but give its text.
fn is_the_same(known: &[Known], name: &str, body: &str) -> bool {
    let mut of_name = known.iter().filter(|skill| skill.name == name).peekable();
    of_name.peek().is_some()
        && of_name.all(|skill| {
            let file = skill.file.replace("\r\n", "\n");
            let Some((fields, text)) = front_matter(&file) else {
                return false;
            };
            text.trim() == body.replace("\r\n", "\n").trim()
                && is_harmless(&fields, name)
                && !runs_programs(text)
        })
}

/// The fields and the text of a `SKILL.md`. `None` when the fields can't be
/// read: Claude Code would go on without them, and nobody knows what they say.
fn front_matter(file: &str) -> Option<(Mapping, &str)> {
    let Some(rest) = file.strip_prefix("---\n") else {
        return Some((Mapping::new(), file));
    };
    let (fields, text) = match rest.split_once("\n---\n") {
        Some(parts) => parts,
        None => (rest.strip_suffix("\n---")?, ""),
    };
    match serde_yaml_ng::from_str::<Yaml>(fields).ok()? {
        Yaml::Mapping(fields) => Some((fields, text)),
        Yaml::Null => Some((Mapping::new(), text)),
        _ => None,
    }
}

fn is_harmless(fields: &Mapping, name: &str) -> bool {
    fields.iter().all(|(field, value)| match field.as_str() {
        // Another name than its folder's: which of them it hears to isn't sure.
        Some("name") => value.as_str() == Some(name),
        // "false": Claude Code doesn't run its `/name`.
        Some("user-invocable") => value.as_bool() == Some(true),
        Some(field) => HARMLESS.contains(&field),
        None => false,
    })
}

/// `` !`command` `` and a block that opens with `` ```! `` run while the skill
/// is loaded.
fn runs_programs(text: &str) -> bool {
    text.contains("!`") || text.contains("```!")
}

/// Where the words name this skill, and not one whose id only starts alike.
fn find_mention(text: &str, mention: &str) -> Option<usize> {
    text.match_indices(mention).map(|(at, _)| at).find(|&at| {
        let before = text[..at].chars().next_back();
        let after = &text[at + mention.len()..];
        let mut after = after.chars();
        let goes_on = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
        let ends = match after.next() {
            // The full stop of a sentence, or one inside a longer id.
            Some('.') => !after.next().is_some_and(goes_on),
            Some(c) => !goes_on(c),
            None => true,
        };
        ends && before.is_none_or(|c| c.is_whitespace() || c == '(')
    })
}

/// `/name` and what follows. Claude Code ends the name at a space, so a comma
/// right behind it must not become part of it.
fn with_arguments(name: &str, arguments: &str) -> String {
    let arguments = arguments.trim_end();
    let gap = match arguments.chars().next() {
        Some(c) if !c.is_whitespace() => " ",
        _ => "",
    };
    format!("/{name}{gap}{arguments}")
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;
