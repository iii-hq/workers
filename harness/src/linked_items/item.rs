//! One linked item: its shape on the wire and in session metadata, and how a
//! caller's input becomes one.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use url::Url;

use super::recognise::{Recognised, recognise};
use crate::error::HarnessError;
use crate::text::one_line;

/// [`LinkedItem::kind`] of a pull request (a merge request on GitLab).
pub const PULL_REQUEST: &str = "pull_request";
/// [`LinkedItem::kind`] of an issue, a ticket or a work item.
pub const ISSUE: &str = "issue";

const MAX_URL: usize = 2_048;
const MAX_SLUG: usize = 32;
const MAX_SCOPE: usize = 256;
const MAX_KEY: usize = 128;
const MAX_TITLE: usize = 300;
const MAX_STATE_NAME: usize = 64;
const MAX_STACK_ID: usize = 200;
/// More than a service gives one.
const MAX_BRANCH: usize = 255;
/// Of an id: more than its parts have together.
const MAX_ID: usize = 2_500;

/// Where an item stands, in the four words every service has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateCategory {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemState {
    pub category: StateCategory,
    /// The service's own word for it, such as "In Review".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ItemState {
    pub(super) fn is_finished(&self) -> bool {
        matches!(self.category, StateCategory::Merged | StateCategory::Closed)
    }

    /// This state with its name as an item keeps it: one short line.
    pub(super) fn trimmed(&self) -> Self {
        Self {
            category: self.category,
            name: line(self.name.as_deref(), MAX_STATE_NAME),
        }
    }
}

/// How many checks ran. Skipped and neutral ones are in none of the numbers;
/// cancelled and timed out ones failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemChecks {
    /// `passed + failed + running`.
    pub total: u32,
    pub passed: u32,
    pub failed: u32,
    pub running: u32,
}

impl ItemChecks {
    pub(super) fn adds_up(&self) -> bool {
        [self.passed, self.failed, self.running]
            .iter()
            .try_fold(0u32, |sum, n| sum.checked_add(*n))
            == Some(self.total)
    }
}

/// The stack of pull requests an item is part of, each built on the one below.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemStack {
    /// The same for every item of the stack: 1 to 200 characters, one line.
    #[schemars(length(min = 1, max = 200))]
    pub id: String,
    /// How many items the stack has.
    #[schemars(range(min = 1))]
    pub size: u32,
    /// The item's place in it, from 1, the lowest, to `size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub position: Option<u32>,
}

impl ItemStack {
    /// This stack as an item keeps it, or why there can be none like it.
    pub(super) fn checked(&self) -> Result<Self, HarnessError> {
        let id = identifier("stack.id", Some(self.id.as_str()), MAX_STACK_ID)?;
        let fits = self.position.is_none_or(|at| (1..=self.size).contains(&at));
        match id {
            Some(id) if self.size > 0 && fits => Ok(Self {
                id,
                size: self.size,
                position: self.position,
            }),
            _ => Err(invalid(
                "`stack` takes an `id`, a `size` of at least 1 and a `position` from 1 to `size`",
            )),
        }
    }
}

/// Who linked an item: the person (`manual`), an agent or a worker it asked
/// (`agent`, also when a caller doesn't say), or the harness or a worker by itself, because the chat created it (`created`) or
/// its branch belongs to it (`branch`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkSource {
    Manual,
    #[default]
    Agent,
    Created,
    Branch,
}

impl LinkSource {
    /// Nobody asked for this link: an item the person unlinked stays unlinked.
    pub fn is_automatic(self) -> bool {
        matches!(self, Self::Created | Self::Branch)
    }
}

/// A pull request, an issue or anything else a worker linked to a chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkedItem {
    /// `kind:host/scope#key`, lower case: one spelling per item. One that its
    /// address doesn't name has `provider@host`, or only the provider, there.
    pub id: String,
    /// `pull_request`, `issue`, or a worker's own word.
    pub kind: String,
    /// The service: `github`, `gitlab`, `jira`, `linear`, `kanban`…
    pub provider: String,
    /// The service's host, with its port when it has one. Empty for an item
    /// without an address.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// What holds the item: `owner/name`, a project key, a workspace.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// The item's own number or key in its scope.
    pub key: String,
    /// The key as people write it: `#482`, `!12`, `SHOP-7`.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ItemState>,
    /// Absent when nobody read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<ItemChecks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<ItemStack>,
    /// Of a pull request: the branch it was opened from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub source: LinkSource,
    pub linked_at_ms: i64,
}

/// An item to link. A `url` of GitHub, GitLab, Bitbucket, Forgejo, Gitea,
/// Jira or Linear says which item it is, and `kind`, `scope` and `key` are
/// then not read; for anything else name `kind`, `provider` and `key` too.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct LinkItemInput {
    /// The item's page. Optional only for an item that has none.
    #[serde(default)]
    pub url: Option<String>,
    /// `pull_request`, `issue`, or a word of your own (a-z, 0-9, `_`, `-`).
    #[serde(default)]
    pub kind: Option<String>,
    /// The service or worker the item lives in, such as `kanban`.
    #[serde(default)]
    pub provider: Option<String>,
    /// What holds the item, such as a project.
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// How people write the key. Defaults to `key`.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub state: Option<ItemState>,
    #[serde(default)]
    pub checks: Option<ItemChecks>,
    #[serde(default)]
    pub stack: Option<ItemStack>,
}

impl LinkedItem {
    /// Whether `page` is this item's: the address it was linked with, or one
    /// that its own service reads as the item, such as a comment on it.
    pub(super) fn is_at(&self, page: &Url) -> bool {
        self.url.as_deref() == Some(page.as_str())
            || recognise(page, Some(self.provider.as_str())).is_some_and(|known| {
                item_id(&known.kind, &known.host, &known.scope, &known.key) == self.id
            })
    }
}

fn invalid(message: impl Into<String>) -> HarnessError {
    HarnessError::InvalidRequest(message.into())
}

/// One line of text, or `None` when nothing is left of it.
fn line(text: Option<&str>, max: usize) -> Option<String> {
    let text = one_line(text?, max);
    (!text.is_empty()).then_some(text)
}

/// A title as an item keeps it.
pub(super) fn title_line(text: Option<&str>) -> Option<String> {
    line(text, MAX_TITLE)
}

/// A branch as an item keeps it: whole or not at all, since a cut one is another.
pub(super) fn branch_name(text: &str) -> Result<Option<String>, HarnessError> {
    identifier("branch", Some(text), MAX_BRANCH)
}

/// A value that identifies the item: never cut, since a cut one is another.
fn identifier(name: &str, text: Option<&str>, max: usize) -> Result<Option<String>, HarnessError> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(invalid(format!(
            "`{name}` must be one line of at most {max} characters"
        )));
    }
    Ok(Some(text.to_string()))
}

pub(super) fn slug(name: &str, text: Option<&str>) -> Result<Option<String>, HarnessError> {
    let slug = identifier(name, text, MAX_SLUG)?;
    if slug.as_deref().is_some_and(|slug| {
        !slug.starts_with(|c: char| c.is_ascii_lowercase())
            || !slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
    }) {
        return Err(invalid(format!(
            "`{name}` takes a-z, 0-9, `_` and `-`, and starts with a letter"
        )));
    }
    Ok(slug)
}

/// An http(s) address without a sign-in in it.
pub fn page(url: &str) -> Result<Url, HarnessError> {
    let url = url.trim();
    if url.len() > MAX_URL {
        return Err(invalid(format!("`url` is longer than {MAX_URL} bytes")));
    }
    let mut page = Url::parse(url)
        .ok()
        .filter(|page| matches!(page.scheme(), "http" | "https") && page.has_host())
        .ok_or_else(|| invalid("`url` must be an http or https address"))?;
    // Neither fails on an address with a host.
    let _ = page.set_username("");
    let _ = page.set_password(None);
    Ok(page)
}

/// The host of a page as an item names it: with a port that isn't the
/// scheme's own.
pub fn host_of(page: &Url) -> String {
    let host = page.host_str().unwrap_or_default();
    match page.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

pub fn item_id(kind: &str, holder: &str, scope: &str, key: &str) -> String {
    let slash = if scope.is_empty() { "" } else { "/" };
    format!("{kind}:{holder}{slash}{scope}#{key}").to_lowercase()
}

/// Whether an id is one that an item can have, by its length in characters, as
/// its parts are counted.
pub(super) fn is_short(id: &str) -> bool {
    id.chars().count() <= MAX_ID
}

impl LinkItemInput {
    /// The item this input names, or why it names none.
    pub fn into_item(self, source: LinkSource, now_ms: i64) -> Result<LinkedItem, HarnessError> {
        let provider = slug("provider", self.provider.as_deref())?;
        if self.checks.is_some_and(|checks| !checks.adds_up()) {
            return Err(invalid(
                "`checks.total` must be passed + failed + running; leave skipped checks out",
            ));
        }
        let stack = self.stack.as_ref().map(ItemStack::checked).transpose()?;
        let page = match self.url.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(url) => Some(page(url)?),
        };
        // An address that names its item is the item, whatever else is said
        // about it: one item has one id.
        let known = page
            .as_ref()
            .and_then(|page| recognise(page, provider.as_deref()));
        let (known, holder) = match known {
            Some(known) => {
                let host = known.host.clone();
                (known, host)
            }
            None => {
                let kind = slug("kind", self.kind.as_deref())?;
                let scope = identifier("scope", self.scope.as_deref(), MAX_SCOPE)?;
                if scope.as_deref().is_some_and(|scope| scope.contains('#')) {
                    return Err(invalid(
                        "`scope` can't have a `#`: it ends there in an item's id",
                    ));
                }
                let key = identifier("key", self.key.as_deref(), MAX_KEY)?;
                let (Some(kind), Some(provider), Some(key)) = (kind, provider, key) else {
                    return Err(unnamed(page.as_ref()));
                };
                let host = page.as_ref().map(host_of).unwrap_or_default();
                // Many workers have their pages on one host.
                let holder = if host.is_empty() {
                    provider.clone()
                } else {
                    format!("{provider}@{host}")
                };
                let named = Recognised {
                    kind,
                    provider,
                    host,
                    scope: scope.unwrap_or_default(),
                    label: key.clone(),
                    key,
                    url: page.map(String::from),
                };
                (named, holder)
            }
        };
        let id = item_id(&known.kind, &holder, &known.scope, &known.key);
        if !is_short(&id) {
            return Err(invalid(format!(
                "the item's id is longer than {MAX_ID} characters"
            )));
        }
        Ok(LinkedItem {
            id,
            label: line(self.label.as_deref(), MAX_KEY).unwrap_or(known.label),
            kind: known.kind,
            provider: known.provider,
            host: known.host,
            scope: known.scope,
            key: known.key,
            url: known.url,
            title: title_line(self.title.as_deref()),
            state: self.state.as_ref().map(ItemState::trimmed),
            checks: self.checks,
            stack,
            branch: None,
            source,
            linked_at_ms: now_ms,
        })
    }
}

fn unnamed(page: Option<&Url>) -> HarnessError {
    match page {
        Some(page) => invalid(format!(
            "`{page}` is no pull request or issue known by its address: name `kind`, `provider` and `key` too"
        )),
        None => invalid("name the item by its `url`, or by `kind`, `provider` and `key`"),
    }
}
