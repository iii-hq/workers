pub mod source;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use iii_sdk::CallRequest;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use source::{ConversationSummary, ExternalMessage, Source, Transcript};

#[derive(Deserialize, JsonSchema)]
pub struct DiscoverRequest {
    pub source: Source,
    pub query: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct Selection {
    pub source: Source,
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportRequest {
    pub source: Source,
    pub id: String,
    /// The harness of the agent that wrote this history: the new chat
    /// continues that agent's own session instead of starting a fresh one.
    /// Codex and Claude Code histories; the history must name its folder (`launch_cwd`).
    #[serde(default)]
    pub continue_in: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Preview {
    pub conversation: ConversationSummary,
    /// The latest entries of the history, at most `PREVIEW_LIMIT`.
    pub messages: Vec<ExternalMessage>,
    /// Whether older entries were left out of `messages`; the import still carries them.
    pub truncated: bool,
    pub warnings: Vec<String>,
}

/// Entries one preview carries: enough to recognise a conversation, not to read it all.
const PREVIEW_LIMIT: usize = 50;

#[derive(Serialize, JsonSchema)]
pub struct ImportResult {
    pub session_id: String,
    /// Every entry appended to the new session: turns, calls, and results.
    pub imported_messages: usize,
    /// User and assistant turns that carried text.
    pub total_messages: usize,
    /// Tool calls that came across with their recorded results.
    pub imported_commands: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttachRequest {
    /// The harness whose agent owns the session (`acp-opencode`): the chat runs on it.
    pub harness: String,
    /// The agent's own id of the session, as `<harness>::harness::sessions` lists it.
    pub agent_session_id: String,
    /// The session's folder, as listed: the chat runs there.
    pub cwd: String,
    /// The chat's title, as the dialog shows it.
    pub title: String,
    /// True when `title` is the session's own, as its agent listed it: the chat keeps it. A title
    /// the dialog made up gives way to the first message shown, or to the chat's first message
    /// when none was copied.
    #[serde(default)]
    pub own_title: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct AttachResult {
    pub session_id: String,
    /// The earlier messages adopt wrote into the chat; 0 when none.
    pub messages: usize,
}

fn handler_error(error: impl std::fmt::Display) -> Error {
    Error::Handler(error.to_string())
}

pub fn register(iii: &Arc<IIIClient>) {
    iii.register_function(
        "ade::conversations::discover",
        RegisterFunction::new_async(|req: DiscoverRequest| async move {
            tokio::task::spawn_blocking(move || {
                source::discover(req.source, req.query.as_deref(), req.cursor.as_deref())
            })
            .await
            .map_err(handler_error)?
            .map_err(handler_error)
        })
        .description("Find selectable Codex or Claude Code histories on the ADE host.")
        .metadata(json!({"internal":true})),
    );

    iii.register_function(
        "ade::conversations::preview",
        RegisterFunction::new_async(|req: Selection| async move {
            let mut transcript =
                tokio::task::spawn_blocking(move || source::read(req.source, &req.id))
                    .await
                    .map_err(handler_error)?
                    .map_err(handler_error)?;
            let truncated = transcript.messages.len() > PREVIEW_LIMIT;
            if truncated {
                transcript.messages = transcript
                    .messages
                    .split_off(transcript.messages.len() - PREVIEW_LIMIT);
            }
            Ok::<_, Error>(Preview {
                conversation: transcript.conversation,
                messages: transcript.messages,
                truncated,
                warnings: transcript.warnings,
            })
        })
        .description("Preview a selected local conversation without importing or running it.")
        .metadata(json!({"internal":true})),
    );

    let client = iii.clone();
    iii.register_function(
        "ade::conversations::import",
        RegisterFunction::new_async(move |req: ImportRequest| {
            let client = client.clone();
            async move {
                let (source, id) = (req.source, req.id);
                let transcript = tokio::task::spawn_blocking(move || source::read(source, &id))
                    .await
                    .map_err(handler_error)?
                    .map_err(handler_error)?;
                import_transcript(&client, transcript, req.continue_in.as_deref())
                    .await
                    .map_err(handler_error)
            }
        })
        .description(
            "Create a new editable ADE conversation from a local history, commands included.",
        )
        .metadata(json!({"internal":true})),
    );

    let client = iii.clone();
    iii.register_function(
        "ade::conversations::attach",
        RegisterFunction::new_async(move |req: AttachRequest| {
            let client = client.clone();
            async move { attach(&client, req).await.map_err(handler_error) }
        })
        .description(
            "Create an ADE conversation that continues an agent's own session, as `<harness>::harness::sessions` lists it, with the earlier messages the agent replays.",
        )
        .metadata(json!({"internal":true})),
    );
}

/// Messages per `session::append-many` call.
const APPEND_BATCH: usize = 200;

/// Every ade call but attach's adopt.
const CALL_TIMEOUT_MS: u64 = 30_000;
/// Attach's adopt loads and writes the session's history: up to a minute each, plus margin; the
/// wait for acp-client's shared adopt lock is not counted.
const ATTACH_ADOPT_TIMEOUT_MS: u64 = 180_000;

async fn rpc(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(CALL_TIMEOUT_MS),
    })
    .await
    .map_err(Into::into)
}

/// The folder a continued chat runs in; `None` for a plain import.
fn continue_folder<'a>(
    source: &'a ConversationSummary,
    continue_in: Option<&str>,
) -> Result<Option<&'a str>> {
    if continue_in.is_none() {
        return Ok(None);
    }
    source.launch_cwd.as_deref().map(Some).context(
        "This history does not say which folder its session was started in, so it cannot be continued. Import it without continuing.",
    )
}

/// The `session::create` request of an import or an attach. `continued` is `(harness, folder)`:
/// the chat runs on that agent, in that folder.
fn create_payload(
    title: &str,
    external_source: &str,
    external_session_id: &str,
    source_cwd: Option<&str>,
    continued: Option<(&str, &str)>,
    imported_at: i64,
) -> Value {
    let mut payload = json!({
        "title": title,
        "metadata": {
            "surface": "console",
            "external_source": external_source,
            "external_session_id": external_session_id,
            "source_cwd": source_cwd,
            "imported_at": imported_at,
        },
    });
    if let Some((harness, folder)) = continued {
        payload["harness"] = json!(harness);
        payload["metadata"]["fs_scope"] = json!({"root": folder});
    }
    payload
}

/// What an adopt answer that is not "adopted" tells the person.
fn adopt_refusal(answer: &Value) -> Option<String> {
    if answer["status"] == "adopted" {
        return None;
    }
    Some(
        answer["message"]
            .as_str()
            .unwrap_or("The agent did not take over the session.")
            .to_owned(),
    )
}

/// What an adopt call that failed tells the person.
fn adopt_failed(harness: &str, error: &Error) -> anyhow::Error {
    if matches!(error, Error::Remote { code, .. } if code == "function_not_found") {
        return anyhow!(
            "No running worker has {harness}::harness::adopt, so the session cannot be \
             continued. Check that the worker of {harness} is running and up to date, then try \
             again. The session was not changed."
        );
    }
    anyhow!("Could not ask {harness} to continue the session: {error}")
}

/// Removes a session an import or an attach could not finish; the error says why it failed.
async fn discard(iii: &IIIClient, session_id: &str, error: anyhow::Error) -> anyhow::Error {
    match rpc(iii, "session::delete", json!({"session_id": session_id})).await {
        Ok(_) => error,
        Err(cleanup) => cleanup.context(format!(
            "{error}; the incomplete chat {session_id} could not be removed"
        )),
    }
}

/// The adopt call; with `history` adopt also writes the session's earlier messages, which takes longer.
fn adopt_request(
    harness: &str,
    session_id: &str,
    agent_session_id: &str,
    cwd: &str,
    history: bool,
) -> CallRequest {
    let mut payload =
        json!({"session_id": session_id, "agent_session_id": agent_session_id, "cwd": cwd});
    if history {
        payload["history"] = json!(true);
    }
    CallRequest {
        function_id: format!("{harness}::harness::adopt"),
        payload,
        action: None,
        timeout_ms: Some(if history {
            ATTACH_ADOPT_TIMEOUT_MS
        } else {
            CALL_TIMEOUT_MS
        }),
    }
}

/// Binds the new chat to the agent's own session and returns adopt's answer. On a refusal or a
/// failed call the chat is removed and the error is the sentence the person sees.
async fn adopt_or_discard(
    iii: &IIIClient,
    harness: &str,
    session_id: &str,
    agent_session_id: &str,
    cwd: &str,
    history: bool,
) -> Result<Value> {
    let (answer, refusal) = match iii
        .call(adopt_request(
            harness,
            session_id,
            agent_session_id,
            cwd,
            history,
        ))
        .await
    {
        Ok(answer) => {
            let refusal = adopt_refusal(&answer).map(anyhow::Error::msg);
            (answer, refusal)
        }
        Err(error) => (Value::Null, Some(adopt_failed(harness, &error))),
    };
    if let Some(error) = refusal {
        return Err(discard(iii, session_id, error).await);
    }
    Ok(answer)
}

/// Creates the chat and answers its id.
async fn create_session(iii: &IIIClient, payload: Value) -> Result<String> {
    let created = rpc(iii, "session::create", payload).await?;
    created["session_id"]
        .as_str()
        .map(str::to_owned)
        .context("Created session ID is missing")
}

/// Whether the harness a history continues in draws the earlier messages itself, as it draws its
/// own chats: Claude Code's reads the same transcript.
fn draws_history(source: Source, harness: &str) -> bool {
    source == Source::ClaudeCode && harness == Source::ClaudeCode.as_str()
}

/// What an import says of the messages adopt wrote: those with words, and the results of calls. The
/// messages that only call something are not in its answer.
fn adopted_result(session_id: String, answer: &Value) -> ImportResult {
    let count = |key: &str| answer[key].as_u64().unwrap_or(0) as usize;
    let (messages, commands) = (count("messages"), count("commands"));
    ImportResult {
        session_id,
        imported_messages: messages + commands,
        total_messages: messages,
        imported_commands: commands,
    }
}

async fn import_transcript(
    iii: &IIIClient,
    transcript: Transcript,
    continue_in: Option<&str>,
) -> Result<ImportResult> {
    let source = &transcript.conversation;
    // Refused before anything is created.
    let folder = continue_folder(source, continue_in)?;
    let continued = continue_in.zip(folder);
    let imported_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64;
    // The chat runs in the folder the agent resumes its session from (`launch_cwd`), not the history's `cwd`.
    let payload = create_payload(
        &source.title,
        source.source.as_str(),
        &source.id,
        source.cwd.as_deref(),
        continued,
        imported_at,
    );
    if let Some((harness, folder)) =
        continued.filter(|(harness, _)| draws_history(source.source, harness))
    {
        let session_id = create_session(iii, payload).await?;
        let answer = adopt_or_discard(iii, harness, &session_id, &source.id, folder, true).await?;
        return Ok(adopted_result(session_id, &answer));
    }
    let messages: Vec<_> = transcript
        .messages
        .iter()
        .map(|message| {
            let mut content = Vec::new();
            if !message.text.is_empty() {
                content.push(json!({"type":"text","text":message.text}));
            }
            match message.role.as_str() {
                "function_result" => json!({
                    "role": "function_result",
                    "function_call_id": message.call_id.as_deref().unwrap_or(""),
                    "function_id": message.function_id.as_deref().unwrap_or("tool"),
                    "content": content,
                    "details": Value::Null,
                    "is_error": message.is_error,
                    "timestamp": message.timestamp,
                }),
                "assistant" => {
                    for call in &message.calls {
                        content.push(json!({
                            "type": "function_call",
                            "id": call.id,
                            "function_id": call.function_id,
                            "arguments": call.arguments,
                        }));
                    }
                    let stop_reason = if message.calls.is_empty() {
                        match message.native_stop_reason.as_deref() {
                            Some("max_tokens" | "length") => "length",
                            Some("tool_use" | "function_call") => "function_call",
                            Some("aborted") => "aborted",
                            Some("error") => "error",
                            _ => "end",
                        }
                    } else {
                        "function_call"
                    };
                    json!({
                        "role": "assistant",
                        "content": content,
                        "timestamp": message.timestamp,
                        "model": message.model.as_deref().unwrap_or(""),
                        "provider": message.provider.as_deref().unwrap_or(""),
                        "agent": source.source.as_str(),
                        "stop_reason": stop_reason,
                        "native_stop_reason": message.native_stop_reason,
                    })
                }
                _ => json!({
                    "role": message.role,
                    "content": content,
                    "timestamp": message.timestamp,
                }),
            }
        })
        .collect();
    let count = messages.len();
    let total_messages = transcript
        .messages
        .iter()
        .filter(|message| message.role != "function_result" && !message.text.trim().is_empty())
        .count();
    let imported_commands = transcript
        .messages
        .iter()
        .filter(|message| message.role == "function_result")
        .count();
    let session_id = create_session(iii, payload).await?;
    // The store writes a batch message by message under one RPC timeout, and a history with its
    // commands can run to thousands of rows: append in order, each batch chained to the last.
    let appended: Result<()> = async {
        for batch in messages.chunks(APPEND_BATCH) {
            rpc(
                iii,
                "session::append-many",
                json!({
                    "session_id": session_id,
                    "messages": batch,
                }),
            )
            .await?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = appended {
        return Err(discard(iii, &session_id, error).await);
    }
    if let Some((harness, folder)) = continued {
        // Its messages come from the file, not from the agent.
        adopt_or_discard(iii, harness, &session_id, &source.id, folder, false).await?;
    }
    Ok(ImportResult {
        session_id,
        imported_messages: count,
        total_messages,
        imported_commands,
    })
}

/// acp-client's `MAX_TITLE_CHARS`: the list cuts titles to this many characters.
const MAX_TITLE_CHARS: usize = 300;
/// The web's `TITLE_MAX_CHARS`: a title made from a first message is cut to this many characters.
const DERIVED_TITLE_CHARS: usize = 60;

/// The title a chat with a made-up title takes from the first message shown: white space
/// collapsed, cut to 60 characters with "…"; unlike the web's `deriveTitle`, mentions are not
/// rewritten. `None` keeps the chat's title.
fn renamed_title(req: &AttachRequest, answer: &Value) -> Option<String> {
    if req.own_title {
        return None;
    }
    let clean = answer["first_message"]
        .as_str()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        return None;
    }
    if clean.chars().count() <= DERIVED_TITLE_CHARS {
        return Some(clean);
    }
    let cut: String = clean.chars().take(DERIVED_TITLE_CHARS).collect();
    Some(format!("{}…", cut.trim_end()))
}

/// The `session::create` request of an attach; a blank title is refused here, before anything exists.
fn attach_payload(req: &AttachRequest, imported_at: i64) -> Result<Value> {
    let title = req.title.trim();
    anyhow::ensure!(!title.is_empty(), "A chat needs a title.");
    let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
    let mut payload = create_payload(
        &title,
        &req.harness,
        &req.agent_session_id,
        Some(req.cwd.as_str()),
        Some((req.harness.as_str(), req.cwd.as_str())),
        imported_at,
    );
    // The web renames a chat from its first message only while it holds none of the person's: the session's own title must be marked here.
    // A made-up one is only provisional: the harness names the chat.
    if req.own_title {
        payload["metadata"]["title_manual"] = json!(true);
    } else {
        payload["metadata"]["title_by"] = json!("client");
    }
    Ok(payload)
}

/// A chat on the agent, in the session's folder, bound to the agent's own session: its first
/// message resumes it. It opens with the earlier messages the agent replays, which adopt writes;
/// empty when the agent replays none.
async fn attach(iii: &IIIClient, req: AttachRequest) -> Result<AttachResult> {
    let imported_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64;
    let payload = attach_payload(&req, imported_at)?;
    let session_id = create_session(iii, payload).await?;
    let answer = adopt_or_discard(
        iii,
        &req.harness,
        &session_id,
        &req.agent_session_id,
        &req.cwd,
        true,
    )
    .await?;
    if let Some(title) = renamed_title(&req, &answer) {
        let patch = json!({"session_id": session_id, "title": title});
        if let Err(error) = rpc(iii, "session::patch-meta", patch).await {
            tracing::warn!(
                %session_id,
                %error,
                "could not name the continued chat from its first message"
            );
        }
    }
    let messages = answer["messages"].as_u64().unwrap_or(0) as usize;
    Ok(AttachResult {
        session_id,
        messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_accept_engine_caller_metadata() {
        let request: DiscoverRequest = serde_json::from_value(json!({
            "source":"codex", "_caller_worker_id":"console-client"
        }))
        .unwrap();
        assert_eq!(request.source, Source::Codex);
        let selection: Selection = serde_json::from_value(json!({
            "source":"claude-code", "id":"external-id", "_caller_worker_id":"console-client"
        }))
        .unwrap();
        assert_eq!(selection.id, "external-id");
    }

    const ID: &str = "external-session";

    fn summary(source: Source, cwd: Option<&str>, launch_cwd: Option<&str>) -> ConversationSummary {
        ConversationSummary {
            id: ID.into(),
            source,
            title: "Imported context".into(),
            cwd: cwd.map(Into::into),
            launch_cwd: launch_cwd.map(Into::into),
            created_at: 1,
            updated_at: 2,
            message_count: 1,
            command_count: 0,
        }
    }

    #[test]
    fn a_plain_import_creates_the_session_as_before() {
        let source = summary(Source::ClaudeCode, Some("/work/app/sub"), Some("/work/app"));
        assert_eq!(
            create_payload(
                &source.title,
                source.source.as_str(),
                &source.id,
                source.cwd.as_deref(),
                None,
                7
            ),
            json!({
                "title": "Imported context",
                "metadata": {
                    "surface": "console",
                    "external_source": "claude-code",
                    "external_session_id": ID,
                    "source_cwd": "/work/app/sub",
                    "imported_at": 7,
                },
            })
        );
    }

    #[test]
    fn a_continued_import_sets_the_harness_and_the_launch_folder() {
        let source = summary(Source::ClaudeCode, Some("/work/app/sub"), Some("/work/app"));
        let folder = continue_folder(&source, Some("acp-opencode")).unwrap();
        let payload = create_payload(
            &source.title,
            source.source.as_str(),
            &source.id,
            source.cwd.as_deref(),
            Some("acp-opencode").zip(folder),
            7,
        );
        assert_eq!(payload["harness"], "acp-opencode");
        assert_eq!(
            payload["metadata"]["fs_scope"],
            json!({"root": "/work/app"})
        );
        assert_eq!(payload["metadata"]["source_cwd"], "/work/app/sub");
    }

    #[test]
    fn a_codex_history_continues_in_its_folder() {
        let source = summary(Source::Codex, Some("/work/app"), Some("/work/app/sub"));
        let folder = continue_folder(&source, Some("acp-codex")).unwrap();
        assert_eq!(folder, Some("/work/app/sub"));
        let payload = create_payload(
            &source.title,
            source.source.as_str(),
            &source.id,
            source.cwd.as_deref(),
            Some("acp-codex").zip(folder),
            7,
        );
        assert_eq!(payload["harness"], "acp-codex");
        assert_eq!(
            payload["metadata"]["fs_scope"],
            json!({"root": "/work/app/sub"})
        );
        assert_eq!(payload["metadata"]["source_cwd"], "/work/app");
    }

    #[test]
    fn a_codex_history_without_a_folder_cannot_continue() {
        let source = summary(Source::Codex, Some("/work/app"), None);
        let error = continue_folder(&source, Some("acp-codex")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "This history does not say which folder its session was started in, so it cannot be continued. Import it without continuing."
        );
    }

    #[test]
    fn a_history_without_a_launch_folder_cannot_continue() {
        let source = summary(Source::ClaudeCode, Some("/work/app"), None);
        let error = continue_folder(&source, Some("acp-opencode")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "This history does not say which folder its session was started in, so it cannot be continued. Import it without continuing."
        );
    }

    // Prevents: a Claude Code history that continues in Claude Code with its messages twice, or
    // drawn otherwise than a chat that began there.
    #[test]
    fn claude_code_draws_the_history_it_continues() {
        assert!(draws_history(Source::ClaudeCode, "claude-code"));
        assert!(!draws_history(Source::ClaudeCode, "acp-opencode"));
        assert!(!draws_history(Source::Codex, "acp-codex"));
        let answer = json!({"status":"adopted","history":"loaded","messages":3,"commands":2});
        let result = adopted_result("s1".into(), &answer);
        assert_eq!(
            (
                result.imported_messages,
                result.total_messages,
                result.imported_commands
            ),
            (5, 3, 2)
        );
        assert_eq!(
            adopted_result("s1".into(), &json!({"status":"adopted"})).total_messages,
            0
        );
    }

    #[test]
    fn a_plain_import_needs_no_folder() {
        for source in [
            summary(Source::Codex, None, None),
            summary(Source::ClaudeCode, None, None),
        ] {
            assert_eq!(continue_folder(&source, None).unwrap(), None);
        }
    }

    #[test]
    fn the_import_request_tolerates_the_callers_key() {
        let request: ImportRequest = serde_json::from_value(json!({
            "source":"claude-code", "id":ID, "continue_in":"acp-opencode",
            "_caller_worker_id":"w"
        }))
        .unwrap();
        assert_eq!(request.source, Source::ClaudeCode);
        assert_eq!(request.id, ID);
        assert_eq!(request.continue_in.as_deref(), Some("acp-opencode"));
        let plain: ImportRequest =
            serde_json::from_value(json!({"source":"claude-code", "id":ID})).unwrap();
        assert_eq!(plain.continue_in, None);
    }

    fn attach_request(title: &str) -> AttachRequest {
        AttachRequest {
            harness: "acp-opencode".into(),
            agent_session_id: "ses_1".into(),
            cwd: "/work/app".into(),
            title: title.into(),
            own_title: true,
        }
    }

    #[test]
    fn the_attach_request_tolerates_the_callers_key() {
        let request: AttachRequest = serde_json::from_value(json!({
            "harness":"acp-opencode", "agent_session_id":"ses_1", "cwd":"/work/app",
            "title":"Fix login", "_caller_worker_id":"w"
        }))
        .unwrap();
        assert_eq!(request.harness, "acp-opencode");
        assert_eq!(request.agent_session_id, "ses_1");
        assert_eq!(request.cwd, "/work/app");
        assert_eq!(request.title, "Fix login");
        assert!(!request.own_title);
        // Every other key is required.
        assert!(
            serde_json::from_value::<AttachRequest>(
                json!({"harness":"acp-opencode", "agent_session_id":"ses_1", "cwd":"/work/app"})
            )
            .is_err()
        );
    }

    #[test]
    fn an_attach_asks_adopt_for_the_history_and_waits_longer() {
        let call = adopt_request("acp-opencode", "chat-1", "ses_1", "/work/app", true);
        assert_eq!(call.function_id, "acp-opencode::harness::adopt");
        assert_eq!(
            call.payload,
            json!({"session_id": "chat-1", "agent_session_id": "ses_1", "cwd": "/work/app", "history": true})
        );
        assert_eq!(call.timeout_ms, Some(180_000));
        let call = adopt_request("acp-codex", "chat-2", "ses_2", "/work/app", false);
        assert_eq!(
            call.payload,
            json!({"session_id": "chat-2", "agent_session_id": "ses_2", "cwd": "/work/app"})
        );
        assert_eq!(call.timeout_ms, Some(30_000));
    }

    #[test]
    fn a_made_up_title_gives_way_to_the_sessions_first_message() {
        let made_up = AttachRequest {
            own_title: false,
            ..attach_request("app · Dec 10")
        };
        let answer = json!({"status": "adopted", "history": "loaded", "messages": 6, "first_message": "Fix   the\nparser"});
        assert_eq!(
            renamed_title(&made_up, &answer).as_deref(),
            Some("Fix the parser")
        );
        assert_eq!(renamed_title(&attach_request("Fix login"), &answer), None); // a session's own title stays
        let long = json!({"first_message": format!("{}tail", "word ".repeat(20))});
        assert_eq!(
            renamed_title(&made_up, &long),
            Some(format!("{}…", "word ".repeat(12).trim_end()))
        );
        for none in [
            json!({"status": "adopted", "history": "none", "messages": 0}),
            json!({"first_message": " \n "}),
        ] {
            assert_eq!(renamed_title(&made_up, &none), None);
        }
    }

    #[test]
    fn an_attached_chat_runs_on_its_agent_in_the_session_folder() {
        assert_eq!(
            attach_payload(&attach_request("  Fix login "), 7).unwrap(),
            json!({
                "title": "Fix login",
                "harness": "acp-opencode",
                "metadata": {
                    "surface": "console",
                    "external_source": "acp-opencode",
                    "external_session_id": "ses_1",
                    "source_cwd": "/work/app",
                    "imported_at": 7,
                    "fs_scope": {"root": "/work/app"},
                    "title_manual": true,
                },
            })
        );
    }

    #[test]
    fn a_chat_with_a_made_up_title_is_named_by_its_first_message() {
        let request = AttachRequest {
            own_title: false,
            ..attach_request("app · Dec 11")
        };
        let payload = attach_payload(&request, 7).unwrap();
        assert_eq!(payload["title"], "app · Dec 11");
        assert_eq!(payload["metadata"].get("title_manual"), None);
        assert_eq!(payload["metadata"]["title_by"], "client");
    }

    #[test]
    fn a_blank_title_is_refused_when_the_payload_is_built() {
        for title in ["", "   "] {
            assert_eq!(
                attach_payload(&attach_request(title), 7)
                    .unwrap_err()
                    .to_string(),
                "A chat needs a title."
            );
        }
    }

    #[test]
    fn a_long_title_is_cut_to_the_lists_limit() {
        let title = format!(" {} ", "é".repeat(400));
        assert_eq!(
            attach_payload(&attach_request(&title), 7).unwrap()["title"],
            "é".repeat(300)
        );
    }

    // Prevents: "Function not found" as all that says why a session cannot be continued.
    #[test]
    fn a_missing_adopt_says_what_to_check() {
        let failed = |code: &str| {
            let error = Error::Remote {
                code: code.into(),
                message: "it broke".into(),
                stacktrace: None,
            };
            adopt_failed("claude-code", &error).to_string()
        };
        assert_eq!(
            failed("function_not_found"),
            "No running worker has claude-code::harness::adopt, so the session cannot be \
             continued. Check that the worker of claude-code is running and up to date, then try \
             again. The session was not changed."
        );
        assert!(
            failed("TIMEOUT").starts_with("Could not ask claude-code to continue the session: ")
        );
    }

    #[test]
    fn an_adopted_answer_is_no_refusal() {
        assert_eq!(adopt_refusal(&json!({"status":"adopted"})), None);
    }

    #[test]
    fn a_refusal_reads_as_its_message() {
        let answer = json!({
            "status":"refused", "reason":"in_use",
            "message":"Another chat already continues this session."
        });
        assert_eq!(
            adopt_refusal(&answer).as_deref(),
            Some("Another chat already continues this session.")
        );
    }

    #[test]
    fn a_refusal_without_a_message_reads_as_the_default_sentence() {
        for answer in [json!({"status":"refused", "reason":"started"}), json!({})] {
            assert_eq!(
                adopt_refusal(&answer).as_deref(),
                Some("The agent did not take over the session.")
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires ADE_IMPORT_TEST_ENGINE_URL pointing at an isolated iii engine"]
    async fn imports_create_independent_native_sessions_and_remove_failed_copies() {
        use std::collections::HashMap;
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let url = std::env::var("ADE_IMPORT_TEST_ENGINE_URL").expect("isolated engine URL");
        let iii = iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions {
                namespace: Some(format!("native-import-test-{}", uuid::Uuid::new_v4())),
                ..Default::default()
            },
        );
        let sessions = Arc::new(Mutex::new(HashMap::<String, Value>::new()));
        let fail = Arc::new(AtomicBool::new(false));
        let stored = sessions.clone();
        iii.register_function(
            "session::create",
            RegisterFunction::new(move |request: Value| {
                let id = uuid::Uuid::new_v4().to_string();
                stored.lock().unwrap().insert(id.clone(), request);
                Ok::<_, Error>(json!({"session_id": id}))
            }),
        );
        let stored = sessions.clone();
        let fail_append = fail.clone();
        iii.register_function(
            "session::append-many",
            RegisterFunction::new(move |request: Value| {
                if fail_append.load(Ordering::SeqCst) {
                    return Err(Error::Handler("append failed".into()));
                }
                let mut stored = stored.lock().unwrap();
                let session = stored
                    .get_mut(request["session_id"].as_str().unwrap())
                    .unwrap();
                session["messages"]
                    .as_array_mut()
                    .map(|all| all.extend(request["messages"].as_array().unwrap().clone()))
                    .unwrap_or_else(|| session["messages"] = request["messages"].clone());
                Ok(json!({}))
            }),
        );
        let stored = sessions.clone();
        let deleted = Arc::new(Mutex::new(Vec::<String>::new()));
        let removed = deleted.clone();
        iii.register_function(
            "session::delete",
            RegisterFunction::new(move |request: Value| {
                let id = request["session_id"].as_str().unwrap();
                stored.lock().unwrap().remove(id);
                removed.lock().unwrap().push(id.to_owned());
                Ok::<_, Error>(json!({"deleted":true}))
            }),
        );
        let stored = sessions.clone();
        let patches = Arc::new(Mutex::new(Vec::<Value>::new()));
        let patched = patches.clone();
        iii.register_function(
            "session::patch-meta",
            RegisterFunction::new(move |mut request: Value| {
                if request["title"] == "Break the rename" {
                    return Err(Error::Handler("patch failed".into()));
                }
                request.as_object_mut().unwrap().remove("_caller_worker_id");
                let mut stored = stored.lock().unwrap();
                stored
                    .get_mut(request["session_id"].as_str().unwrap())
                    .unwrap()["title"] = request["title"].clone();
                patched.lock().unwrap().push(request);
                Ok(json!({}))
            }),
        );
        let adopt_answer = Arc::new(Mutex::new(json!({"status":"adopted"})));
        let adopt_requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let (answer, requests) = (adopt_answer.clone(), adopt_requests.clone());
        iii.register_function(
            "acp-opencode::harness::adopt",
            RegisterFunction::new(move |mut request: Value| {
                // The engine stamps every call with its caller; the test checks what ADE sent.
                request.as_object_mut().unwrap().remove("_caller_worker_id");
                requests.lock().unwrap().push(request);
                Ok::<_, Error>(answer.lock().unwrap().clone())
            }),
        );
        let claude_answer = Arc::new(Mutex::new(json!({"status":"adopted"})));
        let claude_requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let (answer, requests) = (claude_answer.clone(), claude_requests.clone());
        iii.register_function(
            "claude-code::harness::adopt",
            RegisterFunction::new(move |mut request: Value| {
                request.as_object_mut().unwrap().remove("_caller_worker_id");
                requests.lock().unwrap().push(request);
                Ok::<_, Error>(answer.lock().unwrap().clone())
            }),
        );
        iii.wait_until_registered(Duration::from_secs(5))
            .await
            .unwrap();
        let history = || Transcript {
            conversation: ConversationSummary {
                id: "external-session".into(),
                source: Source::Codex,
                title: "Imported context".into(),
                cwd: Some("/external/project".into()),
                launch_cwd: None,
                created_at: 1,
                updated_at: 2,
                message_count: 1,
                command_count: 0,
            },
            messages: vec![ExternalMessage::new(
                "original-message",
                "user",
                "context".into(),
                1,
            )],
            warnings: vec![],
            folders: Vec::new(),
        };
        let first = import_transcript(&iii, history(), None).await.unwrap();
        let second = import_transcript(&iii, history(), None).await.unwrap();
        assert_ne!(first.session_id, second.session_id);
        assert_eq!(second.imported_messages, 1);
        {
            let stored = sessions.lock().unwrap();
            let meta = &stored[&first.session_id]["metadata"];
            assert_eq!(meta["external_source"], "codex");
            assert_eq!(meta["external_session_id"], "external-session");
            assert_eq!(meta["source_cwd"], "/external/project");
            assert!(meta["imported_at"].is_i64());
            assert!(meta.get("read_only").is_none());
            assert!(meta.get("fs_scope").is_none());
            assert!(meta.get("model").is_none());
            assert_eq!(
                stored[&first.session_id]["messages"],
                json!([{
                    "role":"user", "timestamp":1, "content":[{"type":"text","text":"context"}]
                }])
            );
        }
        // A history longer than one batch arrives whole and in order.
        let long = Transcript {
            messages: (0..APPEND_BATCH * 2 + 50)
                .map(|n| {
                    ExternalMessage::new(format!("m{n}"), "user", format!("text {n}"), n as i64)
                })
                .collect(),
            ..history()
        };
        let long_result = import_transcript(&iii, long, None).await.unwrap();
        assert_eq!(long_result.imported_messages, APPEND_BATCH * 2 + 50);
        {
            let stored = sessions.lock().unwrap();
            let all = stored[&long_result.session_id]["messages"]
                .as_array()
                .unwrap();
            assert_eq!(all.len(), APPEND_BATCH * 2 + 50);
            assert_eq!(all[0]["content"][0]["text"], "text 0");
            assert_eq!(all[all.len() - 1]["content"][0]["text"], "text 449");
        }
        fail.store(true, Ordering::SeqCst);
        assert!(import_transcript(&iii, history(), None).await.is_err());
        assert_eq!(sessions.lock().unwrap().len(), 3);
        fail.store(false, Ordering::SeqCst);
        assert!(adopt_requests.lock().unwrap().is_empty());

        // A continued history runs on the agent asked for, in its launch folder.
        let claude = || Transcript {
            conversation: ConversationSummary {
                source: Source::ClaudeCode,
                cwd: Some("/work/app/sub".into()),
                launch_cwd: Some("/work/app".into()),
                ..history().conversation
            },
            ..history()
        };
        let continued = import_transcript(&iii, claude(), Some("acp-opencode"))
            .await
            .unwrap();
        assert_eq!(
            sessions.lock().unwrap()[&continued.session_id]["harness"],
            "acp-opencode"
        );
        assert_eq!(
            sessions.lock().unwrap()[&continued.session_id]["metadata"]["fs_scope"],
            json!({"root": "/work/app"})
        );
        assert_eq!(
            adopt_requests.lock().unwrap().as_slice(),
            [json!({
                "session_id": continued.session_id,
                "agent_session_id": "external-session",
                "cwd": "/work/app",
            })]
        );

        // Claude Code writes the history of a session it takes over.
        *claude_answer.lock().unwrap() =
            json!({"status":"adopted","history":"loaded","messages":4,"commands":1});
        let drawn = import_transcript(&iii, claude(), Some("claude-code"))
            .await
            .unwrap();
        assert_eq!((drawn.total_messages, drawn.imported_commands), (4, 1));
        assert!(
            sessions.lock().unwrap()[&drawn.session_id]
                .get("messages")
                .is_none()
        );
        assert_eq!(
            claude_requests.lock().unwrap().as_slice(),
            [json!({
                "session_id": drawn.session_id,
                "agent_session_id": "external-session",
                "cwd": "/work/app",
                "history": true,
            })]
        );

        // A refusal removes the new session and fails with the agent's sentence.
        *adopt_answer.lock().unwrap() = json!({
            "status":"refused", "reason":"in_use",
            "message":"Another chat already continues this session."
        });
        let error = import_transcript(&iii, claude(), Some("acp-opencode"))
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Another chat already continues this session."
        );
        let refused = adopt_requests.lock().unwrap()[1]["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(deleted.lock().unwrap().last(), Some(&refused));
        assert_eq!(sessions.lock().unwrap().len(), 5);

        // An attach creates a chat on the agent, in the session's folder, and binds it.
        *adopt_answer.lock().unwrap() = json!({
            "status": "adopted", "history": "loaded", "messages": 6,
            "first_message": "Fix the parser"
        });
        let attach_to = |harness: &str| AttachRequest {
            harness: harness.into(),
            agent_session_id: "ses_1".into(),
            cwd: "/work/app".into(),
            title: "Fix login".into(),
            own_title: true,
        };
        // A blank title is refused before anything is created.
        let before = sessions.lock().unwrap().len();
        let blank = AttachRequest {
            title: "  ".into(),
            ..attach_to("acp-opencode")
        };
        assert_eq!(
            attach(&iii, blank)
                .await
                .map(|_| ())
                .unwrap_err()
                .to_string(),
            "A chat needs a title."
        );
        assert_eq!(sessions.lock().unwrap().len(), before);
        let attached = attach(&iii, attach_to("acp-opencode")).await.unwrap();
        assert_eq!(attached.messages, 6);
        // The session's own title stays.
        assert!(patches.lock().unwrap().is_empty());
        {
            let stored = sessions.lock().unwrap();
            let chat = &stored[&attached.session_id];
            assert_eq!(chat["title"], "Fix login");
            assert_eq!(chat["harness"], "acp-opencode");
            assert_eq!(chat["metadata"]["external_source"], "acp-opencode");
            assert_eq!(chat["metadata"]["fs_scope"], json!({"root": "/work/app"}));
            assert!(chat.get("messages").is_none());
        }
        assert_eq!(
            adopt_requests.lock().unwrap().last(),
            Some(&json!({
                "session_id": attached.session_id,
                "agent_session_id": "ses_1",
                "cwd": "/work/app",
                "history": true,
            }))
        );
        assert_eq!(sessions.lock().unwrap().len(), 6);

        // A made-up title gives way to the session's first message.
        let made_up = || AttachRequest {
            title: "app · Dec 10".into(),
            own_title: false,
            ..attach_to("acp-opencode")
        };
        let named = attach(&iii, made_up()).await.unwrap();
        assert_eq!(
            sessions.lock().unwrap()[&named.session_id]["title"],
            "Fix the parser"
        );
        assert_eq!(
            patches.lock().unwrap().last(),
            Some(&json!({"session_id": named.session_id, "title": "Fix the parser"}))
        );

        // A failed rename is only logged: the chat keeps its made-up title.
        adopt_answer.lock().unwrap()["first_message"] = json!("Break the rename");
        let kept = attach(&iii, made_up()).await.unwrap();
        assert_eq!(kept.messages, 6);
        assert_eq!(
            sessions.lock().unwrap()[&kept.session_id]["title"],
            "app · Dec 10"
        );

        // The same session again: adopt's sentence, and the second chat is removed.
        *adopt_answer.lock().unwrap() = json!({
            "status":"refused", "reason":"in_use",
            "message":"Another chat already continues this Fake session."
        });
        let error = attach(&iii, attach_to("acp-opencode"))
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Another chat already continues this Fake session."
        );
        let refused = adopt_requests.lock().unwrap().last().unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(refused, attached.session_id);
        assert_eq!(deleted.lock().unwrap().last(), Some(&refused));
        assert_eq!(sessions.lock().unwrap().len(), 8);

        // A harness with no worker behind it leaves no chat either.
        let error = attach(&iii, attach_to("acp-nothing"))
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("No running worker has acp-nothing::harness::adopt")
        );
        assert_eq!(sessions.lock().unwrap().len(), 8);
        iii.shutdown_async().await;
    }
}
