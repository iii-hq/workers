//! Change one top-level string list of a file's frontmatter, and nothing
//! else: what `directory::agents::functions::add` / `::remove` write with.
//!
//! The items are found in the text and edited there, so comments, quotes,
//! order and line ends stay as the author wrote them. YAML has more ways to
//! write a list than this search knows, so the result is read back: it is
//! returned only when the list is the old one with the change asked for and
//! every other field is what it was. Otherwise the edit is refused.

use std::ops::Range;

use serde_yaml_ng::{Mapping, Value};

use crate::fs_source::split_frontmatter;

/// The change to a list. Items are compared trimmed.
#[derive(Debug, Clone, Copy)]
pub enum ListEdit<'a> {
    /// Put these at the end.
    Add(&'a [String]),
    /// Take out every item that is one of these; a list left empty goes with
    /// its field.
    Remove(&'a [String]),
}

/// `content` with the list `key` of its frontmatter edited, or why not.
pub fn edit_string_list(content: &str, key: &str, edit: ListEdit) -> Result<String, String> {
    let (mut before, body) = read_fields(content)?;
    let present = before.contains_key(key);
    let old = take_list(&mut before, key)?;
    let goes: Vec<bool> = old
        .iter()
        .map(|item| match edit {
            ListEdit::Add(_) => false,
            ListEdit::Remove(ids) => item
                .as_str()
                .is_some_and(|item| ids.iter().any(|id| id == item.trim())),
        })
        .collect();
    let add = match edit {
        ListEdit::Add(ids) => ids,
        ListEdit::Remove(_) => &[],
    };

    // The frontmatter's lines, each with its line end.
    let start = content.find('\n').map_or(0, |i| i + 1);
    let end = content.len() - body.len();
    let end = start + content[start..end].rfind("\n---").map_or(0, |i| i + 1);
    let block = &content[start..end];
    let edited = if present {
        edit_field(block, key, &goes, add)
    } else {
        let eol = line_end(&content[..start]);
        Some(format!("{block}{key}:{eol}{}", items("  ", add, eol)))
    }
    .ok_or_else(|| format!("`{key}` is not written as a list this can edit"))?;
    let text = format!("{}{edited}{}", &content[..start], &content[end..]);

    let mut wanted: Vec<Value> = old
        .into_iter()
        .zip(&goes)
        .filter_map(|(item, gone)| (!gone).then_some(item))
        .collect();
    wanted.extend(add.iter().cloned().map(Value::String));
    let as_asked = read_fields(&text).is_ok_and(|(mut after, body_after)| {
        take_list(&mut after, key).is_ok_and(|list| list == wanted)
            && after == before
            && body_after == body
    });
    if !as_asked {
        return Err(format!(
            "changing `{key}` alone would change something else in the file"
        ));
    }
    Ok(text)
}

/// Every top-level field, and the body.
fn read_fields(content: &str) -> Result<(Mapping, &str), String> {
    let (Some(fm), body) = split_frontmatter(content) else {
        return Err("missing YAML frontmatter (expected --- ... --- block at file start)".into());
    };
    // With the line end of its last line, so that a text block reads the
    // same whether or not another field follows it.
    let fields = serde_yaml_ng::from_str(&format!("{fm}\n"))
        .map_err(|e| format!("invalid frontmatter YAML: {e}"))?;
    Ok((fields, body))
}

fn take_list(fields: &mut Mapping, key: &str) -> Result<Vec<Value>, String> {
    match fields.remove(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Sequence(list)) => Ok(list),
        Some(_) => Err(format!("`{key}` is not a list")),
    }
}

/// Edit the field `key`, which `block` has. `goes` says for each item of its
/// list whether it is taken out. `None`: the list is not where or what this
/// looks for.
fn edit_field(block: &str, key: &str, goes: &[bool], add: &[String]) -> Option<String> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in block.split_inclusive('\n') {
        lines.push(at..at + line.len());
        at += line.len();
    }
    // `key:` or `key :` at column 0, and nothing that only begins like it.
    let value_of = |line: &Range<usize>| {
        let after = block[line.clone()].strip_prefix(key)?.trim_start();
        let value = after.strip_prefix(':')?;
        value
            .starts_with(char::is_whitespace)
            .then_some(line.end - value.len())
    };
    let mut headers = lines
        .iter()
        .enumerate()
        .filter_map(|(n, line)| Some((n, value_of(line)?)));
    let (header, value) = headers.next()?;
    if headers.next().is_some() {
        return None;
    }
    let first = first_token(block, value);
    if block[first..].starts_with('[') {
        edit_flow(block, &lines, header, first, goes, add)
    } else if first >= lines[header].end {
        edit_items(block, &lines, header, goes, add)
    } else {
        None
    }
}

/// Where the value itself begins: past spaces, line ends, comments, and an
/// anchor or tag.
fn first_token(block: &str, mut at: usize) -> usize {
    loop {
        let rest = &block[at..];
        at += rest.len() - rest.trim_start().len();
        let skip: &[char] = match block[at..].chars().next() {
            Some('#') => &['\n'],
            Some('&' | '!') => &[' ', '\t', '\r', '\n'],
            _ => return at,
        };
        at = block[at..].find(skip).map_or(block.len(), |i| at + i);
    }
}

/// A list of `- item` lines, indented or not.
fn edit_items(
    block: &str,
    lines: &[Range<usize>],
    header: usize,
    goes: &[bool],
    add: &[String],
) -> Option<String> {
    let line = |n: usize| &block[lines[n].clone()];
    let indent = |n: usize| line(n).len() - line(n).trim_start_matches(' ').len();
    let is_item = |n: usize| {
        line(n)
            .trim_start_matches(' ')
            .strip_prefix('-')
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    };
    // Each item's lines. A blank line or a comment is an item's own only
    // when more of the item follows it.
    let mut found: Vec<Range<usize>> = Vec::new();
    for n in header + 1..lines.len() {
        if is_blank_or_comment(line(n)) {
            continue;
        }
        let margin = found.first().map(|item| indent(item.start));
        if is_item(n) && margin.is_none_or(|m| indent(n) == m) {
            found.push(n..n + 1);
        } else if margin.is_some_and(|m| indent(n) > m) {
            found.last_mut()?.end = n + 1;
        } else {
            break; // the next field
        }
    }
    if found.len() != goes.len() {
        return None;
    }
    let left_empty = add.is_empty() && goes.iter().all(|gone| *gone);
    let last = found.last().map_or(header, |item| item.end - 1);
    let margin = found.first().map_or("  ", |item| {
        &line(item.start)[..indent(item.start)] // as the author's
    });
    let mut out = String::with_capacity(block.len());
    for n in 0..lines.len() {
        let item = found.iter().position(|item| item.contains(&n));
        let gone = item.map_or(n == header && left_empty, |i| goes[i]);
        if !gone {
            out.push_str(line(n));
        }
        if n == last {
            out.push_str(&items(margin, add, line_end(line(header))));
        }
    }
    Some(out)
}

/// A list in brackets, which begins at `open`, on one line or more.
fn edit_flow(
    block: &str,
    lines: &[Range<usize>],
    header: usize,
    open: usize,
    goes: &[bool],
    add: &[String],
) -> Option<String> {
    let (found, commas, close, comments) = scan_flow(block, open)?;
    let last_line = lines.iter().position(|line| line.contains(&close))?;
    if found.len() != goes.len() || !is_blank_or_comment(&block[close + 1..lines[last_line].end]) {
        return None;
    }
    if !add.is_empty() {
        let new: Vec<String> = add.iter().map(|id| yaml_list_scalar(id)).collect();
        let new = new.join(", ");
        return Some(match found.last() {
            Some(item) => format!("{}, {new}{}", &block[..item.end], &block[item.end..]),
            None => format!("{}{new}{}", &block[..=open], &block[open + 1..]),
        });
    }
    // Emptied: the field goes, unless comments of their own stand in it.
    let kept = goes.iter().rposition(|gone| !gone);
    let above = &block[lines[header].end.min(open)..open];
    if kept.is_none() && !comments && above.trim().is_empty() {
        return Some(format!(
            "{}{}",
            &block[..lines[header].start],
            &block[lines[last_line].end..]
        ));
    }
    let same_line = |from: usize| {
        let rest = &block[from..];
        from + rest.len() - rest.trim_start_matches([' ', '\t']).len()
    };
    let mut cut: Vec<Range<usize>> = Vec::new();
    for (i, item) in found.iter().enumerate().filter(|(i, _)| goes[*i]) {
        match commas.get(i) {
            Some(comma) => {
                let next = same_line(comma + 1);
                let start = if block[next..].starts_with(['\r', '\n']) {
                    block[..item.start].trim_end_matches([' ', '\t']).len()
                } else {
                    item.start
                };
                cut.push(start..item.end);
                cut.push(*comma..next);
            }
            None => cut.push(item.clone()),
        }
    }
    // The comma that is now the last, where the list did not end in one.
    if let Some(kept) = kept
        && commas.len() < found.len()
        && let Some(comma) = commas.get(kept)
        && block[comma + 1..found[kept + 1].start].trim().is_empty()
    {
        cut.push(*comma..found[kept + 1].start);
    }
    let mut out = String::with_capacity(block.len());
    for line in lines {
        let left: String = block[line.clone()]
            .char_indices()
            .filter(|(i, _)| !cut.iter().any(|c| c.contains(&(line.start + i))))
            .map(|(_, c)| c)
            .collect();
        // A line that held only what went goes too, with its comment.
        if left.len() == line.len() || !is_blank_or_comment(&left) {
            out.push_str(&left);
        }
    }
    Some(out)
}

/// The items of a list in brackets, the commas after them, the closing
/// bracket, and whether a comment stands on a line of its own.
#[allow(clippy::type_complexity)]
fn scan_flow(block: &str, open: usize) -> Option<(Vec<Range<usize>>, Vec<usize>, usize, bool)> {
    let bytes = block.as_bytes();
    let (mut found, mut commas, mut comments) = (Vec::new(), Vec::new(), false);
    let mut item: Option<Range<usize>> = None;
    let mut quote = None;
    let mut at = open + 1;
    loop {
        let byte = *bytes.get(at)?;
        if let Some(q) = quote {
            let escaped = (q == b'"' && byte == b'\\')
                || (q == b'\'' && byte == q && bytes.get(at + 1) == Some(&q));
            if escaped {
                at += 1;
            } else if byte == q {
                quote = None;
            }
            item.as_mut()?.end = at + 1;
        } else {
            match byte {
                b']' => {
                    found.extend(item);
                    return Some((found, commas, at, comments));
                }
                b',' => {
                    found.push(item.take()?);
                    commas.push(at);
                }
                b'[' | b'{' | b'}' => return None,
                b'#' if bytes[at - 1].is_ascii_whitespace() => {
                    let line = block[..at].rfind('\n').map_or(0, |i| i + 1);
                    comments |= block[line..at].trim().is_empty();
                    at += block[at..].find('\n')?;
                }
                b if b.is_ascii_whitespace() => {}
                b => match &mut item {
                    Some(item) => item.end = at + 1,
                    None => {
                        quote = matches!(b, b'"' | b'\'').then_some(b);
                        item = Some(at..at + 1);
                    }
                },
            }
        }
        at += 1;
    }
}

fn is_blank_or_comment(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#')
}

fn line_end(line: &str) -> &'static str {
    if line.ends_with("\r\n") { "\r\n" } else { "\n" }
}

fn items(margin: &str, ids: &[String], eol: &str) -> String {
    ids.iter()
        .map(|id| format!("{margin}- {}{eol}", yaml_list_scalar(id)))
        .collect()
}

/// One YAML scalar for a list item: bare when YAML cannot misread it (ids
/// like `coder::tree` qualify: a `:` not followed by a space is plain
/// text), double-quoted JSON otherwise (valid YAML, round-trips exactly).
fn yaml_list_scalar(value: &str) -> String {
    let bare = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':'))
        && !value.starts_with(['-', '.', ':', '/'])
        && !value.ends_with(':');
    if bare {
        value.to_string()
    } else {
        serde_json::to_string(value).expect("a string always serializes")
    }
}
