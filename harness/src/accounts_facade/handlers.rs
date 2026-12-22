//! The facade's reads and account writes, and the registrations. Which
//! functions agents see: the three reads (contract §2, D105); the rest is
//! `internal`, and an agent's call waits for the person (`resolve`, tmux's,
//! is denied: `iii-permissions.yaml`).

use std::sync::Arc;
use std::time::Instant;

use iii_sdk::IIIClient;
use serde_json::{Map, Value, json};

use super::calls::{self, CallError};
use super::conversations::{Reserved, Taken};
use super::tmux::{self, CodexUsage, FamilyFrame, Snapshot, TmuxAccount, UsageSnapshot};
use super::wire::{
    Account, AccountUsageRow, CONTRACT, DismissRequest, Empty, Family, FamilyUsage, ListRequest,
    ListResponse, PinKind, RemoveRequest, RemoveResponse, RulesRequest, RulesResponse,
    SetDefaultRequest, SetDefaultResponse, SwitchState, UpdateRequest, UsageReadRequest,
    UsageReadResponse,
};
use super::{
    OWNER_MS, Offered, REFRESH_MS, SWITCH_MS, Served, ask, conversations, not_supported, now_ms,
    owner_error, owner_failed, owners, pins, runs, served, sign_in, unknown_account,
    unknown_harness, unreadable,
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
    let value = ask(deps, tmux::LIST_ID, json!({}), OWNER_MS).await?;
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
    calls::call(&deps.iii, tmux::USAGE_READ_ID, payload, timeout).await
}

// ── reads ──

pub(super) async fn list(deps: &Deps, request: ListRequest) -> Result<ListResponse, HarnessError> {
    let harness = named(request.harness.as_ref());
    let claude = async {
        if wants(harness, tmux::CLAUDE_CODE) {
            Some(claude_code(deps).await)
        } else {
            None
        }
    };
    let (claude, others) = tokio::join!(claude, others(deps, harness));
    let harnesses: Vec<Family> = claude
        .into_iter()
        .chain(others?)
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

/// Every family wanted but Claude Code's, all asked at the same time: the
/// ones a worker holds, and Codex's usage from tmux while none holds that.
async fn others(deps: &Deps, harness: Option<&str>) -> Result<Vec<Family>, HarnessError> {
    if harness == Some(tmux::CLAUDE_CODE) {
        return Ok(Vec::new());
    }
    let since = Instant::now();
    let owned = owners::owned(deps).await;
    let wanted: Vec<&owners::Owned> = owned
        .iter()
        .filter(|owned| wants(harness, &owned.info.id))
        .collect();
    let unowned = || async {
        if wants(harness, tmux::CODEX) {
            codex(deps, harness.is_some()).await
        } else {
            Ok(None)
        }
    };
    let held = wanted.iter().any(|owned| owned.info.id == tmux::CODEX);
    let read = wanted.iter().map(|owned| owned_family(deps, owned, since));
    let (codex, read) = tokio::join!(
        async { if held { Ok(None) } else { unowned().await } },
        futures_util::future::join_all(read)
    );
    let mut families: Vec<Family> = read.into_iter().flatten().collect();
    // Its worker left just now.
    let left = held && !families.iter().any(|family| family.id == tmux::CODEX);
    let codex = if left { unowned().await } else { codex };
    if let Some(codex) = codex? {
        families.insert(0, codex);
    }
    Ok(families)
}

/// A family as the worker that holds it lists it, with what the harness
/// knows of it; `None` when no worker holds it any more.
async fn owned_family(deps: &Deps, owned: &owners::Owned, since: Instant) -> Option<Family> {
    let (read, runs, conversations) = tokio::join!(
        owners::read(deps, owned, since),
        runs(deps, &owned.info.id),
        conversations::counts(deps)
    );
    let mut family = match read {
        Ok(family) => family,
        Err(error) => {
            let id = &owned.info.id;
            let held = deps.accounts_facade.owners().known().unwrap_or_default();
            if !held.iter().any(|held| held.info.id == *id) {
                return None;
            }
            let (code, message) = told(&error);
            tmux::failing(owned.frame(), &code, &message)
        }
    };
    let more = runs.into_iter().filter(|id| !family.runs.contains(id));
    let more: Vec<String> = more.collect();
    family.runs.extend(more);
    // The windows' accounts are tmux's to pin.
    family.can.pin.retain(|kind| *kind != PinKind::Window);
    // One account: every conversation of its harnesses. Of several, those
    // whose last turn ran on each (harness-hub W8, D478); a turn that named none
    // (an older harness worker) isn't anybody's.
    if let ([account], false) = (&mut family.accounts[..], family.multi) {
        account.used_by.conversations = conversations.by(&family.runs);
    } else if family.multi {
        for account in &mut family.accounts {
            account.used_by.conversations = conversations.of(&family.id, &account.id);
        }
    }
    Some(family)
}

/// The family with its revision.
fn counted(deps: &Deps, mut family: Family) -> Family {
    let shown = serde_json::to_value(&family).unwrap_or(Value::Null);
    family.revision = deps.accounts_facade.feed().listed(&family.id, &shown);
    family
}

/// An error's code and words, for a family's `error`.
pub(super) fn told(error: &HarnessError) -> (String, String) {
    let text = error.to_string();
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let field = |field: &str| body[field].as_str().map(str::to_string);
    (
        field("code").unwrap_or_else(|| "failed".into()),
        field("message").unwrap_or(text),
    )
}

async fn claude_code(deps: &Deps) -> Family {
    let asked = Instant::now();
    let read = async {
        let value = calls::call(&deps.iii, tmux::LIST_ID, json!({}), OWNER_MS).await?;
        Ok(super::parse::<Snapshot>(tmux::LIST_ID, value))
    };
    let (read, runs, conversations) = tokio::join!(
        read,
        runs(deps, tmux::CLAUDE_CODE),
        conversations::counts(deps)
    );
    let mut frame = FamilyFrame {
        runs,
        ..FamilyFrame::default()
    };
    if !matches!(read, Err(CallError::Absent)) {
        let offered = Offered::by_tmux(deps).await;
        frame.runs.push("tmux".into());
        frame.windows = !offered.lacks(tmux::PANE_ACCOUNT_ID);
        frame.sign_in = !offered.lacks(tmux::LOGIN_START_ID);
    }
    let failed = |error: HarnessError| {
        let (code, message) = told(&error);
        tmux::claude_failing(&frame, &code, &message)
    };
    match read {
        Err(CallError::Absent) => tmux::claude_without_tmux(&frame),
        Err(error) => failed(owner_error(tmux::LIST_ID, error)),
        Ok(Err(error)) => failed(error),
        Ok(Ok(snapshot)) => {
            sign_in::follow_tmux(deps, &snapshot, Some(asked));
            let mut family = tmux::claude_family(
                &snapshot,
                &frame,
                |account| conversations.on(account),
                now_ms(),
            );
            family.sign_ins = deps.accounts_facade.book().summaries(&snapshot);
            if let Some(switch) = family.switch.as_mut() {
                super::switch_now::name_pending(deps, &mut switch.pending).await;
            }
            family
        }
    }
}

/// Codex's usage as tmux reads it; no family while tmux has none (§6.2),
/// and a family with its `error` when tmux couldn't say. Without tmux it is
/// an error only for who `named` it.
async fn codex(deps: &Deps, named: bool) -> Result<Option<Family>, HarnessError> {
    let read = match read_usage(deps, false).await {
        Err(CallError::Absent) if !named => return Ok(None),
        Err(error @ CallError::Absent) => return Err(owner_error(tmux::USAGE_READ_ID, error)),
        Err(error) => Err(owner_error(tmux::USAGE_READ_ID, error)),
        Ok(value) => super::parse::<Option<CodexUsage>>(
            tmux::USAGE_READ_ID,
            value.get("codex").cloned().unwrap_or_default(),
        ),
    };
    let usage = match read {
        Ok(None) => return Ok(None),
        Ok(Some(usage)) => Ok(usage),
        Err(error) => Err(told(&error)),
    };
    let frame = FamilyFrame {
        runs: runs(deps, tmux::CODEX).await,
        ..FamilyFrame::default()
    };
    Ok(Some(match usage {
        Ok(usage) => tmux::codex_family(&usage, &frame, now_ms()),
        Err((code, message)) => tmux::codex_failing(&frame, &code, &message),
    }))
}

pub(super) async fn usage_read(
    deps: &Deps,
    request: UsageReadRequest,
) -> Result<UsageReadResponse, HarnessError> {
    let harness = named(request.harness.as_ref());
    let since = Instant::now();
    let owned = match harness {
        Some(tmux::CLAUDE_CODE) => Arc::default(),
        _ => owners::owned(deps).await,
    };
    let holds = |id: &str| owned.iter().any(|owned| owned.info.id == id);
    let codex = !holds(tmux::CODEX) && wants(harness, tmux::CODEX);
    if let Some(harness) = harness
        && harness != tmux::CLAUDE_CODE
        && !codex
        && !holds(harness)
    {
        return Err(unknown_harness(harness));
    }
    let of_tmux = async {
        if codex || wants(harness, tmux::CLAUDE_CODE) {
            let refresh = request.refresh == Some(true);
            tmux_usage(deps, harness, codex, refresh).await
        } else {
            Ok(Vec::new())
        }
    };
    let wanted = owned.iter().filter(|owned| wants(harness, &owned.info.id));
    let of_owners = wanted.map(|owned| owned_usage(deps, owned, &request, since));
    let (of_tmux, of_owners) = tokio::join!(of_tmux, futures_util::future::join_all(of_owners));
    let mut harnesses = Vec::new();
    let mut failed = None;
    for families in std::iter::once(of_tmux).chain(of_owners) {
        match families {
            Ok(families) => harnesses.extend(families),
            // The others still answer; `list` says what this one's error is.
            Err(error) => {
                tracing::debug!(%error, "a family's usage could not be read");
                failed.get_or_insert(error);
            }
        }
    }
    if let Some(account) = named(request.account.as_ref()) {
        for family in &mut harnesses {
            family.accounts.retain(|row| row.id == account);
        }
        harnesses.retain(|family| !family.accounts.is_empty());
        if harnesses.is_empty() {
            return Err(failed.unwrap_or_else(|| unknown_account(account)));
        }
    }
    match failed {
        Some(error) if harnesses.is_empty() => Err(error),
        _ => Ok(UsageReadResponse { harnesses }),
    }
}

/// A family's usage from the worker that holds it, asked for at `since` (as
/// in [`owners::read`]).
async fn owned_usage(
    deps: &Deps,
    owned: &owners::Owned,
    request: &UsageReadRequest,
    since: Instant,
) -> Result<Vec<FamilyUsage>, HarnessError> {
    let timeout = if request.refresh == Some(true) {
        REFRESH_MS
    } else {
        OWNER_MS
    };
    let timeout = owners::left(timeout, since);
    let answer = owners::pass(deps, owned, "usage::read", request, timeout).await;
    match answer {
        Ok(UsageReadResponse { mut harnesses }) => {
            harnesses.retain(|family| family.id == owned.info.id);
            Ok(harnesses)
        }
        // The account asked for is another family's.
        Err(error) if told(&error).0 == "unknown_account" => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// The usage tmux reads: Claude Code's, and Codex's when `codex` is wanted
/// from there.
async fn tmux_usage(
    deps: &Deps,
    harness: Option<&str>,
    codex: bool,
    refresh: bool,
) -> Result<Vec<FamilyUsage>, HarnessError> {
    let value = match read_usage(deps, refresh).await {
        // No tmux: no family of its has a reading. One asked for by name
        // can't answer.
        Err(CallError::Absent) if harness.is_none() => return Ok(Vec::new()),
        Ok(value) => value,
        Err(error) => return Err(owner_failed(deps, tmux::USAGE_READ_ID, error).await),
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
    if codex && let Some(codex) = &usage.codex {
        harnesses.push(FamilyUsage {
            id: tmux::CODEX.into(),
            accounts: vec![AccountUsageRow {
                id: tmux::BUILTIN.into(),
                usage: Some(tmux::codex_usage(codex)),
            }],
        });
    }
    Ok(harnesses)
}

// ── writes ──

/// Make an account the default. Asking for the one that is answers
/// `unchanged`; while a switch waits, tmux is still asked, and calls that
/// switch off.
pub(super) async fn set_default(
    deps: &Deps,
    request: SetDefaultRequest,
) -> Result<SetDefaultResponse, HarnessError> {
    let what = "change the default account";
    if let Served::Owner(owned) = served(deps, &request.harness, what).await? {
        return owners::pass(deps, &owned, "set_default", &request.owned(), SWITCH_MS).await;
    }
    let until = super::switch_now::now_until(deps, Instant::now());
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
    let mut answer = ask(deps, tmux::GLOBAL_ID, payload, SWITCH_MS).await?;
    // D394: tmux first; only a switch that waits has anything stopped, and
    // a refusal stops nothing.
    if request.now == Some(true) && answer["state"] == "waiting" {
        answer = super::switch_now::stop_and_ask_again(deps, account, answer, until).await?;
    }
    let default = default_after(deps, &answer).await?;
    let state = if answer["state"] == "waiting" {
        SwitchState::Waiting
    } else if default != account {
        return Err(unreadable(tmux::GLOBAL_ID));
    } else if default == before.global {
        SwitchState::Unchanged
    } else {
        SwitchState::Switched
    };
    let ids = |field: &str| -> Vec<String> {
        serde_json::from_value(answer[field].clone()).unwrap_or_default()
    };
    let mut sessions = answer["waiting_for_sessions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    super::switch_now::name_conversations(deps, &mut sessions, until).await;
    Ok(SetDefaultResponse {
        state,
        default,
        following: answer["following"].as_u64().unwrap_or(0) as u32,
        restarted: ids("restarted"),
        after_turn: ids("after_turn"),
        waiting_for: ids("waiting_for"),
        waiting_for_sessions: sessions,
        sessions_error: answer["sessions_error"].as_str().map(str::to_string),
    })
}

/// The default account after a switch, as tmux answered it (`answer`): an
/// answer that doesn't name it proves nothing, so tmux is asked again.
pub(super) async fn default_after(deps: &Deps, answer: &Value) -> Result<String, HarnessError> {
    match answer["global"].as_str() {
        Some(default) => Ok(default.to_string()),
        None => Ok(read_snapshot(deps).await?.global),
    }
}

pub(super) async fn update(deps: &Deps, request: UpdateRequest) -> Result<Account, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "change an account").await? {
        return owners::pass(deps, &owned, "update", &request, OWNER_MS).await;
    }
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
    let answer = ask(deps, tmux::UPDATE_ID, Value::Object(payload), OWNER_MS).await?;
    let updated: TmuxAccount = super::parse(tmux::UPDATE_ID, answer["account"].clone())?;
    let conversations = conversations::counts(deps).await;
    Ok(tmux::account(
        &updated,
        conversations.on(&updated.id),
        now_ms(),
    ))
}

pub(super) async fn remove(
    deps: &Deps,
    request: RemoveRequest,
) -> Result<RemoveResponse, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "remove an account").await? {
        return owners::pass(deps, &owned, "remove", &request, SWITCH_MS).await;
    }
    let account = request.account.trim();
    if read_snapshot(deps).await?.account(account).is_none() {
        return Ok(RemoveResponse { removed: false });
    }
    let answer = if request.delete_files.unwrap_or(false) {
        // A turn that starts there meanwhile is refused.
        let reserved = reserved(deps, account).await?;
        remove_with_files(deps, account, reserved, false).await
    } else {
        let payload = json!({ "account": account, "delete_files": false });
        calls::call(&deps.iii, tmux::REMOVE_ID, payload, SWITCH_MS).await
    };
    match answer {
        Ok(_) => {
            sign_in::forget_made(deps, account);
            Ok(RemoveResponse { removed: true })
        }
        Err(error) => Err(owner_failed(deps, tmux::REMOVE_ID, error).await),
    }
}

/// Have tmux delete `account` with its folder, and hold it until tmux is
/// through: tmux goes on when its answer is lost, and this does when its own
/// caller goes away.
/// With `only_if_signed_out`, tmux keeps an account that holds a sign-in,
/// or may (W2 on; an older tmux ignores it).
pub(super) async fn remove_with_files(
    deps: &Deps,
    account: &str,
    reserved: Reserved,
    only_if_signed_out: bool,
) -> Result<Value, CallError> {
    let deps = deps.clone();
    let mut payload = json!({ "account": account, "delete_files": true });
    if only_if_signed_out {
        payload["only_if_signed_out"] = json!(true);
    }
    let removal = tokio::spawn(async move {
        let answer = calls::call(&deps.iii, tmux::REMOVE_ID, payload, SWITCH_MS).await;
        match &answer {
            Err(CallError::Timeout | CallError::Bus(_)) => reserved.until(through(deps)),
            // Done or refused; or no tmux got it.
            _ => drop(reserved),
        }
        answer
    });
    let answer = removal.await;
    answer.unwrap_or_else(|error| Err(CallError::Bus(error.to_string())))
}

/// Wait until tmux is through with the removals it had got by now, however
/// long that takes. Its list doesn't tell: an account stays there while its
/// folder goes, and for good when tmux refused. Its answer about one more
/// removal does, of no account, which it always refuses.
///
/// Why that one comes last: the first thing tmux's `accounts::remove` does is
/// to wait for its accounts' gate, which it holds to the end of its work, also
/// once its caller is gone (`gated` in tmux's `functions/accounts.rs`). The
/// gate is a tokio mutex, passed on in the order it was asked for, and this is
/// asked a [`watch_poll`](super::Timings) or more after the removal was given
/// up here: that one had the gate, stood in line for it, or never got there.
/// Another tmux process has another gate, but the removal went with the old
/// one.
///
/// With no tmux to answer, the account stays held until there is one, and a
/// turn on it is told so ([`conversations::Removal::Unanswered`]). The wait ends
/// with the connection to the engine: as a handler's, its task runs on the
/// client's own runtime, which goes with it.
async fn through(deps: Deps) {
    loop {
        tokio::time::sleep(deps.accounts_facade.timings().watch_poll).await;
        let payload = json!({ "account": "", "delete_files": false });
        match calls::call(&deps.iii, tmux::REMOVE_ID, payload, SWITCH_MS).await {
            Ok(_) | Err(CallError::Refused(_) | CallError::Sentence(_)) => return,
            Err(CallError::Absent | CallError::Timeout | CallError::Bus(_)) => {}
        }
    }
}

/// `account` held for the deletion of its folder; `in_use` while a Chat
/// turn runs on it: its Claude Code runs in that folder (or on the sign-in
/// kept there), and tmux, which refuses for its panes, does not see it.
async fn reserved(deps: &Deps, account: &str) -> Result<Reserved, HarnessError> {
    conversations::reserve(deps, account).await.map_err(|taken| {
        let (code, message) = match taken {
            Taken::Unread(error) => (
                "failed",
                format!("The conversations could not be looked at ({error}); the folder was kept."),
            ),
            Taken::Running(1) => (
                "in_use",
                "A conversation is working on this account: wait for it or stop it, or remove \
                 the account and keep its folder."
                    .into(),
            ),
            Taken::Running(n) => (
                "in_use",
                format!(
                    "{n} conversations are working on this account: wait for them or stop them, \
                     or remove the account and keep its folder."
                ),
            ),
        };
        HarnessError::rejected(code, message, json!({ "retry": true }))
    })
}

pub(super) async fn rules(
    deps: &Deps,
    request: RulesRequest,
) -> Result<RulesResponse, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "have rules").await? {
        return Err(not_supported(&owned.info.name, "have rules"));
    }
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
    let answer = ask(deps, tmux::RULES_ID, Value::Object(payload), OWNER_MS).await?;
    Ok(RulesResponse(answer["rules"].clone()))
}

pub(super) async fn dismiss(deps: &Deps, request: DismissRequest) -> Result<Empty, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "suggest an account").await? {
        return Err(not_supported(&owned.info.name, "suggest an account"));
    }
    let payload = json!({ "suggestion": request.suggestion });
    ask(deps, tmux::DISMISS_ID, payload, OWNER_MS).await?;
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
    // An agent's call to any of these waits for the person.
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
    register_internal(
        iii,
        deps,
        super::SWITCH_NOW_ID,
        super::SWITCH_NOW_DESC,
        |d, r| async move { super::switch_now::switch_now(&d, r).await },
    );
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
    register_internal(
        iii,
        deps,
        super::ON_OWNER_CHANGED_ID,
        super::ON_OWNER_CHANGED_DESC,
        |d, r| async move { super::feed::on_owner_changed(&d, r).await },
    );
}
