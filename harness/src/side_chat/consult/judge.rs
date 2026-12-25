//! What a side chat may do: what the conversation it consults may do at that
//! moment, asked of the harness that runs the conversation
//! (`claude-code::permissions::check`), once for every call.
//!
//! A call the conversation would run runs; one it would refuse is refused;
//! for one it would ask about, the person gets a permission card in the side
//! chat and the call is held. What the harness has no name for, and anything
//! it does not answer, is a card. approval-gate, where an engine runs it,
//! still judges the call after this: the stricter of the two wins.

use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::ConsultRecord;
use crate::ask::{AskAbout, AskClass, AskOption, AskQuestion, AskRequest, CardObjects};
use crate::ask_store::{Entry, WithdrawReason, WithdrawRequest};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::function_resolve::FunctionResolveRequest;
use crate::hooks::runner::PreCallOutcome;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{CallState, TurnRecord};

/// Who holds a call that waits for the person's card.
pub const HOLDER: &str = "harness::side-chat::judge";
/// `deliver_to` of its cards: the answer comes back here, to no worker.
pub const DELIVER_TO: &str = "harness::side-chat";
/// `<harness>::permissions::check`.
const CHECK_SUFFIX: &str = "::permissions::check";
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

const ALLOW_ONCE: &str = "Allow once";
const ALLOW_HERE: &str = "Always allow in this side chat";
const DENY: &str = "Deny";

/// Functions of iii that only tell what iii has: no conversation's rules
/// speak of them, and they read nothing of the person's.
const TELLS_OF_III: [&str; 4] = [
    "engine::functions::list",
    "engine::functions::info",
    "engine::workers::list",
    "engine::workers::info",
];

/// Workers whose functions a yes to the name would open too wide: what a call
/// does is in what it is given (a command, code, a page, other functions).
/// The person is asked for each of these, unless the conversation's harness
/// offers a rule of its own.
const DOES_WHAT_IT_IS_GIVEN: [&str; 21] = [
    "acp",
    "bridge",
    "browser",
    "claude-code",
    "code-runner",
    "coder",
    "codex",
    "compose",
    "computer",
    "cron",
    "engine",
    "fp",
    "harness",
    "http",
    "iii",
    "queue",
    "sandbox",
    "shell",
    "tmux",
    "web",
    "workflow",
];

/// Whether "always" may mean every call of `function_id`.
fn allowed_by_name(function_id: &str) -> bool {
    let worker = function_id.split("::").next().unwrap_or_default();
    !DOES_WHAT_IT_IS_GIVEN.contains(&worker)
}

/// One call, in the words of the conversation's harness.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub tool: &'static str,
    pub input: Value,
}

/// What the call would be in Claude Code, a call for each path it touches.
/// `None`: it has no equivalent there, or it has something this does not
/// know (a sandbox, a new argument), so the person is asked.
pub fn translate(function_id: &str, args: &Value, root: Option<&str>) -> Option<Vec<ToolCall>> {
    let object = args.as_object()?;
    // A path elsewhere (a sandbox, another machine) is not the folder's.
    if object
        .get("target")
        .is_some_and(|t| !t.is_null() && t["kind"] != "host" && t != "host")
    {
        return None;
    }
    let known = |keys: &[&str]| {
        object.iter().all(|(key, value)| {
            value.is_null() || key == "fs_scope" || key == "target" || keys.contains(&key.as_str())
        })
    };
    let at = |path: &str| -> String {
        match root {
            Some(root) if !path.starts_with('/') => {
                let path = path.trim_start_matches("./");
                if path.is_empty() || path == "." {
                    root.to_string()
                } else {
                    format!("{}/{path}", root.trim_end_matches('/'))
                }
            }
            _ => path.to_string(),
        }
    };
    let on = |tool: &'static str, paths: Vec<String>| -> Option<Vec<ToolCall>> {
        (!paths.is_empty()).then(|| {
            paths
                .into_iter()
                .map(|path| ToolCall {
                    tool,
                    input: json!({ "file_path": at(&path) }),
                })
                .collect()
        })
    };
    let one = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_string);
    // The paths of a list, each a string or an object that has `keys`; one
    // without a path makes the whole unreadable.
    let many = |list: &str, keys: &[&str]| -> Option<Vec<String>> {
        let mut out = Vec::new();
        for item in object.get(list)?.as_array()? {
            match item {
                Value::String(path) => out.push(path.clone()),
                item => {
                    for key in keys {
                        out.push(item.get(*key)?.as_str()?.to_string());
                    }
                }
            }
        }
        Some(out)
    };
    let shell = |command: String| {
        let mut input = json!({ "command": command });
        if let Some(cwd) = one("cwd") {
            input["cwd"] = json!(at(&cwd));
        }
        if function_id == "shell::exec_bg" {
            input["run_in_background"] = json!(true);
        }
        Some(vec![ToolCall {
            tool: "Bash",
            input,
        }])
    };
    match function_id {
        "shell::exec" | "shell::exec_bg" => {
            if !known(&["command", "args", "cwd", "timeout_ms", "job_id"]) {
                return None;
            }
            let command = one("command")?;
            match object.get("args").filter(|args| !args.is_null()) {
                None => shell(command),
                Some(args) => {
                    let mut line = vec![quoted(&command)];
                    for arg in args.as_array()? {
                        line.push(quoted(arg.as_str()?));
                    }
                    shell(line.join(" "))
                }
            }
        }
        "shell::fs::read" | "shell::fs::ls" | "shell::fs::stat" | "shell::fs::grep"
        | "coder::list-folder" | "coder::tree" | "coder::search" => {
            on("Read", vec![one("path").unwrap_or_default()])
        }
        "coder::read-file" => match object.get("paths").filter(|paths| !paths.is_null()) {
            Some(_) => {
                let mut paths = many("paths", &["path"])?;
                paths.extend(one("path"));
                on("Read", paths)
            }
            None => on("Read", vec![one("path")?]),
        },
        "coder::info" => on("Read", vec![String::new()]),
        "coder::create-file" | "coder::update-file" => on("Edit", many("files", &["path"])?),
        "coder::move" => on("Edit", many("files", &["from", "to"])?),
        "shell::fs::write" => match object.get("files").filter(|files| !files.is_null()) {
            Some(_) => {
                let mut paths = many("files", &["path"])?;
                paths.extend(one("path"));
                on("Edit", paths)
            }
            None => on("Edit", vec![one("path")?]),
        },
        "shell::fs::mkdir" | "shell::fs::chmod" => on("Edit", vec![one("path")?]),
        "shell::fs::mv" => on("Edit", vec![one("src")?, one("dst")?]),
        "shell::fs::sed" => {
            let mut paths = many("files", &["path"]).unwrap_or_default();
            paths.extend(one("path"));
            on("Edit", paths)
        }
        // A removal is a command there: its modes treat one apart.
        "coder::delete-file" => {
            let paths = many("paths", &["path"])?;
            (!paths.is_empty()).then_some(())?;
            shell(removal(paths.iter().map(|path| at(path))))
        }
        "shell::fs::rm" => shell(removal([at(&one("path")?)].into_iter())),
        "web::fetch" => Some(vec![ToolCall {
            tool: "WebFetch",
            input: json!({ "url": one("url")? }),
        }]),
        _ => None,
    }
}

fn removal(paths: impl Iterator<Item = String>) -> String {
    let paths: Vec<String> = paths.map(|path| quoted(&path)).collect();
    format!("rm -r {}", paths.join(" "))
}

/// `word` as a shell takes it for one word.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:=@%+,".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Allow,
    Deny,
    Ask,
}

/// The answer of `<harness>::permissions::check`.
#[derive(Debug, Clone, Deserialize)]
struct Checked {
    decision: Decision,
    #[serde(default)]
    reason: Option<String>,
    /// It only reads.
    #[serde(default)]
    reads: bool,
    /// The rule that would allow it from now on.
    #[serde(default)]
    rule: Option<String>,
    /// For `ask`: the permission card, as the harness draws its own.
    #[serde(default)]
    card: Option<Map<String, Value>>,
}

/// What becomes of a call.
#[derive(Debug, Clone, PartialEq)]
enum Verdict {
    /// It runs; `reads`: it changes nothing.
    Run {
        reads: bool,
    },
    Refuse(String),
    /// The person is asked, with the harness's card or, when it has none,
    /// one of the call itself.
    Card(Option<Map<String, Value>>),
}

async fn check(deps: &Deps, consult: &ConsultRecord, call: &ToolCall) -> Result<Checked, String> {
    let function_id = format!("{}{CHECK_SUFFIX}", consult.harness);
    let request = CallRequest {
        function_id: function_id.clone(),
        payload: json!({
            "session_id": consult.conversation_id,
            "tool": call.tool,
            "input": call.input,
            "allow": consult.allowed,
        }),
        action: None,
        timeout_ms: Some(CHECK_TIMEOUT.as_millis() as u64),
    };
    let answer = tokio::time::timeout(CHECK_TIMEOUT, deps.iii.call(request))
        .await
        .map_err(|_| format!("{function_id} timed out"))?
        .map_err(|error| format!("{function_id}: {error}"))?;
    serde_json::from_value(answer).map_err(|error| format!("{function_id}: {error}"))
}

async fn verdict(
    deps: &Deps,
    consult: &ConsultRecord,
    function_id: &str,
    here: bool,
    args: &Value,
    root: Option<&str>,
) -> Verdict {
    if here && TELLS_OF_III.contains(&function_id) {
        return Verdict::Run { reads: true };
    }
    // Another machine's files and commands are not the conversation's.
    let calls = here.then(|| translate(function_id, args, root)).flatten();
    let Some(calls) = calls else {
        let named = function_name(function_id, here);
        return if allowed_by_name(function_id) && consult.allowed_functions.contains(&named) {
            Verdict::Run { reads: false }
        } else {
            Verdict::Card(None)
        };
    };
    let mut reads = true;
    let mut asks = None;
    for call in &calls {
        match check(deps, consult, call).await {
            Ok(checked) => match checked.decision {
                Decision::Allow => reads &= checked.reads,
                Decision::Deny => {
                    return Verdict::Refuse(checked.reason.unwrap_or_else(|| {
                        format!("{} does not allow this in the conversation.", consult.name)
                    }));
                }
                Decision::Ask if asks.is_none() => {
                    let mut card = checked.card.unwrap_or_default();
                    // A rule covers one call; with several it would say less
                    // than what it allows.
                    match checked.rule.filter(|_| calls.len() == 1) {
                        Some(rule) => card.insert("side_chat_rule".into(), json!(rule)),
                        None => card.remove("side_chat_rule"),
                    };
                    asks = Some(card);
                }
                Decision::Ask => {}
            },
            Err(error) => {
                tracing::warn!(session_id = %consult.session_id, %error, "the conversation's harness did not say whether a side chat's call may run; the person is asked");
                asks.get_or_insert_with(Map::new);
            }
        }
    }
    match asks {
        Some(card) => Verdict::Card(Some(card).filter(|card| card.contains_key("plain"))),
        None => Verdict::Run { reads },
    }
}

/// A function as `allowed_functions` keeps it.
fn function_name(function_id: &str, here: bool) -> String {
    if here {
        function_id.to_string()
    } else {
        format!("elsewhere/{function_id}")
    }
}

/// The hooks a released call resumes after: the holder's place in the chain,
/// or all of them when it was held here, before the chain.
pub fn resumes_after(held_by: &str) -> Option<&str> {
    (held_by != HOLDER).then_some(held_by)
}

/// [`crate::hooks::HookRegistry::run_pre_call`], with this judgement before
/// it in a side chat that consults a conversation. `may_hold` is false where
/// nothing could be shown to the person: the call is then refused.
#[allow(clippy::too_many_arguments)]
pub async fn pre_call(
    deps: &Deps,
    record: &TurnRecord,
    step: u64,
    call_id: &str,
    function_id: &str,
    namespace: &str,
    arguments: &Value,
    description: Option<&str>,
    may_hold: bool,
) -> PreCallOutcome {
    let consult = match super::record(deps, &record.session_id).await {
        Ok(consult) => consult,
        Err(error) => return PreCallOutcome::Deny(format!("this session cannot be read: {error}")),
    };
    if let Some(consult) = consult {
        let implicit = crate::clients::engine::resolve_namespace(function_id, None);
        let here = namespace == implicit;
        let root = record.options.filesystem_root();
        let verdict = verdict(deps, &consult, function_id, here, arguments, root).await;
        if let Verdict::Refuse(reason) = verdict {
            return PreCallOutcome::Deny(reason);
        }
        if verdict != (Verdict::Run { reads: true })
            && let Err(reason) = super::talk::settled(deps, record).await
        {
            return PreCallOutcome::Deny(reason);
        }
        if let Verdict::Card(card) = verdict {
            if !may_hold {
                return PreCallOutcome::Deny(
                    "The person would have to allow this, and cannot be asked from here.".into(),
                );
            }
            let card = card.unwrap_or_else(|| plain_card(function_id, namespace, here, arguments));
            return match open_card(deps, record, &consult, call_id, function_id, here, card).await {
                Ok(()) => PreCallOutcome::Hold {
                    held_by: HOLDER.into(),
                    arguments: arguments.clone(),
                    annotations: Map::new(),
                },
                Err(error) => PreCallOutcome::Deny(format!(
                    "The person would have to allow this, and could not be asked: {error}"
                )),
            };
        }
    }
    deps.hooks
        .run_pre_call(
            record,
            step,
            call_id,
            function_id,
            namespace,
            arguments,
            description,
            None,
        )
        .await
}

/// The card of a call the conversation's harness has no name for: the
/// function and what it is given.
fn plain_card(function_id: &str, namespace: &str, here: bool, args: &Value) -> Map<String, Value> {
    let mut shown = args.clone();
    if let Some(map) = shown.as_object_mut() {
        map.remove("fs_scope");
    }
    let mut text = shown.to_string();
    let bytes = text.len();
    text.truncate(text.floor_char_boundary(6_000));
    let place = if here {
        String::new()
    } else {
        format!(" on {namespace}")
    };
    let mut card = json!({
        "v": 2,
        "kind": "function",
        "kind_label": "iii function",
        "tool": function_id,
        "plain": format!("Call {function_id}{place}"),
        "details": { "input": text, "truncated": bytes > 6_000, "bytes_total": bytes },
        "risk": { "level": "normal", "marks": [] },
    });
    match card.take() {
        Value::Object(card) => card,
        _ => Map::new(),
    }
}

async fn open_card(
    deps: &Deps,
    record: &TurnRecord,
    consult: &ConsultRecord,
    call_id: &str,
    function_id: &str,
    here: bool,
    mut card: Map<String, Value>,
) -> Result<(), HarnessError> {
    let rule = card
        .get("side_chat_rule")
        .and_then(Value::as_str)
        .map(str::to_string);
    // What the harness's own card offers (a rule in the conversation, a
    // saved one) would change the conversation: this one stays in here.
    let mut choices =
        vec![json!({ "id": "allow_once", "label": ALLOW_ONCE, "kind": "allow_once" })];
    let translated = card.get("kind") != Some(&json!("function"));
    let high = card.get("risk").and_then(|risk| risk.get("level")) == Some(&json!("high"));
    let always = match (&rule, translated) {
        _ if high => None,
        (Some(rule), true) => Some(json!({ "text": rule, "plain": rule })),
        (None, false) if allowed_by_name(function_id) => {
            let named = function_name(function_id, here);
            Some(json!({ "text": named, "plain": format!("every call of {function_id}") }))
        }
        _ => None,
    };
    if let Some(rule) = &always {
        choices.push(json!({ "id": "always_side_chat", "label": ALLOW_HERE,
            "kind": "allow_always", "scope": "side_chat", "rule": rule }));
    }
    choices.push(json!({ "id": "deny", "label": DENY, "kind": "deny" }));
    let plain = card
        .get("plain")
        .and_then(Value::as_str)
        .unwrap_or(function_id)
        .to_string();
    let offered = if always.is_some() {
        "side_chat_only"
    } else {
        "none"
    };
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
                Some("deny") => "The side chat goes on without it".to_string(),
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
            question: format!("The side chat asks: {plain}"),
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
        &question_id(&consult.session_id, &record.turn_id, call_id),
        &request,
        &card,
        Some(DELIVER_TO.into()),
    )
    .await
    .map(|_| ())
}

fn question_id(session_id: &str, turn_id: &str, call_id: &str) -> String {
    crate::ids::function_result_entry_id(&format!("{session_id}_{turn_id}"), call_id)
        .replacen("e_", "sc_", 1)
}

/// The person answered a card of [`open_card`]: the held call runs, or ends
/// with their no. `false`: nothing waits for it any more. The call itself is
/// not waited for (a command may take minutes).
pub(crate) async fn answered(deps: &Deps, entry: &Entry) -> bool {
    let Some(permission) = &entry.card.permission else {
        return false;
    };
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
    if !waits {
        return false;
    }
    if kind == "allow_always"
        && let Some(rule) = choice.and_then(|choice| choice["rule"]["text"].as_str())
        && let Err(error) = allow_here(deps, &entry.session_id, permission, rule).await
    {
        // It still runs this once: the person said yes to it.
        tracing::warn!(session_id = %entry.session_id, %error, "could not keep what the side chat may do");
    }
    let mut resolve = FunctionResolveRequest {
        session_id: entry.session_id.clone(),
        turn_id: entry.turn_id.clone(),
        function_call_id: call_id,
        action: Some("execute".into()),
        ..FunctionResolveRequest::default()
    };
    if !matches!(kind, "allow_once" | "allow_always") {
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
    true
}

async fn allow_here(
    deps: &Deps,
    session_id: &str,
    permission: &Map<String, Value>,
    rule: &str,
) -> Result<(), HarnessError> {
    let Some(mut consult) = super::record(deps, session_id).await? else {
        return Ok(());
    };
    let list = if permission.get("kind") == Some(&json!("function")) {
        &mut consult.allowed_functions
    } else {
        &mut consult.allowed
    };
    if !list.iter().any(|kept| kept == rule) {
        list.push(rule.to_string());
        super::save(deps, &consult).await?;
    }
    Ok(())
}

/// A turn of a side chat ended: its open cards ask about nothing any more.
pub(crate) async fn withdraw_cards(deps: &Deps, session_id: &str, turn_id: &str) {
    match super::record(deps, session_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not tell whether a side chat has open cards");
            return;
        }
    }
    let entries = match crate::ask_store::all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not list a side chat's open cards");
            return;
        }
    };
    for entry in entries.into_iter().filter(|entry| {
        entry.session_id == session_id
            && entry.turn_id == turn_id
            && entry.deliver_to.as_deref() == Some(DELIVER_TO)
            && entry.is_open()
    }) {
        let request = WithdrawRequest {
            session_id: entry.session_id,
            question_id: entry.question_id,
            reason: Some(WithdrawReason::TurnStopped),
            detail: None,
        };
        if let Err(error) = crate::ask_store::withdraw(deps, request).await {
            tracing::warn!(session_id, %error, "could not withdraw a side chat's card");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls(function_id: &str, args: Value) -> Option<Vec<(&'static str, Value)>> {
        Some(
            translate(function_id, &args, Some("/w/shop"))?
                .into_iter()
                .map(|call| (call.tool, call.input))
                .collect(),
        )
    }

    #[test]
    fn a_command_keeps_its_words_and_says_where_it_runs() {
        assert_eq!(
            calls(
                "shell::exec",
                json!({ "command": "npm", "args": ["test", "it's; rm -rf /"], "cwd": "web" })
            ),
            Some(vec![(
                "Bash",
                json!({ "command": r"npm test 'it'\''s; rm -rf /'", "cwd": "/w/shop/web" })
            )])
        );
        assert_eq!(
            calls("shell::exec", json!({ "command": "npm test; rm x" })),
            Some(vec![("Bash", json!({ "command": "npm test; rm x" }))])
        );
    }

    #[test]
    fn what_it_does_not_know_is_asked() {
        for (function, args) in [
            (
                "shell::exec",
                json!({ "command": "ls", "env": { "A": "b" } }),
            ),
            (
                "shell::exec",
                json!({ "command": "ls", "stdin": "rm -rf /" }),
            ),
            (
                "shell::exec",
                json!({ "command": "ls", "target": { "kind": "sandbox", "sandbox_id": "s" } }),
            ),
            (
                "shell::fs::read",
                json!({ "path": "a", "target": { "kind": "sandbox" } }),
            ),
            ("shell::kill", json!({ "job_id": "j" })),
            ("database::query", json!({ "sql": "select 1" })),
            ("fp::pipe", json!({ "steps": [] })),
            ("coder::create-file", json!({ "files": [] })),
            (
                "coder::create-file",
                json!({ "files": [{ "content": "no path" }] }),
            ),
            ("coder::read-file", json!({})),
        ] {
            assert_eq!(calls(function, args.clone()), None, "{function} {args}");
        }
        let host = json!({ "command": "ls", "target": { "kind": "host" }, "stdin": null });
        assert!(calls("shell::exec", host).is_some());
    }

    #[test]
    fn every_path_a_call_touches_is_judged() {
        let file = |tool, path: &str| (tool, json!({ "file_path": path }));
        assert_eq!(
            calls(
                "coder::read-file",
                json!({ "paths": ["src/a.ts", { "path": "/etc/passwd" }] })
            ),
            Some(vec![
                file("Read", "/w/shop/src/a.ts"),
                file("Read", "/etc/passwd")
            ])
        );
        assert_eq!(
            calls(
                "coder::move",
                json!({ "files": [{ "from": "a", "to": "../b" }] })
            ),
            Some(vec![
                file("Edit", "/w/shop/a"),
                file("Edit", "/w/shop/../b")
            ])
        );
        assert_eq!(
            calls("shell::fs::mv", json!({ "src": "a", "dst": "/b" })),
            Some(vec![file("Edit", "/w/shop/a"), file("Edit", "/b")])
        );
        assert_eq!(
            calls("coder::tree", json!({})),
            Some(vec![file("Read", "/w/shop")])
        );
        assert_eq!(
            calls(
                "coder::delete-file",
                json!({ "paths": ["a b", "/c"], "recursive": true })
            ),
            Some(vec![(
                "Bash",
                json!({ "command": "rm -r '/w/shop/a b' /c" })
            )])
        );
    }

    #[test]
    fn a_call_held_here_runs_the_whole_chain_when_it_is_released() {
        assert_eq!(resumes_after(HOLDER), None);
        assert_eq!(resumes_after("approval::gate"), Some("approval::gate"));
    }

    #[test]
    fn a_function_card_shows_what_it_is_given_and_no_harness_stamp() {
        let card = plain_card(
            "database::query",
            "default",
            true,
            &json!({ "sql": "delete from orders", "fs_scope": { "root": "/w" } }),
        );
        let shown = card["details"]["input"].as_str().unwrap();
        assert!(shown.contains("delete from orders") && !shown.contains("fs_scope"));
        let card = plain_card("shell::exec", "laptop", false, &json!({}));
        assert_eq!(card["plain"], "Call shell::exec on laptop");
    }
}
