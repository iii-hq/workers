//! Finding a chat by a pull request, merge request, issue or ticket.
//!
//! What was said in a chat names pull requests of GitHub alone; what is
//! linked to it can be of any service. Only a query that is one reference and
//! nothing else counts, and one that names nothing here (`UTF-8`) goes on as
//! words and as a branch.

mod linked;

pub(super) use linked::ItemQuery;
pub use linked::LinkedItemHit;

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;

use super::branch::match_words_or_branch;
use super::{
    DocMatch, DocMessage, Query, SearchDoc, Tier, Vocabulary, mark, match_messages, needs_texts,
};
use crate::types::{AgentMessage, ContentBlock, SessionMeta};

/// The function whose result names the pull request a chat created.
const CREATE_FN: &str = "github::pr::create";
/// Session metadata: the pull requests the person took off the context pane,
/// as `owner/repo#12`.
const DISMISSED_KEY: &str = "context_dismissed_prs";
const GITHUB: &str = "https://github.com/";

/// A pull request on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PullRequest {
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
    /// The pull or merge request is linked to the chat.
    Linked,
    /// The chat only names it.
    Mentioned,
}

/// The pull or merge request a query named, as one chat has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestHit {
    /// Repository or project path, lower case.
    pub repo: String,
    pub number: u64,
    pub url: String,
    pub source: PullRequestSource,
    /// Of a linked one: its number as people write it, `#12` or `!12`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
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
    /// The newest message that links it, by its place in the doc.
    said: Option<usize>,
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

    /// The pull requests linked in the doc's message at `index`; call it in
    /// message order.
    pub(super) fn add_said(&mut self, text: &str, index: usize) {
        for (pr, _) in links_in(text) {
            self.0.entry(pr).or_default().said = Some(index);
        }
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.0
            .keys()
            .map(|pr| pr.repo.len() + size_of::<(PullRequest, Naming)>() + 32)
            .sum()
    }
}

/// A matching request with the newest message that links it, or an issue.
enum Named {
    PullRequest(PullRequestHit, Option<usize>),
    Item(LinkedItemHit),
}

impl Named {
    fn tier(&self) -> Tier {
        match self {
            Self::PullRequest(pr, _) => match pr.source {
                PullRequestSource::Created => Tier::PullRequestCreated,
                PullRequestSource::Linked => Tier::Linked,
                PullRequestSource::Mentioned => Tier::PullRequestMentioned,
            },
            Self::Item(_) => Tier::Linked,
        }
    }

    fn said(&self) -> Option<usize> {
        match self {
            Self::PullRequest(_, said) => *said,
            Self::Item(_) => None,
        }
    }
}

/// What `query` names of this chat, and the only place that says which pull
/// requests and items a chat has: what its transcript names, without what the
/// person took off the context pane, and what is linked to it. A link counts
/// all the same: somebody made it.
fn pull_requests_of(
    query: &Query,
    meta: &SessionMeta,
    doc: &SearchDoc,
) -> impl Iterator<Item = Named> {
    let dismissed = meta
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(DISMISSED_KEY))
        .and_then(|keys| keys.as_array());
    let hidden = move |pr: &PullRequest| {
        dismissed.is_some_and(|keys| {
            let key = format!("{}#{}", pr.repo, pr.number);
            keys.iter().any(|k| k.as_str() == Some(key.as_str()))
        })
    };
    let transcript = query.reference.iter().flat_map(move |reference| {
        doc.pull_requests.0.iter().filter_map(move |(pr, naming)| {
            if !reference.names(pr) || hidden(pr) {
                return None;
            }
            // A fork copies its source's entries with their original times.
            let own = |at: i64| meta.forked_from.is_none() || at >= meta.created_at;
            let source = if naming.created.is_some_and(own) {
                PullRequestSource::Created
            } else {
                PullRequestSource::Mentioned
            };
            Some(Named::PullRequest(
                PullRequestHit {
                    repo: pr.repo.clone(),
                    number: pr.number,
                    url: format!("{GITHUB}{}/pull/{}", pr.repo, pr.number),
                    source,
                    label: None,
                },
                naming.said,
            ))
        })
    });
    let links = query
        .item
        .iter()
        .flat_map(move |item| linked::matching(item, meta));
    transcript.chain(links.map(move |mut found| {
        // The newest message that links it is still where the hit leads.
        if let Named::PullRequest(hit, said) = &mut found
            && hit.url.starts_with(GITHUB)
        {
            let pr = PullRequest {
                repo: hit.repo.clone(),
                number: hit.number,
            };
            if !hidden(&pr)
                && let Some(naming) = doc.pull_requests.0.get(&pr)
            {
                *said = naming.said;
            }
        }
        found
    }))
}

/// The best reason of a chat: it created the pull request, then it is linked,
/// then a message names it. Of several with the same one, the newest said.
fn named(query: &Query, meta: &SessionMeta, doc: &SearchDoc) -> Option<Named> {
    if query.reference.is_none() && query.item.is_none() {
        return None;
    }
    pull_requests_of(query, meta, doc)
        .max_by_key(|found| (std::cmp::Reverse(found.tier()), found.said()))
}

/// Whether [`match_session`] reads the texts of `doc`.
pub fn session_needs_texts(query: &Query, meta: &SessionMeta, doc: &SearchDoc) -> bool {
    if let Some(found) = named(query, meta, doc) {
        return found.said().is_some();
    }
    match &query.reference {
        Some(reference) => reference.may_be_in(&doc.vocabulary),
        None => needs_texts(query, &meta.title, doc),
    }
}

/// Match one session by the item named, then by the usual text and branch rules.
pub fn match_session(query: &Query, meta: &SessionMeta, doc: &SearchDoc) -> Option<DocMatch> {
    let Some(found) = named(query, meta, doc) else {
        return match &query.reference {
            Some(reference) => match_written_out(reference, query, &meta.title, doc),
            None => match_words_or_branch(query, meta, doc),
        };
    };
    let tier = found.tier();
    let (pr, said) = match found {
        Named::PullRequest(pr, said) => (pr, said),
        Named::Item(item) => {
            return Some(DocMatch {
                tier,
                title_ranges: Vec::new(),
                snippet: None,
                match_count: None,
                pull_request: None,
                linked_item: Some(item),
                branch: None,
            });
        }
    };
    let number = pr.number.to_string();
    let snippet = said.and_then(|index| {
        let message = &doc.messages[index];
        let texts = doc.unpack();
        let text = texts.get(message.text.clone())?;
        let (_, anchor) = links_in(text)
            .find(|(linked, _)| linked.repo == pr.repo && linked.number == pr.number)?;
        Some(message.snippet(text, anchor, |word| opens_with(word, &number)))
    });
    Some(DocMatch {
        tier,
        title_ranges: mark(&meta.title, |word| opens_with(word, &number)),
        snippet,
        match_count: None,
        pull_request: Some(pr),
        linked_item: None,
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

#[cfg(test)]
mod tests;
