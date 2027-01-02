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
//!   half the dictionary. Neither does a word of digits only: `2616`
//!   is not `2617`.
//!
//! Accents don't count (`cafe` finds `café` and the other way round), an
//! umlaut may be spelled out (`ueber` finds `über`), and Chinese, Japanese or
//! Thai, written without spaces, is found inside a run of text.
//!
//! Results rank in tiers (see [`Tier`]): title hits first, then a message
//! holding the query as a phrase, then a message holding every word, then
//! anything looser; newest first inside a tier. Content hits carry a
//! snippet of the best message with the matched words marked, offsets in
//! UTF-16 code units so a browser can slice the string directly.
//!
//! A query that is one pull request reference (`#12`, `owner/repo#12` or its
//! link) finds the chats that pull request belongs to (see
//! [`pull_request`]). Any other query also finds the chats whose branch it
//! names (see [`branch`]).
//!
//! An `origin` filter (see [`match_scoped`]) narrows a session to the
//! messages a stamp covers: an assistant message by its own entry
//! `origin`, a person's message by the origin of the first assistant
//! message that answers it.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::types::{AgentMessage, ContentBlock, JsonMap, SessionEntry, metadata_matches};

mod branch;
mod pull_request;

use pull_request::{ChatPullRequests, PullRequest, Reference, linked_in};
pub use pull_request::{PullRequestHit, PullRequestSource, match_session, session_needs_texts};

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

/// One message of a [`SearchDoc`].
#[derive(Debug, Clone)]
struct DocMessage {
    entry_id: Box<str>,
    role: SnippetRole,
    /// The entry's timestamp, milliseconds since epoch.
    created_at: i64,
    /// Where its text sits in the doc's [`Texts`].
    text: Range<usize>,
    /// The stamp that puts this message in an `origin` filter's scope,
    /// shared with the assistant message it comes from. `None` for a
    /// message no stamp covers.
    stamp: Option<Arc<JsonMap>>,
}

impl DocMessage {
    /// The message around `anchor` (see [`snippet_of`]) of its `text`, with what `hit`
    /// names of its words marked.
    fn snippet(
        &self,
        text: &str,
        anchor: Range<usize>,
        hit: impl Fn(&str) -> Vec<Range<usize>>,
    ) -> Snippet {
        let (text, ranges) = snippet_of(text, anchor, hit);
        Snippet {
            entry_id: self.entry_id.to_string(),
            role: self.role,
            text,
            ranges,
            created_at: Some(self.created_at),
            origin: None,
        }
    }
}

/// Every distinct lowercase word of a text, sorted, a line each. It is only
/// ever read from end to end, and a set of strings takes eight times the
/// memory: most words are shorter than the bookkeeping of a `String`. Behind a
/// word stand its other [`Spellings`], if it has any, a tab before each: working
/// them out takes far longer than a search.
#[derive(Debug, Clone, Default)]
struct Vocabulary(Arc<str>);

impl Vocabulary {
    fn of<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut all = BTreeSet::new();
        for text in texts {
            for (start, end) in words(text) {
                let word = lowercase(&text[start..end]);
                if !all.contains(word.as_ref()) {
                    all.insert(word.into_owned());
                }
            }
        }
        let mut lines = String::with_capacity(all.iter().map(|word| word.len() + 1).sum());
        for word in all {
            lines.push_str(&word);
            if let Some(other) = spellings(&word) {
                for way in [Some(&other.plain), other.umlauts.as_ref()] {
                    let Some(way) = way else { continue };
                    lines.push('\t');
                    lines.push_str(way);
                }
            }
            lines.push('\n');
        }
        Self(lines.into())
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        self.with_ways().map(|(word, _)| word)
    }

    /// Each word with the other ways to write it.
    fn with_ways(&self) -> impl Iterator<Item = (&str, Option<Ways<'_>>)> {
        self.0.split_terminator('\n').map(|line| {
            let Some((word, others)) = line.split_once('\t') else {
                return (line, None);
            };
            let (plain, umlauts) = match others.split_once('\t') {
                Some((plain, umlauts)) => (plain, Some(umlauts)),
                None => (others, None),
            };
            (word, Some(Ways { plain, umlauts }))
        })
    }
}

/// The texts of a doc's messages, one after the other, deflated: a search
/// reads them only where the vocabulary holds every word it looks for.
#[derive(Debug, Clone, Default)]
struct Texts(Arc<[u8]>);

impl Texts {
    /// Chat text is a third of its size at this level, and little less at the
    /// slower ones.
    const LEVEL: u8 = 4;

    fn pack(texts: &str) -> Self {
        Self(miniz_oxide::deflate::compress_to_vec(texts.as_bytes(), Self::LEVEL).into())
    }

    fn unpack(&self) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let texts = miniz_oxide::inflate::decompress_to_vec(&self.0).expect("packed by `pack`");
        String::from_utf8(texts).expect("packed from a string")
    }
}

/// A session's searchable text, built once per revision and reused until
/// the session changes. Held for every session searched, so it is kept small;
/// a clone shares it all.
#[derive(Debug, Clone, Default)]
pub struct SearchDoc {
    messages: Arc<[DocMessage]>,
    /// `None` once dropped to save memory (see [`SearchDoc::drop_texts`]).
    texts: Option<Texts>,
    /// Every distinct lowercase word across `messages`.
    vocabulary: Vocabulary,
    /// The pull requests the transcript names.
    pull_requests: Arc<ChatPullRequests>,
}

/// The other ways to write a word that isn't plain ASCII.
#[derive(Debug, Clone)]
struct Spellings {
    /// Without accents: `uber` for `über`.
    plain: String,
    /// With its umlauts spelled out: `ueber`.
    umlauts: Option<String>,
}

/// [`Spellings`], borrowed.
#[derive(Debug, Clone, Copy)]
struct Ways<'a> {
    plain: &'a str,
    umlauts: Option<&'a str>,
}

impl Spellings {
    fn ways(&self) -> Ways<'_> {
        Ways {
            plain: &self.plain,
            umlauts: self.umlauts.as_deref(),
        }
    }
}

/// Whether `ch` is surely written in one way, and no mark of the letter before it: what
/// fills whole texts, told without looking it up.
fn has_one_way(ch: char) -> bool {
    ch.is_ascii()
        || (is_unspaced(ch)
            && !is_mark(ch)
            // Letters that Unicode has twice.
            && !matches!(ch, '\u{f900}'..='\u{faff}' | '\u{2f800}'..='\u{2fa1f}'))
}

/// [`is_combining_mark`], which looks every letter up, without that for the scripts
/// that have thousands of them.
fn is_mark(ch: char) -> bool {
    ch >= '\u{300}'
        && !matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}')
        && is_combining_mark(ch)
}

/// `None` for a word that has only one way.
fn spellings(lower: &str) -> Option<Box<Spellings>> {
    if lower.chars().all(has_one_way) {
        return None;
    }
    let plain = plain(lower);
    let composed: String = lower.nfc().collect();
    // Its other accents go as well: `uebercafe` is `Übercafé`.
    let umlauts = composed.contains(['ä', 'ö', 'ü']).then(|| {
        let spelled = composed.replace('ä', "ae").replace('ö', "oe");
        self::plain(&spelled.replace('ü', "ue"))
    });
    (umlauts.is_some() || plain != lower).then(|| Box::new(Spellings { plain, umlauts }))
}

/// `lower` without accents, whether they are part of a letter or follow it, as
/// in file names from a Mac. Only of Latin and Greek letters: elsewhere such a
/// mark makes another letter, as in Russian `и` and `й`.
fn plain(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    let mut letter = ' ';
    for ch in lower.nfd() {
        if is_mark(ch) {
            if letter >= '\u{400}' {
                out.push(ch);
            }
            continue;
        }
        letter = ch;
        match ch {
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ø' => out.push('o'),
            'ł' => out.push('l'),
            'đ' => out.push('d'),
            _ => out.push(ch),
        }
    }
    // Letters of other scripts were taken apart too.
    out.nfc().collect()
}

/// A word of a query or a title.
#[derive(Debug, Clone)]
struct Word {
    lower: String,
    spellings: Option<Box<Spellings>>,
}

impl Word {
    fn new(text: &str) -> Self {
        let lower = text.to_lowercase();
        Self {
            spellings: spellings(&lower),
            lower,
        }
    }

    fn ways(&self) -> Option<Ways<'_>> {
        self.spellings.as_deref().map(Spellings::ways)
    }

    /// How this query word matches `word`, by the closest of their spellings. A
    /// typo counts only as they are written: `user` is one letter from `uber`.
    fn finds(&self, word: &str, other: Option<Ways<'_>>) -> Option<Strength> {
        let as_written = strength(&self.lower, word);
        let own = self.ways();
        if as_written == Some(Strength::Exact) || (own.is_none() && other.is_none()) {
            return as_written;
        }
        let only = |plain| Ways {
            plain,
            umlauts: None,
        };
        let own = own.unwrap_or_else(|| only(&self.lower));
        let other = other.unwrap_or_else(|| only(word));
        let other_ways = [Some(other.plain), other.umlauts];
        [Some(own.plain), own.umlauts]
            .into_iter()
            .flatten()
            .flat_map(|own| {
                let others = other_ways.into_iter().flatten();
                others.map(move |other| as_it_stands(own, other))
            })
            .max()
            .flatten()
            .max(as_written)
    }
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

    /// Heap the doc holds, roughly: the packed texts, the vocabulary, each
    /// message's id plus its fixed part, and each stamp once (an assistant's
    /// `origin` is shared by the user messages it covers).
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
                m.entry_id.len() + std::mem::size_of::<DocMessage>() + 16 + stamp
            })
            .sum();
        let texts = self.texts.as_ref().map_or(0, |texts| texts.0.len());
        (messages + texts + self.vocabulary.0.len() + self.pull_requests.heap_bytes()) as u64
    }

    pub fn has_texts(&self) -> bool {
        self.texts.is_some()
    }

    /// Keep what tells whether the session can match, a fifth of the doc. One
    /// that can (see [`needs_texts`]) is then built again to be searched.
    pub fn drop_texts(&mut self) {
        self.texts = None;
    }

    /// The messages' texts, one after the other.
    fn unpack(&self) -> String {
        debug_assert!(self.has_texts(), "searched without its texts");
        self.texts.as_ref().map(Texts::unpack).unwrap_or_default()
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
/// needs: the text of user and assistant messages, the pull requests it names
/// and, for the stamps (see [`SearchDocBuilder::finish`]), each entry's parent,
/// kind and timestamp.
#[derive(Default)]
pub struct SearchDocBuilder {
    nodes: HashMap<String, Node>,
    messages: Vec<DocMessage>,
    /// The messages' texts, one after the other.
    texts: String,
    pull_requests: ChatPullRequests,
    /// The pull requests each message links, by its entry, each with its place in the
    /// message's text: `texts` lacks the addresses behind a link's words.
    linked: HashMap<Box<str>, Vec<(PullRequest, usize)>>,
    /// The calls of `github::pr::create` by the entry that makes them.
    create_calls: HashMap<String, Vec<String>>,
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
    /// An entry that is neither a user nor an assistant message, known without
    /// reading it: a stamp's walk only passes through.
    pub fn pass(&mut self, id: &str, parent_id: Option<&str>) {
        let node = Node {
            parent: parent_id.map(str::to_string),
            timestamp: 0,
            kind: NodeKind::Other,
        };
        self.nodes.insert(id.to_string(), node);
    }

    /// The calls in the entry `id` that create a pull request. Their results
    /// say which: the only ones a doc is built from.
    pub fn create_calls(&self, id: &str) -> &[String] {
        self.create_calls.get(id).map_or(&[], Vec::as_slice)
    }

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
            AgentMessage::Assistant { content, .. } => {
                let calls = pull_request::create_calls(content);
                if !calls.is_empty() {
                    self.create_calls.insert(id.clone(), calls);
                }
                (SnippetRole::Assistant, content)
            }
            other => {
                self.pull_requests.add_created(other, *timestamp);
                return;
            }
        };
        let mut text = String::new();
        let mut linked: Vec<(PullRequest, usize)> = Vec::new();
        for block in content {
            let ContentBlock::Text { text: written } = block else {
                continue;
            };
            let hidden = addresses_in(written);
            let shown = without(written, &hidden);
            let is_empty = shown.trim().is_empty();
            if !is_empty && !text.is_empty() {
                text.push('\n');
            }
            let begins = text.len();
            let links = linked_in(written, &hidden).into_iter();
            linked.extend(links.map(|(pr, at)| (pr, begins + if is_empty { 0 } else { at })));
            if !is_empty {
                text.push_str(&shown);
            }
        }
        if text.is_empty() && linked.is_empty() {
            return;
        }
        if !linked.is_empty() {
            self.linked.insert(id.as_str().into(), linked);
        }
        let start = self.texts.len();
        self.texts.push_str(&text);
        self.messages.push(DocMessage {
            entry_id: id.as_str().into(),
            role,
            created_at: *timestamp,
            text: start..self.texts.len(),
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
        for message in &mut messages {
            message.stamp = stamps.get(&*message.entry_id).cloned().flatten();
        }
        let texts = &self.texts;
        let (mut pull_requests, mut linked) = (self.pull_requests, self.linked);
        for (index, message) in messages.iter().enumerate() {
            pull_requests.add_said(linked.remove(&*message.entry_id).unwrap_or_default(), index);
        }
        SearchDoc {
            vocabulary: Vocabulary::of(messages.iter().map(|m| &texts[m.text.clone()])),
            texts: Some(Texts::pack(texts)),
            messages: messages.into(),
            pull_requests: Arc::new(pull_requests),
        }
    }
}

/// What a chat doesn't show of `text`, in order. Of each Markdown link its words
/// alone are left: `see [the plan](https://x.y/1)` reads `see the plan`, and a
/// search for `github` would find every chat with a link. Nor does a chat show a
/// line that only names an address for later, `[1]: https://x.y`. A picture keeps
/// its file name, code its brackets, and an address that stands there itself stays.
fn addresses_in(text: &str) -> Vec<Range<usize>> {
    if !text.contains("](") && !text.contains("]:") {
        return Vec::new();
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
    hidden
}

/// `text` without what is `hidden` of it (see [`addresses_in`]).
fn without<'a>(text: &'a str, hidden: &[Range<usize>]) -> Cow<'a, str> {
    if hidden.is_empty() {
        return Cow::Borrowed(text);
    }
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
        // It stands on one line.
        let mut bytes = inner.bytes().take(MAX_ADDRESS);
        let end = bytes.position(|byte| matches!(byte, b'>' | b'\n' | b'\r'))?;
        inner[end..].starts_with('>').then_some(end + 1)?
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
    /// The query names a pull request this session created.
    PullRequestCreated,
    /// The query names a pull request this session only names.
    PullRequestMentioned,
    /// The query, of several words, is the name of this session's branch.
    Branch,
    /// The title holds the query as typed, but for case and accents.
    TitlePhrase,
    /// Every word starts a title word.
    TitleWords,
    /// Every word is in the title, some only with a typo.
    TitleFuzzy,
    /// One message holds the query's words in order.
    ContentPhrase,
    /// The query, of several words, is a start or a part of this session's
    /// branch.
    BranchPart,
    /// One message holds every word (exact or prefix).
    ContentWords,
    /// Every word is somewhere — spread over messages or the title, or
    /// with a typo.
    ContentLoose,
    /// The query's single word is this session's branch or starts a word in
    /// it.
    BranchWord,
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
    /// or the pull request answered the query.
    pub match_count: Option<u32>,
    /// The pull request the query names, when it is one of this session's.
    pub pull_request: Option<PullRequestHit>,
    /// This session's branch, when that is what the query found.
    pub branch: Option<String>,
}

/// A parsed query: its words and the phrase they make.
#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<Word>,
    /// Lowercase and without accents.
    phrase: String,
    /// The pull request the whole query names; `terms` and `phrase` are then
    /// its short form (`owner/repo#12` for a link).
    reference: Option<Reference>,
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
        let reference = Reference::parse(text);
        let short = reference.as_ref().map(Reference::short);
        let text = short.as_deref().unwrap_or(text);
        let terms: Vec<Word> = words(text)
            .into_iter()
            .map(|(start, end)| Word::new(&text[start..end]))
            .collect();
        if terms.len() > MAX_QUERY_TERMS {
            return Err(format!("query has more than {MAX_QUERY_TERMS} words"));
        }
        if terms.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            phrase: plain(&text.trim().to_lowercase()),
            terms,
            reference,
        }))
    }

    /// The parts of a matched word to mark: its places, as one where they lie
    /// over each other.
    fn parts(&self, word: &str) -> Vec<Range<usize>> {
        let mut parts: Vec<Range<usize>> = Vec::new();
        for place in self.places(word) {
            match parts.last_mut() {
                Some(last) if place.start < last.end => last.end = last.end.max(place.end),
                _ => parts.push(place),
            }
        }
        parts
    }

    /// Where a matched word holds what was asked for, in order, of those that
    /// begin together the longest first: all of it, or each place in a run of
    /// text without spaces.
    fn places(&self, word: &str) -> Vec<Range<usize>> {
        let terms: Vec<&str> = self
            .terms
            .iter()
            .map(|term| term.ways().map_or(term.lower.as_str(), |ways| ways.plain))
            .filter(|term| term.contains(is_unspaced))
            .collect();
        if terms.is_empty() {
            let whole = 0..word.len();
            return vec![whole];
        }
        // As the words are compared, with the letter that each piece is of.
        let mut folded = String::new();
        let mut letters: Vec<(usize, usize)> = Vec::new();
        let mut at = 0;
        while let Some(first) = word[at..].chars().next() {
            let marks = word[at + first.len_utf8()..]
                .chars()
                .take_while(|&ch| is_mark(ch));
            let end = at + first.len_utf8() + marks.map(char::len_utf8).sum::<usize>();
            letters.push((folded.len(), at));
            if end == at + first.len_utf8() && has_one_way(first) {
                folded.push(first.to_ascii_lowercase());
            } else {
                folded.push_str(&plain(&word[at..end].to_lowercase()));
            }
            at = end;
        }
        letters.push((folded.len(), word.len()));
        let mut found: Vec<Range<usize>> = Vec::new();
        for term in terms {
            for (from, &(start, begins)) in letters.iter().enumerate() {
                if start < folded.len() && folded[start..].starts_with(term) {
                    let end = start + term.len();
                    let after = letters[from..].iter().find(|&&(start, _)| start >= end);
                    found.push(begins..after.map_or(word.len(), |&(_, at)| at));
                }
            }
        }
        if found.is_empty() {
            let whole = 0..word.len();
            return vec![whole];
        }
        found.sort_unstable_by_key(|place| (place.start, Reverse(place.end)));
        found
    }
}

/// How each query word matched the title, and which words of a vocabulary it
/// matched how.
type Found<'a> = (Vec<Option<Strength>>, Vec<HashMap<&'a str, Strength>>);

/// Each query word's matches among the title words and the transcript
/// vocabulary: word -> strength, so scanning a message is a lookup per word
/// rather than an edit distance per word. `None` when a word lands nowhere.
fn find_words<'a>(query: &Query, title: &str, vocabulary: &'a Vocabulary) -> Option<Found<'a>> {
    let title_words: Vec<Word> = words(title)
        .into_iter()
        .map(|(s, e)| Word::new(&title[s..e]))
        .collect();
    let mut found = (Vec::new(), Vec::new());
    for term in &query.terms {
        let in_title = title_words
            .iter()
            .filter_map(|word| term.finds(&word.lower, word.ways()))
            .max();
        let in_content: HashMap<&str, Strength> = vocabulary
            .with_ways()
            .filter_map(|(word, other)| Some((word, term.finds(word, other)?)))
            .collect();
        if in_title.is_none() && in_content.is_empty() {
            return None;
        }
        found.0.push(in_title);
        found.1.push(in_content);
    }
    Some(found)
}

/// Whether [`match_doc`], or [`match_scoped`] with an empty title, reads the
/// texts of `doc`: not when a word lands nowhere, nor when the title has all.
pub fn needs_texts(query: &Query, title: &str, doc: &SearchDoc) -> bool {
    find_words(query, title, &doc.vocabulary)
        .is_some_and(|(in_title, _)| in_title.iter().any(Option::is_none))
}

/// Match one session. `None` when some query word lands nowhere.
pub fn match_doc(query: &Query, title: &str, doc: &SearchDoc) -> Option<DocMatch> {
    let messages: Vec<&DocMessage> = doc.messages.iter().collect();
    match_messages(query, title, &doc.vocabulary, &messages, || {
        doc.unpack().into()
    })
}

/// Match a title and `messages`, whose words `vocabulary` holds. `texts` is
/// asked for only when the messages may answer.
fn match_messages<'a>(
    query: &Query,
    title: &str,
    vocabulary: &Vocabulary,
    messages: &[&DocMessage],
    texts: impl FnOnce() -> Cow<'a, str>,
) -> Option<DocMatch> {
    let (title_best, content_hits) = find_words(query, title, vocabulary)?;
    let all_in_title = title_best.iter().all(Option::is_some);

    let title_ranges = mark(title, |text| {
        let word = Word::new(text);
        let mut terms = query.terms.iter();
        if terms.any(|term| term.finds(&word.lower, word.ways()).is_some()) {
            query.parts(text)
        } else {
            Vec::new()
        }
    });

    if all_in_title {
        let tier = if plain(&title.to_lowercase()).contains(&query.phrase) {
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
            pull_request: None,
            branch: None,
        });
    }

    // The best message: a phrase beats every word beats most words; the
    // earliest such message wins a tie (it is usually the ask that names
    // the topic).
    let texts = texts();
    let lookup = |word: &str| -> Vec<Option<Strength>> {
        let lower = lowercase(word);
        content_hits
            .iter()
            .map(|hits| hits.get(lower.as_ref()).copied())
            .collect()
    };
    let mut best: Option<(u8, usize, usize)> = None; // (rank, covered, index)
    let mut match_count = 0u32;
    for (index, message) in messages.iter().enumerate() {
        let text = &texts[message.text.clone()];
        let spans = words(text);
        let per_word: Vec<Vec<Option<Strength>>> =
            spans.iter().map(|&(s, e)| lookup(&text[s..e])).collect();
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
        let message = messages[index];
        let text = &texts[message.text.clone()];
        let spans = words(text);
        let per_word: Vec<Vec<Option<Strength>>> =
            spans.iter().map(|&(s, e)| lookup(&text[s..e])).collect();
        let anchor = spans
            .get(densest(&per_word, query.terms.len()))
            .map_or(0..0, |&(s, e)| {
                let place = query.places(&text[s..e]).swap_remove(0);
                s + place.start..s + place.end
            });
        message.snippet(text, anchor, |word| {
            if lookup(word).iter().any(Option::is_some) {
                query.parts(word)
            } else {
                Vec::new()
            }
        })
    });
    Some(DocMatch {
        tier,
        title_ranges,
        snippet,
        match_count: Some(match_count),
        pull_request: None,
        branch: None,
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
    // vocabulary cannot match ends it before any text is read.
    if !needs_texts(query, "", doc) {
        return None;
    }
    let texts = doc.unpack();
    // shortcut: vocabulary rebuilt per filtered call, cache per (session, filter) if history gets hot
    let vocabulary = Vocabulary::of(in_scope.iter().map(|m| &texts[m.text.clone()]));
    let mut found = match_messages(query, "", &vocabulary, &in_scope, || texts.as_str().into())?;
    let snippet = found.snippet.as_mut()?;
    let stamp = in_scope
        .iter()
        .find(|m| *m.entry_id == *snippet.entry_id)?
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

/// How `term` matches `word` (both lowercase) without a typo.
fn as_it_stands(term: &str, word: &str) -> Option<Strength> {
    if word == term {
        return Some(Strength::Exact);
    }
    let found = word.starts_with(term)
        || (!term.is_ascii() && term.contains(is_unspaced) && word.contains(term));
    found.then_some(Strength::Prefix)
}

/// How `term` matches `word` (both lowercase).
fn strength(term: &str, word: &str) -> Option<Strength> {
    let as_it_stands = as_it_stands(term, word);
    if as_it_stands.is_some() {
        return as_it_stands;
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
    // `stremlin` for `streamlines`). A run without spaces is no word that is
    // being typed: only what was asked for is looked for in there.
    let whole = word_chars.len().abs_diff(term_chars.len()) <= budget
        && within(&term_chars, &word_chars, budget);
    let head = !is_unspaced(term_chars[0])
        && word_chars.len() > term_chars.len()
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

/// `word` in lower case, as it is when nothing changes: most words are.
fn lowercase(word: &str) -> Cow<'_, str> {
    let is_lower = |ch: char| {
        // Most letters of most texts, `ß` to `ÿ` among them, need no table.
        if has_one_way(ch) || matches!(ch, 'ß'..='ÿ') {
            return !ch.is_ascii_uppercase();
        }
        let mut lower = ch.to_lowercase();
        lower.next() == Some(ch) && lower.next().is_none()
    };
    match word.chars().all(is_lower) {
        true => word.into(),
        false => word.to_lowercase().into(),
    }
}

/// Whether `ch` is of a script written without spaces: Thai, Japanese,
/// Chinese. There a word stands anywhere in a run of text.
fn is_unspaced(ch: char) -> bool {
    matches!(ch,
        '\u{e00}'..='\u{e7f}'
        | '\u{3005}'..='\u{3007}'
        | '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff66}'..='\u{ff9f}'
        | '\u{20000}'..='\u{3ffff}')
}

/// Byte spans of the words in `text`: runs of alphanumeric characters, with
/// the marks that follow a letter (accents, Thai tones). One ends too where a
/// script without spaces meets another: `把README更新` is three.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    // Where it began, and whether its script is one without spaces.
    let mut word: Option<(usize, bool)> = None;
    for (at, ch) in text.char_indices() {
        let (goes_on, is_unspaced) = if ch.is_ascii() {
            (ch.is_ascii_alphanumeric(), false)
        } else if matches!(ch, 'à'..='ö' | 'ø'..='ÿ') {
            (true, false)
        } else if !is_mark(ch) {
            (ch.is_alphanumeric(), is_unspaced(ch))
        } else if word.is_some() {
            continue;
        } else {
            // A mark alone is no word: without accents, nothing is left of it.
            (false, false)
        };
        if let Some((start, unspaced)) = word
            && (!goes_on || is_unspaced != unspaced)
        {
            spans.push((start, at));
            word = None;
        }
        if goes_on {
            word.get_or_insert((at, is_unspaced));
        }
    }
    if let Some((start, _)) = word {
        spans.push((start, text.len()));
    }
    spans
}

/// UTF-16 ranges of what `hit` names of the words in `text`.
fn mark(text: &str, hit: impl Fn(&str) -> Vec<Range<usize>>) -> Vec<Range16> {
    let mut ranges = Vec::new();
    let mut units = 0usize;
    let mut cursor = 0usize;
    for (start, end) in words(text) {
        for part in hit(&text[start..end]) {
            let (from, to) = (start + part.start, start + part.end);
            units += text[cursor..from].encode_utf16().count();
            let len = text[from..to].encode_utf16().count();
            ranges.push([units, units + len]);
            units += len;
            cursor = to;
        }
    }
    ranges
}

/// Characters of context kept before the first match.
const SNIPPET_BEFORE: usize = 40;
/// Total characters a snippet aims for.
const SNIPPET_LENGTH: usize = 160;

/// A window of `text` opening a little before `match_at` (a word, or one place in
/// a run without spaces), whitespace collapsed to single spaces, with what `hit`
/// names of its words marked.
fn snippet_of(
    text: &str,
    match_at: Range<usize>,
    hit: impl Fn(&str) -> Vec<Range<usize>>,
) -> (String, Vec<Range16>) {
    let spans = words(text);
    let first = match_at.start;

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
            // Within a run that is longer than the window.
            .unwrap_or(start);
    }
    let mut end = text[start..]
        .char_indices()
        .nth(SNIPPET_LENGTH)
        .map_or(text.len(), |(at, _)| start + at);
    if end < text.len() {
        // Do not cut a word in half: end where the last whole word ends. A run
        // without spaces holds many, and may be cut.
        let cuts_a_run = spans
            .iter()
            .any(|&(s, e)| s < end && e > end && text[s..].starts_with(is_unspaced));
        if !cuts_a_run {
            end = spans
                .iter()
                .map(|&(_, e)| e)
                .rfind(|&e| e > start && e <= end)
                .unwrap_or(end);
        }
    }
    // The match the window opens on is always inside it, even when that
    // word alone runs past SNIPPET_LENGTH (a long path or identifier); the
    // reader truncates the row, never the reason it matched. In a text without
    // spaces that is no longer than a query: a match in it whose place isn't
    // known is all of the text.
    let mut reason = match_at.end;
    if text[first..].starts_with(is_unspaced) {
        // Each letter may have a mark.
        let longest = text[first..].char_indices().nth(2 * MAX_QUERY_CHARS);
        reason = longest.map_or(reason, |(at, _)| reason.min(first + at));
    }
    end = end.max(reason);

    let marked: Vec<(usize, usize)> = spans
        .iter()
        .filter(|&&(s, e)| s < end && e > start)
        .flat_map(|&(s, e)| {
            let parts = hit(&text[s..e]).into_iter();
            parts.map(move |part| (s + part.start, s + part.end))
        })
        // A run, and a match in it, may go on past the window's edge.
        .filter(|&(s, e)| s < end && e > start)
        .map(|(s, e)| (s.max(start), e.min(end)))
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

    fn without_addresses(text: &str) -> Cow<'_, str> {
        without(text, &addresses_in(text))
    }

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
            for (message, stamp) in Arc::make_mut(&mut stamped.messages).iter_mut().zip(stamps) {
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
        let mut texts = String::new();
        let mut found = Vec::new();
        for (index, (text, role)) in messages.iter().enumerate() {
            let start = texts.len();
            texts.push_str(text);
            found.push(DocMessage {
                entry_id: format!("e{index}").into(),
                role: *role,
                created_at: 1_000 + index as i64,
                text: start..texts.len(),
                stamp: None,
            });
        }
        SearchDoc {
            messages: found.into(),
            vocabulary: Vocabulary::of(messages.iter().map(|(text, _)| *text)),
            texts: Some(Texts::pack(&texts)),
            ..SearchDoc::default()
        }
    }

    fn slice16(text: &str, [from, to]: Range16) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[from..to]).expect("valid utf-16 slice")
    }

    /// Marks the whole of each accepted word.
    fn whole(hit: impl Fn(&str) -> bool) -> impl Fn(&str) -> Vec<Range<usize>> {
        move |word| hit(word).then_some(0..word.len()).into_iter().collect()
    }

    /// The tier `asked` reaches in a message, and what its excerpt marks.
    fn found(asked: &str, said: &str) -> Option<(Tier, Vec<String>)> {
        let hit = match_doc(&query(asked), "Misc", &doc(&[(said, SnippetRole::User)]))?;
        let snippet = hit.snippet.expect("a message was hit");
        let marked = snippet.ranges.iter().map(|r| slice16(&snippet.text, *r));
        Some((hit.tier, marked.collect()))
    }

    #[test]
    fn accents_do_not_count() {
        for (asked, said, marked) in [
            ("cafe", "im Café", "Café"),
            ("café", "the cafe", "cafe"),
            // An accent of its own, as in file names from a Mac.
            (
                "resume",
                "my Re\u{301}sume\u{301}.pdf",
                "Re\u{301}sume\u{301}",
            ),
            (
                "résumé",
                "my Re\u{301}sume\u{301}.pdf",
                "Re\u{301}sume\u{301}",
            ),
            ("uber", "Über uns", "Über"),
            ("ueber", "Über uns", "Über"),
            ("über", "Ueber uns", "Ueber"),
            ("strasse", "die Straße", "Straße"),
            ("groesse", "die Größenordnung", "Größenordnung"),
            ("lodz", "nach Łódź", "Łódź"),
            // Both at once, and each spelled out in another place.
            ("uebercafe", "im Übercafé", "Übercafé"),
            ("maedchenbücher", "die Mädchenbuecher", "Mädchenbuecher"),
        ] {
            let hit = found(asked, said);
            assert_eq!(
                hit,
                Some((Tier::ContentPhrase, vec![marked.to_string()])),
                "{asked} in {said}"
            );
        }
        // "ue" is an umlaut only where one is written.
        assert_eq!(found("due", "durch"), None);
        // No typo counts across spellings.
        for (asked, said) in [
            ("user", "über"),
            ("über", "user"),
            ("tür", "terminal"),
            ("fuel", "für"),
        ] {
            assert_eq!(found(asked, said), None, "{asked} in {said}");
        }
        // Another letter in Russian, not an accent.
        assert_eq!(found("мои", "мой"), None);
        let title = match_doc(&query("ueber uns"), "Über uns", &SearchDoc::default()).unwrap();
        assert_eq!(title.tier, Tier::TitleWords);
        let title = match_doc(&query("uber uns"), "Über uns", &SearchDoc::default()).unwrap();
        assert_eq!(title.tier, Tier::TitlePhrase);
    }

    #[test]
    fn a_word_is_found_in_text_without_spaces() {
        let hit = |marked: &str| Some((Tier::ContentPhrase, vec![marked.to_string()]));
        assert_eq!(found("搜索", "请修复搜索结果。"), hit("搜索"));
        assert_eq!(found("検索", "🚀 この検索を直す"), hit("検索"));
        assert_eq!(found("搜索", "请修复结果"), None);
        assert_eq!(found("readme", "把README更新一下"), hit("README"));
        // Each place in a run, and nothing between them.
        let (tier, marked) = found("修复 结果", "请修复搜索结果和结果").unwrap();
        assert_eq!(tier, Tier::ContentWords);
        assert_eq!(marked, ["修复", "结果", "结果"]);
        assert_eq!(found("人々", "人は時々"), None);
        // Thai with its tone marks, and Japanese as a Mac writes a file name.
        assert_eq!(found("น้ำ", "ดื่มน้ำ"), hit("น้ำ"));
        assert_eq!(found("น้ำ", "นาำ"), None);
        let decomposed = "デバッグ";
        assert_eq!(found("デバッグ", decomposed), hit(decomposed));
        // Korean has spaces: a word is found by its start, not inside another.
        assert_eq!(found("검색", "검색을 고쳐"), hit("검색을"));
        assert_eq!(found("색을", "검색을 고쳐"), None);
        let title = match_doc(&query("结果"), "搜索结果页面", &SearchDoc::default()).unwrap();
        assert_eq!(title.title_ranges, [[2, 4]]);
        let marked = |asked: &str, title: &str| {
            let found = match_doc(&query(asked), title, &SearchDoc::default());
            found.unwrap().title_ranges
        };
        // Where it stands, also when the title writes its marks apart.
        let apart = "前テ\u{3099}ハ\u{3099}ック\u{3099}後";
        assert_eq!(marked("デバッグ", apart), [[1, 8]]);
        assert_eq!(marked("人人", "人人人"), [[0, 3]]);
        // A typo only in a run that is as long as what was asked for.
        assert_eq!(marked("搜索结果", "搜索结里"), [[0, 4]]);
        assert_eq!(found("搜索结果", "搜索结里和别的"), None);
    }

    // Prevents: a mark that stands alone, of which nothing is left without
    // accents, found at the start of every word.
    #[test]
    fn a_mark_alone_is_no_word() {
        for mark in ["\u{345}", "\u{363}", "\u{301}"] {
            assert!(Query::parse(mark).unwrap().is_none(), "{mark:?}");
        }
        assert_eq!(words("\u{363}a b"), [(2, 3), (4, 5)]);
    }

    // Prevents: a snippet as long as a whole text without spaces, and one that
    // marks nothing.
    #[test]
    fn a_long_run_without_spaces_is_cut_around_the_match() {
        let text = format!("{}搜索{}", "请修复".repeat(200), "结果".repeat(300));
        let entries = transcript(&[("v1", None, "assistant", None, text.as_str())]);
        let doc = SearchDoc::from_entries(&entries);
        let snippet = match_doc(&query("搜索"), "Misc", &doc).unwrap();
        let snippet = snippet.snippet.unwrap();
        assert!(snippet.text.chars().count() <= SNIPPET_LENGTH + 2);
        let [[from, to]] = snippet.ranges[..] else {
            panic!("{:?}", snippet.ranges)
        };
        // All of them are one UTF-16 unit.
        let shown: String = snippet.text.chars().skip(from).take(to - from).collect();
        assert_eq!(shown, "搜索");
        assert!(from >= SNIPPET_BEFORE - 1, "{from}");
        // Also behind a word, and when all of it is what was asked for.
        for (asked, text) in [
            (
                "搜索",
                format!("Hi 请修复请修复请修复请修复搜索{}", "结果".repeat(300)),
            ),
            ("搜搜", "搜".repeat(20_000)),
        ] {
            let entries = transcript(&[("v1", None, "assistant", None, text.as_str())]);
            let found = match_doc(&query(asked), "Misc", &SearchDoc::from_entries(&entries));
            let snippet = found.unwrap().snippet.unwrap();
            let length = snippet.text.chars().count();
            assert!(
                (SNIPPET_LENGTH..=SNIPPET_LENGTH + 2).contains(&length),
                "{length}"
            );
            assert_eq!(snippet.ranges.len(), 1, "{asked}");
        }
        // The window ends within the second match: what is left of it is marked.
        let please = |count| "请".repeat(count);
        let text = format!("{}搜索{}搜索{}", please(200), please(117), please(100));
        let entries = transcript(&[("v1", None, "assistant", None, text.as_str())]);
        let found = match_doc(&query("搜索"), "Misc", &SearchDoc::from_entries(&entries));
        let ranges = found.unwrap().snippet.unwrap().ranges;
        assert_eq!(ranges, [[41, 43], [160, 161]]);
        // A mark that makes another letter of the first one: its place isn't known.
        let text = format!("か\u{3099}{}", "あ".repeat(20_000));
        let entries = transcript(&[("v1", None, "assistant", None, text.as_str())]);
        let found = match_doc(&query("か"), "Misc", &SearchDoc::from_entries(&entries));
        let shown = found.unwrap().snippet.unwrap().text;
        assert!(shown.chars().count() <= 2 * MAX_QUERY_CHARS + 2);
        // What was asked for is there to its end, however long it is.
        let asked = format!("{}索", "搜".repeat(129));
        let text = format!("{}{asked}{}", "请".repeat(200), "果".repeat(200));
        let entries = transcript(&[("v1", None, "assistant", None, text.as_str())]);
        let found = match_doc(&query(&asked), "Misc", &SearchDoc::from_entries(&entries));
        let snippet = found.unwrap().snippet.unwrap();
        let [[from, to]] = snippet.ranges[..] else {
            panic!("{:?}", snippet.ranges)
        };
        let shown: String = snippet.text.chars().skip(from).take(to - from).collect();
        assert_eq!(shown, asked);
    }

    // Prevents: an accent of a rarer kind that makes a word another one.
    #[test]
    fn every_accent_of_a_latin_letter_is_left_out() {
        for accent in ['\u{301}', '\u{1ab0}', '\u{1dc4}', '\u{20d7}', '\u{fe20}'] {
            assert_eq!(plain(&format!("a{accent}b")), "ab", "{accent:?}");
        }
        for word in ["й", "が", "ไม่", "नि"] {
            assert_eq!(plain(word), word);
        }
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
        let (text, ranges) = snippet_of(&long, at..at + 6, whole(|w| w == "needle"));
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
        let (out, ranges) = snippet_of(text, 0..0, whole(|w| w == "onboarding"));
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
        let (out, ranges) = snippet_of(&text, at..text.len(), whole(|w| w.starts_with("needle")));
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
        let (text, ranges) = snippet_of("🚀 ship the rocket", 0..0, whole(|w| w == "rocket"));
        assert_eq!(slice16(&text, ranges[0]), "rocket");
        let ranges = mark("🚀 Rocket launch", whole(|w| w == "Rocket"));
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

    // Prevents: a search reading every tool result just to know who answers whom.
    #[test]
    fn an_entry_known_by_its_parent_alone_passes_a_stamp_on() {
        let entries = transcript(&[
            ("u1", None, "user", None, "the walrus plan"),
            ("n1", Some("u1"), "notice", None, "memory recalled"),
            ("r1", Some("n1"), "result", None, "walrus walrus"),
            ("v1", Some("r1"), "assistant", Some("a"), "noted"),
        ]);
        let mut builder = SearchDocBuilder::default();
        for entry in &entries {
            match entry.id() {
                "r1" => builder.pass("r1", Some("n1")),
                _ => builder.add(entry),
            }
        }
        let hit = match_scoped(&query("walrus"), &builder.finish(), &bank("a"));
        let snippet = hit.expect("in scope").snippet.expect("a snippet");
        assert_eq!(snippet.entry_id, "u1");
        assert_eq!(scoped_hit(&entries, "walrus", "a").as_deref(), Some("u1"));
    }

    #[test]
    fn a_doc_without_its_texts_tells_whether_they_are_needed() {
        let mut doc = doc(&[("The walrus plan, twice: a WALRUS.", SnippetRole::User)]);
        let whole = doc.heap_bytes();
        doc.drop_texts();
        assert!(!doc.has_texts());
        assert!(doc.heap_bytes() < whole);

        assert!(needs_texts(&query("walrus"), "notes", &doc));
        assert!(needs_texts(&query("notes walrs"), "notes", &doc));
        assert!(!needs_texts(&query("penguin"), "notes", &doc), "nowhere");
        assert!(!needs_texts(&query("walrus penguin"), "notes", &doc));
        assert!(!needs_texts(&query("walrus"), "The walrus", &doc), "titled");
        assert!(match_doc(&query("walrus"), "The walrus", &doc).is_some());
        assert!(match_doc(&query("penguin"), "notes", &doc).is_none());
    }

    // Prevents: a chat that is found only while its texts are in memory.
    #[test]
    fn a_doc_without_its_texts_goes_by_the_same_words() {
        for (asked, said, is_found) in [
            ("cafe", "im Café", true),
            ("café", "the cafe", true),
            ("resume", "my Re\u{301}sume\u{301}.pdf", true),
            ("ueber", "Über uns", true),
            ("検索", "この検索を直す", true),
            ("readme", "把README更新一下", true),
            ("น้ำ", "ดื่มน้ำ", true),
            ("user", "über", false),
            ("мои", "мой", false),
            ("人々", "人は時々", false),
            ("색을", "검색을 고쳐", false),
        ] {
            let mut doc = doc(&[(said, SnippetRole::User)]);
            let found = match_doc(&query(asked), "Misc", &doc);
            assert_eq!(found.is_some(), is_found, "{asked} in {said}");
            doc.drop_texts();
            let needed = needs_texts(&query(asked), "Misc", &doc);
            assert_eq!(needed, is_found, "{asked} in {said}, dropped");
        }
    }

    #[test]
    fn packed_texts_and_words_come_back_as_they_were() {
        let texts = "Größe, ÇA VA 2616\nİstanbul 日本語 \u{1F980} walrus walrus";
        assert_eq!(Texts::pack(texts).unpack(), texts);
        assert_eq!(Texts::pack("").unpack(), "");
        let vocabulary = Vocabulary::of([texts, "walrus 2616"].into_iter());
        let expected: BTreeSet<String> = words(texts)
            .into_iter()
            .map(|(start, end)| texts[start..end].to_lowercase())
            .collect();
        assert!(vocabulary.iter().eq(expected.iter().map(String::as_str)));
        assert_eq!(Vocabulary::default().iter().count(), 0);
    }

    /// Worked out for each search, they took ninety times as long as the search.
    #[test]
    fn a_vocabulary_keeps_the_other_ways_to_write_its_words() {
        let text = "über Café log 月光 か\u{3099}く ไม้ Straße";
        let vocabulary = Vocabulary::of([text].into_iter());
        let ways: Vec<_> = vocabulary
            .with_ways()
            .map(|(word, other)| (word, other.map(|ways| (ways.plain, ways.umlauts))))
            .collect();
        assert_eq!(
            ways,
            [
                ("café", Some(("cafe", None))),
                ("log", None),
                ("straße", Some(("strasse", None))),
                ("über", Some(("uber", Some("ueber")))),
                ("ไม้", None),
                ("か\u{3099}く", Some(("がく", None))),
                ("月光", None),
            ]
        );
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
        doc.vocabulary = Vocabulary::of(["a"].into_iter());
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
        assert!(doc.vocabulary.iter().any(|word| word == "streamline"));
        assert!(!doc.vocabulary.iter().any(|word| word == "secretword"));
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
            "[plan](<https://x.y/walrus\naddress>)",
            "[plan](<https://x.y/walrus\r\naddress>)",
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
