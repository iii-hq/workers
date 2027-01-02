//! The items the harness links to a chat, as `linked_items` of the session's
//! metadata has them. They are read at each search: linking and unlinking
//! leave the transcript as it is.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use super::{Named, PullRequestHit, PullRequestSource, whole_number};
use crate::types::SessionMeta;

const ITEMS_KEY: &str = "linked_items";
/// A side chat has a copy of its conversation's metadata, and a sub-agent's
/// links stand on the root: neither has links of its own.
const COPY_KEYS: [&str; 2] = ["side_chat_of", "spawned_by"];
/// The harness links no more to one chat.
const MAX_ITEMS: usize = 100;

/// The issue, the ticket or the worker's own item a query named, as it is
/// linked to this chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LinkedItemHit {
    /// `issue`, or a worker's own word.
    pub kind: String,
    /// Its number or key, such as `SHOP-7`.
    pub key: String,
    /// The key as people write it, such as `#12`.
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A query of one word, as the name of an item. Most are none: they match no
/// item, and the query goes on as words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::search) enum ItemQuery {
    /// `#12`, `owner/repo#12`, `group/project!12`; an empty `scope` is any.
    Label { scope: String, label: String },
    /// `SHOP-7`.
    Key(String),
    /// The item's page, as [`page_of`] writes it.
    Page(String),
}

impl ItemQuery {
    pub(in crate::search) fn parse(query: &str) -> Option<Self> {
        let query = query.trim().to_lowercase();
        if query.contains(char::is_whitespace) {
            return None;
        }
        if let Some(at) = query.find(['#', '!'])
            && whole_number(&query[at + 1..]).is_some()
        {
            let (scope, label) = query.split_at(at);
            return Some(Self::Label {
                scope: scope.into(),
                label: label.into(),
            });
        }
        if query.contains('/') {
            return Some(Self::Page(page_of(&query)));
        }
        // A bare number is a word like any other.
        whole_number(&query).is_none().then_some(Self::Key(query))
    }

    fn names(&self, item: &Value) -> bool {
        let field = |name: &str| item[name].as_str().unwrap_or_default().to_lowercase();
        match self {
            Self::Label { scope, label } => {
                field("label") == *label && (scope.is_empty() || field("scope") == *scope)
            }
            Self::Key(key) => field("key") == *key,
            // A tab or a comment of the page has the page's address in front.
            Self::Page(asked) => {
                let page = page_of(&field("url"));
                !page.is_empty()
                    && asked
                        .strip_prefix(page.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }
        }
    }
}

/// `address`, in lower case, without its scheme, its query and its anchor. A
/// ticket opened over a list or a board of Jira and a work item of GitLab get
/// the address the harness stores for them.
fn page_of(address: &str) -> String {
    let address = address
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.");
    let (page, rest) = address.split_at(address.find(['?', '#']).unwrap_or(address.len()));
    let page = page.trim_end_matches('/');
    if let Some((host, path)) = page.split_once('/')
        && host.ends_with(".atlassian.net")
    {
        let selected = rest
            .split(['?', '&', '#'])
            .find_map(|part| part.strip_prefix("selectedissue="));
        let listed = path
            .starts_with("jira/")
            .then(|| path.rsplit_once("/issues/"))
            .flatten();
        if let Some(key) = listed.map(|(_, key)| key).or(selected) {
            return format!("{host}/browse/{key}");
        }
    }
    page.replacen("/-/work_items/", "/-/issues/", 1)
}

/// What of `item` the answer shows. Anybody can write a session's metadata:
/// an item without its parts is none.
fn read(item: &Value) -> Option<Named> {
    let text = |name: &str| Some(item[name].as_str()?.to_string());
    let (kind, key, label) = (text("kind")?, text("key")?, text("label")?);
    let url = text("url").filter(|url| url.starts_with("https://") || url.starts_with("http://"));
    if kind == "pull_request"
        && let Some(number) = whole_number(&key)
        && let Some(url) = &url
    {
        let request = PullRequestHit {
            repo: text("scope")?.to_lowercase(),
            number,
            url: url.clone(),
            source: PullRequestSource::Linked,
            label: Some(label),
        };
        return Some(Named::PullRequest(request, None));
    }
    Some(Named::Item(LinkedItemHit {
        kind,
        key,
        label,
        url,
    }))
}

/// The items of this chat that `query` names.
pub(super) fn matching(query: &ItemQuery, meta: &SessionMeta) -> impl Iterator<Item = Named> {
    meta.metadata
        .as_ref()
        .filter(|metadata| !COPY_KEYS.iter().any(|key| metadata.contains_key(*key)))
        .and_then(|metadata| metadata.get(ITEMS_KEY)?.as_array())
        .into_iter()
        .flatten()
        .take(MAX_ITEMS)
        .filter(move |item| query.names(item))
        .filter_map(read)
}
