use std::collections::BTreeMap;
use std::path::PathBuf;

use super::*;

#[test]
fn layout_allocates_the_stable_run_tree() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-001").unwrap();

    assert_eq!(layout.root, artifacts.path().join("run-001"));
    assert_eq!(layout.engine_dir, layout.root.join("engine"));
    assert_eq!(layout.seeds_dir, layout.root.join("seeds"));
    assert_eq!(layout.logs_dir, layout.root.join("logs"));
    assert_eq!(
        layout.engine_config_path(),
        layout.root.join("engine/engine.yaml")
    );
    assert_eq!(layout.stack_manifest_path(), layout.root.join("stack.json"));
    assert_eq!(layout.skills_dir(), layout.root.join("skills"));
    assert_eq!(layout.agents_dir(), layout.root.join("agents"));
    assert!(layout.engine_dir.is_dir());
    assert!(layout.seeds_dir.is_dir());
    assert!(layout.logs_dir.is_dir());

    let scenario = layout.scenario_dir("INT-001").unwrap();
    assert_eq!(scenario, layout.root.join("scenarios/INT-001"));
    assert!(scenario.is_dir());
}

#[test]
fn directory_seed_separates_agent_and_skill_roots() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-001").unwrap();
    let seed = config::render_seed("iii-directory", &layout).unwrap();

    assert_eq!(
        seed["skills_folder"],
        serde_json::json!(layout.skills_dir().to_string_lossy())
    );
    assert_eq!(
        seed["agents_folder"],
        serde_json::json!(layout.agents_dir().to_string_lossy())
    );
    // Personal skills and profiles must not change the scripted transcript.
    for key in [
        "agents_skills_folder",
        "global_agents_skills_folder",
        "global_claude_skills_folder",
        "global_agents_folder",
    ] {
        let path = PathBuf::from(seed[key].as_str().expect("isolated directory root"));
        assert!(path.is_absolute() && path.starts_with(&layout.root));
    }
    // Nor may a skill that comes from the network while the stack starts.
    assert_eq!(seed["auto_download"], serde_json::json!(false));
}

#[test]
fn engine_config_uses_rc_compatible_builtin_workers() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-001").unwrap();
    let yaml = config::render_engine_yaml(&layout, 3210);

    assert!(!yaml.contains("name: iii-stream"));
    assert!(!yaml.contains("name: iii-cron"));
    assert!(!yaml.contains("name: iii-observability"));
    assert!(config::WORKER_START_ORDER.contains(&"cron"));
}

#[test]
fn layout_rejects_path_traversal_components() {
    let artifacts = tempfile::tempdir().unwrap();
    for unsafe_id in ["", ".", "..", "../escape", "nested/run", "/tmp/escape"] {
        assert!(
            RunLayout::allocate(artifacts.path(), unsafe_id).is_err(),
            "unsafe run id was accepted: {unsafe_id:?}"
        );
    }

    let layout = RunLayout::allocate(artifacts.path(), "safe-run").unwrap();
    assert!(layout.scenario_dir("../escape").is_err());
    assert!(layout.seed_path("../escape").is_err());
    assert!(layout.log_path("../escape", "out").is_err());
}

#[test]
fn manifest_is_canonical_and_uses_layout_paths() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-001").unwrap();
    let binary = artifacts.path().join("stub-bin");
    std::fs::write(&binary, b"stub").unwrap();
    let bins = StackBins {
        engine: binary.clone(),
        harness: binary.clone(),
        console: None,
        workers: BTreeMap::from([("queue".to_string(), PathBuf::from(&binary))]),
    };

    manifest::write_stack_manifest(&bins, &layout, 3210).unwrap();
    let committed = std::fs::read_to_string(layout.stack_manifest_path()).unwrap();
    let value = manifest::stack_info(&bins, &layout, 3210).unwrap();
    assert_eq!(committed, crate::canonical::canonical_json_pretty(&value));
    assert_eq!(value["profile"], "harness-core-v1");
    assert_eq!(value["provenance"]["engine_channel"], "rc");
    assert_eq!(
        value["components"]["controlled_services"],
        serde_json::json!(["scripted-router", "integration-probe"])
    );
    assert_eq!(value["run_root"], layout.root.to_string_lossy().as_ref());
    assert_eq!(value["port"], 3210);
}

#[test]
fn manifest_fails_when_a_binary_cannot_be_identified() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-001").unwrap();
    let missing = artifacts.path().join("missing-bin");
    let bins = StackBins {
        engine: missing.clone(),
        harness: missing.clone(),
        console: None,
        workers: BTreeMap::new(),
    };
    let error = manifest::stack_info(&bins, &layout, 3210).unwrap_err();
    assert!(format!("{error:#}").contains("resolve engine binary"));
}

#[tokio::test]
async fn boot_failure_carries_a_complete_typed_teardown() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-boot-failure").unwrap();
    let bins = StackBins {
        engine: PathBuf::from("/bin/true"),
        harness: PathBuf::from("/bin/true"),
        console: None,
        workers: BTreeMap::new(),
    };

    let failure = match Stack::boot(&bins, layout).await {
        Ok(_) => panic!("missing workers must fail before boot"),
        Err(failure) => failure,
    };
    assert!(failure.teardown.complete());
    assert!(format!("{:#}", failure.error).contains("missing --worker-bin"));
}

#[tokio::test]
async fn integration_engine_receives_telemetry_opt_out() {
    let artifacts = tempfile::tempdir().unwrap();
    let layout = RunLayout::allocate(artifacts.path(), "run-engine-env").unwrap();
    let marker = layout.root.join("engine-telemetry-env.txt");
    let args = vec![
        "-c".to_string(),
        "printf '%s' \"$III_TELEMETRY_ENABLED\" > \"$1\"".to_string(),
        "engine-test".to_string(),
        marker.to_string_lossy().into_owned(),
    ];
    let mut stack = Stack::for_tests(layout.clone());

    stack
        .spawn_engine_logged(
            "engine",
            PathBuf::from("/bin/sh").as_path(),
            &args,
            &layout.root,
        )
        .unwrap();
    stack.wait_for_early_exit().await.unwrap();

    assert_eq!(std::fs::read_to_string(marker).unwrap(), "false");
}
