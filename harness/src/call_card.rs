//! The permission card of one held call that the harness itself holds: what it
//! shows, what the person may choose, and what their answer does to the call.
//! A side chat that consults a conversation ([`crate::side_chat::consult::judge`])
//! and a conversation with limits ([`crate::limits`]) ask with it.

use serde_json::{Map, Value, json};

use crate::ask::{AskAbout, AskClass, AskOption, AskQuestion, AskRequest, CardObjects};
use crate::ask_store::{Entry, WithdrawReason, WithdrawRequest};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::function_resolve::FunctionResolveRequest;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{CallState, TurnRecord};

const ALLOW_ONCE: &str = "Allow once";
const DENY: &str = "Deny";

/// The choice that allows more than this call.
pub struct Always {
    pub id: &'static str,
    pub label: &'static str,
    /// Where it holds, as the apps read it: `choices[].scope`, and `always`
    /// on the card itself.
    pub scope: &'static str,
    pub offered: &'static str,
    /// `{ text, plain }`: what is kept, and how it reads.
    pub rule: Value,
}

impl Always {
    /// As a card's `choices` have it.
    pub fn choice(&self) -> Value {
        json!({ "id": self.id, "label": self.label, "kind": "allow_always",
            "scope": self.scope, "rule": self.rule })
    }
}

/// A card about to be shown.
pub struct CallCard<'a> {
    pub record: &'a TurnRecord,
    pub call_id: &'a str,
    pub question_id: String,
    /// The permission object without its choices ([`of_function`]).
    pub card: Map<String, Value>,
    pub always: Option<Always>,
    /// Who asks, before the card's plain words: "The side chat asks".
    pub asker: &'static str,
    /// What "Deny" does.
    pub on_deny: &'static str,
    /// Who takes the answer: matched in [`crate::ask_store`].
    pub deliver_to: &'static str,
}

/// Whether `namespace` is the one a bare call of `function_id` runs in.
pub fn is_here(function_id: &str, namespace: &str) -> bool {
    namespace == crate::clients::engine::resolve_namespace(function_id, None)
}

/// A function as the person reads it: of another machine, with the machine.
pub fn function_name(function_id: &str, namespace: &str) -> String {
    if is_here(function_id, namespace) {
        function_id.to_string()
    } else {
        format!("{function_id} on {namespace}")
    }
}

/// The card of an iii function: its name and what it is given.
pub fn of_function(function_id: &str, namespace: &str, args: &Value) -> Map<String, Value> {
    let mut shown = args.clone();
    if let Some(map) = shown.as_object_mut() {
        map.remove("fs_scope");
    }
    let mut text = shown.to_string();
    let bytes = text.len();
    text.truncate(text.floor_char_boundary(6_000));
    let named = function_name(function_id, namespace);
    let mut card = json!({
        "v": 2,
        "kind": "function",
        "kind_label": "iii function",
        "tool": function_id,
        "plain": format!("Call {named}"),
        "details": { "input": text, "truncated": bytes > 6_000, "bytes_total": bytes },
        "risk": { "level": "normal", "marks": [] },
    });
    match card.take() {
        Value::Object(card) => card,
        _ => Map::new(),
    }
}

/// The id of a call's card, the same when a step runs again.
pub fn question_id(prefix: &str, record: &TurnRecord, call_id: &str) -> String {
    let turn = format!("{}_{}", record.session_id, record.turn_id);
    crate::ids::function_result_entry_id(&turn, call_id).replacen("e_", prefix, 1)
}

/// Show it. The caller holds the call.
pub async fn open(deps: &Deps, asked: CallCard<'_>) -> Result<(), HarnessError> {
    let CallCard {
        record,
        call_id,
        question_id,
        mut card,
        always,
        asker,
        on_deny,
        deliver_to,
    } = asked;
    let mut choices =
        vec![json!({ "id": "allow_once", "label": ALLOW_ONCE, "kind": "allow_once" })];
    let offered = always.as_ref().map_or("none", |always| always.offered);
    choices.extend(always.iter().map(Always::choice));
    choices.push(json!({ "id": "deny", "label": DENY, "kind": "deny" }));
    let plain = card
        .get("plain")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    card.insert("choices".into(), json!(choices));
    card.insert("always".into(), json!(offered));
    card.insert("request_id".into(), json!(call_id));
    card.insert("tool_use_id".into(), json!(call_id));
    card.insert("asked_ms".into(), json!(AgentMessage::now_ms()));
    let options = choices
        .iter()
        .map(|choice| AskOption {
            label: choice["label"].as_str().unwrap_or_default().into(),
            description: Some(match choice["kind"].as_str() {
                Some("allow_once") => "This time only".to_string(),
                Some("deny") => on_deny.to_string(),
                _ => choice["rule"]["plain"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            }),
            recommended: false,
        })
        .collect();
    let request = AskRequest {
        questions: vec![AskQuestion {
            header: "Permission".into(),
            question: format!("{asker}: {plain}"),
            multi_select: false,
            options,
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::Security,
            why: Some(plain),
            ..AskAbout::default()
        },
        expires_in_min: None,
        on_expiry: Default::default(),
    };
    let card = CardObjects {
        permission: Some(card),
        ..CardObjects::default()
    };
    card.validate().map_err(HarnessError::InvalidRequest)?;
    crate::ask_store::accept_card(
        deps,
        &record.session_id,
        &record.turn_id,
        &question_id,
        &request,
        &card,
        Some(deliver_to.into()),
    )
    .await
    .map(|_| ())
}

/// What the person chose on a card of [`open`].
pub struct Answer {
    call_id: String,
    /// `allow_once`, `allow_always`; anything else is a no.
    kind: String,
    /// What "always" keeps, when they chose it.
    pub always: Option<String>,
}

/// The answer of a card whose call still waits for it; None: nothing waits
/// for it any more.
pub async fn answer(deps: &Deps, entry: &Entry) -> Option<Answer> {
    let permission = entry.card.permission.as_ref()?;
    let call_id = permission
        .get("tool_use_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let chosen = entry
        .answers
        .as_ref()
        .and_then(|answers| answers.first())
        .and_then(|answer| answer.choice.clone());
    let choice = permission
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|choice| choice["label"].as_str() == chosen.as_deref());
    let kind = choice
        .and_then(|choice| choice["kind"].as_str())
        .unwrap_or("deny");
    let timeout = deps.cfg().await.session_timeout_ms;
    let waits = match crate::state::get_turn_unhydrated(&deps.iii, &entry.session_id, timeout).await
    {
        Ok(Some(turn)) => {
            turn.turn_id == entry.turn_id
                && !turn.status.is_terminal()
                && turn
                    .calls
                    .get(&call_id)
                    .is_some_and(|call| call.state == CallState::Pending)
        }
        Ok(None) => false,
        Err(error) => {
            tracing::warn!(session_id = %entry.session_id, %error, "could not read the turn a permission was given to");
            false
        }
    };
    waits.then(|| Answer {
        call_id,
        always: choice
            .filter(|_| kind == "allow_always")
            .and_then(|choice| choice["rule"]["text"].as_str())
            .map(str::to_string),
        kind: kind.to_string(),
    })
}

/// The held call runs, or ends with the person's no. The call itself is not
/// waited for (a command may take minutes). `holder`: whose card it was. An
/// answer can come a second time, after a failed write or a restart: a call that
/// another one holds by then is left to them.
pub fn settle(deps: &Deps, entry: &Entry, holder: &str, answer: Answer) {
    let mut resolve = FunctionResolveRequest {
        session_id: entry.session_id.clone(),
        turn_id: entry.turn_id.clone(),
        function_call_id: answer.call_id,
        action: Some("execute".into()),
        by_card: true,
        checked_holder: Some(holder.into()),
        ..FunctionResolveRequest::default()
    };
    if !matches!(answer.kind.as_str(), "allow_once" | "allow_always") {
        let message = "The person said no to this. Do not try it another way; go on without it, or \
                       say what you would need.";
        resolve.action = Some("deliver".into());
        resolve.content = Some(vec![ContentBlock::text(message)]);
        resolve.is_error = Some(true);
        resolve.details = Some(json!({ "error": "denied_by_person", "message": message }));
    }
    let deps = deps.clone();
    tokio::spawn(async move {
        let session_id = resolve.session_id.clone();
        if let Err(error) = crate::deferred::resolve(&deps, resolve).await {
            tracing::error!(session_id, %error, "a call the person decided on could not go on");
        }
    });
}

/// A turn ended: its open cards for `deliver_to` ask about nothing any more.
pub async fn withdraw(deps: &Deps, session_id: &str, turn_id: &str, deliver_to: &str) {
    let entries = match crate::ask_store::all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not list a conversation's open permission cards");
            return;
        }
    };
    for entry in entries.into_iter().filter(|entry| {
        entry.session_id == session_id
            && entry.turn_id == turn_id
            && entry.deliver_to.as_deref() == Some(deliver_to)
            && entry.is_open()
    }) {
        let request = WithdrawRequest {
            session_id: entry.session_id,
            question_id: entry.question_id,
            reason: Some(WithdrawReason::TurnStopped),
            detail: None,
        };
        if let Err(error) = crate::ask_store::withdraw(deps, request).await {
            tracing::warn!(session_id, %error, "could not withdraw a permission card");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_card_shows_what_it_is_given_and_no_harness_stamp() {
        let card = of_function(
            "database::query",
            "default",
            &json!({ "sql": "delete from orders", "fs_scope": { "root": "/w" } }),
        );
        let shown = card["details"]["input"].as_str().unwrap();
        assert!(shown.contains("delete from orders") && !shown.contains("fs_scope"));
        let card = of_function("shell::exec", "laptop", &json!({}));
        assert_eq!(card["plain"], "Call shell::exec on laptop");
    }
}
