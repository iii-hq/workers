//! What this worker may change on the node it runs on, whoever calls.
//!
//! The worker drives the node of the machine it runs on. Where other software depends on that
//! node (routes published with `tailscale serve`, the tailnet the machine is reached over), one
//! call could take it away. Set, `node_guard` is an allow-list of serve ports and node-wide
//! actions, and every other change to this node is refused for every caller, the Console page
//! included; approval rules only hold agents. Unset, nothing is guarded.
//!
//! A setting can be changed while the worker runs. With [`REQUIRED_ENV`] in the worker's
//! environment, where no `configuration::set` reaches, a missing guard allows nothing, and the
//! guard the worker started with holds until it restarts ([`on_reload`]).

use std::path::{Component, Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::WorkerConfig;

/// Set to `required` (any other text counts as that too), the worker never runs unguarded.
pub const REQUIRED_ENV: &str = "III_TAILSCALE_NODE_GUARD";

/// A node-wide change the guard can allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NodeAction {
    /// `serve::reset`: remove every route on the ports the guard names.
    Reset,
    /// Publishing to the internet (`share` / `serve::add` with `mode=funnel`).
    Funnel,
    /// Setting or clearing the exit node in use, or offering this node as one.
    ExitNode,
    /// Shields-up, which refuses every incoming connection. `prefs::set` needs `prefs` too.
    Shields,
    /// Any change through `prefs::set`: host name, SSH, routes, DNS and the rest.
    Prefs,
    /// `logout`: expire the node's key and sign it out.
    Logout,
    /// `login`, and `connect`, which signs in a node that needs it.
    Login,
    /// `disconnect` (`tailscale down`).
    Down,
    /// `accounts::switch`.
    AccountSwitch,
    /// `update`, and turning on automatic updates.
    Update,
    /// Admin API changes that can cut this node off: to its own device (`devices::*`), suspending
    /// or deleting the user who owns it, and turning the tailnet's MagicDNS or HTTPS certificates
    /// off.
    ThisDevice,
    /// `cert`: write a certificate and its key.
    Cert,
    /// `file::send`: send files of this machine to a peer.
    FileSend,
    /// `file::receive`: write received files.
    FileReceive,
    /// `drive::share` and `drive::unshare`.
    Drive,
    /// `bugreport`: send diagnostics about this node to Tailscale.
    Bugreport,
}

/// What the worker may change on its node; everything it does not name is refused. An unknown key
/// is ignored and noted in `problem`, since in an allow-list a stray key can only fail to grant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NodeGuard {
    /// HTTPS ports of `tailscale serve` the worker may publish on, change or remove.
    pub ports: Vec<u16>,
    /// Node-wide changes the worker may make.
    pub allow: Vec<NodeAction>,
    /// Set when the guard allows less than its setting was meant to: what is wrong with it.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Reads `node_guard`: absent or `null` is no guard. Anything else that is not a guard (an
/// unknown action, a list) allows nothing, so a mistake never opens the node. The published
/// schema accepts any value, or the engine would keep such a mistake from getting here.
pub fn read_guard<'de, D>(deserializer: D) -> Result<Option<NodeGuard>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    let mistake = mistake(&value);
    // A list would read as the guard's fields in order.
    let guard = Some(value)
        .filter(Value::is_object)
        .and_then(|value| serde_json::from_value::<NodeGuard>(value).ok());
    let Some(mut guard) = guard else {
        let mistake = mistake.unwrap_or_else(|| "it is not a guard".to_string());
        tracing::error!(%mistake, "node_guard does not read: every change to the node is refused");
        return Ok(Some(NodeGuard {
            problem: Some(format!("it does not read, so it allows nothing: {mistake}")),
            ..NodeGuard::default()
        }));
    };
    if let Some(mistake) = &mistake {
        tracing::warn!(%mistake, "node_guard may allow less than was meant");
    }
    guard.problem = mistake;
    Ok(Some(guard))
}

/// What is wrong with a `node_guard` value. Names the place, never the value there: it may be a
/// secret pasted by mistake, and every caller gets to see this.
fn mistake(value: &Value) -> Option<String> {
    let Some(guard) = value.as_object() else {
        return Some("it is not a map of `ports` and `allow`".to_string());
    };
    let port = |item: &Value| u16::deserialize(item).is_ok();
    let action = |item: &Value| NodeAction::deserialize(item).is_ok();
    entries(guard.get("ports"), "ports", port, "a port number")
        .or_else(|| entries(guard.get("allow"), "allow", action, "a known action"))
        .or_else(|| {
            let key = guard
                .keys()
                .find(|key| *key != "ports" && *key != "allow")?;
            let plain = key.len() <= 20
                && key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-');
            let key = if plain {
                format!("the key `{key}`")
            } else {
                "a key".to_string()
            };
            Some(format!(
                "it has {key}, which is ignored; only `ports` and `allow` count"
            ))
        })
}

/// What is wrong with the list under `key`, if it is there.
fn entries(
    list: Option<&Value>,
    key: &str,
    reads: impl Fn(&Value) -> bool,
    what: &str,
) -> Option<String> {
    let Some(items) = list?.as_array() else {
        return Some(format!("`{key}` is not a list"));
    };
    let wrong = items.iter().position(|item| !reads(item))?;
    Some(format!("entry {} of `{key}` is not {what}", wrong + 1))
}

/// Whether this machine's environment requires a guard.
pub fn required() -> bool {
    std::env::var_os(REQUIRED_ENV).is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

/// The configuration the worker starts with: a required guard that is missing allows nothing.
pub fn at_start(config: WorkerConfig) -> WorkerConfig {
    settle(config, required())
}

fn settle(mut config: WorkerConfig, required: bool) -> WorkerConfig {
    if required && config.node_guard.is_none() {
        tracing::error!(
            "{REQUIRED_ENV} is set but node_guard is not: every change to the node is refused"
        );
        config.node_guard = Some(NodeGuard {
            problem: Some(format!(
                "{REQUIRED_ENV} requires a guard and none is set, so nothing is allowed"
            )),
            ..NodeGuard::default()
        });
    }
    config
}

/// A configuration read later. A required guard stays as the worker started with it, and so do
/// the settings that could undo it: `tailscale_binary` (the program every call runs),
/// `allow_funnel` and `default_https_port`.
pub fn on_reload(started: &WorkerConfig, next: WorkerConfig) -> WorkerConfig {
    hold(started, next, required())
}

fn hold(started: &WorkerConfig, next: WorkerConfig, required: bool) -> WorkerConfig {
    if !required {
        return next;
    }
    let held = WorkerConfig {
        node_guard: started.node_guard.clone(),
        tailscale_binary: started.tailscale_binary.clone(),
        allow_funnel: started.allow_funnel,
        default_https_port: started.default_https_port,
        ..next.clone()
    };
    if held != next {
        tracing::warn!(
            "node_guard, tailscale_binary, allow_funnel and default_https_port stay as they were until the worker restarts"
        );
    }
    held
}

/// The answer to a call the guard does not let through, with what is wrong with the guard itself.
pub(crate) fn refused(config: &WorkerConfig, what: &str) -> String {
    let refusal = format!(
        "refused: {what}; this worker's node_guard setting does not allow it, whoever calls"
    );
    let guard = config.node_guard.as_ref();
    let Some(problem) = guard.and_then(|guard| guard.problem.as_deref()) else {
        return refusal;
    };
    let restart = if required() {
        " and restart the worker"
    } else {
        ""
    };
    format!(
        "{refusal}. The guard in force has a mistake: {problem}. Whoever runs this machine can \
         correct it in the worker's settings{restart}"
    )
}

/// Refuses `action` unless the guard allows it.
pub fn allow(config: &WorkerConfig, action: NodeAction) -> Result<(), String> {
    match &config.node_guard {
        Some(guard) if !guard.allow.contains(&action) => {
            let name = serde_json::to_value(action).unwrap_or_default();
            let what = format!("`{}` on this node", name.as_str().unwrap_or_default());
            Err(refused(config, &what))
        }
        _ => Ok(()),
    }
}

/// Refuses a serve port the guard does not name.
pub fn allow_port(config: &WorkerConfig, port: u16) -> Result<(), String> {
    match &config.node_guard {
        Some(guard) if !guard.ports.contains(&port) => {
            let what = format!(
                "port {port} is not one of the serve ports this worker may publish on, change or \
                 remove"
            );
            Err(refused(config, &what))
        }
        _ => Ok(()),
    }
}

/// With a guard set, refuses a path outside `data/tailscale/files` in the project folder: the
/// one folder a guarded worker sends, receives, shares and publishes files from.
pub fn allow_file(config: &WorkerConfig, path: &str) -> Result<(), String> {
    allow_inside(config, "data/tailscale/files", path)
}

/// With a guard set, refuses a path outside `data/tailscale/certs` in the project folder: the one
/// folder a guarded worker writes certificates and their keys to. It lies beside the folder for
/// files, not in it, so that no function here can publish, send or share a key from it.
pub fn allow_cert(config: &WorkerConfig, path: &str) -> Result<(), String> {
    allow_inside(config, "data/tailscale/certs", path)
}

fn allow_inside(config: &WorkerConfig, folder: &str, path: &str) -> Result<(), String> {
    if config.node_guard.is_none() {
        return Ok(());
    }
    inside(config, &iii_worker_paths::project_path(folder), path)
}

/// Whether `path` lies in `root`, links followed: no `..`, and the nearest part of it that
/// exists is inside.
fn inside(config: &WorkerConfig, root: &Path, path: &str) -> Result<(), String> {
    let outside = || {
        let root = root.display();
        refused(
            config,
            &format!("`{path}` is outside {root}, the only folder this worker may use for this"),
        )
    };
    let path = Path::new(path.trim());
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(outside());
    }
    std::fs::create_dir_all(root)
        .map_err(|error| format!("could not make {}: {error}", root.display()))?;
    let root = root
        .canonicalize()
        .map_err(|error| format!("could not read {}: {error}", root.display()))?;
    // A dangling link counts as existing, and resolving it fails: it may point anywhere.
    let existing = path
        .ancestors()
        .find(|part| part.symlink_metadata().is_ok())
        .and_then(|part| part.canonicalize().ok())
        .ok_or_else(outside)?;
    if existing.starts_with(&root) {
        Ok(())
    } else {
        Err(outside())
    }
}

#[cfg(test)]
impl WorkerConfig {
    /// A worker whose guard names `ports` and `allow`, with a CLI that is not there: a call the
    /// guard lets through fails on that instead.
    pub(crate) fn guarded(ports: &[u16], allow: &[NodeAction]) -> Self {
        Self {
            tailscale_binary: "/nonexistent/tailscale".into(),
            node_guard: Some(NodeGuard {
                ports: ports.to_vec(),
                allow: allow.to_vec(),
                problem: None,
            }),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn without_a_guard_nothing_is_refused() {
        let config = WorkerConfig::default();
        assert!(allow(&config, NodeAction::Down).is_ok());
        assert!(allow_port(&config, 443).is_ok());
        assert!(allow_file(&config, "/etc/passwd").is_ok());
        assert!(allow_cert(&config, "/etc/node.key").is_ok());
    }

    #[test]
    fn a_guard_allows_only_what_it_names() {
        let config = WorkerConfig::guarded(&[10000], &[NodeAction::Reset]);
        assert!(allow(&config, NodeAction::Reset).is_ok());
        assert!(allow_port(&config, 10000).is_ok());
        let error = allow(&config, NodeAction::AccountSwitch).unwrap_err();
        assert!(error.contains("`account-switch`"), "{error}");
        let error = allow_port(&config, 443).unwrap_err();
        assert!(error.contains("port 443"), "{error}");
    }

    #[test]
    fn a_guard_that_does_not_read_allows_nothing() {
        let read = |value| WorkerConfig::from_json(&value).unwrap().node_guard;
        for wrong in [
            json!(["down"]),
            json!([[443], ["down"]]),
            json!("required"),
            json!({"ports": [443], "allow": ["everything"]}),
            json!({"ports": ["443"]}),
            json!({"port": [443]}),
        ] {
            let guard = read(json!({ "node_guard": wrong })).unwrap();
            assert!(guard.ports.is_empty() && guard.allow.is_empty(), "{wrong}");
            assert!(guard.problem.is_some(), "{wrong}");
        }
        assert_eq!(read(json!({ "node_guard": null })), None);
        assert_eq!(read(json!({})), None);
        assert_eq!(
            read(json!({"node_guard": {"ports": [8443], "allow": ["exit-node", "file-receive"]}})),
            Some(NodeGuard {
                ports: vec![8443],
                allow: vec![NodeAction::ExitNode, NodeAction::FileReceive],
                problem: None,
            })
        );
    }

    #[test]
    fn a_mistake_in_the_guard_gets_past_the_published_schema_and_allows_nothing() {
        let schema = WorkerConfig::json_schema();
        let guard = schema["properties"]["node_guard"].as_object().unwrap();
        // Nothing but annotations, so nothing that a value could fail.
        let keywords: Vec<&str> = guard.keys().map(String::as_str).collect();
        assert_eq!(keywords, ["default", "description"]);
        // The likeliest mistakes, which a strict schema kept from the worker.
        for mistake in [
            json!({"allow": ["exit_node"]}),
            json!({"allow": ["everything"]}),
            json!([{"ports": [443]}]),
            json!("down"),
            json!({"ports": ["443"]}),
            json!({"ports": [70000]}),
        ] {
            let config = WorkerConfig::from_json(&json!({ "node_guard": mistake })).unwrap();
            for action in [NodeAction::Down, NodeAction::Logout, NodeAction::Reset] {
                assert!(allow(&config, action).is_err(), "{mistake}: {action:?}");
            }
            assert!(allow_port(&config, 443).is_err(), "{mistake}");
        }
        let description = guard["description"].as_str().unwrap();
        let actions = serde_json::to_value(schemars::schema_for!(NodeAction)).unwrap();
        let actions = actions["oneOf"].as_array().unwrap();
        assert_eq!(actions.len(), 16);
        for action in actions {
            let name = action["enum"][0].as_str().unwrap();
            assert!(description.contains(&format!("`{name}`")), "{name}");
        }
    }

    #[test]
    fn a_refusal_says_what_is_wrong_with_the_guard() {
        let refusal = |guard: Value| {
            let config = WorkerConfig::from_json(&json!({ "node_guard": guard })).unwrap();
            let port = allow_port(&config, 443).unwrap_err();
            let action = allow(&config, NodeAction::Down).unwrap_err();
            let file = allow_file(&config, "/etc/passwd").unwrap_err();
            let shown = config.node_guard.unwrap().problem.unwrap_or_default();
            for error in [&port, &action, &file] {
                assert!(
                    error.starts_with("refused: ") && error.contains(&shown),
                    "{error}"
                );
            }
            (action, shown)
        };
        for (guard, wrong) in [
            (json!("down"), "it is not a map of `ports` and `allow`"),
            (json!({"allow": "down"}), "`allow` is not a list"),
            (
                json!({"ports": [1, "443"]}),
                "entry 2 of `ports` is not a port number",
            ),
            (
                json!({"ports": [70000]}),
                "entry 1 of `ports` is not a port number",
            ),
            (
                json!({"allow": ["cert", "exit_node"]}),
                "entry 2 of `allow` is not a known action",
            ),
            (
                json!({"alow": ["cert"]}),
                "it has the key `alow`, which is ignored",
            ),
            (
                json!({"problem": "none"}),
                "it has the key `problem`, which is ignored",
            ),
        ] {
            let (_, shown) = refusal(guard);
            assert!(shown.contains(wrong), "{shown}");
        }
        // A guard without a mistake refuses without a word about one.
        let (error, shown) = refusal(json!({"ports": [8443], "allow": ["cert"]}));
        assert!(shown.is_empty() && !error.contains("mistake"), "{error}");
        // What is there may be a secret in the wrong place.
        let secret = "tskey-auth-SECRET";
        for guard in [
            json!(secret),
            json!({"ports": [secret]}),
            json!({"allow": [secret]}),
            json!({secret: true}),
        ] {
            let (error, _) = refusal(guard);
            assert!(
                error.contains("mistake") && !error.contains("SECRET"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_required_guard_allows_nothing_when_missing() {
        let empty = settle(WorkerConfig::default(), true);
        let error = allow(&empty, NodeAction::Down).unwrap_err();
        assert!(
            error.contains("requires a guard and none is set"),
            "{error}"
        );
        let guard = empty.node_guard.unwrap();
        assert!(guard.ports.is_empty() && guard.allow.is_empty());
        assert_eq!(settle(WorkerConfig::default(), false).node_guard, None);
        let own = WorkerConfig::guarded(&[443], &[]);
        assert_eq!(settle(own.clone(), true), own);
    }

    #[test]
    fn a_required_guard_holds_until_the_worker_restarts() {
        let started = WorkerConfig::guarded(&[8443], &[]);
        let next = WorkerConfig {
            node_guard: None,
            tailscale_binary: "/tmp/other".into(),
            allow_funnel: true,
            default_https_port: 9443,
            command_timeout_ms: 5000,
            ..WorkerConfig::default()
        };
        assert_eq!(
            hold(&started, next.clone(), true),
            WorkerConfig {
                command_timeout_ms: 5000,
                ..started.clone()
            },
            "only the rest reloads"
        );
        assert_eq!(hold(&started, next.clone(), false), next);
    }

    #[test]
    fn a_key_never_lies_where_files_are_published_from() {
        let config = WorkerConfig::guarded(&[], &[]);
        let path = |path: &str| {
            let path = iii_worker_paths::project_path(path);
            path.display().to_string()
        };
        assert!(allow_cert(&config, &path("data/tailscale/certs/node.key")).is_ok());
        assert!(allow_file(&config, &path("data/tailscale/files/report.pdf")).is_ok());
        assert!(allow_cert(&config, &path("data/tailscale/files/node.key")).is_err());
        for around in [
            "data/tailscale/certs/node.key",
            "data/tailscale/certs",
            "data/tailscale",
            "data",
        ] {
            assert!(allow_file(&config, &path(around)).is_err(), "{around}");
        }
    }

    #[test]
    fn guarded_paths_stay_in_their_folder() {
        let config = WorkerConfig::guarded(&[], &[]);
        let base = std::env::temp_dir().join(format!("ts-guard-files-{}", std::process::id()));
        let root = base.join("files");
        let path = |rest: &str| format!("{}/{rest}", root.display());
        assert!(inside(&config, &root, &path("cert.pem")).is_ok());
        assert!(inside(&config, &root, &path("new/folder/cert.pem")).is_ok());
        assert!(inside(&config, &root, "/etc/ssl/key.pem").is_err());
        assert!(inside(&config, &root, &path("../elsewhere")).is_err());
        assert!(inside(&config, &root, "relative/path").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
            std::os::unix::fs::symlink(base.join("nowhere"), root.join("dangling")).unwrap();
            assert!(inside(&config, &root, &path("out/passwd")).is_err());
            assert!(inside(&config, &root, &path("dangling")).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
