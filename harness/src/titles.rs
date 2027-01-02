//! A conversation's title, written once from the person's first message.
//!
//! Once a send is accepted, in the background, `router::title` names the
//! conversation, whichever harness runs it. The router picks a small
//! model and knows the person's rules for titles; the conversation's own model
//! is never asked.
//!
//! Only an empty title or a client's provisional one (`title_by: "client"`)
//! is replaced, and the new one is marked `title_by: "harness"`. After that
//! the title stays until a person renames the conversation. When nothing can
//! write now (no model, or a router older than `router::title`), the
//! provisional title stays and the next message tries again. Imported and
//! automated conversations, sub-agents and side chats are not named.
//!
//! While a title is being written the conversation says so
//! (`title_writing_at_ms`), so that every client can show it. A rename at any
//! moment wins: the title is written only over the one it was made for
//! (`expected_title`).
//!
//! A chat in a git worktree of its own works on a branch nobody has named yet
//! (`chat-1a2b3c4d`). Once the turn has ended and the chat has a title, whichever
//! comes last, the `ide` worker is asked to name the branch after the title
//! (`shell::worktree::name`). While the agent works it may still use the old
//! name. That worker knows which branch may be renamed; most chats have none.

pub mod conversation;
pub mod regenerate;

use serde_json::{Value, json};

use crate::calling_chat::without_private_values;
use crate::chat_folders::{absent, call};
use crate::clients::session::{
    FIRST_MESSAGES, LoadedEntry, MetaPatch, SessionClient, SessionSummary,
};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::text::one_line;
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::event::Usage;
use crate::types::message::AgentMessage;

/// `title_by` of a title the harness wrote.
pub const TITLE_BY: &str = "harness";
/// `title_by` of a client's provisional title, which the harness may replace.
pub const CLIENT: &str = "client";
/// `title_by` of a name another harness's agent gave (`harness::agent-named`).
pub const AGENT: &str = "agent";
/// The longest title the harness or an agent gives a conversation.
pub const MAX_TITLE_CHARS: usize = 60;
/// Metadata key: the title a client or an agent gave, noted at the first
/// message or with the agent's name. While the conversation has another one,
/// that is a name somebody typed in an older client, which doesn't mark a
/// rename.
pub const LEFT: &str = "title_left";
/// The ADE's title for a chat whose first message has no text.
const UNTITLED: &str = "New chat";
/// Metadata key: since when a title is being written. A client ignores one
/// older than two minutes: the harness stopped meanwhile.
pub const WRITING_AT: &str = "title_writing_at_ms";
const WRITE_ID: &str = "router::title";
/// How a message names another chat.
const CHAT_MENTION: &str = "@session(id=\"";
/// More chats than this in one message don't make its title clearer.
const MAX_CHATS: usize = 5;
/// `router::title` answers within 100 seconds.
const WRITE_TIMEOUT_MS: u64 = 120_000;

const NAME_BRANCH_FN: &str = "shell::worktree::name";
const NAME_BRANCH_TIMEOUT_MS: u64 = 60_000;
/// Metadata key: the folder whose branch the `ide` worker was asked about last.
const BRANCH_NAMED: &str = "branch_named";

/// How the job ended: for logs and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written(String),
    Skipped(&'static str),
    Failed(String),
}

/// Whether the conversation still wants a title: nobody named it, or only a
/// client did, provisionally.
pub fn wants_title(summary: &SessionSummary) -> bool {
    let title_by = summary.meta_str("title_by");
    // An attached conversation is external too, but its client asks for a
    // title with the mark.
    let external = has(summary, "external_source") && title_by != Some(CLIENT);
    may_name(summary)
        && !external
        && match title_by {
            Some(_) => is_provisional(summary),
            None => !has(summary, "title_by") && summary.title.trim().is_empty(),
        }
}

/// Whether a client's opening words are still the title.
pub fn is_provisional(summary: &SessionSummary) -> bool {
    summary.meta_str("title_by") == Some(CLIENT) && is_as_noted(summary)
}

/// Whether nobody changed the title since it was noted. Not `meta_str`, which
/// takes the empty note of a name from before for none.
fn is_as_noted(summary: &SessionSummary) -> bool {
    let noted = summary
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(LEFT))
        .and_then(Value::as_str);
    noted.is_none_or(|noted| noted == summary.title)
}

/// Whether the title just written still goes in. A name the agent gave
/// meanwhile gives way: the person's rules for titles are in this one.
fn may_replace(summary: &SessionSummary) -> bool {
    let agents = summary.meta_str("title_by") == Some(AGENT) && is_as_noted(summary);
    wants_title(summary) || (may_name(summary) && agents)
}

fn may_name(summary: &SessionSummary) -> bool {
    let renamed = summary
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("title_manual"))
        .and_then(Value::as_bool)
        == Some(true);
    !renamed
        && summary.meta_str(crate::side_chat::SIDE_CHAT_OF).is_none()
        && summary.meta_str("parent_session_id").is_none()
        && summary.kind.as_deref() != Some("automation")
}

fn has(summary: &SessionSummary, key: &str) -> bool {
    summary
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.contains_key(key))
}

/// The first message with text a person wrote. One another session sent
/// (held-messages §2) never names a conversation, nor does `/compact`, which
/// another harness gets as a message.
fn first_content(entries: &[LoadedEntry]) -> Option<&[ContentBlock]> {
    entries.iter().find_map(|entry| {
        let Some(AgentMessage::User(user)) = &entry.message else {
            return None;
        };
        let text = ContentBlock::join_text(&user.content);
        let text = text.trim();
        let says_something = !text.is_empty() && crate::compaction::parse(text).is_none();
        (from_person(entry) && says_something).then_some(&*user.content)
    })
}

/// What that message says, with the names of its files where it mentions them.
pub fn first_message(entries: &[LoadedEntry]) -> Option<String> {
    Some(words(first_content(entries)?).trim().to_string())
}

/// `text` with the name of each chat it mentions in place of its id: "go on
/// with that chat" says what this one is about only by that name. One nobody
/// has named yet stays an id.
async fn with_chat_names(deps: &Deps, session: &SessionClient, own_id: &str, text: &str) -> String {
    let mut named = String::with_capacity(text.len());
    let mut rest = text;
    for _ in 0..MAX_CHATS {
        let Some((before, mention)) = rest.split_once(CHAT_MENTION) else {
            break;
        };
        let Some((id, after)) = mention.split_once("\")") else {
            break;
        };
        named.push_str(before);
        match chat_name(deps, session, own_id, id).await {
            Some(name) => named.push_str(&format!("the chat {}", json!(name))),
            None => named.push_str(&rest[before.len()..rest.len() - after.len()]),
        }
        rest = after;
    }
    named + rest
}

/// What the chat `id` is called, when that says anything: without private
/// values, as a model reads it and can put it into the title it writes.
async fn chat_name(deps: &Deps, session: &SessionClient, own_id: &str, id: &str) -> Option<String> {
    if id == own_id {
        return None;
    }
    let chat = session
        .summary(id)
        .await
        .inspect_err(|error| tracing::debug!(id, %error, "a mentioned chat has no name to read"))
        .ok()??;
    let title = chat.title.trim();
    if title.is_empty() || title == UNTITLED || is_provisional(&chat) {
        return None;
    }
    let clean = without_private_values(deps, id, Some(own_id), json!(title)).await?;
    // Shortened after the cut: a part of a value is not known for one.
    let name = one_line(clean.as_str()?, MAX_TITLE_CHARS);
    (!name.is_empty()).then_some(name)
}

/// A user message no other session sent.
fn from_person(entry: &LoadedEntry) -> bool {
    let peer = entry
        .origin
        .as_ref()
        .is_some_and(|origin| origin.get("peer_message").is_some());
    matches!(entry.message, Some(AgentMessage::User(_))) && !peer
}

/// Notes the client's title as the provisional one, before a model is asked.
/// `false` when it is a name from before the harness noted them: older clients
/// left their mark also on the headings a model wrote and on what a person
/// typed. Such a title is noted as none, which keeps it.
async fn note_provisional(
    session: &SessionClient,
    summary: &SessionSummary,
    entries: &[LoadedEntry],
) -> bool {
    let client = summary.meta_str("title_by") == Some(CLIENT);
    if !client || has(summary, LEFT) || summary.title.trim().is_empty() {
        return true;
    }
    // A page of other sessions' messages can hide the person's later ones.
    let first_send = entries.iter().filter(|entry| from_person(entry)).count() < 2
        && entries.len() < FIRST_MESSAGES;
    let provisional = first_send
        || summary.title == UNTITLED
        || first_content(entries).is_some_and(|first| {
            // A client shows a mentioned file by its name, or the mention.
            [words(first), ContentBlock::join_text(first)]
                .iter()
                .any(|text| opens(&summary.title, text))
        });
    let noted = if provisional {
        summary.title.as_str()
    } else {
        ""
    };
    let patch = MetaPatch {
        // A client's own patch may land first, with its note.
        expected_title: Some(summary.title.clone()),
        ..MetaPatch::set(LEFT, json!(noted)).quiet()
    };
    if let Err(error) = session.patch_meta(&summary.session_id, &patch).await {
        tracing::debug!(session_id = %summary.session_id, %error, "could not note the provisional title");
    }
    provisional
}

/// Whether `title` is a client's opening words of `text`: all of it, or its
/// start and "…". The ADE shortens a mention to "@name", so nothing after one
/// can be compared.
fn opens(title: &str, text: &str) -> bool {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut rest = text.as_str();
    for c in title.trim().chars() {
        if c == '@' && is_mention(rest) {
            return true;
        }
        match rest.strip_prefix(c) {
            Some(after) => rest = after,
            None => return c == '…',
        }
    }
    rest.is_empty()
}

/// `#file(…)`, or `@name(…)` such as `@session(id="…")`.
fn is_mention(text: &str) -> bool {
    let name = |text: &str| {
        text.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
            .is_some_and(|end| end > 0 && text[end..].starts_with('('))
    };
    text.starts_with("#file(") || text.strip_prefix('@').is_some_and(name)
}

/// After an accepted send: name the conversation in the background when it
/// still wants a title. One job per conversation at a time.
pub fn after_send(deps: &Deps, session_id: &str) {
    if let Some(job) = title_job(deps, session_id) {
        tokio::spawn(job);
    }
}

fn title_job(deps: &Deps, session_id: &str) -> Option<impl Future<Output = ()> + Send + 'static> {
    if deps.titling.contains(session_id) {
        return None;
    }
    let running = deps.titling.enter(session_id);
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    Some(async move {
        if let Outcome::Failed(error) = run(&deps, &session_id).await {
            tracing::warn!(session_id, %error, "no title for the conversation yet");
        }
        // Let the turn's end schedule its own check before we look for it.
        drop(running);
        name_branch(&deps, &session_id).await;
    })
}

/// A turn can move to another worktree, or have JSON output and skip automatic titles.
pub(crate) fn after_turn(deps: &Deps, record: &crate::types::turn::TurnRecord) {
    if record.depth == 0 && record.parent.is_none() && record.display_parent_session_id.is_none() {
        schedule_branch(deps, &record.session_id);
    }
}

pub(crate) async fn after_foreign_turn(deps: &Deps, session_id: &str) {
    let known = deps.functions().await;
    if known.generation == 0 || crate::discovery::known_absent(&known, NAME_BRANCH_FN) {
        return;
    }
    schedule_branch(deps, session_id);
}

fn schedule_branch(deps: &Deps, session_id: &str) {
    if deps.titling.contains(session_id) {
        return;
    }
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move { name_branch(&deps, &session_id).await });
}

/// Only a known end lets us rename. A turn waiting for approval is still running.
async fn turn_ended(deps: &Deps, session_id: &str, harness: Option<&str>) -> bool {
    use crate::functions::{ext_turn, harnesses::III};

    if let Some(other) = harness.filter(|h| !h.is_empty() && *h != III) {
        matches!(ext_turn::get_record(deps, session_id).await,
            Ok(Some(turn)) if turn.harness == other && turn.status.is_terminal())
    } else {
        let timeout = deps.cfg().await.session_timeout_ms;
        matches!(crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await,
            Ok(Some(turn)) if turn.status.is_terminal())
    }
}

/// Best effort: a branch that keeps its first name works just as well.
async fn name_branch(deps: &Deps, session_id: &str) {
    if deps.function_known_absent(NAME_BRANCH_FN).await {
        return;
    }
    let _guard = deps.naming_branches.guard(session_id).await;
    let session = deps.session().await;
    let Ok(Some(summary)) = session.summary(session_id).await else {
        return;
    };
    let known = |key: &str| summary.metadata.as_ref().and_then(|m| m.get(key));
    let title = summary.title.trim();
    // A provisional one is only the beginning of the first message.
    let for_now = is_provisional(&summary) && known("title_manual") != Some(&json!(true));
    // A sub-agent and a side chat work in their chat's folder, or in a worktree
    // named for them.
    let own = crate::functions::projects::is_root(&summary);
    let folder = crate::functions::projects::session_root(&summary);
    let Some(folder) = folder.filter(|_| own && !title.is_empty() && !for_now) else {
        return;
    };
    if known(BRANCH_NAMED).and_then(Value::as_str) == Some(folder)
        || !turn_ended(deps, session_id, summary.harness.as_deref()).await
    {
        return;
    }
    let request = json!({ "path": folder, "title": title });
    match call(deps, NAME_BRANCH_FN, request, NAME_BRANCH_TIMEOUT_MS).await {
        Ok(answer) if answer["renamed"] == json!(true) => {
            let branch = answer["branch"].as_str().unwrap_or_default();
            tracing::info!(%session_id, %branch, "the chat's branch has its title now");
        }
        Ok(_) => {}
        // In no worktree of that worker's: most chats.
        Err(iii_sdk::errors::Error::Remote { code, .. }) if code.starts_with('S') => {}
        Err(error) if absent(&error) => return,
        Err(error) => {
            tracing::warn!(%session_id, %error, "the chat's branch keeps its first name for now");
            return;
        }
    }
    let patch = MetaPatch::set(BRANCH_NAMED, json!(folder)).quiet();
    if let Err(error) = session.patch_meta(session_id, &patch).await {
        tracing::warn!(%session_id, %error, "that a branch was named could not be stored");
    }
}

/// The whole job, awaited.
pub async fn run(deps: &Deps, session_id: &str) -> Outcome {
    let session = deps.session().await;
    let summary = match session.summary(session_id).await {
        Ok(Some(summary)) => summary,
        Ok(None) => return Outcome::Skipped("no session"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if !wants_title(&summary) {
        return Outcome::Skipped("named");
    }
    let entries = match session.first_user_messages(session_id).await {
        Ok(entries) => entries,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if !note_provisional(&session, &summary, &entries).await {
        return Outcome::Skipped("named");
    }
    let Some(first) = first_message(&entries) else {
        return Outcome::Skipped("no message to name it after");
    };
    let first = with_chat_names(deps, &session, session_id, &first).await;
    mark(&session, session_id).await;
    let outcome = name(deps, &session, &summary, &first).await;
    if !matches!(outcome, Outcome::Written(_)) {
        forget(&session, session_id).await;
    }
    outcome
}

async fn name(
    deps: &Deps,
    session: &SessionClient,
    summary: &SessionSummary,
    first: &str,
) -> Outcome {
    let session_id = summary.session_id.as_str();
    let answer = match write(deps, session_id, request(summary, first)).await {
        Ok(title) => Some(title),
        // Asking again won't help.
        Err(why) if why.code == "router/bad_answer" => None,
        Err(why) => return Outcome::Failed(why.message),
    };
    let now = session.summary(session_id).await;
    let (title, over) = match (now, answer) {
        (Ok(Some(now)), Some(title)) if may_replace(&now) => (title, now.title),
        // A model answered without a title, twice: the opening words are the
        // title from now on.
        (Ok(Some(now)), None) if wants_title(&now) => match now.title.trim() {
            "" => (one_line(first, MAX_TITLE_CHARS), now.title.clone()),
            title => (title.to_string(), now.title.clone()),
        },
        (Ok(_), _) => return Outcome::Skipped("named meanwhile"),
        (Err(error), _) => return Outcome::Failed(error.to_string()),
    };
    match store(session, session_id, &title, &over).await {
        Ok(true) => Outcome::Written(title),
        Ok(false) => Outcome::Skipped("named meanwhile"),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

/// Write `title` in place of `over`. `false` when the conversation has another
/// title by now, which stays.
async fn store(
    session: &SessionClient,
    session_id: &str,
    title: &str,
    over: &str,
) -> Result<bool, HarnessError> {
    let mut patch = MetaPatch {
        title: Some(title.into()),
        expected_title: Some(over.into()),
        unset: vec![WRITING_AT.into(), LEFT.into()],
        ..MetaPatch::default()
    }
    .quiet();
    patch.set.insert("title_by".into(), json!(TITLE_BY));
    let meta = session.patch_meta(session_id, &patch).await?;
    Ok(meta["title"] == title)
}

/// Say that a title is being written. Best effort: it is only shown.
async fn mark(session: &SessionClient, session_id: &str) {
    let patch = MetaPatch::set(WRITING_AT, json!(AgentMessage::now_ms())).quiet();
    if let Err(error) = session.patch_meta(session_id, &patch).await {
        tracing::debug!(session_id, %error, "could not say that a title is being written");
    }
}

async fn forget(session: &SessionClient, session_id: &str) {
    let patch = MetaPatch::unset(WRITING_AT).quiet();
    if let Err(error) = session.patch_meta(session_id, &patch).await {
        tracing::debug!(session_id, %error, "could not say that no title is being written");
    }
}

/// Why `router::title` gave none: its error's code and message.
struct NoTitle {
    code: String,
    message: String,
}

/// What `router::title` is asked: the person can have rules of their own for
/// a project.
fn request(summary: &SessionSummary, text: &str) -> Value {
    let mut request = json!({ "kind": "chat", "text": text });
    if let Some(project) = summary
        .meta_str(crate::projects::METADATA_KEY)
        .filter(|project| *project != crate::projects::NONE)
    {
        request["scope"] = json!([format!("project:{project}")]);
    }
    request
}

async fn write(deps: &Deps, session_id: &str, payload: Value) -> Result<String, NoTitle> {
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: WRITE_ID.into(),
            payload,
            action: None,
            timeout_ms: Some(WRITE_TIMEOUT_MS),
        })
        .await
        .map_err(|error| NoTitle {
            message: format!("{WRITE_ID}: {error}"),
            code: match error {
                iii_sdk::errors::Error::Remote { code, .. } => code,
                _ => String::new(),
            },
        })?;
    if let (Some(model), Ok(usage)) = (
        answer["model"].as_str(),
        serde_json::from_value::<Usage>(answer["usage"].clone()),
    ) {
        crate::usage_daily::record_title(deps, session_id, model, &usage).await;
    }
    let title = one_line(
        answer["title"].as_str().unwrap_or_default(),
        MAX_TITLE_CHARS,
    );
    if title.is_empty() {
        return Err(NoTitle {
            code: "router/bad_answer".into(),
            message: format!("{WRITE_ID} answered no title"),
        });
    }
    Ok(title)
}

#[cfg(test)]
mod tests;
