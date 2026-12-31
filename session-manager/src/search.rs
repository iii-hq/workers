//! Fuzzy full-text search over session titles and transcripts — the engine
//! behind `session::search`.
//!
//! Each session becomes a [`SearchDoc`]: its title plus the plain text of
//! every user and assistant message (function calls, their results and
//! thinking are left out — they are mostly file dumps and would drown the
//! words people remember). A query is split into words, and every word must
//! land somewhere in the session, by one of three strengths:
//!
//! - **exact**: the whole word (`login` finds `login`);
//! - **prefix**: the start of a word (`stream` finds `streamlines`);
//! - **fuzzy**: a typo away (`stremline` finds `streamline`): one edit for
//!   words of four to seven characters, two from eight, the first letter
//!   always right. Shorter words never match fuzzily — `cat` would find
//!   half the dictionary. Neither does a word of digits only: `2616`
//!   is not `2617`.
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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Serialize;

use crate::types::{AgentMessage, ContentBlock, JsonMap, SessionEntry, metadata_matches};

mod branch;
mod pull_request;

use pull_request::{ChatPullRequests, Reference};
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
    /// The message around byte offset `anchor` (a word start) of its `text`,
    /// with the words `hit` accepts marked.
    fn snippet(&self, text: &str, anchor: usize, hit: impl Fn(&str) -> bool) -> Snippet {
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
/// memory: most words are shorter than the bookkeeping of a `String`.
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
            lines.push('\n');
        }
        Self(lines.into())
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.split_terminator('\n')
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
        let text = content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return;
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
        let mut pull_requests = self.pull_requests;
        for (index, message) in messages.iter().enumerate() {
            pull_requests.add_said(&texts[message.text.clone()], index);
        }
        SearchDoc {
            vocabulary: Vocabulary::of(messages.iter().map(|m| &texts[m.text.clone()])),
            texts: Some(Texts::pack(texts)),
            messages: messages.into(),
            pull_requests: Arc::new(pull_requests),
        }
    }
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
    /// The title holds the query as typed (case-insensitive).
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

/// A parsed query: its lowercase words and the phrase they make.
#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<String>,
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
            reference,
        }))
    }
}

/// What `session::find` looks for in one chat.
///
/// The text is Markdown and the reader sees it drawn, so this decides on the
/// safe side: a message passes when it holds every word of the query, read
/// with the marks and links that can stand inside a word taken out. The words
/// may be apart, or in a link's address; the reader, which draws the message,
/// drops those.
#[derive(Debug, Clone)]
pub struct FindQuery {
    needles: Vec<String>,
    /// The query is symbols only (`=>`): the marks count then.
    symbols: bool,
}

impl FindQuery {
    /// `Ok(None)` for a blank query; `Err` (the message for
    /// `session/invalid_request`) past [`MAX_QUERY_CHARS`].
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        if text.chars().count() > MAX_QUERY_CHARS {
            return Err(format!("query is longer than {MAX_QUERY_CHARS} characters"));
        }
        let plain = folded(text, &MARKS);
        let mut needles: Vec<String> = words(&plain)
            .into_iter()
            .map(|(start, end)| plain[start..end].to_string())
            .collect();
        let symbols = needles.is_empty();
        if symbols {
            needles = text.split_whitespace().map(str::to_string).collect();
        }
        Ok((!needles.is_empty()).then_some(Self { needles, symbols }))
    }

    fn can_be_in(&self, text: &str) -> bool {
        // `&lt;` or `caf&eacute;`: what it is drawn as is the reader's to say.
        if has_entity(text) {
            return true;
        }
        let (as_written, bare) = if self.symbols {
            (text.to_string(), folded(text, &['\\']))
        } else {
            let plain = folded(text, &MARKS);
            let bare = without_links(&plain);
            (plain, bare)
        };
        self.needles
            .iter()
            .all(|needle| as_written.contains(needle) || bare.contains(needle))
    }
}

/// Markdown marks that can stand inside a word: `**fold**ed`, `max\_width`.
const MARKS: [char; 5] = ['*', '_', '`', '~', '\\'];

/// `text` in lower case and without the characters in `drop`. Lowered letter
/// by letter, so a word reads the same wherever it stands: Greek has a small
/// sigma of its own for the end of a word.
fn folded(text: &str, drop: &[char]) -> String {
    text.chars()
        .filter(|ch| !drop.contains(ch))
        .flat_map(char::to_lowercase)
        .map(|ch| if ch == 'ς' { 'σ' } else { ch })
        .collect()
}

/// `text` with each link as its words alone: `[PR](https://x.y)s` reads
/// `PRs`, and so does `[PR][1]s`.
fn without_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['[', ']']) {
        out.push_str(&rest[..at]);
        let closes = rest[at..].starts_with(']');
        rest = &rest[at + 1..];
        if !closes {
            continue;
        }
        let end = match rest.chars().next() {
            Some('(') => rest.find(')'),
            Some('[') => rest.find(']'),
            _ => None,
        };
        if let Some(end) = end {
            rest = &rest[end + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Whether `text` has an HTML entity: `&amp;`, `&#39;`.
fn has_entity(text: &str) -> bool {
    text.split('&').skip(1).any(|after| {
        after
            .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '#')
            .is_some_and(|end| end > 1 && after[end..].starts_with(';'))
    })
}

/// The newest messages of `path` (entry ids, oldest first) that can hold the
/// query, oldest first, and whether an older one can too. Ends at `limit`
/// messages or `max_bytes` of text, but never before the first message.
pub fn find_page<'a>(
    query: &FindQuery,
    doc: &SearchDoc,
    path: &[&'a str],
    limit: usize,
    max_bytes: usize,
) -> (Vec<&'a str>, bool) {
    let texts = doc.unpack();
    let texts: HashMap<&str, &str> = doc
        .messages
        .iter()
        .map(|message| (&*message.entry_id, &texts[message.text.clone()]))
        .collect();
    let mut page = Vec::new();
    let mut bytes = 0;
    let mut has_more = false;
    for id in path.iter().rev() {
        let Some(text) = texts.get(id).filter(|text| query.can_be_in(text)) else {
            continue;
        };
        bytes += text.len();
        if !page.is_empty() && (page.len() >= limit || bytes > max_bytes) {
            has_more = true;
            break;
        }
        page.push(*id);
    }
    page.reverse();
    (page, has_more)
}

/// How each query word matched the title, and which words of a vocabulary it
/// matched how.
type Found<'a> = (Vec<Option<Strength>>, Vec<HashMap<&'a str, Strength>>);

/// Each query word's matches among the title words and the transcript
/// vocabulary: word -> strength, so scanning a message is a lookup per word
/// rather than an edit distance per word. `None` when a word lands nowhere.
fn find_words<'a>(query: &Query, title: &str, vocabulary: &'a Vocabulary) -> Option<Found<'a>> {
    let title_words: Vec<String> = words(title)
        .into_iter()
        .map(|(s, e)| title[s..e].to_lowercase())
        .collect();
    let mut found = (Vec::new(), Vec::new());
    for term in &query.terms {
        let in_title = title_words
            .iter()
            .filter_map(|word| strength(term, word))
            .max();
        let in_content: HashMap<&str, Strength> = vocabulary
            .iter()
            .filter_map(|word| strength(term, word).map(|s| (word, s)))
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
            .map_or(0, |&(s, _)| s);
        message.snippet(text, anchor, |word| {
            lookup(word).iter().any(Option::is_some)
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

/// `word` in lower case, as it is when nothing changes: most words are.
fn lowercase(word: &str) -> Cow<'_, str> {
    match word
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        true => word.into(),
        false => word.to_lowercase().into(),
    }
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

    fn found(text: &str, message: &str) -> bool {
        FindQuery::parse(text)
            .expect("query within limits")
            .expect("query is not blank")
            .can_be_in(message)
    }

    #[test]
    fn find_reads_through_markdown_marks() {
        assert!(found("Fold open", "the **fold** is _open_"));
        assert!(found("folded", "the **fold**ed text"));
        assert!(found("max_width", "set `max_width` to 0"));
        assert!(found(
            "the gateway again",
            "[the gateway](https://x.y) again"
        ));
        assert!(found("PRs", "two [PR](https://x.y/1)s"));
        assert!(found("PRs", "two [PR][1]s, [folded]"));
        assert!(found("x.y", "[the gateway](https://x.y) again"));
        assert!(found("CAFÉ", "a café"));
        assert!(found("café", "a caf&eacute;"));
        assert!(found("ΟΔΟΣ", "ΟΔΟΣΗΜΑ"));
        assert!(!found("folder", "the **fold**ed text"));
    }

    #[test]
    fn find_takes_symbols_as_they_are() {
        assert!(found("=>", "(a) => b"));
        assert!(found("**", "2 ** 3"));
        assert!(found("**", r"2 \*\* 3"));
        assert!(found("||", r"| a \|\| b |"));
        assert!(found("<", "a &lt; b"));
        assert!(!found("**", "2 * 3"));
        assert!(!found("<", "a & b; c"));
        assert!(FindQuery::parse(" \n ").expect("within limits").is_none());
        assert!(FindQuery::parse(&"a".repeat(MAX_QUERY_CHARS + 1)).is_err());
    }

    #[test]
    fn find_pages_walk_backwards_over_the_given_path() {
        let doc = doc(&[
            ("box one", SnippetRole::User),
            ("box two", SnippetRole::Assistant),
            ("no match", SnippetRole::User),
            ("box on another branch", SnippetRole::User),
            ("box three", SnippetRole::Assistant),
        ]);
        let query = FindQuery::parse("box").unwrap().unwrap();
        let page = |path: &[&str], limit, max_bytes| {
            let (page, more) = find_page(&query, &doc, path, limit, max_bytes);
            (page.join(" "), more)
        };
        let path = ["e0", "e1", "e2", "e4"];
        assert_eq!(page(&path, 10, 1_000), ("e0 e1 e4".into(), false));
        assert_eq!(page(&path, 2, 1_000), ("e1 e4".into(), true));
        assert_eq!(page(&path[..1], 2, 1_000), ("e0".into(), false));
        // The bytes end a page, but not before its first message.
        assert_eq!(page(&path, 10, 16), ("e1 e4".into(), true));
        assert_eq!(page(&path, 10, 1), ("e4".into(), true));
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
}
