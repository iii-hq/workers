//! Per-session settings: `approval_settings/<session_id>`, created
//! lazily on first mutation only (approval-gate.md § State lifecycle).
//! Reads never write — the *effective* settings are the stored record
//! when one exists (see [`effective`] for the one thing left out of it),
//! else the configuration defaults computed in memory.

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
        event_id: None,
    }
}

/// What the session runs on. In a stored record a seed does not count while
/// the rule that allows its pattern in auto mode has `args`
/// ([`WorkerConfig::auto_allow_limited`]); a person's own entry always does.
pub fn effective(
    stored: Option<ApprovalSettings>,
    cfg: &WorkerConfig,
) -> (ApprovalSettings, SettingsSource) {
    match stored {
        Some(mut settings) => {
            let is_seed = |e: &AlwaysAllowEntry| e.granted_by == GrantedBy::Seed;
            if settings.always_allow.iter().any(is_seed) {
                let limited = cfg.auto_allow_limited();
                settings.always_allow.retain(|e| {
                    let id = (e.namespace.as_deref(), e.function_id.as_str());
                    !is_seed(e) || !limited.iter().any(|p| split_namespace_pattern(p) == id)
                });
            }
            (settings, SettingsSource::Stored)
        }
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
/// seed change does not retroactively edit it). Seeds that no longer count
/// are dropped as in [`effective`]. The whole record is written in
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
    let base = match stored.clone() {
        // Without the seeds that no longer count: one of them would swallow
        // a person's grant for the same function.
        Some(stored) => effective(Some(stored), &cfg).0,
        None => seeded_from(&cfg, now),
    };
    let mut next = mutate(base, now);
    if stored.as_ref() != Some(&next) {
        let event = record_change(session_id, &mut next, now);
        let written = state::set(
            &deps.iii,
            SETTINGS_SCOPE,
            session_id,
            serde_json::to_value(&next).unwrap_or(Value::Null),
        )
        .await;
        // A lost reply can hide a committed write. Check its id before announcing it.
        let committed = written.is_ok()
            || read_strict(&deps.iii, session_id)
                .await
                .is_ok_and(|held| held.is_some_and(|s| s.event_id == next.event_id));
        drop(one_at_a_time);
        if committed {
            deps.sink.settings_changed(&event).await;
        }
        written
            .map_err(|e| ApprovalError::StateUnavailable(format!("settings write failed: {e}")))?;
    }
    Ok(next)
}

/// Stamp the record once, before the write. Delivery never allocates an id.
fn record_change(
    session_id: &str,
    next: &mut ApprovalSettings,
    changed_at: i64,
) -> SettingsChangedEvent {
    let event_id = uuid::Uuid::new_v4().to_string();
    next.event_id = Some(event_id.clone());
    SettingsChangedEvent {
        event_id,
        session_id: session_id.to_string(),
        changed_at,
    }
}

/// Drop the stored record (the session reverts to configuration
/// defaults). Returns whether a record existed.
pub async fn clear(deps: &Deps, session_id: &str) -> Result<bool, ApprovalError> {
    validate_id("session_id", session_id)?;
    let one_at_a_time = WRITES.lock().await;
    // Keep the old record in case the delete succeeds but its reply is lost.
    let before = state::get(&deps.iii, SETTINGS_SCOPE, session_id).await;
    let removed = state::delete(&deps.iii, SETTINGS_SCOPE, session_id).await;
    let deleted = if let Ok(old) = &removed {
        Some(old)
    } else if state::get(&deps.iii, SETTINGS_SCOPE, session_id)
        .await
        .is_ok_and(|v| v.is_null())
    {
        before.as_ref().ok()
    } else {
        None
    };
    drop(one_at_a_time);
    if let Some(old) = deleted.filter(|v| !v.is_null()) {
        deps.sink
            .settings_changed(&cleared(session_id, old, now_ms()))
            .await;
    }
    let old = removed
        .map_err(|e| ApprovalError::StateUnavailable(format!("settings delete failed: {e}")))?;
    Ok(!old.is_null())
}

fn cleared(session_id: &str, old: &Value, changed_at: i64) -> SettingsChangedEvent {
    // Each stored revision can be removed once. Earlier gates wrote no id.
    let revision = old["event_id"]
        .as_str()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .unwrap_or_else(uuid::Uuid::new_v4);
    SettingsChangedEvent {
        event_id: format!("clear:{revision}"),
        session_id: session_id.to_string(),
        changed_at,
    }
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

    #[test]
    fn changes_in_one_millisecond_have_distinct_ids_even_after_a_clear() {
        let mut record = parse_settings(&json!({"mode": "auto"})).unwrap();
        assert_eq!(record.event_id, None);
        record.limits_ask = true;
        let first = record_change("s", &mut record, 42);
        assert_eq!(record.event_id.as_ref(), Some(&first.event_id));
        record.limits_ask = false;
        let second = record_change("s", &mut record, 42);
        let old = json!(record);
        let deletion = cleared("s", &old, 42);
        assert_eq!(deletion.event_id, cleared("s", &old, 43).event_id);
        let mut fresh = ApprovalSettings::default();
        let third = record_change("s", &mut fresh, 42);
        let again = cleared("s", &json!(fresh), 42);
        let mut ids = std::collections::HashSet::new();
        for event in [first, second, deletion, third, again] {
            assert_eq!(event.changed_at, 42);
            assert!(ids.insert(event.event_id));
        }
    }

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

    fn entry(pattern: &str, granted_by: GrantedBy) -> AlwaysAllowEntry {
        let (namespace, function_id) = split_namespace_pattern(pattern);
        AlwaysAllowEntry {
            namespace: namespace.map(str::to_string),
            function_id: function_id.to_string(),
            granted_at: 10,
            granted_by,
        }
    }

    /// What of `stored` still counts under `rules`.
    fn honoured(stored: &[AlwaysAllowEntry], rules: Vec<Value>) -> Vec<AlwaysAllowEntry> {
        let cfg = WorkerConfig {
            rules,
            ..WorkerConfig::default()
        };
        let stored = ApprovalSettings {
            always_allow: stored.to_vec(),
            approved_always: stored.to_vec(),
            ..Default::default()
        };
        let (settings, source) = effective(Some(stored.clone()), &cfg);
        assert_eq!(source, SettingsSource::Stored);
        assert_eq!(settings.approved_always, stored.approved_always);
        settings.always_allow
    }

    fn auto_allow(function: &str) -> Value {
        json!({ "function": function, "action": "allow", "modes": ["auto"] })
    }

    fn limited_allow(function: &str) -> Value {
        json!({ "function": function, "action": "allow", "modes": ["auto"],
                "args": { "cmd": { "matches": "^ls" } } })
    }

    /// Trust a session copied from the configuration gives way to an
    /// auto-mode allow for the same pattern that limits the arguments.
    #[test]
    fn a_stored_seed_yields_to_a_rule_with_args() {
        let stored = [
            entry("shell::exec", GrantedBy::Seed),
            entry("laptop/shell::exec", GrantedBy::Seed),
            entry("state::get", GrantedBy::Seed),
        ];
        let limited = vec![
            limited_allow("shell::exec"),
            limited_allow("laptop/shell::exec"),
            auto_allow("state::get"),
        ];
        assert_eq!(honoured(&stored, limited), stored[2..]);
        // The namespace is part of the pattern.
        let limited = vec![limited_allow("shell::exec")];
        assert_eq!(honoured(&stored, limited), stored[1..]);

        // It counts while a rule without `args` stands beside it, and when
        // the list has no rule for it.
        let any = vec![limited_allow("shell::exec"), auto_allow("shell::exec")];
        assert_eq!(honoured(&stored, any), stored);
        assert_eq!(honoured(&stored, vec![]), stored);
        // A person's own entry always does.
        let clicked = [entry("shell::exec", GrantedBy::UserClick)];
        assert_eq!(
            honoured(&clicked, vec![limited_allow("shell::exec")]),
            clicked
        );
    }

    /// A rule without `modes` applies in auto mode as well; one for the other
    /// modes alone does not.
    #[test]
    fn a_stored_seed_yields_to_a_rule_with_args_and_no_modes() {
        let stored = [entry("shell::exec", GrantedBy::Seed)];
        let with_modes = |modes: Value| {
            let mut rule = limited_allow("shell::exec");
            rule["modes"] = modes;
            rule
        };
        assert_eq!(honoured(&stored, vec![with_modes(Value::Null)]), []);
        let manual = with_modes(json!(["manual"]));
        assert_eq!(honoured(&stored, vec![manual]), stored);
        // It counts beside an auto-mode rule without `args`, as above.
        let any = vec![with_modes(Value::Null), auto_allow("shell::exec")];
        assert_eq!(honoured(&stored, any), stored);
    }

    /// A rule the gate cannot read may be one that limits the arguments.
    #[test]
    fn a_stored_seed_yields_to_a_rule_for_it_that_cannot_be_read() {
        let stored = [
            entry("shell::exec", GrantedBy::Seed),
            entry("state::get", GrantedBy::Seed),
        ];
        let misspelled = json!({ "function": "shell::exec", "action": "allow", "modes": ["auto"],
                                 "arg": { "cmd": { "matches": "^ls" } } });
        assert_eq!(
            honoured(&stored, vec![misspelled, auto_allow("state::get")]),
            stored[1..]
        );
    }

    /// Otherwise the seed, which no longer counts, would swallow the click.
    #[test]
    fn a_click_is_stored_where_a_seed_no_longer_counts() {
        let stored = [entry("shell::exec", GrantedBy::Seed)];
        let base = honoured(&stored, vec![limited_allow("shell::exec")]);
        let granted = with_grant(&base, None, "shell::exec", 20);
        assert_eq!(granted.len(), 1);
        assert_eq!(granted[0].granted_by, GrantedBy::UserClick);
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
