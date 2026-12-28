//! The published `devices::*` surface.

use std::collections::HashSet;

use devices::wire::catalog;

#[test]
fn ids_are_unique_namespaced_and_described() {
    let specs = catalog();
    let ids: HashSet<&str> = specs.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), specs.len(), "duplicate function id");
    for spec in &specs {
        assert!(spec.id.starts_with("devices::"), "{}", spec.id);
        assert!(!spec.description.is_empty(), "{}", spec.id);
    }
}

/// Nothing that runs a command of the caller's own, and nothing that hands out
/// where a pool is or what opens it.
#[test]
fn no_function_takes_a_command_or_tells_a_pools_address_or_token() {
    for spec in catalog() {
        let request = serde_json::to_value(&spec.request).unwrap();
        let response = serde_json::to_value(&spec.response).unwrap();
        for (schema, words) in [
            (
                &request,
                ["\"args\"", "\"command\"", "\"tool\"", "\"exec\""],
            ),
            (&response, ["\"token\"", "\"url\"", "\"lease\"", "\"udid\""]),
        ] {
            let text = schema["properties"].to_string() + &schema["definitions"].to_string();
            for word in words {
                assert!(!text.contains(word), "{}: {word}", spec.id);
            }
        }
    }
}
