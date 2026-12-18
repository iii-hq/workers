//! Validates the `--manifest` subcommand the registry publish pipeline relies on.
//!
//! Spawns the compiled `storage` binary with `--manifest`, parses stdout as
//! JSON, and asserts the five fields required by `POST /publish`:
//! `name`, `version`, `description`, `default_config` (object), and
//! `supported_targets` (non-empty array).

use std::process::Command;

use serde_json::Value;

#[test]
fn manifest_subcommand_emits_valid_json() {
    let bin = env!("CARGO_BIN_EXE_storage");
    let output = Command::new(bin)
        .arg("--manifest")
        .output()
        .expect("spawn storage --manifest");

    assert!(
        output.status.success(),
        "binary exited with {:?}; stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );

    let stdout = String::from_utf8(output.stdout).expect("manifest stdout is utf-8");
    let manifest: Value = serde_json::from_str(&stdout).expect("manifest stdout is valid JSON");

    assert_eq!(manifest["name"], env!("CARGO_PKG_NAME"));
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        manifest["description"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "description must be a non-empty string"
    );
    assert!(
        manifest["default_config"].is_object(),
        "default_config must be an object"
    );
    assert!(
        !manifest["supported_targets"]
            .as_array()
            .expect("supported_targets must be an array")
            .is_empty(),
        "supported_targets must not be empty"
    );
}

/// Relay limits that would refuse every session are refused at startup.
#[test]
fn relay_limits_are_checked_at_startup() {
    let bin = env!("CARGO_BIN_EXE_storage");
    for (flag, value) in [
        ("--relay-max-sessions", "0"),
        ("--relay-memory-mib", "0"),
        ("--relay-memory-mib", "64"),
    ] {
        let output = Command::new(bin)
            .args(["--manifest", flag, value])
            .output()
            .expect("spawn storage");
        assert!(!output.status.success(), "{flag} {value} accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(flag), "{flag} {value}: {stderr}");
    }
    let output = Command::new(bin)
        .args([
            "--manifest",
            "--relay-max-sessions",
            "1",
            "--relay-memory-mib",
            "80",
        ])
        .output()
        .expect("spawn storage");
    assert!(output.status.success(), "the smallest limits start");
}

/// The functions that put, replace, move or remove objects, hand out a URL
/// that does, or change which providers the worker uses: an agent's call
/// must never be allowed without approval.
const WRITES: &[&str] = &[
    "storage::putObject",
    "storage::copyObject",
    "storage::moveObject",
    "storage::deleteObject",
    "storage::deleteObjects",
    "storage::presignPost",
    "storage::presignUrl",
    "storage::uploadStart",
    "storage::uploadChunk",
    "storage::uploadFinish",
    "storage::uploadAbort",
    "storage::createMultipartUpload",
    "storage::presignUploadPart",
    "storage::listMultipartParts",
    "storage::completeMultipartUpload",
    "storage::abortMultipartUpload",
    "storage::saveBucket",
    "storage::deleteBucket",
    "storage::testBucket",
];

/// One permissions rule: a string (`'pattern'` allows, `'!pattern'`
/// denies) or a map `{function, action, args?}`, which with `args` only
/// applies to some calls.
struct Rule {
    pattern: String,
    /// `Some(true)` allow, `Some(false)` deny, `None` any other action.
    allow: Option<bool>,
    conditional: bool,
}

/// A permissions file's rules, in order.
fn rules(path: &str) -> Vec<Rule> {
    let text = std::fs::read_to_string(path).unwrap();
    let file: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap();
    file["rules"]
        .as_sequence()
        .expect("a `rules` list")
        .iter()
        .map(|rule| match rule.as_str() {
            Some(rule) => match rule.strip_prefix('!') {
                Some(pattern) => Rule {
                    pattern: pattern.to_string(),
                    allow: Some(false),
                    conditional: false,
                },
                None => Rule {
                    pattern: rule.to_string(),
                    allow: Some(true),
                    conditional: false,
                },
            },
            None => Rule {
                pattern: rule["function"]
                    .as_str()
                    .expect("a rule map names its `function`")
                    .to_string(),
                allow: match rule["action"].as_str() {
                    Some("allow") => Some(true),
                    Some("deny") => Some(false),
                    _ => None,
                },
                conditional: !rule["args"].is_null(),
            },
        })
        .collect()
}

/// `*` matches any run of characters (the harness's glob).
fn glob(pattern: &str, id: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == id,
        Some((head, rest)) => {
            let Some(tail) = id.strip_prefix(head) else {
                return false;
            };
            (0..=tail.len())
                .filter(|at| tail.is_char_boundary(*at))
                .any(|at| glob(rest, &tail[at..]))
        }
    }
}

/// First match wins: `Some(true)` allowed (for some call, at least),
/// `Some(false)` denied, `None` needs approval.
fn verdict(rules: &[Rule], id: &str) -> Option<bool> {
    for rule in rules.iter().filter(|rule| glob(&rule.pattern, id)) {
        if rule.allow == Some(true) || !rule.conditional {
            return rule.allow;
        }
    }
    None
}

#[test]
fn the_glob_matches_like_the_harness() {
    assert!(glob("storage::*", "storage::putObject"));
    assert!(glob("*::putObject", "storage::putObject"));
    assert!(glob("*", "storage::putObject"));
    assert!(!glob("storage::get*", "storage::putObject"));
    assert!(glob("storage::put*ct", "storage::putObject"));
}

/// No rule of the worker's permissions file, nor of the repository's
/// default one, lets an agent write without approval; every other function
/// the worker registers has a rule.
#[test]
fn no_permission_rule_lets_an_agent_write() {
    let main =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).unwrap();
    let registered: Vec<&str> = main
        .split('"')
        .filter(|part| part.starts_with("storage::") && !part.contains(' '))
        .collect();
    assert!(registered.len() >= 25, "{registered:?}");
    for write in WRITES {
        assert!(registered.contains(write), "{write} is not registered");
    }
    let worker = rules(concat!(env!("CARGO_MANIFEST_DIR"), "/iii-permissions.yaml"));
    for id in &registered {
        let found = verdict(&worker, id);
        if WRITES.contains(id) {
            assert_ne!(found, Some(true), "{id} is allowed to agents");
        } else {
            assert!(found.is_some(), "{id} has no rule in iii-permissions.yaml");
        }
    }
    let defaults = concat!(env!("CARGO_MANIFEST_DIR"), "/../iii-permissions.yaml");
    if std::path::Path::new(defaults).exists() {
        let defaults = rules(defaults);
        for write in WRITES {
            assert_ne!(
                verdict(&defaults, write),
                Some(true),
                "{write} is allowed by the repository's default permissions"
            );
        }
    }
}
