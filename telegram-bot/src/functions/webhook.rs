use std::sync::Arc;

use iii_activity::channel;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::clients::{approval, harness, router, telegram};
use crate::config::{
    ChannelContext, ModelRef, SteeringMode, SystemPromptMode, UpdatesAdapter, WorkerConfig,
};
use crate::deps::Deps;
use crate::functions::bindings::message_added::BindingAck;
use crate::kv;
use crate::preferences::{self, parse_thinking_level, parse_verbosity, thinking_level_wire};
use crate::telemetry;
use crate::types::{ChatFsm, HttpRequest, PendingApprovalRecord, ResolveDecision, TelegramUpdate};

#[derive(Debug, Serialize, JsonSchema)]
pub struct WebhookResponse {
    pub ok: bool,
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        super::WEBHOOK_ID,
        "Receive Telegram updates; route commands, messages, and callbacks.",
        |d, req| async move { handle(&d, req).await },
    );
}

pub async fn handle(deps: &Deps, req: HttpRequest) -> Result<WebhookResponse, Error> {
    let cfg = deps.cfg().await;
    if let UpdatesAdapter::Webhook(webhook) = &cfg.updates {
        // Validate the secret token only when one is configured. A secret-less
        // webhook is accepted (the operator opted out of validation) so ingress
        // works without it, but it is strongly recommended — without it anyone
        // who learns the URL can inject forged updates.
        match webhook.secret.as_deref().filter(|s| !s.is_empty()) {
            Some(secret) => {
                if !header_matches(&req.headers, secret) {
                    return Err(Error::Handler("invalid webhook secret".into()));
                }
            }
            None => {
                tracing::warn!(
                    "webhook update accepted without secret validation; set updates.webhook.config.secret"
                );
            }
        }
    } else {
        return Err(Error::Handler(
            "webhook HTTP ingress is disabled; updates adapter is not webhook".into(),
        ));
    }

    let update: TelegramUpdate = serde_json::from_value(req.body)
        .map_err(|e| Error::Handler(format!("invalid telegram update: {e}")))?;

    process_update_with_tracing(deps, update).await?;
    Ok(WebhookResponse { ok: true })
}

/// Resolve harness session id for trace baggage from a Telegram update.
async fn baggage_session_for_update(deps: &Deps, update: &TelegramUpdate) -> String {
    let chat_id = update.message.as_ref().map(|m| m.chat.id).or_else(|| {
        update
            .callback_query
            .as_ref()
            .and_then(|cb| cb.message.as_ref())
            .map(|m| m.chat.id)
    });
    if let Some(chat_id) = chat_id {
        if let Some(sid) = kv::chat_session(deps, chat_id).await {
            return sid;
        }
        return telemetry::pending_session_id(chat_id);
    }
    "telegram-update".into()
}

pub async fn process_update_with_tracing(deps: &Deps, update: TelegramUpdate) -> Result<(), Error> {
    let session_id = baggage_session_for_update(deps, &update).await;
    let message_id = telemetry::telegram_message_id(update.update_id);
    telemetry::with_baggage(&session_id, &message_id, || async {
        process_update(deps, update).await
    })
    .await
}

pub async fn process_update(deps: &Deps, update: TelegramUpdate) -> Result<(), Error> {
    if let Some(cb) = update.callback_query {
        return handle_callback(deps, cb).await;
    }

    if let Some(message) = update.message {
        let update_id = update.update_id;
        return handle_message(deps, update_id, message).await;
    }

    Ok(())
}

async fn handle_message(
    deps: &Deps,
    update_id: i64,
    message: crate::types::TelegramMessage,
) -> Result<(), Error> {
    let chat_id = message.chat.id;
    let cfg = deps.cfg().await;

    // A reply to an item that needs the person belongs to the attention
    // channel, not to the harness; a `/start` or the first message also says
    // where the channel sends.
    if crate::channel::on_message(deps, &message).await? {
        return Ok(());
    }

    if let Some(text) = message.text.as_deref()
        && text.starts_with('/')
    {
        // What the commands show and change is this machine's.
        let user_id = message.from.as_ref().map(|from| from.id);
        if !crate::channel::may_use(deps, chat_id, user_id).await? {
            let first = iii_activity::channel::ACCEPT_FIRST;
            telegram::send_message(deps, chat_id, first, None, None).await?;
            return Ok(());
        }
        return handle_command(deps, chat_id, text, &cfg).await;
    }

    let user_text = extract_user_content(&message);
    if user_text.is_empty() {
        return Ok(());
    }

    // Another chat writing to the bot is a message for the person, not work for
    // the agent.
    if crate::inbound::route(deps, &message).await? == crate::inbound::Verdict::Taken {
        return Ok(());
    }

    let session_id = kv::chat_session(deps, chat_id).await;
    if let Some(ref sid) = session_id {
        catch_up_approvals(deps, sid, &cfg).await;
    }

    if kv::get_fsm(deps, chat_id).await == ChatFsm::AwaitingModel {
        telegram::send_message(
            deps,
            chat_id,
            "Pick a model with /start or /model first.",
            None,
            None,
        )
        .await?;
        return Ok(());
    }

    let Some(model) = kv::chat_model(deps, chat_id).await else {
        telegram::send_message(deps, chat_id, "No model selected. Send /start.", None, None)
            .await?;
        return Ok(());
    };

    if cfg.steering_mode == SteeringMode::Fifo
        && let Some(ref sid) = session_id
    {
        match harness::status_active(&deps.iii, sid, cfg.timeout_ms).await {
            Ok(true) => {
                deps.runtime
                    .fifo_queues
                    .entry(chat_id)
                    .or_default()
                    .push(user_text);
                return Ok(());
            }
            Ok(false) => {}
            Err(e) if iii_activity::channel::unreachable(&e) => {
                return Err(crate::channel::not_taken(e));
            }
            Err(e) => {
                tracing::warn!(error = %e, session_id = %sid, "harness::status failed; queueing message");
                deps.runtime
                    .fifo_queues
                    .entry(chat_id)
                    .or_default()
                    .push(user_text);
                return Ok(());
            }
        }
    }

    send_user_message(
        deps,
        chat_id,
        session_id.as_deref(),
        &user_text,
        Some(update_id),
        &cfg,
        &model,
    )
    .await
    // The update's id is the idempotency key: sent again, it is one turn.
    .map_err(|e| match iii_activity::channel::unreachable(&e) {
        true => crate::channel::not_taken(e),
        false => e,
    })
}

fn extract_user_content(message: &crate::types::TelegramMessage) -> String {
    if let Some(text) = &message.text
        && !text.is_empty()
    {
        return text.clone();
    }
    if let Some(caption) = &message.caption
        && !caption.is_empty()
    {
        return caption.clone();
    }
    if message.photo.is_some() {
        return "[User sent a photo]".into();
    }
    if message.document.is_some() {
        return "[User sent a document]".into();
    }
    if message.voice.is_some() {
        return "[User sent a voice message]".into();
    }
    String::new()
}

async fn handle_command(
    deps: &Deps,
    chat_id: i64,
    text: &str,
    cfg: &WorkerConfig,
) -> Result<(), Error> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let cmd = parts.first().copied().unwrap_or(text);
    let arg = parts.get(1).copied();

    match cmd {
        "/start" => start_flow(deps, chat_id, arg, cfg).await,
        "/stop" => {
            if let Some(session_id) = kv::chat_session(deps, chat_id).await {
                harness::stop(&deps.iii, &session_id, cfg.timeout_ms).await?;
            }
            telegram::send_message(deps, chat_id, "Stopped.", None, None).await?;
            Ok(())
        }
        "/model" => show_model_picker(deps, chat_id, cfg).await,
        "/help" => help_message(deps, chat_id).await,
        "/thinking" => thinking_command(deps, chat_id, arg, cfg).await,
        "/verbosity" => verbosity_command(deps, chat_id, arg, cfg).await,
        "/settings" => settings_message(deps, chat_id, cfg).await,
        _ => {
            telegram::send_message(deps, chat_id, "Unknown command. Try /help.", None, None)
                .await?;
            Ok(())
        }
    }
}

async fn help_message(deps: &Deps, chat_id: i64) -> Result<(), Error> {
    let text = "/start — start a new session and pick a model\n\
/stop — stop the current turn\n\
/model — change model\n\
/thinking — set reasoning depth (off|minimal|low|medium|high|xhigh)\n\
/verbosity — set transcript detail (none|minimal|high|debug)\n\
/settings — show current preferences\n\
/help — this message";
    telegram::send_message(deps, chat_id, text, None, None).await?;
    Ok(())
}

async fn settings_message(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> Result<(), Error> {
    let verbosity = preferences::effective_verbosity(deps, chat_id, cfg).await;
    let thinking = preferences::effective_thinking_level(deps, chat_id, cfg)
        .await
        .map(|l| thinking_level_wire(l).to_string())
        .unwrap_or_else(|| "default".into());
    let text = format!(
        "verbosity: {verbosity:?}\nthinking: {thinking}\nstreaming: {:?}",
        cfg.streaming.transport
    );
    telegram::send_message(deps, chat_id, &text, None, None).await?;
    Ok(())
}

async fn thinking_command(
    deps: &Deps,
    chat_id: i64,
    arg: Option<&str>,
    cfg: &WorkerConfig,
) -> Result<(), Error> {
    let Some(arg) = arg else {
        let current = preferences::effective_thinking_level(deps, chat_id, cfg)
            .await
            .map(|l| thinking_level_wire(l).to_string())
            .unwrap_or_else(|| "default (off)".into());
        telegram::send_message(
            deps,
            chat_id,
            &format!(
                "Thinking level: {current}. Usage: /thinking off|minimal|low|medium|high|xhigh"
            ),
            None,
            None,
        )
        .await?;
        return Ok(());
    };

    let level = parse_thinking_level(arg);
    if level.is_none() && arg.to_lowercase() != "off" && arg.to_lowercase() != "none" {
        telegram::send_message(
            deps,
            chat_id,
            "Invalid level. Use: off, minimal, low, medium, high, xhigh",
            None,
            None,
        )
        .await?;
        return Ok(());
    }

    kv::set_chat_thinking_level(deps, chat_id, level).await?;
    let label = level.map(thinking_level_wire).unwrap_or("off");
    telegram::send_message(
        deps,
        chat_id,
        &format!("Thinking level set to {label}."),
        None,
        None,
    )
    .await?;
    Ok(())
}

async fn verbosity_command(
    deps: &Deps,
    chat_id: i64,
    arg: Option<&str>,
    cfg: &WorkerConfig,
) -> Result<(), Error> {
    let Some(arg) = arg else {
        let current = preferences::effective_verbosity(deps, chat_id, cfg).await;
        telegram::send_message(
            deps,
            chat_id,
            &format!("Verbosity: {current:?}. Usage: /verbosity none|minimal|high|debug"),
            None,
            None,
        )
        .await?;
        return Ok(());
    };

    let Some(v) = parse_verbosity(arg) else {
        telegram::send_message(
            deps,
            chat_id,
            "Invalid verbosity. Use: none, minimal, high, debug",
            None,
            None,
        )
        .await?;
        return Ok(());
    };

    kv::set_chat_verbosity(deps, chat_id, v).await?;
    telegram::send_message(
        deps,
        chat_id,
        &format!("Verbosity set to {v:?}."),
        None,
        None,
    )
    .await?;
    Ok(())
}

async fn start_flow(
    deps: &Deps,
    chat_id: i64,
    payload: Option<&str>,
    cfg: &WorkerConfig,
) -> Result<(), Error> {
    if let Some(p) = payload
        && !p.is_empty()
    {
        tracing::info!(chat_id, payload = p, "deep link /start payload");
    }

    reset_chat_for_start(deps, chat_id, cfg).await?;

    if let Some(model) = cfg.default_model.clone() {
        bind_model(deps, chat_id, &model).await?;
        telegram::send_message(
            deps,
            chat_id,
            &format!("Ready. Model: {} ({})", model.id, model.provider),
            None,
            None,
        )
        .await?;
        return Ok(());
    }
    show_model_picker(deps, chat_id, cfg).await
}

async fn reset_chat_for_start(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> Result<(), Error> {
    let old_session = kv::chat_session(deps, chat_id).await;
    if let Some(ref sid) = old_session {
        let _ = harness::stop(&deps.iii, sid, cfg.timeout_ms).await;
    }
    deps.runtime.reset_for_chat(chat_id, old_session.as_deref());
    kv::clear_chat_session(deps, chat_id).await?;
    kv::clear_chat_model(deps, chat_id).await?;
    Ok(())
}

async fn show_model_picker(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> Result<(), Error> {
    if cfg.default_model.is_some() {
        telegram::send_message(
            deps,
            chat_id,
            "Model is fixed by configuration.",
            None,
            None,
        )
        .await?;
        return Ok(());
    }

    let models = router::list_models(&deps.iii, cfg.timeout_ms).await?;
    if models.is_empty() {
        telegram::send_message(deps, chat_id, "No models available.", None, None).await?;
        return Ok(());
    }

    let mut rows = Vec::new();
    for model in models.iter().take(12) {
        let mut label = model
            .display_name
            .clone()
            .unwrap_or_else(|| model.id.clone());
        if model.supports_thinking == Some(true) {
            label.push_str(" 🧠");
        }
        rows.push(vec![(
            format!("{label} ({})", model.provider),
            format!("m:{}:{}", model.provider, model.id),
        )]);
    }

    kv::set_fsm(deps, chat_id, ChatFsm::AwaitingModel).await?;
    telegram::send_message(
        deps,
        chat_id,
        "Choose a model:",
        Some(telegram::inline_keyboard(rows)),
        None,
    )
    .await?;
    Ok(())
}

async fn handle_callback(
    deps: &Deps,
    cb: crate::types::TelegramCallbackQuery,
) -> Result<(), Error> {
    let cfg = deps.cfg().await;
    let data = cb.data.unwrap_or_default();
    let chat_id = cb
        .message
        .as_ref()
        .map(|m| m.chat.id)
        .or_else(|| cb.from.as_ref().map(|u| u.id))
        .unwrap_or(0);

    if data.starts_with("m:") {
        let user_id = cb.from.as_ref().map(|from| from.id);
        if !crate::channel::may_use(deps, chat_id, user_id).await? {
            let first = iii_activity::channel::ACCEPT_FIRST;
            telegram::answer_callback_query(deps, &cb.id, Some(first)).await?;
            return Ok(());
        }
        let parts: Vec<&str> = data.splitn(3, ':').collect();
        if parts.len() == 3 {
            let model = ModelRef {
                provider: parts[1].into(),
                id: parts[2].into(),
            };
            bind_model(deps, chat_id, &model).await?;
            telegram::answer_callback_query(deps, &cb.id, Some("Model selected")).await?;
            telegram::send_message(
                deps,
                chat_id,
                &format!("Model set to {} ({})", model.id, model.provider),
                None,
                None,
            )
            .await?;
        }
        return Ok(());
    }

    // The buttons of an item delivered by the control plane.
    if crate::channel::is_channel_callback(&data) {
        let cb = crate::types::TelegramCallbackQuery {
            data: Some(data),
            ..cb
        };
        return crate::channel::on_callback(deps, &cb).await;
    }

    let decided = match data.split_at_checked(2) {
        Some(("a:", token)) => Some((token, ResolveDecision::Allow, false, "Approved")),
        Some(("d:", token)) => Some((token, ResolveDecision::Deny, false, "Rejected")),
        Some(("w:", token)) => Some((token, ResolveDecision::Allow, true, "Approved always")),
        _ => None,
    };
    if let Some((token, decision, always, word)) = decided {
        // An old message too: only where the channel sends now decides.
        if !crate::channel::may_decide(deps, chat_id).await? {
            if let Some(message) = &cb.message {
                let id = message.message_id;
                let _ = telegram::edit_message_reply_markup(deps, chat_id, id).await;
            }
            let said = channel::CANNOT_ANSWER;
            telegram::answer_callback_query(deps, &cb.id, Some(said)).await?;
            return Ok(());
        }
        let tapped = resolve_callback(deps, token, decision, always, &cfg).await;
        // Its buttons decide nothing any more; a newer message, if the call
        // is held for something else, keeps its own.
        if let (Tapped::Nothing(_), Some(message)) = (&tapped, &cb.message) {
            let _ = telegram::edit_message_reply_markup(deps, chat_id, message.message_id).await;
        }
        let said = match tapped {
            Tapped::Decided => word.to_owned(),
            Tapped::DecidedOnce(unsaved) => format!("Approved. {unsaved}"),
            Tapped::Nothing(why) | Tapped::Unanswered(why) => why.to_owned(),
        };
        telegram::answer_callback_query(deps, &cb.id, Some(&said)).await?;
        return Ok(());
    }

    telegram::answer_callback_query(deps, &cb.id, None).await?;
    Ok(())
}

const NOTHING_LEFT: &str = "Nothing was decided: this request was already answered, or changed.";

/// What came of a tap on a held call's button.
enum Tapped {
    Decided,
    /// The call was approved, and the rule for later ones was not saved: what
    /// to say of it.
    DecidedOnce(&'static str),
    /// There is nothing left to decide, or the call is held for something else
    /// than the message shows: what to say, which is the decision that came
    /// first when the gate knows it.
    Nothing(&'static str),
    /// Nobody said it counted: what to say. The message keeps its buttons, to
    /// try again, and the end of its hold closes it if it did count.
    Unanswered(&'static str),
}

async fn resolve_callback(
    deps: &Deps,
    token: &str,
    decision: ResolveDecision,
    approve_always: bool,
    cfg: &WorkerConfig,
) -> Tapped {
    let data = match kv::load_approval_callback(deps, token).await {
        Ok(Some(data)) => data,
        Ok(None) => return Tapped::Nothing(NOTHING_LEFT),
        Err(error) => {
            tracing::warn!(%error, "approval callback not read");
            return Tapped::Unanswered(channel::NOT_DECIDED);
        }
    };
    let reason = if decision == ResolveDecision::Deny {
        Some("rejected via telegram".into())
    } else {
        None
    };
    let answer = approval::resolve(
        &deps.iii,
        approval::ResolveRequest {
            session_id: data.session_id.clone(),
            function_call_id: data.function_call_id,
            decision,
            reason,
            namespace: data.namespace.clone(),
            pending_at: data.pending_at,
        },
        cfg.timeout_ms,
    )
    .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(%error, "approval resolve failed");
            return Tapped::Unanswered(channel::unanswered(&error));
        }
    };
    kv::delete_approval_callback(deps, token).await;
    // A tap that decided nothing allows no later call either.
    if !answer.resolved {
        let first = channel::decided_before(answer.standing.as_deref());
        return Tapped::Nothing(first.unwrap_or(NOTHING_LEFT));
    }
    if approve_always
        && let Err(error) = approval::approve_always(
            &deps.iii,
            &data.session_id,
            &data.function_id,
            data.namespace.as_deref(),
            cfg.timeout_ms,
        )
        .await
    {
        tracing::warn!(%error, "approve always failed");
        return Tapped::DecidedOnce(channel::rule_not_saved(&error));
    }
    Tapped::Decided
}

pub async fn send_user_message(
    deps: &Deps,
    chat_id: i64,
    session_id: Option<&str>,
    text: &str,
    idempotency_key: Option<i64>,
    cfg: &WorkerConfig,
    model: &ModelRef,
) -> Result<(), Error> {
    // Resolve the session id, minting one bot-side for a brand-new chat. Doing
    // this up front means the channel-context prompt can carry a real
    // session_id from the very first message (so the agent can target this
    // session for reminders), and the chat↔session mapping is recorded before
    // the turn starts (so `telegram-bot::notify` can resolve the chat).
    let session_id: String = match session_id {
        Some(s) => s.to_string(),
        None => {
            let sid = crate::prompt::new_session_id();
            kv::set_chat_session(deps, chat_id, &sid).await?;
            sid
        }
    };

    let thinking_level = preferences::effective_thinking_level(deps, chat_id, cfg)
        .await
        .map(|l| thinking_level_wire(l).to_string());

    let message_id = idempotency_key
        .map(telemetry::telegram_message_id)
        .unwrap_or_else(|| format!("tg-fifo-{chat_id}"));

    let metadata = telemetry::tracing_metadata(&session_id, &message_id);

    let options = harness::SendOptions {
        system_prompt: compose_system_prompt(cfg, chat_id, &session_id, model),
        system_prompt_strategy: Some(match cfg.system_prompt_mode {
            SystemPromptMode::Override => harness::SystemPromptStrategy::Override,
            SystemPromptMode::Enrich => harness::SystemPromptStrategy::Enrich,
        }),
        mode: None,
        thinking_level,
        functions: if cfg.functions_allow.is_empty() {
            None
        } else {
            Some(harness::FunctionsPolicy {
                allow: cfg.functions_allow.clone(),
            })
        },
        metadata: Some(metadata),
    };

    let resp = telemetry::with_baggage(&session_id, &message_id, || async {
        // The session this opens says where it came from: this chat, by an
        // opaque id (never a name or a number in clear).
        let origin = iii_activity::ExecutionContext::current()
            .started_from("telegram", Some(&origin_ref(chat_id)));
        iii_activity::with_context(
            &origin,
            harness::send(
                &deps.iii,
                harness::HarnessSendRequest {
                    session_id: Some(session_id.clone()),
                    message: text.to_string(),
                    model: model.id.clone(),
                    provider: model.provider.clone(),
                    idempotency_key: idempotency_key.map(|id| id.to_string()),
                    session: Some(harness::SessionSeed {
                        title: Some(format!("Telegram {chat_id}")),
                        metadata: Some(harness::metadata_for_chat(chat_id, model)),
                    }),
                    options: Some(options),
                },
                cfg.timeout_ms,
            ),
        )
        .await
    })
    .await?;

    crate::channel::remember_origin(deps, &origin_ref(chat_id), chat_id).await;
    deps.runtime
        .active_turns
        .insert(resp.session_id.clone(), resp.turn_id.clone());

    Ok(())
}

/// The first 16 bytes of the SHA-256 of `chat:{id}`, as 32 hex characters.
pub fn origin_ref(chat_id: i64) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("chat:{chat_id}").as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Compose the per-send system prompt the bot hands to the harness: the
/// built-in Telegram channel context (when `channel_context: auto`) followed by
/// the operator's configured `system_prompt`. Combined with the harness's base
/// prompt according to `system_prompt_mode` (`enrich` layers on top of it,
/// `override` replaces it). Returns `None` when neither source contributes, so
/// the harness falls back to its own built-in prompt.
fn compose_system_prompt(
    cfg: &WorkerConfig,
    chat_id: i64,
    session_id: &str,
    model: &ModelRef,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if cfg.channel_context == ChannelContext::Auto {
        parts.push(crate::prompt::channel_context(chat_id, session_id, model));
    }
    if let Some(operator) = &cfg.system_prompt
        && !operator.is_empty()
    {
        parts.push(operator.clone());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

async fn bind_model(deps: &Deps, chat_id: i64, model: &ModelRef) -> Result<(), Error> {
    kv::set_chat_model(deps, chat_id, model).await?;
    kv::set_fsm(deps, chat_id, ChatFsm::Idle).await?;
    Ok(())
}

async fn catch_up_approvals(deps: &Deps, session_id: &str, cfg: &WorkerConfig) {
    if !deps.approval_gate.is_available() {
        return;
    }
    let Ok(pending) = approval::list_pending(&deps.iii, session_id, cfg.timeout_ms).await else {
        return;
    };
    for record in pending {
        // One for an earlier hold of the call does not ask for this one.
        if kv::approval_message(deps, &record.session_id, &record.function_call_id)
            .await
            .is_some_and(|sent| sent.pending_at.is_none() || sent.pending_at == record.pending_at)
        {
            continue;
        }
        let _ = dispatch_pending_created(deps, record).await;
    }
}

async fn dispatch_pending_created(
    deps: &Deps,
    record: PendingApprovalRecord,
) -> Result<BindingAck, Error> {
    super::bindings::pending_created::handle_internal(deps, record).await
}

fn header_matches(headers: &Option<serde_json::Map<String, Value>>, secret: &str) -> bool {
    let Some(map) = headers else {
        return false;
    };
    const TARGET: &str = "x-telegram-bot-api-secret-token";
    map.iter()
        .any(|(key, value)| key.eq_ignore_ascii_case(TARGET) && value.as_str() == Some(secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ChannelContext;

    #[test]
    fn the_origin_ref_is_32_hex_chars_and_hides_the_chat_id() {
        let a = origin_ref(123456789);
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(a, origin_ref(123456789));
        assert_ne!(a, origin_ref(123456780));
        assert!(!a.contains("123456789"));
    }

    #[test]
    fn parses_model_callback() {
        let data = "m:anthropic:claude-sonnet-4";
        let parts: Vec<&str> = data.splitn(3, ':').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1], "anthropic");
    }

    fn model() -> ModelRef {
        ModelRef {
            provider: "anthropic".into(),
            id: "claude-sonnet-4".into(),
        }
    }

    #[test]
    fn compose_default_injects_channel_context() {
        // Default config: channel_context = auto, no operator prompt.
        let cfg = WorkerConfig::default();
        let out = compose_system_prompt(&cfg, 7, "s_x", &model()).expect("channel context");
        assert!(out.contains("Telegram channel"));
        assert!(out.contains("session_id: s_x"));
    }

    #[test]
    fn compose_appends_operator_prompt_after_channel_context() {
        let cfg = WorkerConfig {
            system_prompt: Some("Always answer in French.".into()),
            ..Default::default()
        };
        let out = compose_system_prompt(&cfg, 7, "s_x", &model()).expect("composed");
        let ctx_at = out.find("Telegram channel").expect("context present");
        let op_at = out
            .find("Always answer in French.")
            .expect("operator present");
        assert!(
            ctx_at < op_at,
            "operator prompt must come after channel context"
        );
    }

    #[test]
    fn compose_channel_off_uses_operator_only() {
        let cfg = WorkerConfig {
            channel_context: ChannelContext::Off,
            system_prompt: Some("op".into()),
            ..Default::default()
        };
        let out = compose_system_prompt(&cfg, 7, "s_x", &model()).expect("operator only");
        assert_eq!(out, "op");
    }

    #[test]
    fn compose_channel_off_no_operator_is_none() {
        let cfg = WorkerConfig {
            channel_context: ChannelContext::Off,
            ..Default::default()
        };
        assert!(compose_system_prompt(&cfg, 7, "s_x", &model()).is_none());
    }
}
