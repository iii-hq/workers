//! Finding a chat by its pull request.
//!
//! A query that is one reference (`#12`, `owner/repo#12` or the link) and
//! nothing else is matched against the pull requests of each chat, by exact
//! number. Chats without it that write the reference out follow, as ordinary
//! title and message hits. A bare number stays a word like any other.
//!
//! [`pull_requests_of`] is the only place that says which pull requests a
//! chat has. Today they come from its transcript, by the rules of the
//! harness's context pane (`harness::context-items`): the ones it created and
//! the ones linked in what was said. One the person dismissed from the pane
//! is not the chat's, and is found as ordinary words like any other text. The
//! pane also counts links in other functions' results; a search leaves them
//! out, since one list of pull requests names dozens.

use std::collections::BTreeMap;
use std::ops::Range;

use schemars::JsonSchema;
use serde::Serialize;

use super::branch::match_words_or_branch;
use super::{
    DocMatch, DocMessage, Query, SearchDoc, Tier, Vocabulary, mark, match_messages, needs_texts,
    words,
};
use crate::types::{AgentMessage, ContentBlock, SessionMeta};

/// The function whose result names the pull request a chat created.
const CREATE_FN: &str = "github::pr::create";
/// Session metadata: the pull requests the person took off the context pane,
/// as `owner/repo#12`.
const DISMISSED_KEY: &str = "context_dismissed_prs";
const GITHUB: &str = "https://github.com/";
const HOST: &str = "github.com/";

/// A pull request on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PullRequest {
    /// `owner/name`, lower case: GitHub ignores it, and one spelling is one
    /// pull request.
    repo: String,
    number: u64,
}

/// How a chat has a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestSource {
    /// The chat created it with `github::pr::create`.
    Created,
    /// The chat only names it.
    Mentioned,
}

/// The GitHub pull request a query named, as one chat has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestHit {
    /// `owner/name`, lower case.
    pub repo: String,
    pub number: u64,
    pub url: String,
    pub source: PullRequestSource,
}

/// What a query that is only a pull request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reference {
    /// `owner/name`, lower case; `None` for `#12`, any repository's.
    repo: Option<String>,
    number: u64,
}

impl Reference {
    /// Whether `text` writes this reference, in any case: `owner/repo#12` or
    /// the address with or without its scheme; for `#12` also `PR 12` and
    /// `pull request 12`.
    fn written_in(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let number = self.number;
        // Not a part of `another-owner/repo`, nor of `expr 12`.
        let in_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        let in_word = |c: char| c.is_ascii_alphanumeric();
        match &self.repo {
            Some(repo) => {
                holds(&text, &format!("{repo}#{number}"), |c| {
                    in_name(c) || c == '/'
                }) || holds(&text, &format!("{repo}/pull/{number}"), in_name)
            }
            None => {
                holds(&text, &format!("#{number}"), |_| false)
                    || holds(&text, &format!("/pull/{number}"), |_| false)
                    || holds(&text, &format!("pr {number}"), in_word)
                    || holds(&text, &format!("pull request {number}"), in_word)
            }
        }
    }

    /// Whether a chat with these words can write this reference out.
    fn may_be_in(&self, vocabulary: &Vocabulary) -> bool {
        let number = self.number.to_string();
        vocabulary.iter().any(|word| opens_with(word, &number))
    }

    pub(super) fn parse(query: &str) -> Option<Self> {
        // Neither a host nor a repository on GitHub has a case of its own.
        let query = query.trim().to_lowercase();
        if query.contains(char::is_whitespace) {
            return None;
        }
        if let Some((repo, number)) = query.split_once('#')
            && let Some(number) = whole_number(number)
        {
            return match repo {
                "" => Some(Self { repo: None, number }),
                repo => is_repo(repo).then(|| Self {
                    repo: Some(repo.to_string()),
                    number,
                }),
            };
        }
        // A link as people paste it: any part of the pull request's page,
        // with or without the scheme.
        let page = query
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("www.");
        let (found, _) = pull_request_at(page.strip_prefix("github.com/")?)?;
        Some(Self {
            repo: Some(found.repo),
            number: found.number,
        })
    }

    /// `#12` or `owner/repo#12`, as people write it in text.
    pub(super) fn short(&self) -> String {
        format!("{}#{}", self.repo.as_deref().unwrap_or(""), self.number)
    }

    fn names(&self, pr: &PullRequest) -> bool {
        self.number == pr.number && self.repo.as_ref().is_none_or(|repo| *repo == pr.repo)
    }
}

/// Whether `text` holds `form`, which ends in a number, with that number at
/// its end (not `#123` for `#12`) and no character before it that `joins` it
/// to something else.
fn holds(text: &str, form: &str, joins: impl Fn(char) -> bool) -> bool {
    text.match_indices(form).any(|(at, _)| {
        let after = &text[at + form.len()..];
        !text[..at].chars().next_back().is_some_and(&joins)
            && !after.starts_with(|c: char| c.is_ascii_alphanumeric())
    })
}

/// `text` as a pull request number, when it is nothing else.
fn whole_number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    (digits && !text.starts_with('0'))
        .then(|| text.parse().ok())
        .flatten()
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_repo(text: &str) -> bool {
    text.split_once('/')
        .is_some_and(|(owner, name)| is_name(owner) && is_name(name))
}

/// The pull request `path` (what follows `github.com/`) opens with, and the
/// byte offset of its number.
fn pull_request_at(path: &str) -> Option<(PullRequest, usize)> {
    let mut parts = path.splitn(4, '/');
    let (owner, name, kind, rest) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if !is_name(owner) || !is_name(name) || kind != "pull" {
        return None;
    }
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let number = whole_number(&rest[..end])?;
    let at = path.len() - rest.len();
    let repo = format!("{owner}/{name}").to_lowercase();
    Some((PullRequest { repo, number }, at))
}

/// The pull request links in `text`, in order, each with the byte offset of
/// its number.
fn links_in(text: &str) -> impl Iterator<Item = (PullRequest, usize)> + '_ {
    text.match_indices(GITHUB).filter_map(|(at, _)| {
        let path = at + GITHUB.len();
        pull_request_at(&text[path..]).map(|(pr, number)| (pr, path + number))
    })
}

/// The pull requests a message with `text` links, each with its place in what a
/// chat shows: without what is `hidden`. An address behind other words is only read
/// here, so it counts in any way that opens GitHub, and its place is where they end.
pub(super) fn linked_in(text: &str, hidden: &[Range<usize>]) -> Vec<(PullRequest, usize)> {
    if hidden.is_empty() {
        return links_in(text).collect();
    }
    let lower = text.to_ascii_lowercase();
    let opened = lower.match_indices(HOST).filter_map(|(at, _)| {
        let before = &lower[..at];
        let before = before.strip_suffix("www.").unwrap_or(before);
        if !before.ends_with("https://") && !before.ends_with("http://") {
            return None;
        }
        let path = at + HOST.len();
        pull_request_at(&lower[path..]).map(|(pr, number)| (pr, path + number))
    });
    // Both go forward through the text: what is hidden is read once.
    let (mut hidden, mut gone) = (hidden.iter().peekable(), 0);
    let shown = opened.map(|(pr, at)| {
        while let Some(range) = hidden.next_if(|range| range.end <= at) {
            gone += range.len();
        }
        let within = hidden
            .peek()
            .map_or(0, |range| at.saturating_sub(range.start));
        (pr, at - gone - within)
    });
    shown.collect()
}

/// The ids of the calls in `content` that create a pull request, also through
/// a function that calls another one it is given.
pub(super) fn create_calls(content: &[ContentBlock]) -> Vec<String> {
    let calls = content.iter().filter_map(|block| match block {
        ContentBlock::FunctionCall {
            id,
            function_id,
            arguments,
        } => (function_id == CREATE_FN || arguments.as_str().contains(CREATE_FN)).then_some(id),
        _ => None,
    });
    calls.cloned().collect()
}

/// How a transcript names one pull request.
#[derive(Debug, Clone, Copy, Default)]
struct Naming {
    /// When a `github::pr::create` last answered with it, by the entry's
    /// time.
    created: Option<i64>,
    /// The newest message that links it, by its place in the doc, and where in
    /// its text.
    said: Option<(usize, usize)>,
}

/// The pull requests a transcript names, each once.
#[derive(Debug, Clone, Default)]
pub(super) struct ChatPullRequests(BTreeMap<PullRequest, Naming>);

impl ChatPullRequests {
    /// The pull request a function result, written at `at`, says was
    /// created, if it is one.
    pub(super) fn add_created(&mut self, message: &AgentMessage, at: i64) {
        let AgentMessage::FunctionResult {
            function_id,
            content,
            details,
            is_error: false,
            ..
        } = message
        else {
            return;
        };
        if function_id != CREATE_FN {
            return;
        }
        let texts = content.iter().filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        });
        for (pr, _) in texts.chain([details.as_str()]).flat_map(links_in) {
            let naming = self.0.entry(pr).or_default();
            naming.created = naming.created.max(Some(at));
        }
    }

    /// The pull requests `linked` in the doc's message at `index`, each with its
    /// place in there; call it in message order.
    pub(super) fn add_said(&mut self, linked: Vec<(PullRequest, usize)>, index: usize) {
        for (pr, at) in linked {
            let said = &mut self.0.entry(pr).or_default().said;
            // Of several in one message the first.
            if said.is_none_or(|(message, _)| message != index) {
                *said = Some((index, at));
            }
        }
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.0
            .keys()
            .map(|pr| pr.repo.len() + size_of::<(PullRequest, Naming)>() + 32)
            .sum()
    }
}

/// A pull request of a chat with how the chat has it, its newest message with
/// the link and where it stands in there.
type Named<'a> = (&'a PullRequest, PullRequestSource, Option<(usize, usize)>);

/// The pull requests of a chat. Whoever records them on the session itself adds
/// them here; the matching below stays as it is.
fn pull_requests_of<'a>(
    meta: &'a SessionMeta,
    doc: &'a SearchDoc,
) -> impl Iterator<Item = Named<'a>> {
    let dismissed = meta
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(DISMISSED_KEY))
        .and_then(|keys| keys.as_array());
    doc.pull_requests
        .0
        .iter()
        .filter(move |(pr, _)| {
            !dismissed.is_some_and(|keys| {
                let key = format!("{}#{}", pr.repo, pr.number);
                keys.iter().any(|k| k.as_str() == Some(key.as_str()))
            })
        })
        .map(move |(pr, naming)| {
            // A fork (a side chat too) copies its source's entries with their
            // times, all before it was made: those are the source's.
            let own = |at: i64| meta.forked_from.is_none() || at >= meta.created_at;
            let source = if naming.created.is_some_and(own) {
                PullRequestSource::Created
            } else {
                PullRequestSource::Mentioned
            };
            (pr, source, naming.said)
        })
}

/// The pull request of a chat that `reference` names. `#12` can name one of
/// several repositories' pull requests: the one this chat created, else the
/// one it linked last.
fn named<'a>(
    reference: &Reference,
    meta: &'a SessionMeta,
    doc: &'a SearchDoc,
) -> Option<Named<'a>> {
    pull_requests_of(meta, doc)
        .filter(|(pr, ..)| reference.names(pr))
        .max_by_key(|(_, source, said)| (*source == PullRequestSource::Created, *said))
}

/// Whether [`match_session`] reads the texts of `doc`: for a pull request only
/// to show the message that links it, or to look where its number is written.
pub fn session_needs_texts(query: &Query, meta: &SessionMeta, doc: &SearchDoc) -> bool {
    let Some(reference) = &query.reference else {
        return needs_texts(query, &meta.title, doc);
    };
    match named(reference, meta, doc) {
        Some((_, _, said)) => said.is_some(),
        None => reference.may_be_in(&doc.vocabulary),
    }
}

/// Match one session: by its pull requests when the query names one, else by
/// its words and its branch.
pub fn match_session(query: &Query, meta: &SessionMeta, doc: &SearchDoc) -> Option<DocMatch> {
    let Some(reference) = &query.reference else {
        return match_words_or_branch(query, meta, doc);
    };
    let Some((pr, source, said)) = named(reference, meta, doc) else {
        return match_written_out(reference, query, &meta.title, doc);
    };
    let number = pr.number.to_string();
    let snippet = said.and_then(|(index, place)| {
        let message = &doc.messages[index];
        let texts = doc.unpack();
        let text = texts.get(message.text.clone())?;
        // The address may stand behind other words, which the text has alone.
        let written = links_in(text).find(|(linked, _)| linked == pr);
        let anchor = written.map_or_else(
            || {
                let mut words = words(text).into_iter();
                let named = words.find(|&(from, to)| opens_with(&text[from..to], &number));
                named.map_or(place, |(from, _)| from)
            },
            |(_, at)| at,
        );
        Some(message.snippet(text, anchor..anchor, |word| number_in(word, &number)))
    });
    Some(DocMatch {
        tier: match source {
            PullRequestSource::Created => Tier::PullRequestCreated,
            PullRequestSource::Mentioned => Tier::PullRequestMentioned,
        },
        title_ranges: mark(&meta.title, |word| number_in(word, &number)),
        snippet,
        match_count: None,
        pull_request: Some(PullRequestHit {
            repo: pr.repo.clone(),
            number: pr.number,
            url: format!("{GITHUB}{}/pull/{}", pr.repo, pr.number),
            source,
        }),
        branch: None,
    })
}

/// A chat whose title or messages write the reference out (`#12`, or its
/// address in a way [`links_in`] doesn't read). Only those messages are
/// matched, so the number in another place (a year, a port) is no hit.
fn match_written_out(
    reference: &Reference,
    query: &Query,
    title: &str,
    doc: &SearchDoc,
) -> Option<DocMatch> {
    let title = if reference.written_in(title) {
        title
    } else {
        ""
    };
    // Most chats lack the number: the vocabulary says so without a read.
    let texts = if reference.may_be_in(&doc.vocabulary) {
        doc.unpack()
    } else {
        String::new()
    };
    let messages: Vec<&DocMessage> = doc
        .messages
        .iter()
        .filter(|message| {
            texts
                .get(message.text.clone())
                .is_some_and(|text| reference.written_in(text))
        })
        .collect();
    if title.is_empty() && messages.is_empty() {
        return None;
    }
    let vocabulary = Vocabulary::of(messages.iter().map(|m| &texts[m.text.clone()]));
    match_messages(query, title, &vocabulary, &messages, || {
        texts.as_str().into()
    })
}

/// Whether `word` is `number`, or the number with text of another script run
/// on to it (`12を`), as in scripts without spaces.
fn opens_with(word: &str, number: &str) -> bool {
    word.strip_prefix(number)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
}

/// `word`, to be marked, when it is `number`.
fn number_in(word: &str, number: &str) -> Vec<Range<usize>> {
    let whole = 0..word.len();
    opens_with(word, number)
        .then_some(whole)
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests;
