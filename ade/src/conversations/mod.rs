pub mod source;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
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
        RegisterFunction::new_async(move |req: Selection| {
            let client = client.clone();
            async move {
                let transcript =
                    tokio::task::spawn_blocking(move || source::read(req.source, &req.id))
                        .await
                        .map_err(handler_error)?
                        .map_err(handler_error)?;
                import_transcript(&client, transcript)
                    .await
                    .map_err(handler_error)
            }
        })
        .description(
            "Create a new editable ADE conversation from a local history, commands included.",
        )
        .metadata(json!({"internal":true})),
    );
}

/// Messages per `session::append-many` call.
const APPEND_BATCH: usize = 200;

async fn rpc(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(30_000),
    })
    .await
    .map_err(Into::into)
}

async fn import_transcript(iii: &IIIClient, transcript: Transcript) -> Result<ImportResult> {
    let source = &transcript.conversation;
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
    let created = rpc(
        iii,
        "session::create",
        json!({
            "title": source.title,
            "metadata": {
                "surface": "console",
                "external_source": source.source,
                "external_session_id": source.id,
                "source_cwd": source.cwd,
                "imported_at": SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64,
            },
        }),
    )
    .await?;
    let session_id = created["session_id"]
        .as_str()
        .context("Created session ID is missing")?
        .to_owned();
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
        rpc(iii, "session::delete", json!({"session_id": session_id}))
            .await
            .with_context(|| {
                format!("Import failed ({error}); could not remove incomplete session {session_id}")
            })?;
        return Err(error);
    }
    Ok(ImportResult {
        session_id,
        imported_messages: count,
        total_messages,
        imported_commands,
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
        iii.register_function(
            "session::delete",
            RegisterFunction::new(move |request: Value| {
                stored
                    .lock()
                    .unwrap()
                    .remove(request["session_id"].as_str().unwrap());
                Ok::<_, Error>(json!({"deleted":true}))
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
        let first = import_transcript(&iii, history()).await.unwrap();
        let second = import_transcript(&iii, history()).await.unwrap();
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
        let long_result = import_transcript(&iii, long).await.unwrap();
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
        assert!(import_transcript(&iii, history()).await.is_err());
        assert_eq!(sessions.lock().unwrap().len(), 3);
        iii.shutdown_async().await;
    }
}
