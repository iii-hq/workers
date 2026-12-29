//! Public-contract tests. CI's validate_worker.py requires a non-empty
//! tests/ suite for source-changed workers; the deep per-builder coverage
//! lives in the unit tests under src/functions/, and the process mechanics
//! in src/gh.rs.

use github::config::Config;
use github::functions::{catalog, passthrough, pr};
use serde_json::json;

/// The engine injects `_caller_worker_id` into every payload; typed requests
/// must tolerate it (serde's default unknown-field behavior — pinned here so
/// nobody adds `deny_unknown_fields` and breaks every live call).
#[test]
fn requests_tolerate_engine_injected_metadata() {
    let r: pr::ListRequest = serde_json::from_value(json!({
        "repo": "o/r",
        "_caller_worker_id": "harness",
    }))
    .expect("live shape parses");
    assert_eq!(pr::list_args(&r)[..4], ["pr", "list", "-R", "o/r"]);

    let r: passthrough::ExecRequest = serde_json::from_value(json!({
        "args": ["--version"],
        "_caller_worker_id": "harness",
    }))
    .expect("live shape parses");
    assert_eq!(r.args, vec!["--version"]);
}

#[test]
fn config_defaults_are_the_documented_ones() {
    let c = Config::default();
    assert_eq!(c.gh_bin(), "gh");
    assert!(c.token.is_empty());
    assert_eq!(c.default_timeout_ms, 30_000);
    assert_eq!(c.max_timeout_ms, 120_000);
    assert_eq!(c.max_output_bytes, 1_048_576);
    assert_eq!(c.max_look_points_per_hour, 1_000);
    assert_eq!(c.webhooks.max_watch_days, 90);
    // With fewer the looks would wait most of the time.
    let of = |most: u64| Config::from_json(&json!({ "max_look_points_per_hour": most }));
    assert_eq!(of(100).unwrap().max_look_points_per_hour, 100);
    let why = of(99).unwrap_err().to_string();
    assert!(why.contains("max_look_points_per_hour"), "{why}");
}

#[test]
fn resolve_timeout_clamps_to_the_configured_max() {
    let c = Config::default();
    assert_eq!(c.resolve_timeout(None), 30_000);
    assert_eq!(c.resolve_timeout(Some(5)), 5);
    assert_eq!(c.resolve_timeout(Some(999_999)), 120_000);
}

/// `${NAME}` in the seed expands from the process env; untouched fields keep
/// their defaults; a missing file yields the full defaults.
#[test]
fn seed_loading_expands_env_and_defaults_the_rest() {
    const CHILD: &str = "III_EDITION_ENV_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "seed_loading_expands_env_and_defaults_the_rest",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("GH_CONTRACT_TOKEN_92AF", "sekrit")
            .output()
            .expect("start isolated test");
        assert!(
            output.status.success(),
            "isolated test failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "isolated test did not execute"
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(
        &path,
        "token: \"${GH_CONTRACT_TOKEN_92AF}\"\ndefault_timeout_ms: 1000\n",
    )
    .unwrap();
    let c = Config::load(path.to_str().unwrap()).unwrap();
    assert_eq!(c.token, "sekrit");
    assert_eq!(c.default_timeout_ms, 1000);
    assert_eq!(c.max_timeout_ms, 120_000);

    let c = Config::load(dir.path().join("nope.yaml").to_str().unwrap()).unwrap();
    assert_eq!(c.default_timeout_ms, 30_000);
}

#[test]
fn gh_bin_prefers_the_configured_path() {
    let c = Config {
        gh_executable: "/opt/homebrew/bin/gh".to_string(),
        ..Config::default()
    };
    assert_eq!(c.gh_bin(), "/opt/homebrew/bin/gh");
}

/// 32 curated functions + exec + api + info + 8 watching operations + 6 writes and 10 reads of the native UI + a branch and a commit + 6 to work on one pull request + 5 for comments + 1 for templates + 2 for the code + 8 for the pages of items. The exact ids and order are pinned in
/// tests/schemas.rs; this is the cheap headcount.
#[test]
fn catalog_covers_the_full_surface() {
    assert_eq!(catalog().len(), 84);
}

/// Every deny goes into the policy of each chat too, and one that denies an
/// event keeps the chat from observing it.
#[test]
fn no_rule_keeps_agents_from_observing_an_event() {
    for rules in [
        include_str!("../iii-permissions.yaml"),
        include_str!("../../iii-permissions.yaml"),
    ] {
        for event in [
            "github::on-called",
            "github::on-notification",
            "github::items::on-change",
            "github::pr::on-event",
            "github::issue::on-event",
        ] {
            assert!(!rules.contains(&format!("'!{event}'")), "{event}");
        }
        assert!(rules.contains("'!github::on-config-change'"));
    }
}

/// `allowed_hosts` is in force from the start, not from its first change.
#[test]
fn the_worker_starts_with_the_hosts_of_its_configuration() {
    let of_a_host = || {
        let request = json!({ "repo": "ghe.example.com/o/r", "number": 1 });
        serde_json::from_value::<pr::ViewRequest>(request)
    };
    assert!(of_a_host().is_err());
    let config = Config {
        allowed_hosts: vec!["ghe.example.com".into()],
        ..Config::default()
    };
    github::configuration::config_cell(config);
    assert!(of_a_host().is_ok());
}

/// The registry publishes `iii.worker.yaml`'s `config:` block, not config.yaml.
/// Keep them identical (minus the environment-specific token) so a registry
/// install gets the same defaults as a source checkout.
#[test]
fn manifest_config_matches_config_yaml() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(&std::fs::read_to_string(root.join("iii.worker.yaml")).unwrap())
            .unwrap();
    let mut seed: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(&std::fs::read_to_string(root.join("config.yaml")).unwrap())
            .unwrap();
    seed.as_mapping_mut().unwrap().remove("token");
    assert_eq!(
        manifest["config"], seed,
        "iii.worker.yaml config: must mirror config.yaml (except token)"
    );
    // Both parse as a valid worker configuration.
    let parsed: github::config::Config =
        serde_json::from_value(serde_json::to_value(&manifest["config"]).unwrap()).unwrap();
    assert_eq!(
        parsed.webhooks.notifications.profile,
        github::webhooks::notifications::NotificationProfile::AgentActionable
    );
    // tunnel is installed on demand, never as a hard dependency.
    assert!(manifest["dependencies"].get("tunnel").is_none());
}
