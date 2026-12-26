//! The `control-plane` configuration entry: policies, budgets, retention and the
//! rest of what the person tunes (ARCHITECTURE §1.5, §6.2, §6.5). Everything is
//! empty or notify-only by default (§10, D13): no limit is invented.
//!
//! `contract: 1` marks the shape. An entry stored without it is the old
//! worker's: it is replaced by the defaults, once, with a log line (§7b).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use iii_config_client::EntrySpec;
use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ctx::Ctx;

pub const CONFIG_ID: &str = "control-plane";
pub const CONFIG_NAME: &str = "Activity";
pub const CONFIG_DESCRIPTION: &str =
    "Budgets, policies, retention and sharing for what runs on this machine.";
pub const CONTRACT: u32 = 1;
/// The defaults a stored entry was seeded with. 2: the ports nobody owns
/// show by default (`resources.show_unmanaged_listeners`).
pub const DEFAULTS: u32 = 4;
pub const RELOAD_FN_ID: &str = "control-plane::on-config-change";

/// The entry id of this process: `III_CONFIG_NAME` when a supervisor assigns
/// one, else `control-plane`. Stable for the life of the process.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
    .as_str()
}

fn contract() -> u32 {
    CONTRACT
}
/// An entry stored without `defaults` was seeded before they had a number.
fn first_defaults() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyConfig {
    /// Shape marker; always 1.
    #[serde(default = "contract")]
    pub contract: u32,
    /// The defaults this entry was seeded with ([`DEFAULTS`]); a value only
    /// the defaults chose follows newer ones on load ([`PolicyConfig::upgrade`]).
    #[serde(default = "first_defaults")]
    pub defaults: u32,
    /// Priority order, highest first.
    #[serde(default = "default_priorities")]
    pub priorities: Vec<String>,
    /// Admission classes, by rule over kind and command name (§6.4).
    #[serde(default = "default_classes")]
    pub classes: Vec<AdmissionClass>,
    #[serde(default)]
    pub budgets: Budgets,
    #[serde(default = "default_policies")]
    pub policies: Vec<Policy>,
    #[serde(default)]
    pub retention: Retention,
    #[serde(default)]
    pub leases: Leases,
    #[serde(default)]
    pub reconcile: Reconcile,
    #[serde(default)]
    pub orphans: Orphans,
    #[serde(default)]
    pub commands: CommandSettings,
    #[serde(default)]
    pub admission: AdmissionSettings,
    #[serde(default)]
    pub resources: ResourceSettings,
    #[serde(default)]
    pub federation: FederationSettings,
    /// The channels that carry "needs you" (company view §1.7), by channel id.
    /// A channel not listed has the defaults: off.
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelSettings>,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            contract: CONTRACT,
            defaults: DEFAULTS,
            priorities: default_priorities(),
            classes: default_classes(),
            budgets: Budgets::default(),
            policies: default_policies(),
            retention: Retention::default(),
            leases: Leases::default(),
            reconcile: Reconcile::default(),
            orphans: Orphans::default(),
            commands: CommandSettings::default(),
            admission: AdmissionSettings::default(),
            resources: ResourceSettings::default(),
            federation: FederationSettings::default(),
            channels: BTreeMap::new(),
        }
    }
}

impl PolicyConfig {
    /// Brings an entry seeded with older defaults to today's where the
    /// defaults, not the person, chose (D-45): the entry is seeded whole, so
    /// before 2 a stored `show_unmanaged_listeners: false` is the old default
    /// (nobody turned it off: it was off), and before 3 a stored
    /// `resources.outside` limit is the person's only when it is not the old
    /// default: that one now holds for everything (`resources.heavy`). Before 4
    /// a stored `day_offset_minutes: 0` is the old default, the day of UTC.
    /// Returns whether anything changed.
    pub fn upgrade(&mut self) -> bool {
        if self.defaults >= DEFAULTS {
            return false;
        }
        if self.defaults < 2 {
            self.resources.show_unmanaged_listeners = true;
        }
        if self.defaults < 3 {
            let resources = &mut self.resources;
            let (cpu, memory) = (
                resources.outside.cpu_percent.take(),
                resources.outside.memory_percent.take(),
            );
            if let Some(cpu) = cpu.filter(|limit| *limit != 50.0) {
                resources.heavy.cpu_percent = cpu;
            }
            if let Some(memory) = memory.filter(|limit| *limit != 10.0) {
                resources.heavy.memory_percent = memory;
            }
        }
        if self.defaults < 4 {
            self.resources.day_offset_minutes.take_if(|m| *m == 0);
        }
        self.defaults = DEFAULTS;
        true
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn json_schema() -> Value {
        serde_json::to_value(schemars::schema_for!(PolicyConfig)).unwrap_or(Value::Null)
    }

    /// Parses a stored value. `Err` carries why it was not accepted.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        match value.get("contract").and_then(Value::as_u64) {
            Some(1) => {
                let config: Self =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                crate::policies::validate(&config)?;
                Ok(config)
            }
            _ => Err("it has no `contract: 1` (it is the old control plane's)".into()),
        }
    }
}

fn default_priorities() -> Vec<String> {
    [
        "interactive",
        "user_initiated",
        "agent_initiated",
        "background",
        "maintenance",
    ]
    .map(String::from)
    .to_vec()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionClass {
    pub class: String,
    pub kinds: Vec<String>,
    pub commands: Vec<String>,
    #[serde(default)]
    pub subcommands: Vec<String>,
}

fn default_classes() -> Vec<AdmissionClass> {
    let words = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![AdmissionClass {
        class: "build".into(),
        kinds: words(&["shell.job"]),
        commands: words(&[
            "cargo", "pnpm", "npm", "yarn", "bun", "go", "make", "gradle", "mvn", "docker", "tsc",
            "vite",
        ]),
        subcommands: words(&[
            "build", "test", "check", "clippy", "install", "compile", "bundle",
        ]),
    }]
}

/// Limits; every field empty means no limit (§6.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Budgets {
    #[serde(default)]
    pub machine: MachineBudget,
    #[serde(default)]
    pub projects: BTreeMap<String, ProjectBudget>,
    #[serde(default)]
    pub kinds: BTreeMap<String, KindBudget>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MachineBudget {
    pub reserve_memory_bytes: Option<u64>,
    /// Of everything on this machine, in a project or in none.
    pub daily_cost_usd: Option<f64>,
    /// Per admission class.
    #[serde(default)]
    pub max_concurrent: BTreeMap<String, Option<u32>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectBudget {
    pub max_concurrent_agents: Option<u32>,
    pub max_memory_bytes: Option<u64>,
    pub daily_cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KindBudget {
    /// Without use for this long; what works is never idle.
    pub idle_timeout_s: Option<u64>,
    pub max_duration_s: Option<u64>,
    pub max_cost_usd: Option<f64>,
}

/// A deterministic rule (§6.5). The defaults only notify.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Policy {
    /// `budget_exceeded`, `idle_timeout`, `max_duration`, `failed`, `pressure`, `diverged`.
    pub when: String,
    #[serde(default)]
    pub kinds: Vec<String>,
    /// For `pressure`: `warning` or `critical`.
    pub level: Option<String>,
    /// `notify`, `ask`, `pause` or `stop`.
    #[serde(rename = "do")]
    pub action: String,
}

fn default_policies() -> Vec<Policy> {
    let rule = |when: &str, kinds: &[&str], level: Option<&str>, action: &str| Policy {
        when: when.into(),
        kinds: kinds.iter().map(|s| s.to_string()).collect(),
        level: level.map(String::from),
        action: action.into(),
    };
    vec![
        rule("budget_exceeded", &["agent.session"], None, "notify"),
        rule("idle_timeout", &["browser.session"], None, "ask"),
        rule(
            "failed",
            &["workflow.run", "worker.instance"],
            None,
            "notify",
        ),
        rule("pressure", &[], Some("critical"), "notify"),
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Retention {
    #[serde(default = "thirty")]
    pub metrics_raw_minutes: u32,
    #[serde(default = "twenty_four")]
    pub metrics_minute_hours: u32,
    #[serde(default = "seven")]
    pub metrics_hour_days: u32,
    /// Finished activities and history.
    #[serde(default = "thirty")]
    pub finished_days: u32,
    /// Commands, remote commands and resolved attention items.
    #[serde(default = "thirty")]
    pub audit_days: u32,
    /// An activity unknown for this long leaves the active list.
    #[serde(default = "seven")]
    pub unknown_days: u32,
}

fn thirty() -> u32 {
    30
}
fn twenty_four() -> u32 {
    24
}
fn seven() -> u32 {
    7
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            metrics_raw_minutes: 30,
            metrics_minute_hours: 24,
            metrics_hour_days: 7,
            finished_days: 30,
            audit_days: 30,
            unknown_days: 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Leases {
    #[serde(default = "grace")]
    pub disconnected_grace_s: u32,
}
fn grace() -> u32 {
    120
}
impl Default for Leases {
    fn default() -> Self {
        Self {
            disconnected_grace_s: 120,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Reconcile {
    #[serde(default = "safety")]
    pub safety_interval_s: u32,
}
fn safety() -> u32 {
    600
}
impl Default for Reconcile {
    fn default() -> Self {
        Self {
            safety_interval_s: 600,
        }
    }
}

/// An activity whose owner or parent ended is an orphan after this long.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Orphans {
    #[serde(default = "orphan_grace")]
    pub grace_s: u32,
}
fn orphan_grace() -> u32 {
    300
}
impl Default for Orphans {
    fn default() -> Self {
        Self { grace_s: 300 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandSettings {
    #[serde(default = "approval_ttl")]
    pub approval_ttl_s: u32,
    #[serde(default = "settle")]
    pub settle_timeout_s: u32,
    /// How long a preview can still be executed.
    #[serde(default = "preview_ttl")]
    pub preview_ttl_s: u32,
}
fn preview_ttl() -> u32 {
    300
}
fn approval_ttl() -> u32 {
    3600
}
fn settle() -> u32 {
    30
}
impl Default for CommandSettings {
    fn default() -> Self {
        Self {
            approval_ttl_s: 3600,
            settle_timeout_s: 30,
            preview_ttl_s: 300,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionSettings {
    #[serde(default = "request_timeout")]
    pub request_timeout_ms: u32,
}
fn request_timeout() -> u32 {
    1000
}
impl Default for AdmissionSettings {
    fn default() -> Self {
        Self {
            request_timeout_ms: 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResourceSettings {
    /// List the listening processes no activity claims, as observed
    /// activities of the provider `ports`: the ports programs outside iii
    /// open. On by default; `false` hides them.
    #[serde(default = "listeners_shown")]
    pub show_unmanaged_listeners: bool,
    /// Seconds between samples while nobody watches but something runs (§6.1).
    #[serde(default = "sample_interval")]
    pub sample_interval_s: u32,
    /// Seconds between samples while the Console watches.
    #[serde(default = "sample_interval_observed")]
    pub sample_interval_observed_s: u32,
    /// Where the day of the costs and their budgets starts, in minutes east of
    /// UTC. Empty: at midnight on this machine's clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_offset_minutes: Option<i32>,
    /// When something is shown as heavy, of iii or outside it (display only:
    /// nothing acts on it).
    #[serde(default)]
    pub heavy: HeavySettings,
    /// The heavy processes outside iii.
    #[serde(default)]
    pub outside: OutsideSettings,
}

/// What makes work, a process or a container "heavy": either limit, over the
/// average of its last two samples. The control plane never acts on these
/// numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HeavySettings {
    /// Percent of one core.
    #[serde(default = "heavy_cpu")]
    pub cpu_percent: f64,
    /// Percent of the machine's memory.
    #[serde(default = "heavy_memory")]
    pub memory_percent: f64,
}
fn heavy_cpu() -> f64 {
    80.0
}
fn heavy_memory() -> f64 {
    10.0
}
impl Default for HeavySettings {
    fn default() -> Self {
        Self {
            cpu_percent: 80.0,
            memory_percent: 10.0,
        }
    }
}

/// How the heavy processes outside iii are listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OutsideSettings {
    /// At most this many rows, the heaviest first.
    #[serde(default = "outside_rows")]
    pub max_rows: u32,
    /// Limits of an entry from before `heavy`: read, never written
    /// ([`PolicyConfig::upgrade`]).
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    cpu_percent: Option<f64>,
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    memory_percent: Option<f64>,
}
fn outside_rows() -> u32 {
    10
}
impl Default for OutsideSettings {
    fn default() -> Self {
        Self {
            max_rows: 10,
            cpu_percent: None,
            memory_percent: None,
        }
    }
}
fn listeners_shown() -> bool {
    true
}
fn sample_interval() -> u32 {
    30
}
fn sample_interval_observed() -> u32 {
    5
}
impl Default for ResourceSettings {
    fn default() -> Self {
        Self {
            show_unmanaged_listeners: true,
            sample_interval_s: 30,
            sample_interval_observed_s: 5,
            day_offset_minutes: None,
            heavy: HeavySettings::default(),
            outside: OutsideSettings::default(),
        }
    }
}

/// The grants the person gives the iii cloud (§7.10). All off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FederationSettings {
    #[serde(default)]
    pub sharing: bool,
    /// `off`, `respond` or `respond_and_control`.
    #[serde(default = "off")]
    pub remote_commands: String,
    #[serde(default)]
    pub accept_work: AcceptWorkSettings,
    /// The chat from iii cloud (company view §3): its own switch, apart from `accept_work`.
    #[serde(default)]
    pub chat: bool,
    #[serde(default)]
    pub fleet_budgets: bool,
    #[serde(default)]
    pub history_sync: bool,
    /// Seconds after which an allowance from iii cloud no longer limits anything.
    #[serde(default = "stale_s")]
    pub fleet_budgets_stale_s: u32,
    /// Milliseconds the view waits for more changes before it is announced.
    #[serde(default = "debounce_ms")]
    pub debounce_ms: u32,
    /// Seconds a command may be past its `expires_at` and still be taken
    /// (the two clocks differ a little).
    #[serde(default = "clock_skew_s")]
    pub clock_skew_s: u32,
}
fn debounce_ms() -> u32 {
    2000
}
fn clock_skew_s() -> u32 {
    60
}
fn stale_s() -> u32 {
    900
}
fn off() -> String {
    "off".into()
}

impl Default for FederationSettings {
    fn default() -> Self {
        Self {
            sharing: false,
            remote_commands: off(),
            accept_work: AcceptWorkSettings::default(),
            chat: false,
            fleet_budgets: false,
            history_sync: false,
            fleet_budgets_stale_s: stale_s(),
            debounce_ms: debounce_ms(),
            clock_skew_s: clock_skew_s(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AcceptWorkSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Every kind of iii cloud's contract, connected now or not: `kinds` is not read.
    #[serde(default)]
    pub all: bool,
    /// The kinds the person chose.
    #[serde(default)]
    pub kinds: Vec<String>,
}

/// One channel of "needs you" (§1.7). Off until the person turns it on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelSettings {
    #[serde(default)]
    pub enabled: bool,
    /// The kinds of item it receives: `approval`, `question`, `action_required`,
    /// `failure`, `orphan`.
    #[serde(default = "channel_kinds")]
    pub kinds: Vec<String>,
}
fn channel_kinds() -> Vec<String> {
    vec!["approval".into(), "question".into()]
}

impl Default for ChannelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            kinds: channel_kinds(),
        }
    }
}

/// The live policy, swapped when the entry changes.
pub type SharedPolicy = Arc<RwLock<PolicyConfig>>;

pub fn current(shared: &SharedPolicy) -> PolicyConfig {
    shared.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn entry_spec() -> EntrySpec {
    EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: PolicyConfig::json_schema(),
        default_value: PolicyConfig::default().to_json(),
    }
}

/// Registers the entry (the defaults seed it only when nothing is stored),
/// then reads it. A stored value without `contract: 1`, or one that does not
/// parse, is replaced by the defaults, once, with a log line.
pub async fn load(iii: &IIIClient) -> Result<PolicyConfig, String> {
    iii_config_client::ensure(iii, &entry_spec(), None).await?;
    match iii_config_client::fetch(iii, config_id()).await? {
        None => Ok(PolicyConfig::default()),
        Some(value) => match PolicyConfig::from_json(&value) {
            Ok(mut config) => {
                if config.upgrade() {
                    tracing::info!(
                        entry = config_id(),
                        defaults = DEFAULTS,
                        "the stored control-plane configuration follows the new defaults"
                    );
                    if let Err(error) = set(iii, config.to_json()).await {
                        tracing::warn!(%error, "could not store the upgraded control-plane configuration");
                    }
                }
                Ok(config)
            }
            Err(why) => {
                tracing::warn!(
                    entry = config_id(),
                    %why,
                    "the stored control-plane configuration is not usable; replacing it with the defaults"
                );
                if let Err(error) = replace_with_defaults(iii).await {
                    tracing::warn!(%error, "could not store the default control-plane configuration");
                }
                Ok(PolicyConfig::default())
            }
        },
    }
}

async fn replace_with_defaults(iii: &IIIClient) -> Result<(), iii_sdk::Error> {
    set(iii, PolicyConfig::default().to_json()).await
}

async fn set(iii: &IIIClient, value: Value) -> Result<(), iii_sdk::Error> {
    iii.call(
        iii_sdk::CallRequest {
            function_id: "configuration::set".into(),
            payload: json!({ "id": config_id(), "value": value }),
            action: None,
            timeout_ms: Some(5_000),
        }
        .namespace("default"),
    )
    .await
    .map(|_| ())
}

/// Stores the configuration entry and makes it the one in force. For the
/// changes this worker makes itself (what is shared); a person's edit of the
/// entry arrives through [`bind_reload`].
pub async fn store(ctx: &Ctx, config: &PolicyConfig) -> Result<(), iii_sdk::Error> {
    ctx.iii
        .call(
            iii_sdk::CallRequest {
                function_id: "configuration::set".into(),
                payload: json!({ "id": config_id(), "value": config.to_json() }),
                action: None,
                timeout_ms: Some(5_000),
            }
            .namespace("default"),
        )
        .await?;
    *ctx.policy.write().unwrap_or_else(|e| e.into_inner()) = config.clone();
    Ok(())
}

/// Reads the entry again and swaps the policy in force; the one it read, when
/// there is one. An invalid value keeps the previous policy.
pub async fn reload(iii: &IIIClient, shared: &SharedPolicy) -> Option<PolicyConfig> {
    match iii_config_client::fetch(iii, config_id()).await {
        Ok(Some(value)) => match PolicyConfig::from_json(&value) {
            Ok(next) => {
                let mut live = shared.write().unwrap_or_else(|e| e.into_inner());
                if *live != next {
                    *live = next.clone();
                    tracing::info!("control-plane configuration reloaded");
                }
                Some(next)
            }
            Err(why) => {
                tracing::error!(%why, "invalid control-plane configuration; keeping the previous one");
                None
            }
        },
        Ok(None) => None,
        Err(error) => {
            tracing::error!(%error, "control-plane configuration reload failed; keeping the previous one");
            None
        }
    }
}

/// Follows `configuration::on-updated` for this entry.
pub fn bind_reload(iii: &Arc<IIIClient>, ctx: &Arc<Ctx>) -> iii_config_client::Reload {
    let ctx = ctx.clone();
    iii_config_client::on_change(
        iii,
        config_id(),
        RELOAD_FN_ID,
        "Internal: re-read the control-plane configuration after an operator change.",
        move || {
            let ctx = ctx.clone();
            async move { crate::federation::reload(&ctx).await }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_have_no_limits_and_only_notify() {
        let config = PolicyConfig::default();
        assert_eq!(config.contract, 1);
        assert_eq!(config.budgets, Budgets::default());
        assert!(
            config
                .policies
                .iter()
                .all(|p| matches!(p.action.as_str(), "notify" | "ask"))
        );
        assert_eq!(config.classes[0].class, "build");
        assert_eq!(config.federation.remote_commands, "off");
        assert!(!config.federation.sharing);
        assert_eq!(config.priorities[0], "interactive");
    }

    /// D-45: an entry seeded whole before the ports showed by default holds
    /// the old `false`, which nobody chose: it follows the new default once.
    /// An entry of today's defaults keeps the person's `false`.
    #[test]
    fn an_entry_seeded_with_the_old_defaults_shows_the_ports() {
        let mut old = PolicyConfig::from_json(
            &json!({ "contract": 1, "resources": { "show_unmanaged_listeners": false } }),
        )
        .unwrap();
        assert_eq!(old.defaults, 1);
        assert!(old.upgrade(), "it is stored again");
        assert!(old.resources.show_unmanaged_listeners);
        assert_eq!(old.to_json()["defaults"], DEFAULTS);
        assert!(!old.upgrade(), "once");

        let mut chosen = PolicyConfig::from_json(&json!({
            "contract": 1, "defaults": DEFAULTS,
            "resources": { "show_unmanaged_listeners": false },
        }))
        .unwrap();
        assert!(!chosen.upgrade());
        assert!(!chosen.resources.show_unmanaged_listeners);
        assert!(!PolicyConfig::default().upgrade());
    }

    /// An entry seeded whole held the day of UTC, which nobody chose: its day
    /// is now this machine's. One the person set stays, UTC too.
    #[test]
    fn the_day_of_the_costs_leaves_utc_unless_the_person_chose_it() {
        let day = |defaults: u32, minutes: i32| {
            let mut entry = PolicyConfig::from_json(&json!({
                "contract": 1, "defaults": defaults,
                "resources": { "day_offset_minutes": minutes },
            }))
            .unwrap();
            entry.upgrade();
            entry.resources.day_offset_minutes
        };
        assert_eq!(day(3, 0), None);
        assert_eq!(day(3, -180), Some(-180));
        assert_eq!(day(DEFAULTS, 0), Some(0));
        assert_eq!(PolicyConfig::default().resources.day_offset_minutes, None);
    }

    /// SPEC, "O que está fora do iii": the ports programs outside iii open
    /// show unless the person turns them off, an entry without the key too.
    #[test]
    fn the_ports_nobody_owns_show_unless_turned_off() {
        assert!(PolicyConfig::default().resources.show_unmanaged_listeners);
        let without = PolicyConfig::from_json(
            &json!({ "contract": 1, "resources": { "sample_interval_s": 30 } }),
        )
        .unwrap();
        assert!(without.resources.show_unmanaged_listeners);
        let off = PolicyConfig::from_json(
            &json!({ "contract": 1, "resources": { "show_unmanaged_listeners": false } }),
        )
        .unwrap();
        assert!(!off.resources.show_unmanaged_listeners);
    }

    /// A configuration stored before the heavy-process keys existed gets
    /// their defaults.
    #[test]
    fn heavy_process_keys_default_when_missing() {
        let old = PolicyConfig::from_json(
            &json!({ "contract": 1, "resources": { "outside": { "max_rows": 3 } } }),
        )
        .unwrap();
        assert_eq!(old.resources.outside.max_rows, 3);
        assert_eq!(old.resources.heavy, HeavySettings::default());
        assert_eq!(PolicyConfig::default().resources.outside.max_rows, 10);
    }

    /// 5.5: the limits were of the processes outside iii only. One the person
    /// changed now holds for everything; the old default does not.
    #[test]
    fn a_limit_the_person_changed_moves_to_heavy() {
        let upgraded = |outside: Value| {
            let mut old = PolicyConfig::from_json(
                &json!({ "contract": 1, "defaults": 2, "resources": { "outside": outside } }),
            )
            .unwrap();
            assert!(old.upgrade());
            let stored = old.to_json();
            assert_eq!(stored["resources"]["outside"], json!({ "max_rows": 4 }));
            assert_eq!(PolicyConfig::from_json(&stored).unwrap(), old);
            old.resources.heavy
        };
        let seeded = json!({ "cpu_percent": 50.0, "memory_percent": 10.0, "max_rows": 4 });
        assert_eq!(upgraded(seeded), HeavySettings::default());
        let changed = json!({ "cpu_percent": 120.0, "memory_percent": 25.0, "max_rows": 4 });
        assert_eq!(
            upgraded(changed),
            HeavySettings {
                cpu_percent: 120.0,
                memory_percent: 25.0
            }
        );
    }

    #[test]
    fn the_defaults_round_trip_through_json() {
        let json = PolicyConfig::default().to_json();
        assert_eq!(
            PolicyConfig::from_json(&json).unwrap(),
            PolicyConfig::default()
        );
    }

    #[test]
    fn an_entry_without_the_marker_is_the_old_ones() {
        let old = json!({ "summaries": { "enabled": true } });
        assert!(PolicyConfig::from_json(&old).is_err());
        assert!(PolicyConfig::from_json(&json!({ "contract": 2 })).is_err());
    }

    #[test]
    fn a_partial_entry_with_the_marker_gets_defaults_for_the_rest() {
        let config =
            PolicyConfig::from_json(&json!({ "contract": 1, "retention": { "finished_days": 3 } }))
                .unwrap();
        assert_eq!(config.retention.finished_days, 3);
        assert_eq!(config.retention.audit_days, 30);
        assert_eq!(config.policies, default_policies());
    }

    #[test]
    fn the_schema_describes_the_marker() {
        let schema = PolicyConfig::json_schema();
        assert!(schema["properties"]["contract"].is_object());
    }
}
