//! The facade's reads and account writes, and the registrations. Which
//! functions agents see: the three reads (contract §2, D105); the rest is
//! `internal`, and `iii-permissions.yaml` denies it or asks the person.

use std::sync::Arc;

use iii_sdk::IIIClient;
use serde_json::{Map, Value, json};

use super::tmux::{self, CallError, FamilyFrame, Snapshot, TmuxAccount, UsageSnapshot};
use super::wire::{
    Account, AccountUsageRow, CONTRACT, DismissRequest, Empty, Family, FamilyUsage, ListRequest,
    ListResponse, RemoveRequest, RemoveResponse, RulesRequest, RulesResponse, SetDefaultRequest,
    SetDefaultResponse, SwitchState, UpdateRequest, UsageReadRequest, UsageReadResponse,
};
use super::{
    OWNER_MS, REFRESH_MS, SWITCH_MS, conversations, driven_family, listed, now_ms, owner_error,
    pins, runs, sign_in, unknown_account, unknown_harness,
};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{register as register_public, register_internal};

/// Whether a request that names `harness` (or every family) wants `family`.
fn wants(harness: Option<&str>, family: &str) -> bool {
    harness.is_none_or(|harness| harness == family)
}

fn named(harness: Option<&String>) -> Option<&str> {
    harness
        .map(|harness| harness.trim())
        .filter(|harness| !harness.is_empty())
}

async fn read_snapshot(deps: &Deps) -> Result<Snapshot, HarnessError> {
    let value = tmux::call(&deps.iii, tmux::LIST_ID, json!({}), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::LIST_ID, error))?;
    super::parse(tmux::LIST_ID, value)
}

/// tmux's reading of both agents. `refresh` reads now, within tmux's own
/// limits (once a minute per account, never inside a back-off).
async fn read_usage(deps: &Deps, refresh: bool) -> Result<Value, CallError> {
    let (payload, timeout) = if refresh {
        (json!({ "refresh": true }), REFRESH_MS)
    } else {
        (json!({}), OWNER_MS)
    };
    tmux::call(&deps.iii, tmux::USAGE_READ_ID, payload, timeout).await
}

// ── reads ──

pub(super) async fn list(deps: &Deps, request: ListRequest) -> Result<ListResponse, HarnessError> {
    let harness = named(request.harness.as_ref());
    if let Some(harness) = harness
        && harness != tmux::CLAUDE_CODE
        && harness != tmux::CODEX
    {
        return Err(unknown_harness(harness));
    }
    let claude = async {
        if wants(harness, tmux::CLAUDE_CODE) {
            Some(claude_code(deps).await)
        } else {
            None
        }
    };
    let codex = async {
        if wants(harness, tmux::CODEX) {
            codex(deps).await
        } else {
            None
        }
    };
    let (claude, codex) = tokio::join!(claude, codex);
    let harnesses: Vec<Family> = [claude, codex]
        .into_iter()
        .flatten()
        .map(|family| counted(deps, family))
        .collect();
    if let (Some(harness), true) = (harness, harnesses.is_empty()) {
        return Err(unknown_harness(harness));
    }
    Ok(ListResponse {
        contract: CONTRACT,
        harnesses,
    })
}

/// The family with its revision.
fn counted(deps: &Deps, mut family: Family) -> Family {
    let shown = serde_json::to_value(&family).unwrap_or(Value::Null);
    family.revision = deps.accounts_facade.feed().listed(&family.id, &shown);
    family
}

async fn claude_code(deps: &Deps) -> Family {
    let read = async {
        let value = tmux::call(&deps.iii, tmux::LIST_ID, json!({}), OWNER_MS).await?;
        Ok(super::parse::<Snapshot>(tmux::LIST_ID, value))
    };
    let (read, runs) = tokio::join!(read, runs(deps, tmux::CLAUDE_CODE));
    let frame = FamilyFrame {
        runs,
        revision: 0,
        windows: listed(&*deps.functions().await, tmux::PANE_ACCOUNT_ID),
    };
    let failed = |error: HarnessError| {
        let text = error.to_string();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        tmux::claude_failing(
            &frame,
            body["code"].as_str().unwrap_or("failed"),
            body["message"].as_str().unwrap_or(&text),
        )
    };
    match read {
        Err(CallError::Absent) => tmux::claude_without_tmux(&frame),
        Err(error) => failed(owner_error(tmux::LIST_ID, error)),
        Ok(Err(error)) => failed(error),
        Ok(Ok(snapshot)) => {
            sign_in::follow_tmux(deps, &snapshot);
            let conversations = conversations::counts();
            let mut family = tmux::claude_family(
                &snapshot,
                &frame,
                |account| conversations.get(account).copied().unwrap_or(0),
                now_ms(),
            );
            family.sign_ins = deps.accounts_facade.book().summaries(&snapshot);
            family
        }
    }
}

/// Codex's usage as tmux reads it; no family while tmux has none (§6.2).
async fn codex(deps: &Deps) -> Option<Family> {
    let value = read_usage(deps, false).await.ok()?;
    let usage: UsageSnapshot = super::parse(tmux::USAGE_READ_ID, value).ok()?;
    let frame = FamilyFrame {
        runs: runs(deps, tmux::CODEX).await,
        revision: 0,
        windows: false,
    };
    Some(tmux::codex_family(&usage.codex?, &frame, now_ms()))
}

pub(super) async fn usage_read(
    deps: &Deps,
    request: UsageReadRequest,
) -> Result<UsageReadResponse, HarnessError> {
    let harness = named(request.harness.as_ref());
    if let Some(harness) = harness
        && harness != tmux::CLAUDE_CODE
        && harness != tmux::CODEX
    {
        return Err(unknown_harness(harness));
    }
    let value = match read_usage(deps, request.refresh == Some(true)).await {
        // No tmux: no family has a reading. One asked for by name can't
        // answer.
        Err(CallError::Absent) if harness.is_none() => {
            return Ok(UsageReadResponse {
                harnesses: Vec::new(),
            });
        }
        read => read.map_err(|error| owner_error(tmux::USAGE_READ_ID, error))?,
    };
    let usage: UsageSnapshot = super::parse(tmux::USAGE_READ_ID, value)?;
    let mut harnesses = Vec::new();
    if wants(harness, tmux::CLAUDE_CODE)
        && let Some(claude) = &usage.claude
    {
        harnesses.push(FamilyUsage {
            id: tmux::CLAUDE_CODE.into(),
            accounts: claude
                .accounts
                .iter()
                .map(|account| AccountUsageRow {
                    id: account.id.clone(),
                    usage: account.usage.as_ref().map(tmux::claude_usage),
                })
                .collect(),
        });
    }
    if wants(harness, tmux::CODEX)
        && let Some(codex) = &usage.codex
    {
        harnesses.push(FamilyUsage {
            id: tmux::CODEX.into(),
            accounts: vec![AccountUsageRow {
                id: tmux::BUILTIN.into(),
                usage: Some(tmux::codex_usage(codex)),
            }],
        });
    }
    if let Some(account) = named(request.account.as_ref()) {
        for family in &mut harnesses {
            family.accounts.retain(|row| row.id == account);
        }
        harnesses.retain(|family| !family.accounts.is_empty());
        if harnesses.is_empty() {
            return Err(unknown_account(account));
        }
    }
    Ok(UsageReadResponse { harnesses })
}

// ── writes ──

/// Make an account the default. Asking for the one that is answers
/// `unchanged`; while a switch waits, tmux is still asked, and calls that
/// switch off.
pub(super) async fn set_default(
    deps: &Deps,
    request: SetDefaultRequest,
) -> Result<SetDefaultResponse, HarnessError> {
    driven_family(&request.harness, "change the default account")?;
    let account = request.account.trim();
    let before = read_snapshot(deps).await?;
    if before.account(account).is_none() {
        return Err(unknown_account(account));
    }
    if before.global == account && before.pending_global.is_none() {
        return Ok(SetDefaultResponse {
            state: SwitchState::Unchanged,
            default: before.global,
            following: 0,
            restarted: Vec::new(),
            after_turn: Vec::new(),
            waiting_for: Vec::new(),
            waiting_for_sessions: Vec::new(),
            sessions_error: None,
        });
    }
    let payload = json!({ "account": account });
    let answer = tmux::call(&deps.iii, tmux::GLOBAL_ID, payload, SWITCH_MS)
        .await
        .map_err(|error| owner_error(tmux::GLOBAL_ID, error))?;
    let default = answer["global"].as_str().unwrap_or_default().to_string();
    let state = match answer["state"].as_str() {
        Some("waiting") => SwitchState::Waiting,
        _ if default == before.global => SwitchState::Unchanged,
        _ => SwitchState::Switched,
    };
    let ids = |field: &str| -> Vec<String> {
        serde_json::from_value(answer[field].clone()).unwrap_or_default()
    };
    Ok(SetDefaultResponse {
        state,
        default,
        following: answer["following"].as_u64().unwrap_or(0) as u32,
        restarted: ids("restarted"),
        after_turn: ids("after_turn"),
        waiting_for: ids("waiting_for"),
        waiting_for_sessions: answer["waiting_for_sessions"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        sessions_error: answer["sessions_error"].as_str().map(str::to_string),
    })
}

pub(super) async fn update(deps: &Deps, request: UpdateRequest) -> Result<Account, HarnessError> {
    driven_family(&request.harness, "change an account")?;
    let account = request.account.trim();
    if read_snapshot(deps).await?.account(account).is_none() {
        return Err(unknown_account(account));
    }
    let mut payload = Map::new();
    payload.insert("account".into(), json!(account));
    if let Some(name) = request.name {
        payload.insert("name".into(), json!(name));
    }
    if let Some(color) = request.color {
        payload.insert("color".into(), json!(color));
    }
    if let Some(shared) = request.shared {
        payload.insert("shared".into(), json!(shared));
    }
    let answer = tmux::call(&deps.iii, tmux::UPDATE_ID, Value::Object(payload), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::UPDATE_ID, error))?;
    let updated: TmuxAccount = super::parse(tmux::UPDATE_ID, answer["account"].clone())?;
    let conversations = conversations::counts();
    Ok(tmux::account(
        &updated,
        conversations.get(&updated.id).copied().unwrap_or(0),
        now_ms(),
    ))
}

pub(super) async fn remove(
    deps: &Deps,
    request: RemoveRequest,
) -> Result<RemoveResponse, HarnessError> {
    driven_family(&request.harness, "remove an account")?;
    let account = request.account.trim();
    if read_snapshot(deps).await?.account(account).is_none() {
        return Ok(RemoveResponse { removed: false });
    }
    let payload = json!({
        "account": account,
        "delete_files": request.delete_files.unwrap_or(false),
    });
    tmux::call(&deps.iii, tmux::REMOVE_ID, payload, SWITCH_MS)
        .await
        .map_err(|error| owner_error(tmux::REMOVE_ID, error))?;
    Ok(RemoveResponse { removed: true })
}

pub(super) async fn rules(
    deps: &Deps,
    request: RulesRequest,
) -> Result<RulesResponse, HarnessError> {
    driven_family(&request.harness, "have rules")?;
    let fields = [
        ("mode", json!(request.mode)),
        ("at", json!(request.at)),
        ("five_hour", json!(request.five_hour)),
        ("back_after_reset", json!(request.back_after_reset)),
        ("order", json!(request.order)),
    ];
    let payload: Map<String, Value> = fields
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(field, value)| (field.to_string(), value))
        .collect();
    let answer = tmux::call(&deps.iii, tmux::RULES_ID, Value::Object(payload), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::RULES_ID, error))?;
    Ok(RulesResponse(answer["rules"].clone()))
}

pub(super) async fn dismiss(deps: &Deps, request: DismissRequest) -> Result<Empty, HarnessError> {
    driven_family(&request.harness, "suggest an account")?;
    let payload = json!({ "suggestion": request.suggestion });
    tmux::call(&deps.iii, tmux::DISMISS_ID, payload, OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::DISMISS_ID, error))?;
    Ok(Empty {})
}

// ── registration ──

pub(super) fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    // Agents': reads with no link, code or key.
    register_public(
        iii,
        deps,
        super::LIST_ID,
        super::LIST_DESC,
        |d, r| async move { list(&d, r).await },
    );
    register_public(
        iii,
        deps,
        super::USAGE_READ_ID,
        super::USAGE_READ_DESC,
        |d, r| async move { usage_read(&d, r).await },
    );
    register_public(
        iii,
        deps,
        super::PINS_ID,
        super::PINS_DESC,
        |d, r| async move { pins::pins(&d, r).await },
    );
    // The person's: denied to agents.
    register_internal(
        iii,
        deps,
        super::SIGN_IN_START_ID,
        super::SIGN_IN_START_DESC,
        |d, r| async move { sign_in::start(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::SIGN_IN_STATUS_ID,
        super::SIGN_IN_STATUS_DESC,
        |d, r| async move { sign_in::status(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::SIGN_IN_INPUT_ID,
        super::SIGN_IN_INPUT_DESC,
        |d, r| async move { sign_in::input(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::SIGN_IN_CANCEL_ID,
        super::SIGN_IN_CANCEL_DESC,
        |d, r| async move { sign_in::cancel(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::SET_DEFAULT_ID,
        super::SET_DEFAULT_DESC,
        |d, r| async move { set_default(&d, r).await },
    );
    // Asked of the person when an agent calls them.
    register_internal(
        iii,
        deps,
        super::PIN_ID,
        super::PIN_DESC,
        |d, r| async move { pins::pin(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::UPDATE_ID,
        super::UPDATE_DESC,
        |d, r| async move { update(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::REMOVE_ID,
        super::REMOVE_DESC,
        |d, r| async move { remove(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::RULES_ID,
        super::RULES_DESC,
        |d, r| async move { rules(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::DISMISS_ID,
        super::DISMISS_DESC,
        |d, r| async move { dismiss(&d, r).await },
    );
    // Workers' only.
    register_internal(
        iii,
        deps,
        super::RESOLVE_ID,
        super::RESOLVE_DESC,
        |d, r| async move { pins::resolve(&d, r).await },
    );
    register_internal(
        iii,
        deps,
        super::ON_TMUX_CHANGED_ID,
        super::ON_TMUX_CHANGED_DESC,
        |d, r| async move { super::feed::on_tmux_changed(&d, r).await },
    );
}
