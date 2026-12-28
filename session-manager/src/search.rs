//! Fuzzy full-text search over session titles and transcripts — the engine
//! behind `session::search`.
//!
//! Each session becomes a [`SearchDoc`]: its title plus the plain text of
//! every user and assistant message (function calls, their results and
//! thinking are left out — they are mostly file dumps and would drown the
//! words people remember), read as the chat shows it: a link is its words,
//! not the address behind them. A query is split into words, and every word
//! must land somewhere in the session, by one of three strengths:
//!
//! - **exact**: the whole word (`login` finds `login`);
//! - **prefix**: the start of a word (`stream` finds `streamlines`);
//! - **fuzzy**: a typo away (`stremline` finds `streamline`): one edit for
//!   words of four to seven characters, two from eight, the first letter
//!   always right. Shorter words never match fuzzily — `cat` would find
//!   half the dictionary. Neither does a number: `2616` is not `2617`.
//!
//! Results rank in tiers (see [`Tier`]): title hits first, then a message
//! holding the query as a phrase, then a message holding every word, then
//! anything looser; newest first inside a tier. Content hits carry a
//! snippet of the best message with the matched words marked, offsets in
//! UTF-16 code units so a browser can slice the string directly.
//!
//! An `origin` filter (see [`match_scoped`]) narrows a session to the
//! messages a stamp covers: an assistant message by its own entry
//! `origin`, a person's message by the origin of the first assistant
//! message that answers it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Serialize;

use crate::types::{AgentMessage, ContentBlock, JsonMap, SessionEntry, metadata_matches};

/// How strongly one query word matched one transcript word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Strength {
    Fuzzy = 1,
    Prefix = 2,
    Exact = 3,
}

/// Which message role a snippet came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SnippetRole {
    User,
    Assistant,
}

/// One message's searchable text.
#[derive(Debug, Clone)]
struct DocMessage {
    entry_id: String,
    role: SnippetRole,
    /// The entry's timestamp, milliseconds since epoch.
    created_at: i64,
    text: String,
    /// The stamp that puts this message in an `origin` filter's scope,
    /// shared with the assistant message it comes from. `None` for a
    /// message no stamp covers.
    stamp: Option<Arc<JsonMap>>,
}

/// A session's searchable text, built once per revision and reused until
/// the session changes.
#[derive(Debug, Clone, Default)]
pub struct SearchDoc {
    messages: Vec<DocMessage>,
    /// Every distinct lowercase word across `messages`.
    vocabulary: HashSet<String>,
}

impl SearchDoc {
    /// Build from a session's entries. Every branch is indexed, not only
    /// the active path: a branch switch does not move `updated_at`, and a
    /// word in an abandoned branch is still something the chat said.
    pub fn from_entries(entries: &[SessionEntry]) -> Self {
        let mut builder = SearchDocBuilder::default();
        for entry in entries {
            builder.add(entry);
        }
        builder.finish()
    }

    /// Heap the doc holds, roughly: each message's text and id plus its
    /// fixed part, each stamp once (an assistant's `origin` is shared by
    /// the user messages it covers), and each vocabulary word plus its
    /// table slot.
    pub fn heap_bytes(&self) -> u64 {
        let mut stamps = HashSet::new();
        let messages: usize = self
            .messages
            .iter()
            .map(|m| {
                let stamp = match &m.stamp {
                    Some(map) if stamps.insert(Arc::as_ptr(map)) => {
                        2 * std::mem::size_of::<usize>() + json_map_heap(map)
                    }
                    _ => 0,
                };
                m.text.len() + m.entry_id.len() + std::mem::size_of::<DocMessage>() + 32 + stamp
            })
            .sum();
        let words: usize = self.vocabulary.iter().map(|w| w.len() + 56).sum();
        (messages + words) as u64
    }
}

/// Heap of a JSON map, roughly: each key and value plus its tree slot.
fn json_map_heap(map: &JsonMap) -> usize {
    use std::mem::size_of;
    map.iter()
        .map(|(key, value)| {
            key.len() + size_of::<String>() + size_of::<serde_json::Value>() + 16 + json_heap(value)
        })
        .sum()
}

/// Heap a JSON value holds beyond its own slot.
fn json_heap(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::String(text) => text.len(),
        serde_json::Value::Array(items) => items
            .iter()
            .map(|item| std::mem::size_of::<serde_json::Value>() + json_heap(item))
            .sum(),
        serde_json::Value::Object(map) => json_map_heap(map),
        _ => 0,
    }
}

/// Builds a [`SearchDoc`] from a session's entries fed in any order, in
/// chunks, so a reader can stream a large session through it instead of
/// holding every entry at once. Of each entry it keeps only what the doc
/// needs: the text of user and assistant messages and, for the stamps (see
/// [`SearchDocBuilder::finish`]), each entry's parent, kind and timestamp.
#[derive(Default)]
pub struct SearchDocBuilder {
    nodes: HashMap<String, Node>,
    messages: Vec<DocMessage>,
}

/// What the stamps need of one entry.
struct Node {
    parent: Option<String>,
    timestamp: i64,
    kind: NodeKind,
}

enum NodeKind {
    /// An assistant message, with its own `origin`.
    Assistant(Option<Arc<JsonMap>>),
    /// A user message without an `origin`: the person's own words.
    PlainUser,
    /// Anything else the parent walk passes through.
    Other,
}

impl SearchDocBuilder {
    pub fn add(&mut self, entry: &SessionEntry) {
        let kind = match entry {
            SessionEntry::Message {
                message, origin, ..
            } => match message.as_ref() {
                AgentMessage::Assistant { .. } => NodeKind::Assistant(origin.clone().map(Arc::new)),
                AgentMessage::User { .. } if origin.is_none() => NodeKind::PlainUser,
                _ => NodeKind::Other,
            },
            SessionEntry::Custom { .. } => NodeKind::Other,
        };
        self.nodes.insert(
            entry.id().to_string(),
            Node {
                parent: entry.parent_id().map(str::to_string),
                timestamp: entry.timestamp(),
                kind,
            },
        );
        let SessionEntry::Message {
            id,
            message,
            timestamp,
            ..
        } = entry
        else {
            return;
        };
        let (role, content) = match message.as_ref() {
            AgentMessage::User { content, .. } => (SnippetRole::User, content),
            AgentMessage::Assistant { content, .. } => (SnippetRole::Assistant, content),
            _ => return,
        };
        let text = content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(without_addresses(text)),
                _ => None,
            })
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return;
        }
        self.messages.push(DocMessage {
            entry_id: id.clone(),
            role,
            created_at: *timestamp,
            text,
            stamp: None,
        });
    }

    /// The doc: messages in `(timestamp, id)` order, each with its stamp.
    ///
    /// An assistant message keeps its own `origin`. A user message without
    /// one takes the stamp of the first assistant message (in `(timestamp,
    /// id)` order) whose parent chain reaches it through non-assistant
    /// entries only; the walk stops at the previous assistant message,
    /// stamped or not. A user message with its own `origin` is a harness
    /// notice and gets no stamp.
    pub fn finish(self) -> SearchDoc {
        let mut assistants: Vec<(i64, &str)> = self
            .nodes
            .iter()
            .filter(|(_, node)| matches!(node.kind, NodeKind::Assistant(_)))
            .map(|(id, node)| (node.timestamp, id.as_str()))
            .collect();
        assistants.sort_unstable();
        let mut stamps: HashMap<&str, Option<Arc<JsonMap>>> = HashMap::new();
        for (_, id) in assistants {
            let NodeKind::Assistant(stamp) = &self.nodes[id].kind else {
                continue;
            };
            stamps.insert(id, stamp.clone());
            let mut parent = self.nodes[id].parent.as_deref();
            // Bounded by the entry count: a `parent_id` cycle must not spin.
            for _ in 0..self.nodes.len() {
                let Some((up_id, up)) = parent.and_then(|p| self.nodes.get_key_value(p)) else {
                    break;
                };
                match up.kind {
                    NodeKind::Assistant(_) => break,
                    NodeKind::PlainUser => {
                        stamps
                            .entry(up_id.as_str())
                            .or_insert_with(|| stamp.clone());
                    }
                    NodeKind::Other => {}
                }
                parent = up.parent.as_deref();
            }
        }
        let mut messages = self.messages;
        messages.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.entry_id.cmp(&b.entry_id))
        });
        let mut doc = SearchDoc::default();
        for mut message in messages {
            message.stamp = stamps.get(message.entry_id.as_str()).cloned().flatten();
            for (start, end) in words(&message.text) {
                doc.vocabulary
                    .insert(message.text[start..end].to_lowercase());
            }
            doc.messages.push(message);
        }
        doc
    }
}

/// `text` with each Markdown link as its words alone: `see [the
/// plan](https://x.y/1)` reads `see the plan`. A chat shows no more of it, and
/// a search for `github` would find every chat with a link. Nor does it show a
/// line that only names an address for later, `[1]: https://x.y`. A picture keeps
/// its file name, code its brackets, and an address that stands there itself stays.
fn without_addresses(text: &str) -> Cow<'_, str> {
    if !text.contains("](") && !text.contains("]:") {
        return Cow::Borrowed(text);
    }
    let mut hidden: Vec<Range<usize>> = Vec::new();
    // The mark and length of the code block a line is in.
    let mut fence: Option<(char, usize)> = None;
    // Where the paragraph began: a link may go on over a line's end.
    let mut paragraph = 0;
    // Indented lines belong to the list's item there, and are code elsewhere.
    let mut in_list = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let quoted = line.trim_start_matches([' ', '\t', '>']);
        let words = after_markers(quoted);
        // A list's marker ends no code block, and begins a paragraph.
        let inner = if fence.is_some() { quoted } else { words };
        if fence.is_none() {
            let is_item = words.len() < quoted.len();
            let ends_it = !line.starts_with([' ', '\t']) && !line.trim().is_empty();
            in_list = is_item || (in_list && !ends_it);
        }
        let is_heading = fence.is_none() && is_heading(words);
        if fence.is_none() && (words.len() < quoted.len() || is_heading) {
            hide_addresses(&text[paragraph..offset], paragraph, &mut hidden);
            paragraph = offset;
        }
        let mark = inner.chars().next().filter(|ch| ['`', '~'].contains(ch));
        let run = mark.map_or(0, |mark| inner.chars().take_while(|&ch| ch == mark).count());
        let begins = text[paragraph..offset].is_empty();
        let mut is_code = fence.is_some() || (begins && !in_list && is_indented(line));
        match (fence, mark) {
            (Some(open), Some(mark)) => {
                if mark == open.0 && run >= open.1 && inner[run..].trim().is_empty() {
                    fence = None;
                }
            }
            // "```a```" is code within a line.
            (None, Some(mark))
                if !is_code && run >= 3 && !(mark == '`' && inner[run..].contains('`')) =>
            {
                fence = Some((mark, run));
                is_code = true;
            }
            _ => {}
        }
        if begins && !is_code && names_an_address(words) {
            hidden.push(offset..offset + line.len());
            paragraph = offset + line.len();
        }
        let is_alone = !is_code && (is_heading || is_rule(words));
        if is_code || is_alone || line.trim().is_empty() {
            let end = if is_alone {
                offset + line.len()
            } else {
                offset
            };
            hide_addresses(&text[paragraph..end], paragraph, &mut hidden);
            paragraph = offset + line.len();
        }
        offset += line.len();
    }
    hide_addresses(&text[paragraph..], paragraph, &mut hidden);
    hidden.sort_unstable_by_key(|range| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for range in hidden {
        out.push_str(&text[from..range.start]);
        from = range.end;
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

/// Whether `line` is code by its indentation alone.
fn is_indented(line: &str) -> bool {
    let words = line.trim_start_matches([' ', '\t']);
    let before = &line[..line.len() - words.len()];
    !words.trim().is_empty() && (before.contains('\t') || before.len() >= 4)
}

/// Whether `line` is a heading, `## Sources`: the line behind it begins anew.
fn is_heading(line: &str) -> bool {
    let words = line.trim_start_matches('#');
    (1..=6).contains(&(line.len() - words.len()))
        && (words.trim().is_empty() || words.starts_with([' ', '\t']))
}

/// Whether `line` is a rule, or underlines the heading above it: `---`, `===`.
fn is_rule(line: &str) -> bool {
    let line = line.trim();
    ["-", "=", "*", "_"]
        .iter()
        .any(|mark| line.len() >= 3 && line.trim_start_matches(mark).is_empty())
}

/// Whether `line` only says where the links `[…][name]` lead: `[name]: address`.
fn names_an_address(line: &str) -> bool {
    let Some((name, address)) = line
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("]:"))
    else {
        return false;
    };
    // A note, `[^1]: words`, is shown. So is a line with more than a title behind it.
    let mut parts = address.trim().splitn(2, [' ', '\t']);
    let is_address = parts.next().is_some_and(|first| !first.is_empty());
    let title = parts.next().unwrap_or_default().trim();
    let is_name = !name.is_empty() && !name.starts_with('^') && !name.contains(['[', ']']);
    is_name && is_address && (title.is_empty() || is_title(title))
}

/// Whether `text` is a link's title and nothing more: `"Pull 7"`, `'…'` or `(…)`.
fn is_title(text: &str) -> bool {
    let closes = match text.chars().next() {
        Some('(') => ')',
        Some(quote @ ('"' | '\'')) => quote,
        _ => return false,
    };
    text[1..]
        .find(closes)
        .is_some_and(|at| at + 2 == text.len())
}

/// `line` without the markers a list puts before its words.
fn after_markers(line: &str) -> &str {
    let mut inner = line;
    loop {
        let number = inner.trim_start_matches(|ch: char| ch.is_ascii_digit());
        let marks: &[char] = if number.len() < inner.len() {
            &['.', ')']
        } else {
            &['-', '*', '+']
        };
        match number.strip_prefix(marks) {
            Some(rest) if rest.starts_with([' ', '\t']) => {
                inner = rest.trim_start_matches([' ', '\t', '>']);
            }
            _ => return inner,
        }
    }
}

/// Adds to `hidden` what a chat doesn't show of the links in `text`, which
/// starts at `offset`: the brackets and the address, and of a picture the way
/// to its file.
fn hide_addresses(text: &str, offset: usize, hidden: &mut Vec<Range<usize>>) {
    let bytes = text.as_bytes();
    let last_ticks = last_ticks(bytes);
    // Each `[` a link may still come of, and whether it is a picture's.
    let mut labels: Vec<(usize, bool)> = Vec::new();
    // How many of the first ones hold a link: none of them is one, as links
    // hold no links. A picture may hold one.
    let mut over = 0;
    // The character that a backslash stands before.
    let mut escaped = None;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => {
                escaped = Some(at + 1);
                at += 2;
            }
            b'`' => {
                let run = ticks(&bytes[at..]);
                // Looked for only where they are: a text of openers alone is
                // read once, not once for each.
                let closes = last_ticks.get(&run).is_some_and(|&last| last > at);
                at += run;
                if closes {
                    at += code_len(&bytes[at..], run).unwrap_or(0);
                }
            }
            b'[' => {
                let before = at.checked_sub(1).filter(|&before| escaped != Some(before));
                let is_picture = before.is_some_and(|before| bytes[before] == b'!');
                over = over.min(labels.len());
                labels.push((at, is_picture));
                at += 1;
            }
            b']' => {
                let label = labels.pop();
                let label = label.filter(|&(_, is_picture)| is_picture || labels.len() >= over);
                let address = label.and_then(|_| address_len(&text[at + 1..]));
                let (Some((label, is_picture)), Some(address)) = (label, address) else {
                    at += 1;
                    continue;
                };
                let end = at + 1 + address;
                if is_picture {
                    hidden.push(offset + label - 1..offset + label + 1);
                    hidden.push(offset + at..offset + at + 1);
                    let file = file_in(&text[at + 2..end - 1]);
                    hidden.push(offset + at + 2..offset + at + 2 + file.start);
                    hidden.push(offset + at + 2 + file.end..offset + end - 1);
                } else {
                    hidden.push(offset + label..offset + label + 1);
                    hidden.push(offset + at..offset + end);
                    over = labels.len();
                }
                at = end;
            }
            _ => at += 1,
        }
    }
}

/// Where the last run of backticks of each length begins.
fn last_ticks(bytes: &[u8]) -> HashMap<usize, usize> {
    let mut last = HashMap::new();
    let mut at = 0;
    while at < bytes.len() {
        let run = ticks(&bytes[at..]);
        if run > 0 {
            last.insert(run, at);
        }
        at += run.max(1);
    }
    last
}

/// Where the file name stands in a picture's `address "title"`.
fn file_in(inner: &str) -> Range<usize> {
    let from = inner.len() - inner.trim_start_matches([' ', '<']).len();
    let address = &inner[from..];
    if address.starts_with("data:") {
        return from..from;
    }
    let ends: &[char] = if inner[..from].contains('<') {
        &['>', '?', '#']
    } else {
        &[' ', '\t', '\n', '?', '#']
    };
    let address = &address[..address.find(ends).unwrap_or(address.len())];
    let name = address.rfind('/').map_or(0, |slash| slash + 1);
    from + name..from + address.len()
}

/// How many backticks `bytes` starts with.
fn ticks(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|&&byte| byte == b'`').count()
}

/// The length of the code that `run` backticks opened, with those that close it.
fn code_len(bytes: &[u8], run: usize) -> Option<usize> {
    let mut at = 0;
    while at < bytes.len() {
        let here = ticks(&bytes[at..]);
        if here == run {
            return Some(at + run);
        }
        at += here.max(1);
    }
    None
}

/// The longest address looked through, in bytes.
const MAX_ADDRESS: usize = 4096;

/// The length of the `(address "title")` that `rest` starts with. `None` when
/// it isn't one, as in `[1](see below)`: a chat shows that as written.
fn address_len(rest: &str) -> Option<usize> {
    let inner = rest.strip_prefix('(')?.trim_start();
    let end = if inner.starts_with('<') {
        inner
            .bytes()
            .take(MAX_ADDRESS)
            .position(|byte| byte == b'>')?
            + 1
    } else if inner.starts_with("data:") {
        // A whole picture can stand in there: longer than any other address. No
        // bracket does, so what isn't one is read once.
        inner.find([')', '[', ']', ' ', '\n'])?
    } else {
        let mut depth = 0usize;
        inner.bytes().take(MAX_ADDRESS).position(|byte| {
            match byte {
                b'(' => depth += 1,
                b')' if depth == 0 => return true,
                b')' => depth -= 1,
                _ => {}
            }
            byte.is_ascii_whitespace()
        })?
    };
    let mut tail = inner[end..].trim_start();
    if let Some(quote) = tail.chars().next().filter(|ch| ['"', '\''].contains(ch)) {
        let title = &tail[1..];
        tail = title[title.find(quote)? + 1..].trim_start();
    }
    tail.starts_with(')').then(|| rest.len() - tail.len() + 1)
}

/// Ranking tiers, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// The title holds the query as typed (case-insensitive).
    TitlePhrase = 0,
    /// Every word starts a title word.
    TitleWords = 1,
    /// Every word is in the title, some only with a typo.
    TitleFuzzy = 2,
    /// One message holds the query's words in order.
    ContentPhrase = 3,
    /// One message holds every word (exact or prefix).
    ContentWords = 4,
    /// Every word is somewhere — spread over messages or the title, or
    /// with a typo.
    ContentLoose = 5,
}

/// A half-open `[start, end)` range in UTF-16 code units.
pub type Range16 = [usize; 2];

/// A slice of the best-matching message.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Snippet {
    /// The message's entry id.
    pub entry_id: String,
    pub role: SnippetRole,
    /// About 160 characters around the first match, whitespace collapsed,
    /// with `…` where it was cut.
    pub text: String,
    /// The matched words in `text`, UTF-16 code units, sorted.
    pub ranges: Vec<Range16>,
    /// When the message was written, milliseconds since epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    /// Under an `origin` filter only: the filter's keys with the values of
    /// the stamp that put this message in scope, the proof the filter was
    /// applied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<JsonMap>,
}

/// How one session matched a query.
#[derive(Debug, Clone)]
pub struct DocMatch {
    pub tier: Tier,
    /// The matched words in the title, UTF-16 code units, sorted.
    pub title_ranges: Vec<Range16>,
    /// Absent when the title alone answered the query.
    pub snippet: Option<Snippet>,
    /// How many messages hold every query word as a whole word or a word's
    /// start (typo matches are not counted); absent when the title alone
    /// answered the query.
    pub match_count: Option<u32>,
}

/// A parsed query: its lowercase words and the phrase they make.
#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<String>,
    phrase: String,
}

/// The longest query accepted, in characters. A search box query is a few
/// words; anything near this is a paste, not a search.
pub const MAX_QUERY_CHARS: usize = 256;
/// The most words a query may hold. Matching builds a words-by-terms table
/// per message, so the term count is what bounds a search's memory.
pub const MAX_QUERY_TERMS: usize = 16;

impl Query {
    /// `Ok(None)` when the text holds no word characters; `Err` (the
    /// message for `session/invalid_request`) when it exceeds
    /// [`MAX_QUERY_CHARS`] or [`MAX_QUERY_TERMS`].
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        if text.chars().count() > MAX_QUERY_CHARS {
            return Err(format!("query is longer than {MAX_QUERY_CHARS} characters"));
        }
        let terms: Vec<String> = words(text)
            .into_iter()
            .map(|(start, end)| text[start..end].to_lowercase())
            .collect();
        if terms.len() > MAX_QUERY_TERMS {
            return Err(format!("query has more than {MAX_QUERY_TERMS} words"));
        }
        if terms.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            phrase: text.trim().to_lowercase(),
            terms,
        }))
    }
}

/// Match one session. `None` when some query word lands nowhere.
pub fn match_doc(query: &Query, title: &str, doc: &SearchDoc) -> Option<DocMatch> {
    // Each query word's matches among the title words and the transcript
    // vocabulary: word -> strength, so scanning a message is a lookup per
    // word rather than an edit distance per word.
    let title_words: Vec<String> = words(title)
        .into_iter()
        .map(|(s, e)| title[s..e].to_lowercase())
        .collect();
    let mut title_best = Vec::with_capacity(query.terms.len());
    let mut content_hits: Vec<HashMap<&str, Strength>> = Vec::with_capacity(query.terms.len());
    for term in &query.terms {
        title_best.push(
            title_words
                .iter()
                .filter_map(|word| strength(term, word))
                .max(),
        );
        let mut hits = HashMap::new();
        for word in &doc.vocabulary {
            if let Some(s) = strength(term, word) {
                hits.insert(word.as_str(), s);
            }
        }
        content_hits.push(hits);
    }

    let all_in_title = title_best.iter().all(Option::is_some);
    let everywhere = title_best
        .iter()
        .zip(&content_hits)
        .all(|(title, content)| title.is_some() || !content.is_empty());
    if !everywhere {
        return None;
    }

    let title_ranges = mark(title, |word| {
        query
            .terms
            .iter()
            .any(|term| strength(term, &word.to_lowercase()).is_some())
    });

    if all_in_title {
        let tier = if title.to_lowercase().contains(&query.phrase) {
            Tier::TitlePhrase
        } else if title_best.iter().all(|s| *s >= Some(Strength::Prefix)) {
            Tier::TitleWords
        } else {
            Tier::TitleFuzzy
        };
        return Some(DocMatch {
            tier,
            title_ranges,
            snippet: None,
            match_count: None,
        });
    }

    // The best message: a phrase beats every word beats most words; the
    // earliest such message wins a tie (it is usually the ask that names
    // the topic).
    let lookup = |word: &str| -> Vec<Option<Strength>> {
        let lower = word.to_lowercase();
        content_hits
            .iter()
            .map(|hits| hits.get(lower.as_str()).copied())
            .collect()
    };
    let mut best: Option<(u8, usize, usize)> = None; // (rank, covered, index)
    let mut match_count = 0u32;
    for (index, message) in doc.messages.iter().enumerate() {
        let spans = words(&message.text);
        let per_word: Vec<Vec<Option<Strength>>> = spans
            .iter()
            .map(|&(s, e)| lookup(&message.text[s..e]))
            .collect();
        let covered: Vec<Option<Strength>> = (0..query.terms.len())
            .map(|t| per_word.iter().filter_map(|w| w[t]).max())
            .collect();
        let count = covered.iter().filter(|s| s.is_some()).count();
        if count == 0 {
            continue;
        }
        let strong = covered.iter().all(|s| *s >= Some(Strength::Prefix));
        if strong {
            match_count = match_count.saturating_add(1);
        }
        let rank = if has_phrase(&per_word, query.terms.len()) {
            3
        } else if strong {
            2
        } else if count == query.terms.len() {
            1
        } else {
            0
        };
        if best.is_none_or(|(r, c, _)| (rank, count) > (r, c)) {
            best = Some((rank, count, index));
        }
    }

    let tier = match best {
        Some((3, _, _)) => Tier::ContentPhrase,
        Some((2, _, _)) => Tier::ContentWords,
        _ => Tier::ContentLoose,
    };
    let snippet = best.map(|(_, _, index)| {
        let message = &doc.messages[index];
        let spans = words(&message.text);
        let per_word: Vec<Vec<Option<Strength>>> = spans
            .iter()
            .map(|&(s, e)| lookup(&message.text[s..e]))
            .collect();
        let anchor = spans
            .get(densest(&per_word, query.terms.len()))
            .map_or(0, |&(s, _)| s);
        let (text, ranges) = snippet_of(&message.text, anchor, |word| {
            lookup(word).iter().any(Option::is_some)
        });
        Snippet {
            entry_id: message.entry_id.clone(),
            role: message.role,
            text,
            ranges,
            created_at: Some(message.created_at),
            origin: None,
        }
    });
    Some(DocMatch {
        tier,
        title_ranges,
        snippet,
        match_count: Some(match_count),
    })
}

/// Match only the messages `want` (non-empty) puts in scope: a message
/// whose stamp holds every key of `want` with an equal value. The title is
/// not searched, so a hit always carries a snippet, and the snippet's
/// `origin` is `want`'s keys as that message's stamp holds them. `None`
/// when nothing is in scope or some query word lands nowhere in scope.
pub fn match_scoped(query: &Query, doc: &SearchDoc, want: &JsonMap) -> Option<DocMatch> {
    let in_scope: Vec<&DocMessage> = doc
        .messages
        .iter()
        .filter(|m| {
            m.stamp
                .as_deref()
                .is_some_and(|s| metadata_matches(want, Some(s)))
        })
        .collect();
    if in_scope.is_empty() {
        return None;
    }
    // The scope's words are a subset of the session's: a query word the cached
    // vocabulary cannot match ends it before any text is copied.
    if !query.terms.iter().all(|term| {
        doc.vocabulary
            .iter()
            .any(|word| strength(term, word).is_some())
    }) {
        return None;
    }
    let messages: Vec<DocMessage> = in_scope.into_iter().cloned().collect();
    // shortcut: vocabulary rebuilt per filtered call, cache per (session, filter) if history gets hot
    let vocabulary = messages
        .iter()
        .flat_map(|m| {
            words(&m.text)
                .into_iter()
                .map(|(s, e)| m.text[s..e].to_lowercase())
        })
        .collect();
    let scoped = SearchDoc {
        messages,
        vocabulary,
    };
    let mut found = match_doc(query, "", &scoped)?;
    let snippet = found.snippet.as_mut()?;
    let stamp = scoped
        .messages
        .iter()
        .find(|m| m.entry_id == snippet.entry_id)?
        .stamp
        .as_deref()?;
    snippet.origin = Some(
        want.keys()
            .filter_map(|key| stamp.get_key_value(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    Some(found)
}

/// The word where the query's words cluster: the hit whose next few words
/// cover the most distinct query words (earliest on a tie). A message that
/// mentions `worker` in a path list long before "kanban ticket-worker"
/// opens its snippet on the latter.
fn densest(per_word: &[Vec<Option<Strength>>], terms: usize) -> usize {
    let reach = (terms * 3).max(8);
    let mut best = (0usize, 0usize); // (covered, index)
    for (index, word) in per_word.iter().enumerate() {
        if word.iter().all(Option::is_none) {
            continue;
        }
        let end = (index + reach).min(per_word.len());
        let covered = (0..terms)
            .filter(|&t| per_word[index..end].iter().any(|w| w[t].is_some()))
            .count();
        if covered > best.0 {
            best = (covered, index);
            if covered == terms {
                break;
            }
        }
    }
    best.1
}

/// Whether consecutive words match every query word in order, each at
/// prefix strength or better.
fn has_phrase(per_word: &[Vec<Option<Strength>>], terms: usize) -> bool {
    if terms < 2 {
        return per_word.iter().any(|w| w[0] >= Some(Strength::Prefix));
    }
    per_word.windows(terms).any(|window| {
        window
            .iter()
            .enumerate()
            .all(|(t, w)| w[t] >= Some(Strength::Prefix))
    })
}

/// How `term` matches `word` (both lowercase).
fn strength(term: &str, word: &str) -> Option<Strength> {
    if word == term {
        return Some(Strength::Exact);
    }
    if word.starts_with(term) {
        return Some(Strength::Prefix);
    }
    // Cheap rejections before any allocation: this runs once per
    // vocabulary word per query word. A number a digit away is another
    // number, not a typo.
    if term.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if term.chars().next() != word.chars().next() {
        return None;
    }
    let term_chars: Vec<char> = term.chars().collect();
    let budget = match term_chars.len() {
        0..=3 => return None,
        4..=7 => 1,
        _ => 2,
    };
    let word_chars: Vec<char> = word.chars().collect();
    if word_chars.len() + budget < term_chars.len() {
        return None;
    }
    // The whole word, or its start (a typo in a word still being typed:
    // `stremlin` for `streamlines`).
    let whole = word_chars.len().abs_diff(term_chars.len()) <= budget
        && within(&term_chars, &word_chars, budget);
    let head = word_chars.len() > term_chars.len()
        && (term_chars.len().saturating_sub(budget)..=term_chars.len() + budget)
            .filter(|&n| n <= word_chars.len() && n > 0)
            .any(|n| within(&term_chars, &word_chars[..n], budget));
    (whole || head).then_some(Strength::Fuzzy)
}

/// Optimal string alignment distance between `a` and `b` is at most
/// `budget` (a swap of neighbours counts as one edit).
fn within(a: &[char], b: &[char], budget: usize) -> bool {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > budget {
        return false;
    }
    let mut prev2 = vec![0usize; m + 1];
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur = vec![0usize; m + 1];
    for i in 1..=n {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(prev2[j - 2] + 1);
            }
            cur[j] = d;
            row_min = row_min.min(d);
        }
        if row_min > budget {
            return false;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[m] <= budget
}

/// Byte spans of the words in `text`: runs of alphanumeric characters.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (at, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            start.get_or_insert(at);
        } else if let Some(s) = start.take() {
            spans.push((s, at));
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

/// UTF-16 ranges of the words in `text` that `hit` accepts.
fn mark(text: &str, hit: impl Fn(&str) -> bool) -> Vec<Range16> {
    let mut ranges = Vec::new();
    let mut units = 0usize;
    let mut cursor = 0usize;
    for (start, end) in words(text) {
        units += text[cursor..start].encode_utf16().count();
        let len = text[start..end].encode_utf16().count();
        if hit(&text[start..end]) {
            ranges.push([units, units + len]);
        }
        units += len;
        cursor = end;
    }
    ranges
}

/// Characters of context kept before the first match.
const SNIPPET_BEFORE: usize = 40;
/// Total characters a snippet aims for.
const SNIPPET_LENGTH: usize = 160;

/// A window of `text` opening a little before byte offset `first` (a word
/// start), whitespace collapsed to single spaces, with the accepted words
/// marked.
fn snippet_of(text: &str, first: usize, hit: impl Fn(&str) -> bool) -> (String, Vec<Range16>) {
    let spans = words(text);

    // Walk back SNIPPET_BEFORE characters, then forward to a word start.
    let mut start = text[..first]
        .char_indices()
        .rev()
        .nth(SNIPPET_BEFORE.saturating_sub(1))
        .map_or(0, |(at, _)| at);
    if start > 0 {
        start = spans
            .iter()
            .map(|&(s, _)| s)
            .find(|&s| s >= start && s <= first)
            .unwrap_or(first);
    }
    let mut end = text[start..]
        .char_indices()
        .nth(SNIPPET_LENGTH)
        .map_or(text.len(), |(at, _)| start + at);
    if end < text.len() {
        // Do not cut a word in half: end where the last whole word ends.
        end = spans
            .iter()
            .map(|&(_, e)| e)
            .rfind(|&e| e > start && e <= end)
            .unwrap_or(end);
    }
    // The match the window opens on is always inside it, even when that
    // word alone runs past SNIPPET_LENGTH (a long path or identifier); the
    // reader truncates the row, never the reason it matched.
    if let Some(&(_, anchor_end)) = spans.iter().find(|&&(s, _)| s == first) {
        end = end.max(anchor_end);
    }

    let marked: Vec<(usize, usize)> = spans
        .iter()
        .copied()
        .filter(|&(s, e)| s >= start && e <= end && hit(&text[s..e]))
        .collect();

    let mut out = String::new();
    let mut ranges: Vec<Range16> = Vec::new();
    let mut units = 0usize;
    if start > 0 {
        out.push('…');
        units += 1;
    }
    let syntax = markdown_syntax(text);
    let mut last_space = true;
    let mut open: Option<usize> = None;
    let mut marks = marked.iter().peekable();
    for (offset, ch) in text[start..end].char_indices() {
        let at = start + offset;
        if syntax.contains(&at) {
            continue;
        }
        if let Some(&&(s, _)) = marks.peek()
            && s == at
        {
            open = Some(units);
        }
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                units += 1;
            }
            last_space = true;
        } else {
            out.push(ch);
            units += ch.len_utf16();
            last_space = false;
        }
        if let Some(&&(_, e)) = marks.peek()
            && e == at + ch.len_utf8()
        {
            if let Some(from) = open.take() {
                ranges.push([from, units]);
            }
            marks.next();
        }
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    if end < text.len() {
        out.push('…');
    }
    (out, ranges)
}

/// Byte offsets of the markdown syntax a snippet drops, so it reads as
/// prose: every backtick, `**`/`__`-style runs of two or more `*`, and at a
/// line's start the heading `#`s, quote `>`s and list bullets (`-`, `*`,
/// `+` followed by a space).
fn markdown_syntax(text: &str) -> HashSet<usize> {
    let mut drop = HashSet::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut line_start = true;
    let mut i = 0;
    while i < chars.len() {
        let (at, ch) = chars[i];
        if ch == '\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if line_start && (ch == ' ' || ch == '\t') {
            i += 1;
            continue;
        }
        if line_start {
            line_start = false;
            let next = chars.get(i + 1).map(|&(_, c)| c);
            match ch {
                '#' | '>' => {
                    while let Some(&(at, c)) = chars.get(i)
                        && c == ch
                    {
                        drop.insert(at);
                        i += 1;
                    }
                    continue;
                }
                '-' | '*' | '+' if next == Some(' ') => {
                    drop.insert(at);
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        if ch == '`' {
            drop.insert(at);
        } else if ch == '*' {
            let run = chars[i..].iter().take_while(|&&(_, c)| c == '*').count();
            if run >= 2 {
                for &(at, _) in &chars[i..i + run] {
                    drop.insert(at);
                }
            }
            i += run;
            continue;
        }
        i += 1;
    }
    drop
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `origin` shared by an assistant message and the user messages
    /// it covers is one allocation, counted once; a distinct map counts
    /// on its own.
    #[test]
    fn heap_bytes_counts_a_shared_stamp_once() {
        let mut origin = JsonMap::new();
        origin.insert("memory_bank".into(), "b".repeat(200).into());
        let roles = [("hello there", SnippetRole::User); 3];
        let bare = doc(&roles).heap_bytes();
        let stamped = |stamps: [Arc<JsonMap>; 3]| {
            let mut stamped = doc(&roles);
            for (message, stamp) in stamped.messages.iter_mut().zip(stamps) {
                message.stamp = Some(stamp);
            }
            stamped.heap_bytes() - bare
        };
        let shared = Arc::new(origin.clone());
        let once = stamped([shared.clone(), shared.clone(), shared]);
        assert!(once > 200, "the map counts: {once}");
        let distinct = stamped([
            Arc::new(origin.clone()),
            Arc::new(origin.clone()),
            Arc::new(origin),
        ]);
        assert_eq!(distinct, 3 * once);
    }

    fn query(text: &str) -> Query {
        Query::parse(text)
            .expect("query within limits")
            .expect("query has words")
    }

    fn doc(messages: &[(&str, SnippetRole)]) -> SearchDoc {
        let mut doc = SearchDoc::default();
        for (index, (text, role)) in messages.iter().enumerate() {
            for (s, e) in words(text) {
                doc.vocabulary.insert(text[s..e].to_lowercase());
            }
            doc.messages.push(DocMessage {
                entry_id: format!("e{index}"),
                role: *role,
                created_at: 1_000 + index as i64,
                text: (*text).to_string(),
                stamp: None,
            });
        }
        doc
    }

    fn slice16(text: &str, [from, to]: Range16) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[from..to]).expect("valid utf-16 slice")
    }

    #[test]
    fn strength_covers_exact_prefix_and_typos() {
        assert_eq!(strength("login", "login"), Some(Strength::Exact));
        assert_eq!(strength("stream", "streamlines"), Some(Strength::Prefix));
        assert_eq!(strength("stremline", "streamline"), Some(Strength::Fuzzy));
        assert_eq!(strength("stremlin", "streamlines"), Some(Strength::Fuzzy));
        assert_eq!(strength("teh", "the"), None, "short words never fuzz");
        assert_eq!(strength("recieve", "receive"), Some(Strength::Fuzzy));
        assert_eq!(strength("xogin", "login"), None, "first letter must hold");
        assert_eq!(strength("database", "dashboard"), None);
        assert_eq!(strength("2616", "2617"), None, "a number is no typo");
        assert_eq!(strength("2616", "26160"), Some(Strength::Prefix));
    }

    #[test]
    fn title_hits_rank_by_how_closely_they_match() {
        let empty = SearchDoc::default();
        let m = match_doc(&query("setup ade"), "Streamline the setup ADE", &empty).unwrap();
        assert_eq!(m.tier, Tier::TitlePhrase);
        let m = match_doc(&query("ade setup"), "Streamline the setup ADE", &empty).unwrap();
        assert_eq!(m.tier, Tier::TitleWords);
        let m = match_doc(&query("stremline"), "Streamline the setup", &empty).unwrap();
        assert_eq!(m.tier, Tier::TitleFuzzy);
        assert_eq!(
            slice16("Streamline the setup", m.title_ranges[0]),
            "Streamline"
        );
        assert!(match_doc(&query("kanban"), "Streamline the setup", &empty).is_none());
    }

    #[test]
    fn content_hits_carry_a_marked_snippet() {
        let d = doc(&[
            ("hello there", SnippetRole::User),
            (
                "The onboarding wizard now asks for keys first, then the browser.",
                SnippetRole::Assistant,
            ),
        ]);
        let m = match_doc(&query("onboarding wizard"), "Misc", &d).unwrap();
        assert_eq!(m.tier, Tier::ContentPhrase);
        let snippet = m.snippet.unwrap();
        assert_eq!(snippet.entry_id, "e1");
        assert_eq!(snippet.role, SnippetRole::Assistant);
        let marked: Vec<String> = snippet
            .ranges
            .iter()
            .map(|r| slice16(&snippet.text, *r))
            .collect();
        assert_eq!(marked, ["onboarding", "wizard"]);

        let m = match_doc(&query("browser keys"), "Misc", &d).unwrap();
        assert_eq!(m.tier, Tier::ContentWords);
        let m = match_doc(&query("onbaording"), "Misc", &d).unwrap();
        assert_eq!(m.tier, Tier::ContentLoose);
        assert!(match_doc(&query("kanban"), "Misc", &d).is_none());
    }

    #[test]
    fn snippets_open_where_the_words_cluster() {
        let filler = "lorem ".repeat(40);
        let text = format!(
            "paths: ade-worker-design, worker-ui {filler} use the kanban ticket-worker skill"
        );
        let d = doc(&[(text.as_str(), SnippetRole::User)]);
        let m = match_doc(&query("kanban ticket worker"), "Misc", &d).unwrap();
        let snippet = m.snippet.unwrap();
        assert!(
            snippet.text.contains("kanban ticket-worker"),
            "{}",
            snippet.text
        );
        assert!(!snippet.text.contains("ade-worker"), "{}", snippet.text);
    }

    #[test]
    fn words_may_split_between_title_and_messages() {
        let d = doc(&[("we fixed the redirect", SnippetRole::User)]);
        let m = match_doc(&query("login redirect"), "Login page", &d).unwrap();
        assert_eq!(m.tier, Tier::ContentLoose);
        assert_eq!(m.snippet.unwrap().entry_id, "e0");
    }

    #[test]
    fn snippets_collapse_whitespace_and_cut_long_text() {
        let long = format!(
            "{}\n\n  the needle sits here   {}",
            "word ".repeat(60),
            "tail ".repeat(60)
        );
        let at = long.find("needle").unwrap();
        let (text, ranges) = snippet_of(&long, at, |w| w == "needle");
        assert!(text.starts_with('…'), "{text}");
        assert!(text.ends_with('…'), "{text}");
        assert!(!text.contains("  "), "{text}");
        assert_eq!(ranges.len(), 1);
        assert_eq!(slice16(&text, ranges[0]), "needle");
        assert!(text.chars().count() <= SNIPPET_LENGTH + 2);
    }

    #[test]
    fn snippets_read_as_prose_not_markdown() {
        let text = "## Where to start\n- `onboarding.yaml`: the **setup** flow\n> quoted 2 * 3";
        let (out, ranges) = snippet_of(text, 0, |w| w == "onboarding");
        assert_eq!(
            out,
            "Where to start onboarding.yaml: the setup flow quoted 2 * 3"
        );
        assert_eq!(slice16(&out, ranges[0]), "onboarding");
    }

    #[test]
    fn the_anchor_word_stays_in_the_window_however_long() {
        let text = format!("before needle{}", "x".repeat(200));
        let at = text.find("needle").unwrap();
        let (out, ranges) = snippet_of(&text, at, |w| w.starts_with("needle"));
        assert_eq!(ranges.len(), 1, "{out}");
        assert!(slice16(&out, ranges[0]).starts_with("needle"));
    }

    #[test]
    fn queries_past_the_limits_are_refused() {
        assert!(Query::parse(&"a".repeat(MAX_QUERY_CHARS + 1)).is_err());
        let many = vec!["word"; MAX_QUERY_TERMS + 1].join(" ");
        assert!(Query::parse(&many).is_err());
        let most = vec!["word"; MAX_QUERY_TERMS].join(" ");
        assert!(Query::parse(&most).unwrap().is_some());
        assert!(Query::parse("  ...  ").unwrap().is_none());
    }

    #[test]
    fn ranges_count_utf16_units() {
        let (text, ranges) = snippet_of("🚀 ship the rocket", 0, |w| w == "rocket");
        assert_eq!(slice16(&text, ranges[0]), "rocket");
        let ranges = mark("🚀 Rocket launch", |w| w == "Rocket");
        assert_eq!(slice16("🚀 Rocket launch", ranges[0]), "Rocket");
    }

    type Row<'a> = (&'a str, Option<&'a str>, &'a str, Option<&'a str>, &'a str);

    /// One entry per row `(id, parent, kind, bank, text)`, every row at the
    /// same millisecond so entry order is id order. `kind` is `user`,
    /// `assistant`, `result` (a function result), `custom` (a role-custom
    /// message) or `notice` (a `kind: "custom"` entry); `bank` stamps
    /// `origin.memory_bank`.
    fn transcript(rows: &[Row]) -> Vec<SessionEntry> {
        let entries: Vec<serde_json::Value> = rows
            .iter()
            .map(|&(id, parent, kind, bank, text)| {
                let content = serde_json::json!([{ "type": "text", "text": text }]);
                let mut entry = match kind {
                    "notice" => serde_json::json!({
                        "kind": "custom", "id": id, "parent_id": parent, "timestamp": 1,
                        "custom_type": "notice", "data": { "message": text }
                    }),
                    _ => {
                        let message = match kind {
                            "user" => serde_json::json!({
                                "role": "user", "timestamp": 1, "content": content
                            }),
                            "assistant" => serde_json::json!({
                                "role": "assistant", "timestamp": 1, "model": "m",
                                "provider": "p", "stop_reason": "end", "content": content
                            }),
                            "result" => serde_json::json!({
                                "role": "function_result", "timestamp": 1,
                                "function_call_id": "c", "function_id": "f", "content": content
                            }),
                            "custom" => serde_json::json!({
                                "role": "custom", "timestamp": 1,
                                "custom_type": "marker", "content": content
                            }),
                            other => panic!("unknown row kind {other}"),
                        };
                        serde_json::json!({
                            "kind": "message", "id": id, "parent_id": parent, "timestamp": 1,
                            "message": message
                        })
                    }
                };
                if let Some(bank) = bank {
                    entry["origin"] = serde_json::json!({ "memory_bank": bank, "turn_id": id });
                }
                entry
            })
            .collect();
        serde_json::from_value(serde_json::Value::Array(entries)).expect("entries deserialize")
    }

    fn bank(name: &str) -> JsonMap {
        serde_json::json!({ "memory_bank": name })
            .as_object()
            .expect("object")
            .clone()
    }

    /// The entry id of the scoped snippet for `words` under bank `name`.
    fn scoped_hit(entries: &[SessionEntry], words: &str, name: &str) -> Option<String> {
        let doc = SearchDoc::from_entries(entries);
        let found = match_scoped(&query(words), &doc, &bank(name))?;
        let snippet = found.snippet.expect("a scoped hit has a snippet");
        assert_eq!(
            snippet.origin,
            Some(bank(name)),
            "proof holds only the filter's keys"
        );
        Some(snippet.entry_id)
    }

    #[test]
    fn a_person_takes_the_stamp_of_the_answer_past_a_notice() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("n1", Some("u1"), "notice", None, "memory recalled"),
            ("v1", Some("n1"), "assistant", Some("a"), "noted"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
        assert_eq!(scoped_hit(&entries, "walrus", "b"), None);
    }

    #[test]
    fn a_person_takes_the_stamp_of_the_answer_past_a_custom_message() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("c1", Some("u1"), "custom", None, "marker"),
            ("v1", Some("c1"), "assistant", Some("a"), "noted"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
        assert_eq!(scoped_hit(&entries, "marker", "a"), None);
    }

    #[test]
    fn a_word_the_session_never_says_ends_the_match_before_any_copy() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("v1", Some("u1"), "assistant", Some("a"), "noted"),
        ]);
        let mut doc = SearchDoc::from_entries(&entries);
        assert!(match_scoped(&query("walrus"), &doc, &bank("a")).is_some());
        // The text still holds the word: only the cached vocabulary can say no.
        doc.vocabulary.remove("walrus");
        assert!(match_scoped(&query("walrus"), &doc, &bank("a")).is_none());
    }

    #[test]
    fn an_unanswered_message_is_in_no_scope() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("v1", Some("u1"), "assistant", Some("a"), "noted"),
            ("u2", Some("v1"), "user", None, "and the narwhal budget"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
        assert_eq!(scoped_hit(&entries, "narwhal", "a"), None);
    }

    // Same-millisecond entries sort by id, so `b2` is walked before `x1`:
    // only the stop at `x1` keeps `u1` from taking `b2`'s stamp.
    #[test]
    fn the_cover_stops_at_an_unstamped_assistant() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("x1", Some("u1"), "assistant", None, "noted"),
            ("u2", Some("x1"), "user", None, "the narwhal budget"),
            ("b2", Some("u2"), "assistant", Some("a"), "noted too"),
        ]);
        assert_eq!(scoped_hit(&entries, "narwhal", "a").as_deref(), Some("u2"));
        assert_eq!(scoped_hit(&entries, "walrus", "a"), None);
    }

    #[test]
    fn a_function_result_does_not_carry_the_cover_back() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("x1", Some("u1"), "assistant", Some("b"), "looking"),
            ("r1", Some("x1"), "result", None, "walrus file dump"),
            ("b2", Some("r1"), "assistant", Some("a"), "found it"),
        ]);
        assert_eq!(
            scoped_hit(&entries, "walrus plan", "b").as_deref(),
            Some("u1")
        );
        assert_eq!(scoped_hit(&entries, "walrus", "a"), None);
    }

    #[test]
    fn the_first_answer_wins_a_regenerated_branch() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("v1", Some("u1"), "assistant", Some("a"), "noted"),
            ("v2", Some("u1"), "assistant", Some("b"), "noted again"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
        assert_eq!(scoped_hit(&entries, "walrus", "b"), None);
        assert_eq!(scoped_hit(&entries, "again", "b").as_deref(), Some("v2"));
    }

    #[test]
    fn a_user_message_with_its_own_origin_is_never_in_scope() {
        let entries = transcript(&[
            (
                "u1",
                None,
                "user",
                Some("a"),
                "notification: the walrus task",
            ),
            ("v1", Some("u1"), "assistant", Some("a"), "on it"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a"), None);
        assert_eq!(scoped_hit(&entries, "on", "a").as_deref(), Some("v1"));
    }

    #[test]
    fn a_parent_cycle_terminates() {
        let entries = transcript(&[
            ("u1", Some("n1"), "user", None, "the walrus plan"),
            ("n1", Some("u1"), "notice", None, "loop"),
            ("v1", Some("u1"), "assistant", Some("a"), "noted"),
        ]);
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
    }

    #[test]
    fn from_entries_keeps_user_and_assistant_text_only() {
        let entries: Vec<SessionEntry> = serde_json::from_value(serde_json::json!([
            {
                "kind": "message", "id": "u1", "parent_id": null, "timestamp": 1,
                "message": { "role": "user", "timestamp": 1,
                    "content": [{ "type": "text", "text": "find the streamline chat" }] }
            },
            {
                "kind": "message", "id": "a1", "parent_id": "u1", "timestamp": 2,
                "message": { "role": "assistant", "timestamp": 2, "model": "m", "provider": "p",
                    "stop_reason": "end",
                    "content": [
                        { "type": "thinking", "text": "secretword" },
                        { "type": "text", "text": "Here it is." }
                    ] }
            }
        ]))
        .expect("entries deserialize");
        let doc = SearchDoc::from_entries(&entries);
        assert_eq!(doc.messages.len(), 2);
        assert!(doc.vocabulary.contains("streamline"));
        assert!(!doc.vocabulary.contains("secretword"));
    }

    // Prevents: `github` finds every chat with a link, and the excerpt shows
    // an address the chat doesn't.
    #[test]
    fn a_link_is_searched_by_its_words() {
        let entries = transcript(&[(
            "v1",
            None,
            "assistant",
            None,
            "See [the **plan**](https://github.com/acme/walrus/pull/7 \"Pull 7\") first",
        )]);
        let doc = SearchDoc::from_entries(&entries);
        assert!(match_doc(&query("github"), "Misc", &doc).is_none());
        assert!(match_doc(&query("walrus"), "Misc", &doc).is_none());
        let found = match_doc(&query("plan first"), "Misc", &doc).unwrap();
        assert_eq!(found.tier, Tier::ContentPhrase);
        assert_eq!(found.snippet.unwrap().text, "See the plan first");
    }

    #[test]
    fn only_what_a_chat_does_not_show_is_left_out() {
        for (text, shown) in [
            ("[PR](https://x.y)s", "PRs"),
            ("a ![diagram](/tmp/a.png) b", "a diagram(a.png) b"),
            ("![x](data:image/png;base64,iVBOR/w0KG)", "x()"),
            ("![](https://x.y/) ![]()", "() ()"),
            ("![a](https://x.y/b.png?z=c/d \"e / f\") g", "a(b.png) g"),
            ("![a](</b c/d e.png>)", "a(d e.png)"),
            ("[the\nplan](https://x.y/1) b", "the\nplan b"),
            ("- a ` b\n- [c](/d) and `e`", "- a ` b\n- c and `e`"),
            (
                "```diff\n- ```\n[a](b)\n```\n[c](d)",
                "```diff\n- ```\n[a](b)\n```\nc",
            ),
            ("[[1]](https://x.y/a_(b)) c", "[1] c"),
            ("[![build](a.svg)](https://x.y)", "build(a.svg)"),
            ("[a](<b c>) [d]( e 'f' )", "a d"),
            ("> - [é](/ü) ö", "> - é ö"),
            // Links hold no links, and pictures may.
            ("[a [b](/c)](d)", "[a b](d)"),
            ("![a [b](/c)](d.png)", "a b(d.png)"),
            ("![a [b [c](/d)](e)](f.png)", "a [b c](e)(f.png)"),
            ("[a [b](/c)](d) [e](/f)", "[a b](d) e"),
            ("\\![a](/b)", "\\!a"),
            // A line that names an address for later is not shown.
            (
                "[a][1] b\n\n[1]: https://x.y/c\n[2]: <d> 'e'\n",
                "[a][1] b\n\n",
            ),
            ("[1]: https://x.y (Pull 7)\n", ""),
            ("## a\n[1]: https://x.y\nb", "## a\nb"),
            ("a\n===\n[1]: https://x.y\nb", "a\n===\nb"),
            ("## [a](/b)\n[c](/d)", "## a\nc"),
            ("- a\n\n    [b](/c)", "- a\n\n    b"),
            ("a\n    [b](/c)", "a\n    b"),
        ] {
            assert_eq!(without_addresses(text), shown);
        }
        for shown_as_written in [
            "https://x.y/walrus",
            "`handlers[name](event)`",
            "``a ` [b](c)``",
            "```js\nrun[name](event)\n```",
            "> ~~~\n> run[name](event)\n> ```\n> run[name](event)",
            "\\[a](b)",
            "[1](see below)",
            "[a](b",
            "a](b)",
            "[a]\n(b)",
            "[a\n\nb](c)",
            "1. ```js\n   run[name](event)\n   ```",
            "- ~~~\n  run[name](event)",
            "    run[name](event)\n\n    run[name](event)",
            "- a\n\nb\n\n\trun[name](event)",
            "    ```\n    [a](b)",
            "[^1]: a note",
            "[1]: more than an address",
            "a\n[1]: https://x.y",
            "#a\n[1]: https://x.y",
            "[Bob]: yes (I think) we should ship the walrus",
            "[a]: b \"c",
            "[a]: b (",
            "# a\n    run[name](event)",
        ] {
            assert_eq!(without_addresses(shown_as_written), shown_as_written);
        }
        // Prevents: one message that holds up every search. Each of these openers
        // looked through all that came after it.
        let openers: String = (1..1000).map(|n| "`".repeat(n) + "x").collect();
        let begun = std::time::Instant::now();
        let many = format!("{}{}", "[".repeat(200_000), "[a](b)".repeat(20_000));
        without_addresses(&many);
        let pictures = format!("{}{}", "[".repeat(50_000), "](data:".repeat(50_000));
        assert_eq!(without_addresses(&pictures), pictures);
        assert_eq!(
            without_addresses(&format!("{openers}[a](b)")),
            format!("{openers}a")
        );
        assert!(begun.elapsed().as_secs() < 3, "{:?}", begun.elapsed());
        let long = format!("![a](data:image/png;base64,{}) b", "A".repeat(9000));
        assert_eq!(without_addresses(&long), "a() b");
        assert_eq!(
            without_addresses("```\n[a](b)\n```\n[c](d)"),
            "```\n[a](b)\n```\nc"
        );
    }
}
