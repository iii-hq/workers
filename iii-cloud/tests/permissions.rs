//! What an agent may call, in both policy files: first match wins, and each function that it may is named.

use iii_cloud::functions::catalog;
use serde_json::Value;

/// The rules of a policy file, in order.
fn rules(path: &str) -> Vec<String> {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let text = std::fs::read_to_string(&file).unwrap();
    let policy: Value = serde_yaml_ng::from_str(&text).unwrap();
    let rules = policy["rules"].as_array().unwrap();
    rules
        .iter()
        .filter_map(|r| r.as_str().map(str::to_owned))
        .filter(|r| r.contains("iii-cloud::"))
        .collect()
}

fn allowed(rules: &[String], id: &str) -> bool {
    let rule = rules.iter().find(|r| {
        let r = r.trim_start_matches('!');
        r == id
            || r.strip_suffix('*')
                .is_some_and(|start| id.starts_with(start))
    });
    rule.is_some_and(|r| !r.starts_with('!'))
}

#[test]
fn an_agent_reads_and_the_rest_is_the_persons() {
    for file in ["iii-permissions.yaml", "../iii-permissions.yaml"] {
        let rules = rules(file);
        let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
        for (id, may) in [
            ("iii-cloud::logs::said", true),
            ("iii-cloud::logs::lines", true),
            ("iii-cloud::version::changes", true),
            ("iii-cloud::version::file", true),
            ("iii-cloud::secret::generate", false),
            ("iii-cloud::clone", false),
            ("iii-cloud::folders", false),
            ("iii-cloud::promote", false),
        ] {
            assert!(ids.contains(&id), "{id} is registered");
            assert_eq!(allowed(&rules, id), may, "{file}: {id}");
        }
        // What says agents never call it is denied, whatever is added later.
        for spec in catalog() {
            if spec.description.contains("Agents never call it") {
                assert!(
                    !allowed(&rules, spec.function_id),
                    "{file}: {}",
                    spec.function_id
                );
            }
        }
    }
}

/// Approvals can be off, and then nobody reads the policy: the turn's own list is what stops it.
#[test]
fn a_fix_turn_is_denied_all_that_the_policy_denies() {
    let policy = iii_cloud::handoff::function_policy(iii_cloud::types::Intent::Fix);
    let deny = policy["deny"].as_array().unwrap();
    for file in ["iii-permissions.yaml", "../iii-permissions.yaml"] {
        let rules = rules(file);
        let denied: Vec<&str> = rules.iter().filter_map(|r| r.strip_prefix('!')).collect();
        assert!(denied.len() >= 30, "{file}: {denied:?}");
        for id in denied {
            assert!(deny.contains(&Value::from(id)), "{file}: {id}");
        }
    }
}
