//! Links the pull requests of the branch a chat works on
//! ([`crate::chat_git`]), asked of every worker that offers
//! `<provider>::linked-items::find { host, scope, branch }`. It answers
//! `{ items: [{ url, title, state, head, checks?, stack? }] }`, and nothing for
//! a host that isn't its service's or for a default branch. The cases in
//! `tests/golden/linked-items-find.json` are what both sides agree on.
//!
//! A name alone proves nothing: another fork can have the same, and an older
//! pull request had it before. So only an open one whose newest commit is the
//! one in the chat's folder is linked, and only when no other chat works in
//! that checkout: whose work it is can't be told then.
//!
//! Asked after a turn of the chat ended, and when somebody looks at the chat:
//! the person may have opened one meanwhile. Never by a timer.

use std::time::{Duration, Instant};

use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::item::{ItemState, LinkItemInput, LinkSource, LinkedItem};
use super::refresh::{self, NOT_AS_AGREED, READ_TIMEOUT_MS};
use super::{Links, PULL_REQUEST, change, holder, item};
use crate::chat_git::{ChatGit, folder_of};
use crate::clients::session::SessionSummary;
use crate::deps::Deps;
use crate::description::one_line;
use crate::error::HarnessError;
use crate::side_chat::SIDE_CHAT_OF;
use crate::types::message::AgentMessage;

/// What a worker's function is called, after the worker's own name.
const FINDER: &str = "::linked-items::find";
/// After a turn an answer is good this long: the sub-agents of a chat end
/// together, and most work on one branch.
pub const AFTER_TURN: Duration = Duration::from_secs(30);
/// Metadata of a session that is no chat of its own, or that is put away.
const NOT_AT_WORK: [&str; 3] = ["archived_at", "parent_session_id", SIDE_CHAT_OF];
/// A checkout that another chat works in is taken for one this long.
const SHARED_FOR: Duration = Duration::from_secs(600);
/// Of one answer.
const MOST: usize = 10;

/// Look for somebody who looks at the chat, in the background.
pub fn if_old(deps: &Deps, session_id: &str) {
    let asked = Instant::now();
    let deps = deps.clone();
    let session_id = session_id.to_string();
    tokio::spawn(async move { find(&deps, &session_id, asked, refresh::FRESH).await });
}

/// Link the pull requests of the branch that `session_id` works on to its
/// chat, unless a worker was asked about it less than `fresh` before `asked`.
pub(crate) async fn find(deps: &Deps, session_id: &str, asked: Instant, fresh: Duration) {
    if let Err(error) = find_all(deps, session_id, asked, fresh).await {
        tracing::debug!(%session_id, %error, "could not look for the branch's pull requests");
    }
}

async fn find_all(
    deps: &Deps,
    session_id: &str,
    asked: Instant,
    fresh: Duration,
) -> Result<(), HarnessError> {
    let providers: Vec<String> = refresh::offering(&*deps.functions().await, FINDER)
        .filter(|name| item::slug("provider", Some(name)).is_ok_and(|slug| slug.is_some()))
        .map(str::to_string)
        .collect();
    if providers.is_empty() {
        return Ok(());
    }
    let metadata = deps.session().await.metadata_of(session_id).await?;
    let Some(git) = metadata.as_ref().and_then(ChatGit::of) else {
        return Ok(());
    };
    let (Some(host), Some(scope)) = (&git.host, &git.scope) else {
        return Ok(());
    };
    let (chat, _) = holder(deps, session_id).await?;
    let git = &git;
    let request = json!({ "host": host, "scope": scope, "branch": git.branch });
    let (chat, request) = (chat.as_str(), &request);
    // Each worker by itself, as in a reading.
    futures_util::future::join_all(providers.iter().map(|provider| async move {
        let key = format!("linked-items-find:{provider}:{chat}:{request}:{}", git.head);
        let _one = deps.locks.guard(&key).await;
        if !deps.linked_readings.begin(&key, asked, fresh) {
            return;
        }
        if let Err(error) = find_with(deps, chat, provider, request, git).await {
            tracing::debug!(session_id = %chat, %provider, %error, "could not look for the branch's pull requests");
        }
    }))
    .await;
    Ok(())
}

async fn find_with(
    deps: &Deps,
    chat: &str,
    provider: &str,
    request: &Value,
    git: &ChatGit,
) -> Result<(), HarnessError> {
    let request = CallRequest {
        function_id: format!("{provider}{FINDER}"),
        payload: request.clone(),
        action: None,
        timeout_ms: Some(READ_TIMEOUT_MS),
    };
    let answer = deps
        .iii
        .call(request)
        .await
        .map_err(|error| HarnessError::Dependency(error.to_string()))?;
    let mut faults = Vec::new();
    let items = taken(&answer, provider, &git.head, &mut faults);
    // As of a reading: nothing else tells the worker's author.
    if let Some(first) = faults.first() {
        let (key, now) = (told(chat, provider), Instant::now());
        deps.linked_readings.begin(&key, now, Duration::ZERO);
        let (count, first) = (faults.len(), one_line(first, 300));
        if deps.linked_readings.tells(&key, now) {
            tracing::warn!(session_id = %chat, %provider, count, %first, "{NOT_AS_AGREED}");
        } else {
            tracing::debug!(session_id = %chat, %provider, count, %first, "{NOT_AS_AGREED}");
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    // How a known one stands is the readings' to say.
    let Some(metadata) = deps.session().await.metadata_of(chat).await? else {
        return Ok(());
    };
    let links = Links::read(&metadata);
    let known = |item: &LinkedItem| {
        links.unlinked.contains(&item.id) || links.items.iter().any(|link| link.id == item.id)
    };
    if items.iter().all(known) {
        return Ok(());
    }
    // Every chat is looked at for this, so not again soon for the same commit.
    let key = format!("linked-items-shared:{chat}:{}:{}", git.root, git.head);
    if !deps.linked_readings.begin(&key, Instant::now(), SHARED_FOR)
        || shared(deps, chat, git).await?
    {
        return Ok(());
    }
    change(deps, chat, |_, links| links.link(items)).await?;
    Ok(())
}

/// Where the readings remember what was told of a finder's answers.
pub(super) fn told(chat: &str, provider: &str) -> String {
    format!("linked-items-find:{provider}:{chat}")
}

/// Whether another chat that isn't archived works in this checkout, or there
/// are too many to tell.
async fn shared(deps: &Deps, chat: &str, git: &ChatGit) -> Result<bool, HarnessError> {
    let works_here = |other: &SessionSummary| {
        other.session_id != chat
            && other.message_count > 0
            && other.metadata.as_ref().is_some_and(|metadata| {
                !NOT_AT_WORK.iter().any(|key| metadata.contains_key(*key))
                    && works_in(metadata, git)
            })
    };
    let found = deps.session().await.any_open_chat(works_here).await?;
    Ok(found.unwrap_or(true))
}

/// Whether a session with this metadata works in the checkout of `git`. Of one
/// whose own was not read yet its folder says it, which can be a worktree
/// below: a missing link is better than a wrong one.
fn works_in(metadata: &Map<String, Value>, git: &ChatGit) -> bool {
    if let Some(other) = ChatGit::of(metadata) {
        return other.root == git.root;
    }
    let folder = folder_of(metadata).unwrap_or_default();
    folder
        .strip_prefix(git.root.as_str())
        .is_some_and(|below| below.is_empty() || below.starts_with('/'))
}

/// The pull requests of a finder's answer that are the ones of this commit. What
/// is not as agreed goes to `faults`, by its place and without what it was.
pub(super) fn taken(
    answer: &Value,
    provider: &str,
    head: &str,
    faults: &mut Vec<String>,
) -> Vec<LinkedItem> {
    let Some(items) = answer["items"].as_array() else {
        faults.push("the answer has no `items`".into());
        return Vec::new();
    };
    let mut taken = Vec::new();
    for (found, place) in items.iter().take(MOST).zip(1..) {
        let mut fault = |why: String| faults.push(format!("item {place}: {why}"));
        if !found.is_object() {
            fault("it is no object".into());
            continue;
        }
        match Found::deserialize(found) {
            Ok(found) => taken.extend(found.into_item(provider, head, fault)),
            Err(error) => fault(refresh::why(error)),
        }
    }
    taken
}

/// One item of a finder's answer: outside text.
#[derive(Deserialize)]
struct Found {
    url: String,
    title: String,
    state: ItemState,
    /// Its newest commit.
    head: String,
    #[serde(default)]
    checks: Value,
    #[serde(default)]
    stack: Value,
}

impl Found {
    /// The pull request as a chat links it, when it is of this commit and open:
    /// one that ended may be from before this chat.
    fn into_item(
        self,
        provider: &str,
        head: &str,
        mut fault: impl FnMut(String),
    ) -> Option<LinkedItem> {
        if !self.head.eq_ignore_ascii_case(head) || self.state.is_finished() {
            return None;
        }
        let mut agreed = |field: &str, why: String| fault(format!("`{field}`: {why}"));
        let checks = (!self.checks.is_null()).then(|| refresh::checks(&self.checks));
        let checks = checks.and_then(|said| said.map_err(|why| agreed("checks", why)).ok());
        let stack = (!self.stack.is_null()).then(|| refresh::stack(&self.stack));
        let stack = stack.and_then(|said| said.map_err(|why| agreed("stack", why)).ok());
        let input = LinkItemInput {
            url: Some(self.url),
            provider: Some(provider.to_string()),
            title: Some(self.title),
            state: Some(self.state),
            checks,
            stack,
            ..LinkItemInput::default()
        };
        let item = input.into_item(LinkSource::Branch, AgentMessage::now_ms());
        let item = item.ok();
        let item = item.filter(|item| item.kind == PULL_REQUEST && item.provider == provider);
        if item.is_none() {
            fault(format!("its `url` names no pull request of {provider}"));
        }
        item
    }
}
