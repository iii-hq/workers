//! The wire of the accounts contract (harness-hub `contract.md` §1.2, §2, §5,
//! §6): what the facade `harness::accounts::*` and each family's owner
//! `<prefix>::accounts::*` say to each other and to the clients.
//!
//! Optional fields are absent, never `null`, unless the type says `| null`.
//! Types that carry a sign-in link, a code, a key or a token derive no
//! `Debug` and are never logged (D105). `fixtures/` holds an example of each
//! message; both sides test against them.
//!
//! What a peer answers or tells may have fields a later version added: they are
//! left out, never a reason to drop the message.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What `list` answers as `contract`: it grows only when a field changes
/// meaning.
pub const CONTRACT: u32 = 1;

/// Whether a family can run now (contract §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FamilyState {
    Ready,
    /// No account holds a sign-in.
    SignIn,
    /// Its owner or its CLI is missing.
    Install,
    /// The owner is there but failing.
    Unavailable,
}

/// How a person signs in. The first a family lists is its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    PasteCode,
    DeviceCode,
    PageAddress,
    ApiKey,
    Terminal,
}

/// What a pin can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    Conversation,
    Project,
    Window,
}

/// What a family can do: clients draw from it, never probe functions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Can {
    pub add: bool,
    pub set_default: bool,
    pub update: bool,
    pub remove: bool,
    pub sign_out: bool,
    pub rules: bool,
    pub usage: bool,
    pub pin: Vec<PinKind>,
}

/// The default account's switch (claude-code: tmux's fields, as tmux sends
/// them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchInfo {
    /// How long a running agent may take to notice a switch: 0 on Linux, 30
    /// on macOS.
    pub delay_s: u32,
    /// A switch waiting for windows or sessions on the new account's folder
    /// (tmux's `pending_global`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub pending: Option<Value>,
    /// The latest change of the default account (tmux's `last_switch`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub last: Option<Value>,
    /// Who was the default when, oldest first, at most 50 (tmux's
    /// `global_history`).
    #[serde(default)]
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub history: Vec<Value>,
}

/// A family that failed while the others answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyError {
    pub code: String,
    pub message: String,
}

/// One account family: the accounts one or more harnesses run on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Family {
    /// `claude-code`, `codex`, `antigravity`, `acp-<agent>`.
    pub id: String,
    pub name: String,
    /// The worker holding the accounts now (`tmux` for Claude Code until
    /// harness-hub F2b).
    pub owner: String,
    pub state: FamilyState,
    /// Why it is not ready, in the owner's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The Chat harness ids that run on these accounts, plus `tmux` when
    /// windows do.
    pub runs: Vec<String>,
    /// More than one account.
    pub multi: bool,
    /// How to sign in; the first is the default.
    pub sign_in: Vec<Shape>,
    pub can: Can,
    /// The default account's id (tmux's `global`); `null` when there is none.
    pub default: Option<String>,
    /// The family's change counter: compare for inequality only.
    pub revision: u64,
    pub accounts: Vec<Account>,
    /// Sign-ins under way, and those that ended in the last minute.
    pub sign_ins: Vec<SignInSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<SwitchInfo>,
    /// The rules for when the default account runs low (claude-code:
    /// tmux's, same fields).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub rules: Option<Value>,
    /// Another account suggested for default (claude-code: tmux's, same
    /// fields).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Map<String, Value>>")]
    pub suggestion: Option<Value>,
    /// The owner runs as root: skipping permission prompts is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_as_root: Option<bool>,
    /// This family failed; the others still answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<FamilyError>,
}

/// An account's state, the first that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    Ok,
    /// It holds no sign-in.
    SignedOut,
    /// The provider refused its renewal: sign in again.
    NeedsSignIn,
    /// A five-hour or week window is full and its reset is ahead.
    AtLimit,
}

/// What runs on an account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsedBy {
    /// Conversations whose last turn ran on it.
    pub conversations: u64,
    /// Windows (panes) on it.
    pub windows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Account {
    pub id: String,
    pub name: String,
    /// `blue`, `green`, `violet`, `orange` or `pink`.
    pub color: String,
    /// claude-code: the account with id `default`, which cannot be removed.
    pub builtin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    pub state: AccountState,
    /// Its access token expired; renewed on next use, nothing to act on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_expired: Option<bool>,
    pub usage: Option<AccountUsage>,
    pub used_by: UsedBy,
    /// Its folder, `~` for the home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// claude-code: what its folder shares with `~/.claude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<Vec<String>>,
}

/// One usage shape for every harness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AccountUsage {
    pub as_of_ms: u64,
    pub windows: Vec<UsageWindow>,
    /// codex: the ChatGPT plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// claude-code: usage beyond the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<ExtraUsage>,
    /// codex: credits, the balance as Codex writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<Credits>,
    /// The latest reading failed; the windows are the last good ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<UsageError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    FiveHour,
    Week,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WindowGroup {
    pub id: String,
    pub name: String,
}

/// One window. The headline bars are `five_hour` and `week` with no
/// `model`; clients word the labels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageWindow {
    pub kind: WindowKind,
    /// A per-model week, e.g. `Opus`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<WindowGroup>,
    /// 0-100.
    pub used_percent: f64,
    /// `null`: no window running.
    pub resets_at_ms: Option<u64>,
    /// The reset time passed since this reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_since_read: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtraUsage {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Credits {
    pub balance: String,
    pub unlimited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsageErrorCode {
    RateLimited,
    Unauthorized,
    Network,
    TokenExpired,
    NotSignedIn,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageError {
    pub code: UsageErrorCode,
    pub message: String,
}

/// One sign-in state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    Starting,
    Choosing,
    Waiting,
    Checking,
    Done,
    Failed,
    Expired,
    Cancelled,
}

impl SignInState {
    pub fn ended(self) -> bool {
        matches!(
            self,
            SignInState::Done | SignInState::Failed | SignInState::Expired | SignInState::Cancelled
        )
    }
}

/// A sign-in as `list` shows it: no link, no code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInSummary {
    pub login_id: String,
    pub account: String,
    pub shape: Shape,
    pub state: SignInState,
    pub expires_at_ms: u64,
}

/// Who may open the sign-in page on the engine's computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    #[default]
    None,
    Host,
}

/// How a client offers to go on after a problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RetryHint {
    /// The sign-in still waits: send another value.
    Input,
    /// Start again for the same account ("Get a new link").
    NewLink,
    None,
}

/// `unreadable` comes with a sign-in that is `done`: the CLI says so, and
/// this computer can't tell who it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    pub code: String,
    pub message: String,
    pub retry: RetryHint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInResult {
    pub account: String,
    /// The account was made for this sign-in.
    pub created: bool,
    /// It is the default account now.
    pub default: bool,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub description: String,
}

// What a sign-in's command printed, its codes included: no `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TerminalOutput {
    pub output: String,
    pub output_start: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
}

/// One sign-in, for the client that started it. It carries the page's
/// link: no `Debug`, never logged, never in `list` or the event.
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SignIn {
    pub login_id: String,
    pub harness: String,
    /// The account signing in (a new one's id from the start).
    pub account: String,
    /// Made for this sign-in; removed when it ends without `done`.
    pub new: bool,
    pub shape: Shape,
    pub state: SignInState,
    /// Grows with every change.
    pub version: u64,
    /// When the link or code stops working.
    pub expires_at_ms: u64,
    /// The page to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// device_code: what to type on that page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    /// device_code: how often the owner asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<Browser>,
    /// The link opened on the engine's computer (`browser: host`): only in
    /// `sign_in::start`'s answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_url: Option<String>,
    /// The email the page is filled with (signing in again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<Choice>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// State `done`: the account signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<SignInResult>,
}

// ── requests and answers ──

/// `{ harness? }`: one family, or all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    /// `1`.
    pub contract: u32,
    pub harnesses: Vec<Family>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UsageReadRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Read now: at most once a minute per account (or as often as this family
    /// is read anyway, where that is more), never inside a rate-limit
    /// back-off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AccountUsageRow {
    pub id: String,
    pub usage: Option<AccountUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyUsage {
    pub id: String,
    pub accounts: Vec<AccountUsageRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageReadResponse {
    pub harnesses: Vec<FamilyUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInStartRequest {
    pub harness: String,
    /// Sign this account in again. Absent: a new account, made now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// A new account's name (default `Account <n>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A new account's colour (default the next free one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<Browser>,
    /// Make the account the default once signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make_default: Option<bool>,
    /// Required for a new account, and new for each sign-in a person asks
    /// for: a start with the `client_ref` of a sign-in still told (under way,
    /// or ended a moment ago) answers that one, so a call sent twice makes one
    /// account. With another account or shape it is refused. To try again on
    /// the same account, name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInStatusRequest {
    pub harness: String,
    pub login_id: String,
    /// Answer once the sign-in's version is above this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    /// How long to wait for that, at most 25,000 ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}

/// What a value passed to a sign-in is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputAs {
    Code,
    PageAddress,
    Key,
    Choice,
    Terminal,
}

// `secret_value`, not `value`: iii records every call's payload in its traces
// and masks it by field name (P80).
/// Carries a code or a key: no `Debug`, never logged or kept.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct SignInInputRequest {
    pub harness: String,
    pub login_id: String,
    pub secret_value: String,
    /// Defaults from the sign-in's shape.
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub input_as: Option<InputAs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInCancelRequest {
    pub harness: String,
    pub login_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInCancelResponse {
    /// How the sign-in ended.
    pub state: SignInState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetDefaultRequest {
    pub harness: String,
    pub account: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchState {
    Switched,
    /// The switch waits for the agents on the new account's folder
    /// (`switch.pending` shows it).
    Waiting,
    /// It already was the default.
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetDefaultResponse {
    pub state: SwitchState,
    /// The default account now (the old one while the switch waits).
    pub default: String,
    pub following: u32,
    pub restarted: Vec<String>,
    pub after_turn: Vec<String>,
    pub waiting_for: Vec<String>,
    #[schemars(with = "Vec<Map<String, Value>>")]
    pub waiting_for_sessions: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateRequest {
    pub harness: String,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// claude-code: what its folder shares with `~/.claude` from now on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoveRequest {
    pub harness: String,
    pub account: String,
    /// Delete its folder too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_files: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoveResponse {
    /// `false`: it was already gone.
    pub removed: bool,
}

/// The rules to change; what is left out stays (claude-code: tmux's
/// `RulesInput`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RulesRequest {
    pub harness: String,
    /// `off`, `suggest` or `switch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `week_80`, `week_90` or `limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_after_reset: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
}

/// The rules now (claude-code: tmux's `SwitchRules`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct RulesResponse(#[schemars(with = "Map<String, Value>")] pub Value);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DismissRequest {
    pub harness: String,
    /// The suggestion's `id`.
    pub suggestion: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Empty {}

/// What changed (the event's `change`). In order: of several changes that
/// go out as one event, the first names it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Accounts,
    Default,
    SignIn,
    Pins,
    Rules,
    Usage,
}

/// `harness::accounts::on-changed`: a hint to read `list` again. Never a
/// link, a code or a key: every observer gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    pub revision: u64,
    pub harness: String,
    pub change: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SignInState>,
}

// ── the owners' side (contract §2.8) ──

/// One family as `describe` names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyInfo {
    pub id: String,
    pub name: String,
    pub multi: bool,
    /// How to sign in; the first is the default. Empty: not from here.
    pub sign_in: Vec<Shape>,
    pub can: Can,
    /// The Chat harness ids that run on these accounts, as the owner knows
    /// them.
    pub runs: Vec<String>,
}

/// `<prefix>::accounts::describe`: who holds which accounts. The facade
/// finds owners by this function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DescribeResponse {
    /// `1`.
    pub contract: u32,
    pub families: Vec<FamilyInfo>,
    /// It holds the accounts now.
    pub owner: bool,
    /// It would take them (contract §3.4).
    pub can_own: bool,
    /// Who holds them while it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

/// `<prefix>::accounts::add`: an account without signing in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AddRequest {
    pub harness: String,
    /// Default `Account <n>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Default the next free one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialRequest {
    /// An account id (never `global`).
    pub account: String,
}

/// An account's access token, for another worker on the engine: no `Debug`,
/// never logged, never through the facade.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct CredentialResponse {
    pub account: String,
    /// For `Authorization: Bearer`.
    pub access_token: String,
    /// When it expires; asked for again before then.
    pub expires_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

/// `<prefix>::accounts::on-changed`: the facade reads `list` again and
/// tells its own observers. Never a link, a code or a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OwnerEvent {
    pub family: String,
    pub change: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_id: Option<String>,
    /// A sign-in's state, with `change: sign_in`. Events may arrive out of
    /// order: `sign_in::status` says how it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SignInState>,
}

// ── errors (contract §1.2) ──

/// `retry` in an error: whether to try again, or how a sign-in goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Retry {
    Again(bool),
    How(RetryHint),
}

/// Why a call failed: the one JSON object a handler's error message is.
/// `message` is for people and holds no code, key or link; branch on `code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<Retry>,
    /// With `shape_unavailable`: the shape to offer next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Shape>,
}

impl Refusal {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retry: None,
            next: None,
        }
    }

    /// One that may pass: trying again soon makes sense.
    pub fn busy(message: impl Into<String>) -> Self {
        Self {
            retry: Some(Retry::Again(true)),
            ..Self::new("busy", message)
        }
    }

    /// A sign-in's problem, as the call that met it answers it.
    pub fn of(problem: &Problem) -> Self {
        Self {
            retry: Some(Retry::How(problem.retry)),
            ..Self::new(&problem.code, &problem.message)
        }
    }

    /// Read one out of an SDK error's text, which wraps the object
    /// (`handler error: {…}`): what is between its first `{` and last `}`.
    pub fn read(error: &str) -> Option<Self> {
        let object = error.get(error.find('{')?..=error.rfind('}')?)?;
        serde_json::from_str(object).ok()
    }
}

impl std::fmt::Display for Refusal {
    /// The JSON object itself.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serde_json::to_string(self).unwrap_or_default())
    }
}

impl std::error::Error for Refusal {}
