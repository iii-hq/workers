//! The `claude-code` family's adapter over today's tmux worker
//! (harness-hub F2a, contract §2.1 "F2a mapping"): tmux's shapes in, the
//! facade's out. tmux and its wire do not change (W1).

use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Value, json};

use super::wire::{
    Account, AccountState, AccountUsage, Can, Credits, ExtraUsage, Family, FamilyState, PinKind,
    Shape, SignInState, SignInSummary, SwitchInfo, UsageError, UsageErrorCode, UsageWindow, UsedBy,
    WindowKind,
};

pub const LIST_ID: &str = "tmux::accounts::list";
pub const USAGE_READ_ID: &str = "tmux::usage::read";
pub const ADD_ID: &str = "tmux::accounts::add";
pub const LOGIN_START_ID: &str = "tmux::accounts::login_start";
pub const LOGIN_CODE_ID: &str = "tmux::accounts::login_code";
pub const LOGIN_CANCEL_ID: &str = "tmux::accounts::login_cancel";
pub const UPDATE_ID: &str = "tmux::accounts::update";
pub const REMOVE_ID: &str = "tmux::accounts::remove";
pub const GLOBAL_ID: &str = "tmux::accounts::global";
pub const RULES_ID: &str = "tmux::accounts::rules";
pub const DISMISS_ID: &str = "tmux::accounts::dismiss";
pub const PANE_ACCOUNT_ID: &str = "tmux::panes::account";
pub const SESSIONS_LIST_ID: &str = "tmux::sessions::list";
/// tmux's live feed (`Overview`): observed only while the facade's own
/// event is (P48).
pub const ON_CHANGED_ID: &str = "tmux::on-changed";

/// The family Claude Code's accounts make (D101).
pub const CLAUDE_CODE: &str = "claude-code";
/// Codex's usage, which tmux reads from Codex's rollouts until harness-hub
/// F3 (contract §6.2).
pub const CODEX: &str = "codex";
/// The worker that owns Claude Code's accounts in F2a.
pub const OWNER: &str = "tmux";
/// tmux's word for "the default account, whichever it is" (D102).
pub const GLOBAL: &str = "global";
/// The id of Claude Code's built-in account (and of a one-account family's).
pub const BUILTIN: &str = "default";

// ── calls ──

/// Why a call to tmux did not answer.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No such function: no tmux worker, or one too old for it.
    Absent,
    /// No answer within the facade's bound (D129).
    Timeout,
    /// tmux refused with its own `{code, message, …}` object (P47: passed
    /// through).
    Refused(Value),
    /// tmux refused with a plain sentence (its `add`, `update`, `remove`).
    Sentence(String),
    /// The bus failed (not connected, a dropped socket).
    Bus(String),
}

/// One call to tmux, bounded by `timeout_ms` (its own timeout, then a
/// guard a second later).
pub async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, CallError> {
    let request = iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    match tokio::time::timeout(Duration::from_millis(timeout_ms + 1_000), request).await {
        Err(_) => Err(CallError::Timeout),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(classify(&error)),
    }
}

fn classify(error: &iii_sdk::errors::Error) -> CallError {
    use iii_sdk::errors::Error;
    match error {
        Error::Timeout => CallError::Timeout,
        Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND" => {
            CallError::Absent
        }
        // Its worker left while it worked on it.
        Error::Remote { code, .. } if code == "invocation_stopped" => {
            CallError::Bus(error.to_string())
        }
        Error::Remote { message, .. } | Error::Handler(message) => {
            if message.contains("function_not_found") {
                return CallError::Absent;
            }
            refusal(message)
        }
        Error::NotConnected | Error::WebSocket(_) => CallError::Bus(error.to_string()),
        other => {
            let text = other.to_string();
            if text.contains("function_not_found") {
                CallError::Absent
            } else if text.contains("timed out") {
                CallError::Timeout
            } else {
                refusal(&text)
            }
        }
    }
}

/// A handler's refusal as clients read it: the first `{` to the last `}`
/// when that is an object with a `code` (the SDK wraps it in
/// `handler error: …`), else the sentence itself.
pub fn refusal(message: &str) -> CallError {
    if let (Some(start), Some(end)) = (message.find('{'), message.rfind('}'))
        && start < end
        && let Ok(object) = serde_json::from_str::<Value>(&message[start..=end])
        && object.get("code").and_then(Value::as_str).is_some()
    {
        return CallError::Refused(object);
    }
    let sentence = message
        .trim()
        .trim_start_matches("handler error:")
        .trim()
        .to_string();
    CallError::Sentence(sentence)
}

// ── tmux's shapes, read leniently (field names from tmux/src/model.rs) ──

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Limit {
    #[serde(default)]
    pub used_percent: f64,
    #[serde(default)]
    pub resets_at_ms: Option<u64>,
    #[serde(default)]
    pub reset_since_read: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ModelLimit {
    pub name: String,
    pub limit: Limit,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Extra {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub used_percent: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ClaudeUsage {
    #[serde(default)]
    pub five_hour: Option<Limit>,
    #[serde(default)]
    pub week: Option<Limit>,
    #[serde(default)]
    pub week_opus: Option<Limit>,
    #[serde(default)]
    pub week_sonnet: Option<Limit>,
    #[serde(default)]
    pub week_models: Vec<ModelLimit>,
    #[serde(default)]
    pub extra: Option<Extra>,
    #[serde(default)]
    pub as_of_ms: u64,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct TmuxAccount {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub dir_display: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub organization: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub signed_in: bool,
    #[serde(default)]
    pub token_expired: bool,
    /// harness-hub W2 (P45): Anthropic refused its renewal. Absent before.
    #[serde(default)]
    pub sign_in_refused: bool,
    #[serde(default)]
    pub shared: Vec<String>,
    #[serde(default)]
    pub panes: u64,
    #[serde(default)]
    pub usage: Option<ClaudeUsage>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct LoginError {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// A sign-in from tmux's `logins`. It carries the page's link: no `Debug`.
#[derive(Clone, Deserialize, PartialEq)]
pub struct TmuxLogin {
    pub login_id: String,
    pub account: String,
    /// `waiting_code`, `checking`, `done`, `failed`, `expired`.
    pub state: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub expires_at_ms: u64,
    #[serde(default)]
    pub browser: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub error: Option<LoginError>,
}

/// `tmux::accounts::list`'s answer (`ClaudeSnapshot`), and the feed's
/// `usage.claude`. No `Debug`: its `logins` carry links.
#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Snapshot {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub global: String,
    #[serde(default)]
    pub runs_as_root: bool,
    #[serde(default)]
    pub accounts: Vec<TmuxAccount>,
    #[serde(default)]
    pub rules: Option<Value>,
    #[serde(default)]
    pub suggestion: Option<Value>,
    #[serde(default)]
    pub last_switch: Option<Value>,
    #[serde(default)]
    pub global_history: Vec<Value>,
    #[serde(default)]
    pub pending_global: Option<Value>,
    #[serde(default)]
    pub switch_delay_s: u32,
    #[serde(default)]
    pub logins: Vec<TmuxLogin>,
}

impl Snapshot {
    pub fn account(&self, id: &str) -> Option<&TmuxAccount> {
        self.accounts.iter().find(|account| account.id == id)
    }

    pub fn login(&self, login_id: &str) -> Option<&TmuxLogin> {
        self.logins.iter().find(|login| login.login_id == login_id)
    }

    /// Whether a sign-in could not be read, which looks signed out. On
    /// macOS the login Keychain has them all: one tells for every account.
    pub fn unreadable(&self) -> bool {
        self.accounts.iter().any(|account| {
            let usage = account.usage.as_ref();
            usage.and_then(|usage| usage.error.as_deref()) == Some("unreadable")
        })
    }

    /// The account a switch waits to make the default.
    pub fn pending_account(&self) -> Option<&str> {
        self.pending_global
            .as_ref()?
            .get("account")
            .and_then(Value::as_str)
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct CodexCredits {
    #[serde(default)]
    pub balance: String,
    #[serde(default)]
    pub unlimited: bool,
}

/// tmux's `usage.codex`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct CodexUsage {
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub five_hour: Option<Limit>,
    #[serde(default)]
    pub week: Option<Limit>,
    #[serde(default)]
    pub credits: Option<CodexCredits>,
    #[serde(default)]
    pub as_of_ms: u64,
}

/// `tmux::usage::read`'s answer (`UsageSnapshot`), and the feed's `usage`.
#[derive(Clone, Default, Deserialize)]
pub struct UsageSnapshot {
    #[serde(default)]
    pub claude: Option<Snapshot>,
    #[serde(default)]
    pub codex: Option<CodexUsage>,
}

// ── mapping (contract §2.1, §6) ──

/// tmux's login state as the one state machine says it (§5.1).
pub fn sign_in_state(state: &str) -> SignInState {
    match state {
        "checking" => SignInState::Checking,
        "done" => SignInState::Done,
        "failed" => SignInState::Failed,
        "expired" => SignInState::Expired,
        // `waiting_code`, and a state a later tmux adds: the person acts.
        _ => SignInState::Waiting,
    }
}

fn limit_window(kind: WindowKind, model: Option<String>, limit: &Limit) -> UsageWindow {
    UsageWindow {
        kind,
        model,
        group: None,
        used_percent: limit.used_percent.clamp(0.0, 100.0),
        resets_at_ms: limit.resets_at_ms,
        reset_since_read: limit.reset_since_read.then_some(true),
    }
}

fn usage_error(code: &str) -> UsageError {
    let (code, message) = match code {
        "rate_limited" => (
            UsageErrorCode::RateLimited,
            "Anthropic asked to wait before reading the usage again.",
        ),
        "unauthorized" => (
            UsageErrorCode::Unauthorized,
            "Anthropic refused this account's sign-in for the usage.",
        ),
        "network" => (UsageErrorCode::Network, "Anthropic could not be reached."),
        "token_expired" => (
            UsageErrorCode::TokenExpired,
            "The account's sign-in expired.",
        ),
        "not_signed_in" => (UsageErrorCode::NotSignedIn, "The account is not signed in."),
        // `unreadable`, and a code a later tmux adds (D104: no new values in
        // old fields).
        _ => (UsageErrorCode::Unreadable, "The usage could not be read."),
    };
    UsageError {
        code,
        message: message.into(),
    }
}

/// Claude Code's usage in the one shape: `five_hour`, `week`, then one
/// `week` per model (`week_models`, Opus and Sonnet included; the older
/// `week_opus` / `week_sonnet` only when it is empty).
pub fn claude_usage(usage: &ClaudeUsage) -> AccountUsage {
    let mut windows = Vec::new();
    if let Some(limit) = &usage.five_hour {
        windows.push(limit_window(WindowKind::FiveHour, None, limit));
    }
    if let Some(limit) = &usage.week {
        windows.push(limit_window(WindowKind::Week, None, limit));
    }
    if usage.week_models.is_empty() {
        for (name, limit) in [("Opus", &usage.week_opus), ("Sonnet", &usage.week_sonnet)] {
            if let Some(limit) = limit {
                windows.push(limit_window(WindowKind::Week, Some(name.into()), limit));
            }
        }
    } else {
        for model in &usage.week_models {
            windows.push(limit_window(
                WindowKind::Week,
                Some(model.name.clone()),
                &model.limit,
            ));
        }
    }
    AccountUsage {
        as_of_ms: usage.as_of_ms,
        windows,
        plan: None,
        extra: usage.extra.as_ref().map(|extra| ExtraUsage {
            enabled: extra.enabled,
            used_percent: extra.used_percent,
        }),
        credits: None,
        error: usage.error.as_deref().map(usage_error),
    }
}

pub fn codex_usage(usage: &CodexUsage) -> AccountUsage {
    let mut windows = Vec::new();
    if let Some(limit) = &usage.five_hour {
        windows.push(limit_window(WindowKind::FiveHour, None, limit));
    }
    if let Some(limit) = &usage.week {
        windows.push(limit_window(WindowKind::Week, None, limit));
    }
    AccountUsage {
        as_of_ms: usage.as_of_ms,
        windows,
        plan: usage.plan.clone(),
        extra: None,
        credits: usage.credits.as_ref().map(|credits| Credits {
            balance: credits.balance.clone(),
            unlimited: credits.unlimited,
        }),
        error: None,
    }
}

/// A headline window (no model) full, with its reset still ahead.
fn at_limit(usage: Option<&AccountUsage>, now_ms: u64) -> bool {
    usage.is_some_and(|usage| {
        usage.windows.iter().any(|window| {
            window.model.is_none()
                && window.group.is_none()
                && window.used_percent >= 100.0
                && window.reset_since_read != Some(true)
                && window.resets_at_ms.is_some_and(|reset| reset > now_ms)
        })
    })
}

/// An account's state, the first that applies (D111).
pub fn account_state(
    signed_in: bool,
    refused: bool,
    usage: Option<&AccountUsage>,
    now_ms: u64,
) -> AccountState {
    if !signed_in {
        AccountState::SignedOut
    } else if refused {
        AccountState::NeedsSignIn
    } else if at_limit(usage, now_ms) {
        AccountState::AtLimit
    } else {
        AccountState::Ok
    }
}

pub fn account(account: &TmuxAccount, conversations: u64, now_ms: u64) -> Account {
    let usage = account.usage.as_ref().map(claude_usage);
    Account {
        id: account.id.clone(),
        name: account.name.clone(),
        color: account.color.clone(),
        builtin: account.is_default || account.id == BUILTIN,
        email: account.email.clone(),
        organization: account.organization.clone(),
        plan: account.plan.clone(),
        tier: account.tier.clone(),
        state: account_state(
            account.signed_in,
            account.sign_in_refused,
            usage.as_ref(),
            now_ms,
        ),
        token_expired: account.token_expired.then_some(true),
        usage,
        used_by: UsedBy {
            conversations,
            windows: account.panes,
        },
        folder: account.dir_display.clone(),
        shared: Some(account.shared.clone()),
    }
}

pub fn summary(login: &TmuxLogin) -> SignInSummary {
    SignInSummary {
        login_id: login.login_id.clone(),
        account: login.account.clone(),
        shape: Shape::PasteCode,
        state: sign_in_state(&login.state),
        expires_at_ms: login.expires_at_ms,
    }
}

/// What the family can do with this tmux: windows are pinned only when
/// `tmux::panes::account` is there, accounts added only when it can sign
/// them in.
pub fn claude_can(windows: bool, sign_in: bool) -> Can {
    let mut pin = vec![PinKind::Conversation, PinKind::Project];
    if windows {
        pin.push(PinKind::Window);
    }
    Can {
        add: sign_in,
        set_default: true,
        update: true,
        remove: true,
        sign_out: false,
        rules: true,
        usage: true,
        pin,
    }
}

/// The parts of a family that are the same whatever tmux answered.
#[derive(Default)]
pub struct FamilyFrame {
    pub runs: Vec<String>,
    pub revision: u64,
    /// tmux can pin a window (`tmux::panes::account`).
    pub windows: bool,
    /// tmux can sign an account in (`tmux::accounts::login_start`).
    pub sign_in: bool,
}

fn claude_frame(frame: &FamilyFrame) -> Family {
    Family {
        id: CLAUDE_CODE.into(),
        name: "Claude Code".into(),
        owner: OWNER.into(),
        state: FamilyState::Install,
        detail: None,
        runs: frame.runs.clone(),
        multi: true,
        sign_in: if frame.sign_in {
            vec![Shape::PasteCode]
        } else {
            Vec::new()
        },
        can: Can::default(),
        default: None,
        revision: frame.revision,
        accounts: Vec::new(),
        sign_ins: Vec::new(),
        switch: None,
        rules: None,
        suggestion: None,
        runs_as_root: None,
        error: None,
    }
}

/// The family with no tmux to hold its accounts.
pub fn claude_without_tmux(frame: &FamilyFrame) -> Family {
    Family {
        detail: Some(
            "Claude Code's accounts need the tmux worker, which is not on this engine.".into(),
        ),
        ..claude_frame(frame)
    }
}

/// The family when tmux failed to answer (`failed`, `owner_unavailable`).
pub fn claude_failing(frame: &FamilyFrame, code: &str, message: &str) -> Family {
    failing(claude_frame(frame), code, message)
}

fn failing(family: Family, code: &str, message: &str) -> Family {
    Family {
        state: FamilyState::Unavailable,
        detail: Some(message.to_string()),
        error: Some(super::wire::FamilyError {
            code: code.into(),
            message: message.into(),
        }),
        ..family
    }
}

/// `tmux::accounts::list` as the `claude-code` family (contract §2.1 "F2a
/// mapping"). `conversations` counts, per account, the conversations whose
/// last turn ran on it.
pub fn claude_family(
    snapshot: &Snapshot,
    frame: &FamilyFrame,
    conversations: impl Fn(&str) -> u64,
    now_ms: u64,
) -> Family {
    let accounts: Vec<Account> = snapshot
        .accounts
        .iter()
        .map(|tmux| account(tmux, conversations(&tmux.id), now_ms))
        .collect();
    let (state, detail) = if !snapshot.available {
        (
            FamilyState::Install,
            Some("Claude Code is not installed on the engine's computer.".to_string()),
        )
    } else if !snapshot.accounts.iter().any(|account| account.signed_in) {
        (FamilyState::SignIn, None)
    } else {
        (FamilyState::Ready, None)
    };
    Family {
        // Nothing to sign in or switch without Claude Code.
        can: if state == FamilyState::Install {
            Can::default()
        } else {
            claude_can(frame.windows, frame.sign_in)
        },
        state,
        detail,
        default: Some(snapshot.global.clone()).filter(|global| !global.is_empty()),
        accounts,
        sign_ins: snapshot.logins.iter().map(summary).collect(),
        switch: Some(SwitchInfo {
            delay_s: snapshot.switch_delay_s,
            pending: snapshot.pending_global.clone(),
            last: snapshot.last_switch.clone(),
            history: snapshot.global_history.clone(),
        }),
        rules: snapshot.rules.clone(),
        suggestion: snapshot.suggestion.clone(),
        runs_as_root: Some(snapshot.runs_as_root),
        ..claude_frame(frame)
    }
}

/// Codex's usage as tmux reads it, on the `codex` family's one account
/// until F3 brings its owner (contract §6.2).
pub fn codex_family(usage: &CodexUsage, frame: &FamilyFrame, now_ms: u64) -> Family {
    let usage = codex_usage(usage);
    let state = account_state(true, false, Some(&usage), now_ms);
    Family {
        state: FamilyState::Ready,
        can: Can {
            usage: true,
            ..Can::default()
        },
        default: Some(BUILTIN.into()),
        accounts: vec![Account {
            id: BUILTIN.into(),
            name: "Codex".into(),
            color: "blue".into(),
            builtin: true,
            email: None,
            organization: None,
            plan: usage.plan.clone(),
            tier: None,
            state,
            token_expired: None,
            usage: Some(usage),
            used_by: UsedBy::default(),
            folder: None,
            shared: None,
        }],
        ..codex_frame(frame)
    }
}

/// The family when tmux couldn't say whether it has a reading.
pub fn codex_failing(frame: &FamilyFrame, code: &str, message: &str) -> Family {
    failing(codex_frame(frame), code, message)
}

fn codex_frame(frame: &FamilyFrame) -> Family {
    Family {
        id: CODEX.into(),
        name: "Codex".into(),
        multi: false,
        sign_in: Vec::new(),
        ..claude_frame(frame)
    }
}

/// tmux's `login_start` answer, in what the facade keeps of it.
#[derive(Clone, Deserialize)]
pub struct LoginStarted {
    pub login_id: String,
    pub account: String,
    pub url: String,
    #[serde(default)]
    pub browser_url: Option<String>,
    #[serde(default)]
    pub expires_at_ms: u64,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub browser: Option<String>,
}

/// The payload of `tmux::panes::account` for a window pin (D113): `null`
/// inherits (tmux's `global`), `"global"` follows the default even inside
/// a pinned project (`over_project`, which tmux reads from W2 on and an
/// older tmux ignores), an id pins it.
pub fn pane_account_payload(pane: &str, account: Option<&str>) -> Value {
    match account {
        None => json!({ "pane": pane, "account": GLOBAL }),
        Some(GLOBAL) => json!({ "pane": pane, "account": GLOBAL, "over_project": true }),
        Some(id) => json!({ "pane": pane, "account": id }),
    }
}

/// A window (pane) pinned to an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowPin {
    pub pane: String,
    pub name: String,
    pub folder: Option<String>,
    pub session: Option<String>,
    pub account: String,
}

/// The pinned panes of a sessions snapshot (`tmux::sessions::list`, the
/// feed's `sessions`). tmux doesn't say which account a pinned pane whose
/// Claude Code ended is pinned to, so that one is left out (P52).
pub fn window_pins(sessions: &Value) -> Vec<WindowPin> {
    let text = |value: &Value, field: &str| {
        value
            .get(field)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let mut pins = Vec::new();
    for session in list_of(sessions, "sessions") {
        for window in list_of(session, "windows") {
            for pane in list_of(window, "panes") {
                let Some(claude) = pane.get("claude") else {
                    continue;
                };
                if claude.get("follow").and_then(Value::as_str) != Some("pinned") {
                    continue;
                }
                let (Some(id), Some(account)) = (text(pane, "id"), text(claude, "account")) else {
                    continue;
                };
                pins.push(WindowPin {
                    name: text(window, "name").unwrap_or_else(|| id.clone()),
                    pane: id,
                    folder: text(pane, "cwd"),
                    session: text(session, "name"),
                    account,
                });
            }
        }
    }
    pins
}

/// Whether a sessions snapshot has a pane with this id.
pub fn has_pane(sessions: &Value, pane: &str) -> bool {
    list_of(sessions, "sessions")
        .flat_map(|session| list_of(session, "windows"))
        .flat_map(|window| list_of(window, "panes"))
        .any(|found| found.get("id").and_then(Value::as_str) == Some(pane))
}

fn list_of<'a>(value: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}
