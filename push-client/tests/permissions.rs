//! The agent permission files: the repo-root policy the harness loads and
//! this worker's own copy agree on push-client's functions.

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct PermissionFile {
    rules: Vec<Value>,
}

#[derive(Debug, PartialEq)]
enum Decision {
    Allow,
    Deny,
    NeedsApproval,
}

/// First match wins; `!` denies; a `*` globs.
fn decision(rules: &[Value], function_id: &str) -> Decision {
    for rule in rules.iter().filter_map(Value::as_str) {
        let (deny, pattern) = rule
            .strip_prefix('!')
            .map_or((false, rule), |pattern| (true, pattern));
        let matches = match pattern.split_once('*') {
            None => pattern == function_id,
            Some((prefix, suffix)) => {
                function_id.starts_with(prefix) && function_id.ends_with(suffix)
            }
        };
        if matches {
            return if deny {
                Decision::Deny
            } else {
                Decision::Allow
            };
        }
    }
    Decision::NeedsApproval
}

// Prevents: an agent reading every device's sender secret and key through
// the state accessors the namespace claim registers (review item 1), or
// re-pointing or removing the owner's devices (review item 2).
#[test]
fn both_policies_deny_the_state_accessors_and_device_changes_to_agents() {
    for (name, text) in [
        ("root", include_str!("../../iii-permissions.yaml")),
        ("push-client", include_str!("../iii-permissions.yaml")),
    ] {
        let policy: PermissionFile = serde_yaml_ng::from_str(text).unwrap();
        for (function_id, expected) in [
            ("push-client::state::get", Decision::Deny),
            ("push-client::state::list", Decision::Deny),
            ("push-client::state::compare-and-set", Decision::Deny),
            ("push-client::devices::register", Decision::Deny),
            ("push-client::devices::remove", Decision::Deny),
            ("push-client::deliver", Decision::Deny),
            ("push-client::on-device-changed", Decision::Deny),
            ("push-client::on-config-change", Decision::Deny),
            ("push-client::devices::list", Decision::Allow),
            ("push-client::stats", Decision::Allow),
            ("push-client::send", Decision::NeedsApproval),
            ("push-client::test", Decision::NeedsApproval),
        ] {
            assert_eq!(
                decision(&policy.rules, function_id),
                expected,
                "{name}: {function_id}"
            );
        }
    }
}
