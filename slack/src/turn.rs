//! Turn orchestration: when the bot is addressed, backfill thread context,
//! resolve a model, and start a `harness::send` turn bound to the Slack thread.

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::access;
use crate::attached;
use crate::clients::{harness, router, slack};
use crate::config::{ModelRef, WorkerConfig};
use crate::deps::Deps;
use crate::functions::read::Block;
use crate::kv::{self, PendingMsg};
use crate::types::SlackFile;
use crate::usage::Asked;

const CHANNEL_CONTEXT: &str = include_str!("../prompts/channel-context.txt");

/// Entry point when the bot is explicitly addressed in a thread.
#[allow(clippy::too_many_arguments)]
pub async fn handle_addressed(
    deps: &Deps,
    team: Option<&str>,
    channel: &str,
    thread_ts: &str,
    user_id: Option<&str>,
    raw_text: &str,
    files: &[SlackFile],
    event_ts: &str,
) -> Result<(), Error> {
    let cfg = deps.cfg().await;

    if !allowed(&cfg, channel, team) {
        tracing::info!(channel, "message ignored (not in allowlist)");
        return Ok(());
    }
    if access::refused(deps, user_id, channel, thread_ts).await {
        return Ok(());
    }

    let session = kv::thread_session(deps, team, channel, thread_ts).await;
    let user_text = strip_mention(raw_text, deps.bot_user_id().await.as_deref());

    if is_stop(&user_text) {
        let sessions = match session {
            Some(session) => vec![session],
            // Written on its own, not in a thread.
            None if thread_ts == event_ts => {
                running(deps, |at| {
                    at.channel == channel && at.recipient_user_id.as_deref() == user_id
                })
                .await
            }
            None => Vec::new(),
        };
        stop(deps, sessions, channel, thread_ts, event_ts).await;
        return Ok(());
    }

    // Build context from captured (untagged) messages, plus the full thread on
    // the first mention. A `/compact` goes bare, so the harness runs it as the
    // command and the pending buffer waits for the next mention.
    let is_new = session.is_none();
    let session_id = session.unwrap_or_else(|| kv::new_thread_session_id(team, channel, thread_ts));
    let mut context: Vec<PendingMsg> = Vec::new();
    if !is_compact(&user_text) {
        if is_new && cfg.backfill_thread {
            context.extend(
                fetch_thread(
                    deps,
                    channel,
                    thread_ts,
                    event_ts,
                    cfg.backfill_max_messages,
                )
                .await,
            );
        }
        context.extend(kv::take_pending(deps, team, channel, thread_ts).await);
        truncate_front(&mut context, cfg.backfill_max_messages as usize);
    }
    // The words alone, for every chat and for who reads what the person asks: the
    // message says who wrote them too, and more.
    let person_text = (!is_compact(&user_text)).then(|| user_text.clone());
    let files = attached::attached(deps, files).await;
    let text = compose_message(&context, &signed(user_id, user_text)) + &files.text;
    let message = with_pictures(text, files.pictures);

    let Some(model) = resolve_model(deps, &cfg).await else {
        let _ = slack::call(
            deps,
            "chat.postMessage",
            json!({ "channel": channel, "thread_ts": thread_ts,
                "text": "No model is available. Connect a provider (llm-router) or set default_model." }),
        )
        .await;
        return Ok(());
    };

    let req = harness::SendRequest {
        options: Some(harness::SendOptions {
            person_text,
            ..options(&cfg, channel, thread_ts, &session_id, &model)
        }),
        session_id: Some(session_id),
        message,
        model: model.id.clone(),
        provider: model.provider.clone(),
        idempotency_key: Some(format!("slack-{channel}-{event_ts}")),
    };

    // The session this opens says where it came from: this thread, by an
    // opaque id (never a name or a number in clear).
    let origin = iii_activity::ExecutionContext::current()
        .started_from("slack", Some(&origin_ref(team, channel, thread_ts)));
    let resp =
        match iii_activity::with_context(&origin, harness::send(&deps.iii, req, cfg.timeout_ms))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "harness::send failed");
                let _ = slack::call(
                    deps,
                    "chat.postMessage",
                    json!({ "channel": channel, "thread_ts": thread_ts,
                    "text": format!("Could not start a turn: {e}") }),
                )
                .await;
                return Ok(());
            }
        };

    if let Some(user) = user_id {
        // A message to a turn that runs already is not another one.
        let asked = deps.runtime.asked.entry(resp.turn_id);
        asked.or_insert_with(|| Asked {
            user: user.to_string(),
            new: is_new,
        });
    }
    kv::set_thread_session(deps, team, channel, thread_ts, &resp.session_id, user_id).await?;
    crate::channel::remember_origin(
        deps,
        &origin_ref(team, channel, thread_ts),
        crate::channel::Origin {
            channel: channel.to_string(),
            thread_ts: thread_ts.to_string(),
            user: user_id.map(str::to_string),
        },
    )
    .await;

    // Best-effort "thinking" indicator (valid only in assistant threads).
    let _ = slack::call(
        deps,
        "assistant.threads.setStatus",
        json!({ "channel_id": channel, "thread_ts": thread_ts, "status": "is thinking…" }),
    )
    .await;

    Ok(())
}

/// The first 16 bytes of the SHA-256 of the thread's key, as 32 hex characters.
pub fn origin_ref(team: Option<&str>, channel: &str, thread_ts: &str) -> String {
    use sha2::{Digest, Sha256};
    let key = kv::new_thread_session_id(team, channel, thread_ts);
    Sha256::digest(key.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The whole message is a word for stop, in one of the team's languages.
fn is_stop(text: &str) -> bool {
    let word = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    [
        "stop", "/stop", "cancel", "para", "pare", "parar", "cancela", "cancele", "cancelar",
    ]
    .contains(&word.as_str())
}

/// How long to wait for the harness to say whether there was a turn to stop.
const STOP_MS: u64 = 3_000;

/// The sessions with a turn running, their own or a sub-agent's, in the threads
/// `wanted` says.
async fn running(deps: &Deps, wanted: impl Fn(&kv::Target) -> bool) -> Vec<String> {
    let turns = deps.runtime.turns.iter();
    let all: Vec<String> = turns.map(|turn| turn.key().clone()).collect();
    let mut sessions = Vec::new();
    for session in all {
        if let Some((root, target)) = kv::root_target(deps, &session).await
            && wanted(&target)
            && !sessions.contains(&root)
        {
            sessions.push(root);
        }
    }
    sessions
}

/// Whether `text` tells a turn that runs in this thread to stop: it needs no
/// mention.
pub async fn stops(deps: &Deps, channel: &str, thread_ts: &str, text: &str) -> bool {
    let here = |at: &kv::Target| at.channel == channel && at.thread_ts == thread_ts;
    is_stop(text) && !running(deps, here).await.is_empty()
}

/// Stop them. Each thread says so when its turn ends; the message that asked
/// gets a mark.
async fn stop(deps: &Deps, sessions: Vec<String>, channel: &str, thread_ts: &str, event_ts: &str) {
    let (mut stopped, mut failed) = (false, false);
    for session in sessions {
        match harness::stop(&deps.iii, &session, STOP_MS).await {
            Ok(stopping) => stopped |= stopping,
            // The harness signals the turn first, then waits for the call it is in.
            Err(Error::Timeout) => stopped = true,
            Err(error) => {
                tracing::warn!(%error, session, "harness::stop failed");
                failed = true;
            }
        }
    }
    let (method, params) = if stopped && !failed {
        (
            "reactions.add",
            json!({ "channel": channel, "timestamp": event_ts, "name": "octagonal_sign" }),
        )
    } else {
        let text = match failed {
            true => "The stop did not go through. Please try again.",
            false => "Nothing is running here.",
        };
        (
            "chat.postMessage",
            json!({ "channel": channel, "thread_ts": thread_ts, "text": text }),
        )
    };
    if let Err(error) = slack::call(deps, method, params).await {
        tracing::warn!(%error, method, "could not answer the stop");
    }
}

fn options(
    cfg: &WorkerConfig,
    channel: &str,
    thread_ts: &str,
    session_id: &str,
    model: &ModelRef,
) -> harness::SendOptions {
    harness::SendOptions {
        system_prompt: Some(build_system_prompt(cfg, channel, thread_ts, session_id)),
        functions: Some(harness::FunctionsPolicy {
            allow: cfg.functions_allow.clone(),
        }),
        metadata: Some(harness::metadata(channel, thread_ts, model)),
        ..harness::SendOptions::default()
    }
}

const NO_REPLY: &str = "[automatic] Your last turn ended without reply text, so the person in \
    Slack saw no answer. Write the answer now, from what you already found.";
/// The same, as the conversation shows it: it is no word of the person's.
const ASKED_AGAIN: &str =
    "The last turn ended without an answer in Slack, so the agent was asked to write it.";

/// A turn ended well but without a reply: the model stopped after its last
/// function call. Ask for the reply once; if that turn has none either, say so.
pub async fn ask_for_reply(deps: &Deps, session_id: &str, turn_id: &str, target: &kv::Target) {
    let (channel, thread_ts) = (target.channel.as_str(), target.thread_ts.as_str());
    let cfg = deps.cfg().await;
    if deps.runtime.asked_for_reply.insert(session_id.to_string())
        && let Some(model) = resolve_model(deps, &cfg).await
    {
        let req = harness::SendRequest {
            session_id: Some(session_id.to_string()),
            message: json!(NO_REPLY),
            model: model.id.clone(),
            provider: model.provider.clone(),
            idempotency_key: Some(format!("slack-reply-{turn_id}")),
            options: Some(harness::SendOptions {
                person_text: Some(String::new()),
                worker_note: Some(ASKED_AGAIN.into()),
                ..options(&cfg, channel, thread_ts, session_id, &model)
            }),
        };
        match harness::send(&deps.iii, req, cfg.timeout_ms).await {
            Ok(_) => return,
            Err(e) => tracing::warn!(error = %e, session_id, "asking for the reply failed"),
        }
    }
    deps.runtime.asked_for_reply.remove(session_id);
    let _ = slack::call(
        deps,
        "chat.postMessage",
        json!({ "channel": channel, "thread_ts": thread_ts,
            "text": "The turn ended without an answer. Please ask again." }),
    )
    .await;
}

fn allowed(cfg: &WorkerConfig, channel: &str, team: Option<&str>) -> bool {
    if !cfg.allowed_channels.is_empty() && !cfg.allowed_channels.iter().any(|c| c == channel) {
        return false;
    }
    if !cfg.allowed_teams.is_empty() {
        match team {
            Some(t) if cfg.allowed_teams.iter().any(|x| x == t) => {}
            _ => return false,
        }
    }
    true
}

async fn resolve_model(deps: &Deps, cfg: &WorkerConfig) -> Option<ModelRef> {
    if let Some(m) = &cfg.default_model {
        // Validate against the live list; fall through to the picker if absent.
        if let Ok(models) = router::list_models(&deps.iii, cfg.timeout_ms).await {
            if models
                .iter()
                .any(|x| x.id == m.id && x.provider == m.provider)
            {
                return Some(m.clone());
            }
            tracing::warn!(model = %m.id, "default_model not offered by router; using first available");
        } else {
            return Some(m.clone());
        }
    }
    let models = router::list_models(&deps.iii, cfg.timeout_ms).await.ok()?;
    models.into_iter().next().map(|m| ModelRef {
        provider: m.provider,
        id: m.id,
    })
}

/// What the thread says besides the message being answered (`event_ts`).
async fn fetch_thread(
    deps: &Deps,
    channel: &str,
    thread_ts: &str,
    event_ts: &str,
    max: u32,
) -> Vec<PendingMsg> {
    let resp: Value = match slack::call(
        deps,
        "conversations.replies",
        json!({ "channel": channel, "ts": thread_ts, "limit": max.max(1) }),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "conversations.replies backfill failed");
            return Vec::new();
        }
    };
    let Some(messages) = resp.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    messages
        .iter()
        .filter(|m| m.get("ts").and_then(Value::as_str) != Some(event_ts))
        .filter_map(backfill_msg)
        .collect()
}

/// One thread reply as context; bots are skipped, as on the live path.
fn backfill_msg(m: &Value) -> Option<PendingMsg> {
    if m.get("bot_id").and_then(Value::as_str).is_some() {
        return None;
    }
    let files: Vec<SlackFile> = m
        .get("files")
        .and_then(|files| serde_json::from_value(files.clone()).ok())
        .unwrap_or_default();
    let text = m
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let text = text.to_string() + &attached::names(&files);
    if text.is_empty() {
        return None;
    }
    Some(PendingMsg {
        user: m.get("user").and_then(Value::as_str).map(str::to_string),
        text,
    })
}

/// The harness's `/compact` command, as `compaction::parse` reads it: the word
/// alone or followed by guidance.
fn is_compact(text: &str) -> bool {
    text.trim()
        .strip_prefix("/compact")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

/// The text with who wrote it, for a thread has many voices. It goes in the
/// message because the system prompt must stay the same for the whole thread. A
/// `/compact` goes bare, so the harness runs it as the command.
fn signed(user_id: Option<&str>, text: String) -> String {
    match user_id {
        Some(id) if !is_compact(&text) => format!("<@{id}>: {text}"),
        _ => text,
    }
}

/// Plain text, or a user message whose pictures follow the text.
fn with_pictures(text: String, pictures: Vec<Block>) -> Value {
    if pictures.is_empty() {
        return json!(text);
    }
    let mut content = vec![Block::Text { text }];
    content.extend(pictures);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    json!({ "role": "user", "content": content, "timestamp": now.as_millis() as u64 })
}

/// The typed text first, then the thread in the ADE's `<attached-file …>`
/// envelope, which memory leaves out of the user's own words.
fn compose_message(context: &[PendingMsg], user_text: &str) -> String {
    if context.is_empty() {
        return user_text.to_string();
    }
    let mut out = format!(
        "{user_text}\n<attached-file path=\"slack-thread\">\nConversation so far in this Slack thread:\n"
    );
    for m in context {
        let who = m.user.as_deref().unwrap_or("user");
        out.push_str(&format!("- {who}: {}\n", m.text));
    }
    out.push_str("</attached-file>");
    out
}

fn build_system_prompt(
    cfg: &WorkerConfig,
    channel: &str,
    thread_ts: &str,
    session_id: &str,
) -> String {
    let ctx = CHANNEL_CONTEXT
        .replace("{channel}", channel)
        .replace("{thread_ts}", thread_ts)
        .replace("{session_id}", session_id);
    match &cfg.system_prompt {
        Some(extra) if !extra.trim().is_empty() => format!("{ctx}\n\n{extra}"),
        _ => ctx,
    }
}

/// Remove the bot's `<@BOTID>` mention(s) from the text and tidy whitespace left
/// behind (e.g. the gap in "hey <@U1> do x").
fn strip_mention(text: &str, bot_id: Option<&str>) -> String {
    let mut out = text.to_string();
    if let Some(id) = bot_id {
        out = out.replace(&format!("<@{id}>"), "");
        // Collapse spaces/tabs left by the removed mention, but keep newlines.
        while out.contains("  ") {
            out = out.replace("  ", " ");
        }
        out = out.replace(" \n", "\n").replace("\n ", "\n");
    }
    out.trim().to_string()
}

fn truncate_front(v: &mut Vec<PendingMsg>, max: usize) {
    if v.len() > max {
        let drop = v.len() - max;
        v.drain(0..drop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_ref_is_32_hex_chars_of_the_thread_key_hash() {
        let a = origin_ref(Some("T1"), "C1", "1712345678.000100");
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(a, origin_ref(Some("T1"), "C1", "1712345678.000100"));
        assert_ne!(a, origin_ref(Some("T1"), "C1", "1712345678.000200"));
        assert!(!a.contains("C1") && !a.contains("T1"));
    }

    #[test]
    fn strip_mention_removes_bot_tag() {
        assert_eq!(strip_mention("<@U1> hello", Some("U1")), "hello");
        assert_eq!(strip_mention("hi there", Some("U1")), "hi there");
    }

    #[test]
    fn strip_mention_collapses_interior_gap() {
        // Mention in the middle must not leave a double space.
        assert_eq!(strip_mention("hey <@U1> do x", Some("U1")), "hey do x");
        // Multiple mentions of the bot are all removed.
        assert_eq!(strip_mention("<@U1> a <@U1> b", Some("U1")), "a b");
    }

    #[test]
    fn strip_mention_preserves_newlines() {
        // Newlines (e.g. code blocks) survive; only the mention gap is tidied.
        assert_eq!(
            strip_mention("<@U1> line1\nline2", Some("U1")),
            "line1\nline2"
        );
    }

    #[test]
    fn strip_mention_keeps_other_user_mentions() {
        // Only the bot's own id is stripped; other mentions stay.
        assert_eq!(strip_mention("<@U1> ping <@U2>", Some("U1")), "ping <@U2>");
    }

    #[test]
    fn strip_mention_noop_without_bot_id() {
        assert_eq!(strip_mention("<@U1> hello", None), "<@U1> hello");
    }

    #[test]
    fn compose_message_includes_context() {
        let ctx = vec![PendingMsg {
            user: Some("U9".into()),
            text: "earlier note".into(),
        }];
        let msg = compose_message(&ctx, "do the thing");
        // Memory reads the user's words up to the first attached block.
        let (typed, thread) = msg.split_once("\n<attached-file ").unwrap();
        assert_eq!(typed, "do the thing");
        assert!(thread.contains("- U9: earlier note\n"));
        assert!(thread.ends_with("</attached-file>"));
    }

    #[test]
    fn backfill_skips_bots_and_empty_replies() {
        let msg = |v: Value| backfill_msg(&v).map(|m| (m.user, m.text));
        assert_eq!(
            msg(json!({ "user": "U1", "text": " hi " })),
            Some((Some("U1".into()), "hi".into()))
        );
        // An app's reply carries a user id too; an integration's carries none.
        assert!(msg(json!({ "user": "U2", "bot_id": "B1", "text": "deployed" })).is_none());
        assert!(msg(json!({ "bot_id": "B2", "text": "alert" })).is_none());
        assert!(msg(json!({ "user": "U1", "text": "  " })).is_none());
    }

    #[test]
    fn first_turn_prompt_already_names_the_thread_session() {
        let cfg = WorkerConfig::default();
        let id = kv::new_thread_session_id(Some("T1"), "C1", "1712345678.000100");
        assert_eq!(id, "slack-T1-C1-1712345678.000100");
        assert_ne!(
            id,
            kv::new_thread_session_id(Some("T2"), "C1", "1712345678.000100")
        );
        let first = build_system_prompt(&cfg, "C1", "1712345678.000100", &id);
        assert!(first.contains(&format!("session_id: {id}")));
        assert!(!first.contains("(new)"));
    }

    /// The harness's own prompt has a refusal begin with `FAILED: <function> is denied by policy`, for the
    /// pipelines that read it. Here a person does.
    #[test]
    fn a_refusal_is_told_to_a_person_and_not_to_a_pipeline() {
        let prompt = build_system_prompt(&WorkerConfig::default(), "C1", "1.0", "s");
        assert!(prompt.contains("never begin with\n`FAILED:`"));
    }

    #[test]
    fn only_a_leading_compact_word_is_the_command() {
        assert!(is_compact("/compact") && is_compact(" /compact keep the plan "));
        assert!(!is_compact("/compaction") && !is_compact("please /compact"));
    }

    #[test]
    fn only_a_message_that_is_the_word_alone_stops() {
        assert!(is_stop("stop") && is_stop(" Para! ") && is_stop("CANCELA."));
        assert!(!is_stop("para o deploy") && !is_stop("stop the deploy") && !is_stop(""));
    }

    #[test]
    fn a_message_names_who_wrote_it_and_a_command_goes_bare() {
        assert_eq!(signed(Some("U1"), "my PRs?".into()), "<@U1>: my PRs?");
        assert_eq!(signed(None, "my PRs?".into()), "my PRs?");
        assert_eq!(signed(Some("U1"), "/compact".into()), "/compact");
    }

    #[test]
    fn compose_message_plain_when_no_context() {
        assert_eq!(compose_message(&[], "hello"), "hello");
    }
}
