//! A file's name where a message's words hold its token.
//!
//! The apps draw `@attachment(id="a_…")` in a message as a chip with the
//! file's name. Whoever else reads the words gets the name there too: the
//! model ([`place`]), and titles, previews and records of the conversation
//! ([`words`]). The transcript keeps the tokens.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use mention_contract::{MentionRef, parse_prose_mention_spans};
use serde_json::Value;

use super::content::{ContentBlock, attachment_note, escape_xml_attribute};

const MENTION: &str = "attachment";

/// The names of files, by attachment id.
pub type FileNames = HashMap<String, String>;

/// Adds the files `blocks` carry to `names`.
pub fn collect(blocks: &[ContentBlock], names: &mut FileNames) {
    for block in blocks {
        if let ContentBlock::File {
            attachment_id,
            name,
            ..
        } = block
        {
            names.insert(attachment_id.clone(), name.clone());
        }
    }
}

/// The model-bound copy of a message's `blocks`, `None` when its words hold
/// no token: such a message goes on reaching the model as it always did, or
/// every conversation would lose its cached prefix.
///
/// A token becomes its file's name. When the message carries one of the
/// files its words name, the `<attachment>` note of each picture stands right
/// before the picture, whatever order the blocks came in, and says which of
/// the message's pictures it is: many providers send the pictures after all
/// the text. `earlier` names the files of earlier messages. The files with no
/// picture stay for [`ContentBlock::strip_files`].
pub fn place(
    blocks: &[ContentBlock],
    session_id: Option<&str>,
    earlier: &FileNames,
) -> Option<Vec<ContentBlock>> {
    let mentioned: HashSet<String> = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(tokens(text)),
            _ => None,
        })
        .flatten()
        .map(|(_, token)| token.id)
        .collect();
    if mentioned.is_empty() {
        return None;
    }
    let mut carried = FileNames::new();
    collect(blocks, &mut carried);
    let pictures: Vec<Option<&str>> = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Image { attachment_id, .. } => Some(attachment_id.as_deref()),
            _ => None,
        })
        .collect();
    let has_picture = |id: &str| pictures.contains(&Some(id));
    let told_apart = mentioned
        .iter()
        .any(|id| carried.contains_key(id) || has_picture(id));
    let mut placed = Vec::with_capacity(blocks.len());
    let mut number = 0;
    for block in blocks {
        match block {
            ContentBlock::Text { text } => {
                placed.push(ContentBlock::text(named(text, &carried, earlier)));
            }
            // Its note goes with its picture.
            ContentBlock::File { attachment_id, .. }
                if told_apart && has_picture(attachment_id) => {}
            ContentBlock::Image {
                mime,
                data,
                attachment_id,
            } if told_apart => {
                number += 1;
                if let Some(id) = attachment_id {
                    let which = which_picture(number, pictures.len());
                    placed.push(picture_note(blocks, id, mime, &which, session_id));
                }
                placed.push(ContentBlock::Image {
                    mime: mime.clone(),
                    data: data.clone(),
                    attachment_id: None,
                });
            }
            other => placed.push(other.clone()),
        }
    }
    Some(placed)
}

/// [`place`] over the wire form of the blocks, for a message that did not
/// come through the window.
pub fn place_wire(content: &Value, session_id: Option<&str>) -> Option<Value> {
    content
        .as_array()?
        .iter()
        .find(|block| block["type"] == "file" || block["attachment_id"].is_string())?;
    let blocks: Vec<ContentBlock> = serde_json::from_value(content.clone()).ok()?;
    serde_json::to_value(place(&blocks, session_id, &FileNames::new())?).ok()
}

/// What a message says ([`ContentBlock::join_text`]), with the names of the
/// files it carries as [`place`] writes them.
pub fn words(blocks: &[ContentBlock]) -> String {
    let mut carried = FileNames::new();
    collect(blocks, &mut carried);
    named(
        &ContentBlock::join_text(blocks),
        &carried,
        &FileNames::new(),
    )
    .into_owned()
}

/// A message's `blocks` for a record of the conversation that holds only
/// text: names for the tokens and, as the words then no longer hold the id a
/// file is read by, the id beside the name of each `file` block.
pub fn listed<'a>(blocks: &'a [ContentBlock], earlier: &FileNames) -> Cow<'a, [ContentBlock]> {
    let mut carried = FileNames::new();
    collect(blocks, &mut carried);
    let changes = |block: &ContentBlock| match block {
        ContentBlock::Text { text } => matches!(named(text, &carried, earlier), Cow::Owned(_)),
        _ => false,
    };
    if !blocks.iter().any(changes) {
        return Cow::Borrowed(blocks);
    }
    let listed = blocks.iter().map(|block| match block {
        ContentBlock::Text { text } => ContentBlock::text(named(text, &carried, earlier)),
        ContentBlock::File {
            attachment_id,
            name,
            mime,
            size,
        } => ContentBlock::File {
            attachment_id: attachment_id.clone(),
            name: with_id(&written(name, true), attachment_id),
            mime: mime.clone(),
            size: *size,
        },
        other => other.clone(),
    });
    Cow::Owned(listed.collect())
}

/// The attachment tokens of `text`, none inside code.
fn tokens(text: &str) -> Vec<(std::ops::Range<usize>, MentionRef)> {
    if !text.contains("@attachment(") {
        return Vec::new();
    }
    let mut tokens = parse_prose_mention_spans(text);
    tokens.retain(|(_, token)| token.name == MENTION);
    tokens
}

/// `text` with names for its tokens. A file the message carries: the name,
/// and the id too when another file goes by the same one. A file of an
/// earlier message: the name and the token, whose id reads it. The token of
/// a file nobody named stays as written.
fn named<'a>(text: &'a str, carried: &FileNames, earlier: &FileNames) -> Cow<'a, str> {
    let mut out = String::new();
    let mut at = 0;
    for (range, token) in tokens(text) {
        let id = &token.id;
        let Some(name) = carried.get(id).or_else(|| earlier.get(id)) else {
            continue;
        };
        let apart = stands_apart(&text[..range.start], &text[range.end..]);
        let name_here = written(name, apart);
        let shared = |(other, taken): (&String, &String)| {
            other != id && taken.to_lowercase() == name.to_lowercase()
        };
        out.push_str(&text[at..range.start]);
        out.push_str(&if !carried.contains_key(id) {
            format!("{name_here} ({})", token.token)
        } else if carried.iter().chain(earlier).any(shared) {
            with_id(&name_here, id)
        } else {
            name_here
        });
        at = range.end;
    }
    if at == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[at..]);
    Cow::Owned(out)
}

/// A file's name as written, and its id as its note has it.
fn with_id(written: &str, id: &str) -> String {
    format!("{written} ({})", escape_xml_attribute(id))
}

/// Whether what goes between `before` and `after` is a word of its own.
fn stands_apart(before: &str, after: &str) -> bool {
    let opens = |c: char| c.is_whitespace() || "([{\"'“‘«".contains(c);
    let closes = |c: char| ".,;:!?…)]}\"'”’»".contains(c);
    before.chars().next_back().is_none_or(opens)
        && after
            .trim_start_matches(closes)
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

/// `name` as a sentence holds it. A plain one that stands apart goes as it is
/// (`report.pdf`). Any other goes in quotes, as JSON writes it, so that it
/// can neither end early nor open a tag, code or a line of its own, and what
/// can't be seen in it shows.
fn written(name: &str, apart: bool) -> String {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
    if apart
        && name.contains('.')
        && name.chars().all(plain)
        && name.starts_with(char::is_alphanumeric)
        && name.ends_with(char::is_alphanumeric)
    {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len() + 2);
    for c in Value::from(name).to_string().chars() {
        if matches!(c, '<' | '>' | '`') || is_unseen(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Controls, line separators, and the marks that turn the direction of a
/// text or take no room in it. The joiners stay: words and emoji need them.
fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

fn which_picture(number: usize, of: usize) -> String {
    match of {
        1 => "The picture is in this message".to_string(),
        _ => format!("The picture is number {number} of the {of} in this message"),
    }
}

/// The note right before the picture of attachment `id`. One whose `file`
/// block is missing has no name, only the id its token holds.
fn picture_note(
    blocks: &[ContentBlock],
    id: &str,
    picture_mime: &str,
    which: &str,
    session_id: Option<&str>,
) -> ContentBlock {
    let note = blocks.iter().find_map(|block| match block {
        ContentBlock::File {
            attachment_id,
            name,
            mime,
            size,
        } if attachment_id == id => Some(attachment_note(
            id,
            name,
            mime,
            *size,
            session_id,
            Some(which),
        )),
        _ => None,
    });
    ContentBlock::text(note.unwrap_or_else(|| {
        format!(
            "<attachment id=\"{}\" mime=\"{}\">\n{which}\n</attachment>",
            escape_xml_attribute(id),
            escape_xml_attribute(picture_mime),
        )
    }))
}

#[cfg(test)]
mod tests;
