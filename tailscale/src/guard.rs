//! What this worker may change on the node it runs on, whoever calls.
//!
//! The worker drives the node of the machine it runs on. Where other software depends on that
//! node (routes published with `tailscale serve`, the tailnet the machine is reached over), one
//! call could take it away. Set, `node_guard` is an allow-list of serve ports and node-wide
//! actions, and everything else is refused for every caller, the Console page included; approval
//! rules only hold agents. Unset, nothing is guarded.
//!
//! A setting can be changed while the worker runs. With [`REQUIRED_ENV`] in the worker's
//! environment, where no `configuration::set` reaches, a missing guard allows nothing, and the
//! guard the worker started with holds until it restarts ([`on_reload`]).

use std::path::{Component, Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::WorkerConfig;
use crate::egress::config::EgressConfig;

/// Set to `required` (any other text counts as that too), the worker never runs unguarded.
pub const REQUIRED_ENV: &str = "III_TAILSCALE_NODE_GUARD";

/// The ports, separated by commas, that every egress route is confined to, whatever its settings say.
/// Those do not change, so a worker started without this has them as before.
pub const CONFINE_ENV: &str = "III_TAILSCALE_CONFINE_ROUTES";

/// The ports [`CONFINE_ENV`] names; `None` when it is not set. Read before anything starts: a list that
/// cannot be read confines nothing, so the worker must not start on it.
pub fn confined_ports() -> Result<Option<Vec<u16>>, String> {
    let Some(value) = std::env::var_os(CONFINE_ENV) else {
        return Ok(None);
    };
    let ports = value.to_string_lossy();
    let ports = ports.split(',').map(|port| port.trim().parse());
    match ports.collect::<Result<Vec<u16>, _>>() {
        Ok(ports) if !ports.contains(&0) => Ok(Some(ports)),
        _ => Err(format!(
            "{CONFINE_ENV} must be ports from 1 to 65535, separated by commas"
        )),
    }
}

/// `config` with every egress route confined to the ports of [`CONFINE_ENV`], if it is set.
fn confine_routes(mut config: WorkerConfig) -> WorkerConfig {
    if let Ok(Some(ports)) = confined_ports() {
        for route in config.egress.routes.values_mut() {
            route.confined = true;
            route.ports.clone_from(&ports);
            // A confined route has none.
            route.http_port = 0;
        }
    }
    config
}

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
    /// Admin API changes (`devices::*`) to the device this worker runs on.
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

/// What the worker may change on its node; everything it does not name is refused. Unknown keys
/// are ignored, since in an allow-list a stray key can only fail to grant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NodeGuard {
    /// HTTPS ports of `tailscale serve` the worker may publish on, change or remove.
    pub ports: Vec<u16>,
    /// Node-wide changes the worker may make.
    pub allow: Vec<NodeAction>,
}

/// Reads `node_guard`: absent or `null` is no guard. Anything else that is not a guard (an
/// unknown action, a list) allows nothing, so a mistake never opens the node. The published
/// schema accepts any value, or the engine would keep such a mistake from getting here.
pub fn read_guard<'de, D>(deserializer: D) -> Result<Option<NodeGuard>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    // A list would read as the guard's fields in order.
    let guard = if value.is_object() {
        serde_json::from_value(value).map_err(|error| error.to_string())
    } else {
        Err("it is not a map".to_string())
    };
    Ok(Some(guard.unwrap_or_else(|error| {
        tracing::error!(%error, "node_guard does not read: every change to the node is refused");
        NodeGuard::default()
    })))
}

/// Whether this machine's environment requires a guard.
pub fn required() -> bool {
    std::env::var_os(REQUIRED_ENV).is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

/// The configuration the worker starts with: a required guard that is missing allows nothing, and
/// [`CONFINE_ENV`] confines every egress route.
pub fn at_start(config: WorkerConfig) -> WorkerConfig {
    settle(confine_routes(config), required())
}

fn settle(mut config: WorkerConfig, required: bool) -> WorkerConfig {
    if required && config.node_guard.is_none() {
        tracing::error!(
            "{REQUIRED_ENV} is set but node_guard is not: every change to the node is refused"
        );
        config.node_guard = Some(NodeGuard::default());
    }
    config
}

/// A configuration read later, as the worker takes it on. What is held back waits for the next
/// start:
/// - An egress route that is `locked` in the settings the worker is `running` with stays as it is
///   there, and so does everything else under `egress` but the other routes, and
///   `tailscale_binary`: the page its probes fetch decides which exit node counts as down. If it
///   makes its node's keys (`tag`), so does `api`: another credential would sign the node in to
///   another tailnet, where the exit node's name can belong to another machine.
/// - A required guard stays as the worker `started` with it, and so do the settings that could
///   undo it: the programs the worker runs (`tailscale_binary`, `egress.tailscaled_binary`), the
///   folder its routes write in (`egress.state_dir`), `allow_funnel` and `default_https_port`. What
///   confines an egress route in the settings the worker is `running` with stays too
///   ([`keeps_confined`]).
///
/// # Errors
/// Settings that do not fit beside a locked route, such as another route on its port.
pub fn on_reload(
    started: &WorkerConfig,
    running: &WorkerConfig,
    next: WorkerConfig,
) -> Result<WorkerConfig, String> {
    let next = confine_routes(next);
    let kept = keep_locked(running, next.clone())?;
    if kept != next {
        tracing::warn!(
            "an egress route is locked: it, tailscale_binary, everything under egress but the other routes and, if it has a tag, api stay as they were until the worker restarts"
        );
    }
    Ok(hold(started, running, kept, required()))
}

/// `next` as a worker that is `running` takes its routes on once it is stored ([`on_reload`]),
/// but for what [`allow_routes`] refuses.
///
/// # Errors
/// Settings that do not fit beside a locked route.
pub(crate) fn taken_on(running: &WorkerConfig, next: WorkerConfig) -> Result<WorkerConfig, String> {
    keep_locked(running, confine_routes(next))
}

/// Refuses routes that a required guard holds back until the worker restarts.
pub(crate) fn allow_routes(running: &WorkerConfig, taken: &WorkerConfig) -> Result<(), String> {
    if required() && !keeps_confined(&running.egress, &taken.egress) {
        return Err(
            "refused: this worker's node_guard is required, and its settings would open, move or remove a confined route or change how it is checked; to do that, change the worker's settings and restart the worker"
                .to_string(),
        );
    }
    Ok(())
}

/// `next` as a worker that is `running` with locked routes takes it on.
///
/// # Errors
/// Settings that do not fit beside a locked route.
fn keep_locked(running: &WorkerConfig, mut next: WorkerConfig) -> Result<WorkerConfig, String> {
    let mut locked = running.egress.routes.clone();
    locked.retain(|_, route| route.locked);
    if locked.is_empty() {
        return Ok(next);
    }
    if locked.values().any(|route| !route.tag.is_empty()) {
        next.api = running.api.clone();
    }
    let mut routes = std::mem::take(&mut next.egress.routes);
    routes.extend(locked);
    next.egress = EgressConfig {
        routes,
        ..running.egress.clone()
    };
    next.tailscale_binary = running.tailscale_binary.clone();
    next.validate().map_err(|error| {
        format!("{error} (a locked route keeps its settings until the worker restarts)")
    })?;
    Ok(next)
}

/// Whether every route that is confined in `current` is there in `next` as well, on the port its
/// callers know, confined to the same ports, and checked as often and against the same page. A route
/// that had no `ports` may get some, which only narrows it.
fn keeps_confined(current: &EgressConfig, next: &EgressConfig) -> bool {
    let mut confined = current.routes.iter().filter(|(_, route)| route.confined);
    confined.all(|(name, before)| {
        next.check_url == current.check_url
            && next.check_seconds == current.check_seconds
            && next.routes.get(name).is_some_and(|after| {
                after.confined
                    && (after.ports == before.ports || before.ports.is_empty())
                    && after.socks5_port == before.socks5_port
            })
    })
}

fn hold(
    started: &WorkerConfig,
    current: &WorkerConfig,
    next: WorkerConfig,
    required: bool,
) -> WorkerConfig {
    if !required {
        return next;
    }
    // All of them or none: a route put back beside the new ones could want a port one of those has.
    let egress = if keeps_confined(&current.egress, &next.egress) {
        next.egress.clone()
    } else {
        current.egress.clone()
    };
    let held = WorkerConfig {
        node_guard: started.node_guard.clone(),
        tailscale_binary: started.tailscale_binary.clone(),
        allow_funnel: started.allow_funnel,
        default_https_port: started.default_https_port,
        egress: EgressConfig {
            tailscaled_binary: started.egress.tailscaled_binary.clone(),
            state_dir: started.egress.state_dir.clone(),
            ..egress
        },
        ..next.clone()
    };
    if held != next {
        tracing::warn!(
            "node_guard, tailscale_binary, allow_funnel, default_https_port, egress.tailscaled_binary and egress.state_dir stay as they were until the worker restarts, and all of egress does when a change would open, move or remove a confined route"
        );
    }
    held
}

pub(crate) fn refused(what: &str) -> String {
    format!("refused: {what}; this worker's node_guard setting does not allow it, whoever calls")
}

/// Refuses `action` unless the guard allows it.
pub fn allow(config: &WorkerConfig, action: NodeAction) -> Result<(), String> {
    match &config.node_guard {
        Some(guard) if !guard.allow.contains(&action) => {
            let name = serde_json::to_value(action).unwrap_or_default();
            Err(refused(&format!(
                "`{}` on this node",
                name.as_str().unwrap_or_default()
            )))
        }
        _ => Ok(()),
    }
}

/// Refuses a serve port the guard does not name.
pub fn allow_port(config: &WorkerConfig, port: u16) -> Result<(), String> {
    match &config.node_guard {
        Some(guard) if !guard.ports.contains(&port) => Err(refused(&format!(
            "port {port} is not one of the serve ports this worker may publish on, change or remove"
        ))),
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
    inside(&iii_worker_paths::project_path(folder), path)
}

/// Whether `path` lies in `root`, links followed: no `..`, and the nearest part of it that
/// exists is inside.
fn inside(root: &Path, path: &str) -> Result<(), String> {
    let outside = || {
        refused(&format!(
            "`{path}` is outside {}, the only folder this worker may use for this",
            root.display()
        ))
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
            assert_eq!(
                read(json!({ "node_guard": wrong })),
                Some(NodeGuard::default())
            );
        }
        assert_eq!(read(json!({ "node_guard": null })), None);
        assert_eq!(read(json!({})), None);
        assert_eq!(
            read(json!({"node_guard": {"ports": [8443], "allow": ["exit-node", "file-receive"]}})),
            Some(NodeGuard {
                ports: vec![8443],
                allow: vec![NodeAction::ExitNode, NodeAction::FileReceive],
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
    fn a_required_guard_allows_nothing_when_missing() {
        assert_eq!(
            settle(WorkerConfig::default(), true).node_guard,
            Some(NodeGuard::default())
        );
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
            egress: crate::egress::config::EgressConfig {
                tailscaled_binary: "/tmp/other".into(),
                state_dir: "/tmp".into(),
                check_seconds: 9,
                ..Default::default()
            },
            ..WorkerConfig::default()
        };
        assert_eq!(
            hold(&started, &started, next.clone(), true),
            WorkerConfig {
                command_timeout_ms: 5000,
                egress: crate::egress::config::EgressConfig {
                    check_seconds: 9,
                    ..started.egress.clone()
                },
                ..started.clone()
            },
            "only the rest reloads"
        );
        assert_eq!(hold(&started, &started, next.clone(), false), next);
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
    fn a_locked_route_stays_as_it_is_whatever_is_stored() {
        use crate::egress::config::RouteConfig;
        let with = |name: &str, exit_node: &str, port: u16, locked: bool| {
            let mut config = WorkerConfig::default();
            let route = RouteConfig {
                exit_nodes: vec![exit_node.into()],
                socks5_port: port,
                locked,
                ..RouteConfig::default()
            };
            config.egress.routes.insert(name.into(), route);
            config
        };
        let running = with("home", "home-router", 1055, true);
        // The lock came after the start: what the worker runs with counts, not that.
        let started = with("home", "first-router", 1055, false);
        let reload = |next| on_reload(&started, &running, next);
        let home = &running.egress.routes["home"];

        // Another exit node, with the lock taken off, and other programs, another folder and
        // another page to check with.
        let mut next = with("home", "server", 1055, false);
        next.tailscale_binary = "/tmp/tailscale".into();
        next.egress.tailscaled_binary = "/tmp/tailscaled".into();
        next.egress.state_dir = "/tmp/elsewhere".into();
        // A page that fails for one exit node would move a fail-over route to its next.
        next.egress.check_url = "https://example.com/other".into();
        next.egress.check_seconds = 60;
        next.command_timeout_ms = 5000;
        let kept = reload(next).unwrap();
        assert_eq!(
            kept,
            WorkerConfig {
                command_timeout_ms: 5000,
                ..running.clone()
            },
            "only the rest reloads"
        );
        // Taken out altogether.
        let kept = reload(WorkerConfig::default()).unwrap();
        assert_eq!(kept, running);
        // Another route may come beside it, but not on its port.
        let kept = reload(with("office", "router", 1057, false)).unwrap();
        assert_eq!(&kept.egress.routes["home"], home);
        assert_eq!(kept.egress.routes["office"].exit_nodes, ["router"]);
        let error = reload(with("office", "router", 1055, false)).unwrap_err();
        assert!(
            error.contains("socks5_port") && error.contains("locked"),
            "{error}"
        );

        // Nor under the name of its exit node, which would then name neither machine.
        let mut next = with("office", "router", 1057, false);
        next.egress.routes.get_mut("office").unwrap().hostname = "home-router".into();
        let error = reload(next).unwrap_err();
        assert!(error.contains("an exit node of route `home`"), "{error}");

        // Another credential would sign its node in to another tailnet, if it makes its own keys.
        let mut next = running.clone();
        next.api.tailnet = "other.example".into();
        next.api.api_key = "secret://OTHER_KEY".into();
        assert_eq!(reload(next.clone()).unwrap(), next, "its key is stored");
        let mut tagged = running.clone();
        let home = tagged.egress.routes.get_mut("home").unwrap();
        home.tag = "tag:egress".into();
        assert_eq!(on_reload(&started, &tagged, next).unwrap(), tagged);

        // A route that is not locked reloads, and takes a lock.
        let next = with("home", "server", 1055, true);
        let unlocked = with("home", "home-router", 1055, false);
        assert_eq!(on_reload(&started, &unlocked, next.clone()).unwrap(), next);
    }

    #[test]
    fn guarded_paths_stay_in_their_folder() {
        let base = std::env::temp_dir().join(format!("ts-guard-files-{}", std::process::id()));
        let root = base.join("files");
        let path = |rest: &str| format!("{}/{rest}", root.display());
        assert!(inside(&root, &path("cert.pem")).is_ok());
        assert!(inside(&root, &path("new/folder/cert.pem")).is_ok());
        assert!(inside(&root, "/etc/ssl/key.pem").is_err());
        assert!(inside(&root, &path("../elsewhere")).is_err());
        assert!(inside(&root, "relative/path").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
            std::os::unix::fs::symlink(base.join("nowhere"), root.join("dangling")).unwrap();
            assert!(inside(&root, &path("out/passwd")).is_err());
            assert!(inside(&root, &path("dangling")).is_err());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
