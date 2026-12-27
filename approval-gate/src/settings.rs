//! Per-session settings: `approval_settings/<session_id>`, created
//! lazily on first mutation only (approval-gate.md § State lifecycle).
//! Reads never write — the *effective* settings are the stored record
//! when one exists, else the configuration defaults computed in memory.

use iii_sdk::IIIClient;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::config::WorkerConfig;
use crate::error::ApprovalError;
use crate::functions::Deps;
use crate::permissions::split_namespace_pattern;
use crate::state;
use crate::types::{
    AlwaysAllowEntry, ApprovalSettings, GrantedBy, SettingsChangedEvent, SettingsSource, now_ms,
    validate_id,
};

pub const SETTINGS_SCOPE: &str = "approval_settings";

/// Held from a mutation's read to its write. Two at once would both start
/// from the same record, and the second write would take the first one back:
/// an "always allow" on its way brought back the mode of before a new pick.
/// One lock for all sessions: mutations are human-driven and rare.
static WRITES: Mutex<()> = Mutex::const_new(());

/// Tolerant parse: missing fields fall back to their defaults (serde
/// `#[serde(default)]` on every field); a non-object or unparseable value
/// is treated as no record.
pub fn parse_settings(value: &Value) -> Option<ApprovalSettings> {
    if !value.is_object() {
        return None;
    }
    match serde_json::from_value::<ApprovalSettings>(value.clone()) {
        Ok(settings) => Some(settings),
        Err(e) => {
            tracing::warn!(error = %e, "unparseable approval_settings record; treating as absent");
            None
        }
    }
}

/// The in-memory settings a session with no stored record runs on:
/// configuration defaults, seed entries marked `granted_by: "seed"`.
pub fn seeded_from(cfg: &WorkerConfig, granted_at: i64) -> ApprovalSettings {
    ApprovalSettings {
        mode: cfg.default_mode,
        always_allow: cfg
            .auto_allow_seed()
            .iter()
            .map(|pattern| {
                let (namespace, function_id) = split_namespace_pattern(pattern);
                AlwaysAllowEntry {
                    namespace: namespace.map(str::to_string),
                    function_id: function_id.to_string(),
                    granted_at,
                    granted_by: GrantedBy::Seed,
                }
            })
            .collect(),
        approved_always: Vec::new(),
        limits_ask: false,
        mode_set_at: 0,
    }
}

pub fn effective(
    stored: Option<ApprovalSettings>,
    cfg: &WorkerConfig,
) -> (ApprovalSettings, SettingsSource) {
    match stored {
        Some(settings) => (settings, SettingsSource::Stored),
        None => (seeded_from(cfg, 0), SettingsSource::Defaults),
    }
}

/// Hot-path read for the gate: any failure (state outage, absent record,
/// garbage) degrades to `None` → configuration defaults. Safe because the
/// default mode never widens beyond what the deployment configured.
pub async fn read_tolerant(iii: &IIIClient, session_id: &str) -> Option<ApprovalSettings> {
    let reply = state::get(iii, SETTINGS_SCOPE, session_id).await;
    match reply {
        Ok(value) => parse_settings(&value),
        Err(e) => {
            tracing::warn!(session_id, error = %e, "settings read failed; using defaults");
            None
        }
    }
}

/// Strict read for mutations: a state outage is an error — re-seeding
/// over an unreadable record would clobber it.
pub async fn read_strict(
    iii: &IIIClient,
    session_id: &str,
) -> Result<Option<ApprovalSettings>, ApprovalError> {
    let reply = state::get(iii, SETTINGS_SCOPE, session_id)
        .await
        .map_err(|e| ApprovalError::StateUnavailable(format!("settings read failed: {e}")))?;
    Ok(parse_settings(&reply))
}

/// Change a session's settings: every mutation goes through here, one after
/// the other. The first one materializes the record from the current defaults,
/// then applies the mutation; from then on the stored record wins (a later
/// seed change does not retroactively edit it). The whole record is written in
/// one `state::set`. A mutation that leaves the stored record as it was writes
/// nothing; every other one calls `approval::on-settings-changed`.
pub async fn change<F>(
    deps: &Deps,
    session_id: &str,
    mutate: F,
) -> Result<ApprovalSettings, ApprovalError>
where
    F: FnOnce(ApprovalSettings, i64) -> ApprovalSettings,
{
    validate_id("session_id", session_id)?;
    let cfg = deps.config().await;
    let one_at_a_time = WRITES.lock().await;
    let now = now_ms();
    let stored = read_strict(&deps.iii, session_id).await?;
    let base = stored.clone().unwrap_or_else(|| seeded_from(&cfg, now));
    let next = mutate(base, now);
    if stored.as_ref() != Some(&next) {
        let written = state::set(
            &deps.iii,
            SETTINGS_SCOPE,
            session_id,
            serde_json::to_value(&next).unwrap_or(Value::Null),
        )
        .await;
        drop(one_at_a_time);
        // Also when it failed: a write without an answer may have been made.
        say_changed(deps, session_id, now).await;
        written
            .map_err(|e| ApprovalError::StateUnavailable(format!("settings write failed: {e}")))?;
    }
    Ok(next)
}

/// Drop the stored record (the session reverts to configuration
/// defaults). Returns whether a record existed.
pub async fn clear(deps: &Deps, session_id: &str) -> Result<bool, ApprovalError> {
    validate_id("session_id", session_id)?;
    let one_at_a_time = WRITES.lock().await;
    let removed = state::delete(&deps.iii, SETTINGS_SCOPE, session_id).await;
    drop(one_at_a_time);
    if !removed.as_ref().is_ok_and(Value::is_null) {
        say_changed(deps, session_id, now_ms()).await;
    }
    let old = removed
        .map_err(|e| ApprovalError::StateUnavailable(format!("settings delete failed: {e}")))?;
    Ok(!old.is_null())
}

async fn say_changed(deps: &Deps, session_id: &str, changed_at: i64) {
    deps.sink
        .settings_changed(&SettingsChangedEvent {
            session_id: session_id.to_string(),
            changed_at,
        })
        .await;
}

/// Idempotent append keyed on exact `(namespace, function_id)` (prior art:
/// add-always-allow.ts) — returns a new list, never mutates.
pub fn with_grant(
    entries: &[AlwaysAllowEntry],
    namespace: Option<&str>,
    function_id: &str,
    granted_at: i64,
) -> Vec<AlwaysAllowEntry> {
    if entries
        .iter()
        .any(|e| (e.namespace.as_deref(), e.function_id.as_str()) == (namespace, function_id))
    {
        return entries.to_vec();
    }
    let mut next = entries.to_vec();
    next.push(AlwaysAllowEntry {
        namespace: namespace.map(str::to_string),
        function_id: function_id.to_string(),
        granted_at,
        granted_by: GrantedBy::UserClick,
    });
    next
}

/// Remove by exact `(namespace, function_id)`; absent entries are a no-op.
/// Seed entries are removable like any other — the stored record overrides
/// the deployment seed from first mutation on.
pub fn without_grant(
    entries: &[AlwaysAllowEntry],
    namespace: Option<&str>,
    function_id: &str,
) -> Vec<AlwaysAllowEntry> {
    entries
        .iter()
        .filter(|e| (e.namespace.as_deref(), e.function_id.as_str()) != (namespace, function_id))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PermissionMode;
    use serde_json::json;

    fn defaults_with_seed() -> WorkerConfig {
        WorkerConfig {
            default_mode: PermissionMode::Auto,
            rules: vec![
                json!({ "function": "state::get", "action": "allow", "modes": ["auto"] }),
                json!({
                    "function": "engine::functions::list",
                    "action": "allow",
                    "modes": ["auto"]
                }),
            ],
            grant_reask_limit: crate::config::default_grant_reask_limit(),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn effective_prefers_stored_record() {
        let stored = ApprovalSettings {
            mode: PermissionMode::Full,
            ..Default::default()
        };
        let (settings, source) = effective(Some(stored.clone()), &defaults_with_seed());
        assert_eq!(settings, stored);
        assert_eq!(source, SettingsSource::Stored);
    }

    #[test]
    fn effective_seeds_from_defaults_when_no_record() {
        let (settings, source) = effective(None, &defaults_with_seed());
        assert_eq!(source, SettingsSource::Defaults);
        assert_eq!(settings.mode, PermissionMode::Auto);
        assert_eq!(settings.always_allow.len(), 2);
        assert!(
            settings
                .always_allow
                .iter()
                .all(|e| e.granted_by == GrantedBy::Seed)
        );
        assert!(settings.approved_always.is_empty());
    }

    #[test]
    fn parse_settings_rejects_non_objects() {
        assert!(parse_settings(&Value::Null).is_none());
        assert!(parse_settings(&json!("garbage")).is_none());
        assert!(parse_settings(&json!({})).is_some());
    }

    #[test]
    fn with_grant_is_idempotent_on_function_id() {
        let one = with_grant(&[], None, "shell::run", 10);
        let two = with_grant(&one, None, "shell::run", 20);
        assert_eq!(one, two);
        assert_eq!(two.len(), 1);
        assert_eq!(two[0].granted_at, 10);
        assert_eq!(two[0].granted_by, GrantedBy::UserClick);
    }

    #[test]
    fn without_grant_removes_and_tolerates_absent() {
        let list = with_grant(&[], None, "shell::run", 10);
        assert!(without_grant(&list, None, "shell::run").is_empty());
        assert_eq!(without_grant(&list, None, "other::fn"), list);
    }

    #[test]
    fn grants_dedup_and_remove_by_namespace_and_id() {
        let two = with_grant(
            &with_grant(&[], Some("laptop"), "shell::run", 10),
            None,
            "shell::run",
            20,
        );
        assert_eq!(two.len(), 2);
        assert_eq!(with_grant(&two, Some("laptop"), "shell::run", 30), two);
        assert_eq!(
            without_grant(&two, Some("laptop"), "shell::run"),
            vec![two[1].clone()]
        );
    }

    #[test]
    fn seeds_split_the_namespace_qualifier() {
        let cfg = WorkerConfig {
            rules: vec![
                json!({ "function": "laptop/web::fetch", "action": "allow", "modes": ["auto"] }),
            ],
            ..defaults_with_seed()
        };
        let e = &seeded_from(&cfg, 0).always_allow[0];
        assert_eq!(
            (e.namespace.as_deref(), e.function_id.as_str()),
            (Some("laptop"), "web::fetch")
        );
    }
}
