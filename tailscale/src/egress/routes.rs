//! `tailscale::egress::routes::*`: the egress routes as a person manages them in iii.
//!
//! A route is a setting of this worker (`egress.routes`), changed while it runs: `set` creates
//! or changes one, `remove` takes one out, and `list` shows every route with its state. The
//! worker writes its own settings entry through `configuration`, and picks the change up as it
//! picks up any other. A route's auth key is named by reference, never passed, or made by the
//! worker with the route's tag.

use std::collections::{BTreeMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::config::{OnDown, RouteConfig, valid_route_name};
use super::{Egress, RouteState};
use crate::api::secrets;
use crate::config::WorkerConfig;
use crate::configuration::config_id;
use crate::guard;

pub const LIST_ID: &str = "tailscale::egress::routes::list";
pub const SET_ID: &str = "tailscale::egress::routes::set";
pub const REMOVE_ID: &str = "tailscale::egress::routes::remove";

pub const LIST_DESC: &str = "Every egress route this worker has, with its exit nodes, its proxies on loopback, whether its node has signed in, and its state (up, why not, the exit node in use).";
pub const SET_DESC: &str = "Create or change an egress route: a userspace node of its own that sends traffic out through the exit nodes you name, failing closed by default. `auth_key` names the secret that holds a tailnet auth key (`secret://NAME`), needed for the node to sign in; never pass the key itself. With `tag` instead (such as `tag:egress`), the worker makes a one-time key with that tag through the admin API whenever the node has to sign in, for which its OAuth client must carry exactly this tag, or a tag that owns it. A new route gets the ports you leave out; an existing one keeps everything you leave out. Pass the ordered list from `routes::list` as `expected_exit_nodes` to get `conflict:` without saving if the list changed or the route was removed. A locked route is refused.";
pub const REMOVE_DESC: &str = "Take an egress route out: its node stops and its proxies close. Its node stays in the tailnet and its state folder on disk, so the same route set again keeps its identity. A locked route is refused.";

/// The first loopback port a route's proxies are given, and the first WireGuard port.
const FIRST_PROXY_PORT: u16 = 1055;
const FIRST_WIREGUARD_PORT: u16 = 41642;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// Every route, in name order.
    pub routes: Vec<RouteSummary>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSummary {
    /// Route name.
    pub route: String,
    /// Exit nodes in order of preference.
    pub exit_nodes: Vec<String>,
    /// What the route does while its exit node is down.
    pub on_down: OnDown,
    /// The worker keeps the route's settings as they are until it restarts. What keeps its node
    /// from connecting past the exit node is `confined`.
    pub locked: bool,
    /// The route's SOCKS5 proxy on loopback (`socks5h`).
    pub proxy: String,
    /// The route's HTTP proxy on loopback, when it has one.
    pub http_proxy: Option<String>,
    /// The UDP port its node takes for WireGuard; 0: one the system picks.
    pub wireguard_port: u16,
    /// The reference its auth key is read from; empty when it names none.
    pub auth_key: String,
    /// The tag of the keys the worker makes for its node; empty when it makes none.
    pub tag: String,
    /// Its node has signed in to the tailnet before; it keeps its identity, and needs a key
    /// again only once Tailscale expires its own.
    pub joined: bool,
    /// The route's state; none until the worker has read it once.
    pub state: Option<RouteState>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetInput {
    /// Route name: lowercase letters, digits and `-`, starting with a letter, 32 at most.
    pub route: String,
    /// Exit nodes in order of preference, by host name, MagicDNS name or Tailscale IP.
    pub exit_nodes: Vec<String>,
    /// The route's `exit_nodes` as last read, in the same order. Omit to skip the check.
    #[serde(default)]
    pub expected_exit_nodes: Option<Vec<String>>,
    /// `fail-closed` (default) or `fail-over`.
    #[serde(default)]
    pub on_down: Option<OnDown>,
    /// Loopback port of its SOCKS5 proxy; left out: the route's own, or one picked for a new route.
    #[serde(default)]
    pub socks5_port: Option<u16>,
    /// Loopback port of its HTTP proxy; 0: none; left out: the route's own.
    #[serde(default)]
    pub http_port: Option<u16>,
    /// UDP port for WireGuard; left out: the route's own, or one picked for a new route.
    #[serde(default)]
    pub wireguard_port: Option<u16>,
    /// Host name of its node; left out: the route's own (empty: `iii-egress-<route>`).
    #[serde(default)]
    pub hostname: Option<String>,
    /// Where the node's auth key is kept, as `secret://NAME`, readable by `tailscale`; replaces
    /// `tag`. Left out: the route's own.
    #[serde(default)]
    pub auth_key: Option<String>,
    /// The tag of the keys the worker makes for the node; replaces `auth_key`. Left out: the
    /// route's own.
    #[serde(default)]
    pub tag: Option<String>,
    /// Whatever else a call names. The engine adds fields of its own, which start with `_`.
    #[serde(flatten)]
    #[schemars(skip)]
    pub others: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// Route name.
    pub route: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveOutput {
    /// Route name.
    pub route: String,
    /// The route is out of the worker's settings.
    pub removed: bool,
}

fn summary(egress: &Egress, name: &str, route: &RouteConfig) -> RouteSummary {
    let settings = egress.settings();
    let mut state = egress.state(name);
    // Just saved, the names may be ahead of the ones the worker has looked for.
    if let Some(state) = &mut state {
        let seen = state.exit_nodes.iter().map(|node| &node.name);
        if seen.ne(&route.exit_nodes) {
            state.exit_nodes = super::listed_exit_nodes(route, None);
        }
    }
    RouteSummary {
        route: name.to_string(),
        exit_nodes: route.exit_nodes.clone(),
        on_down: route.on_down,
        locked: route.locked,
        proxy: format!("socks5h://127.0.0.1:{}", route.socks5_port),
        http_proxy: (route.http_port != 0).then(|| format!("http://127.0.0.1:{}", route.http_port)),
        wireguard_port: route.wireguard_port,
        auth_key: route.auth_key.clone(),
        tag: route.tag.clone(),
        joined: settings
            .egress
            .state_root()
            .join(name)
            .join(super::JOINED)
            .exists(),
        state,
    }
}

pub fn list(egress: &Egress, _: ListInput) -> ListOutput {
    let settings = egress.settings();
    ListOutput {
        routes: settings
            .egress
            .routes
            .iter()
            .map(|(name, route)| summary(egress, name, route))
            .collect(),
    }
}

/// The first port from `first` up that `taken` does not hold.
fn free_from(first: u16, taken: &HashSet<u16>) -> u16 {
    (first..=u16::MAX)
        .find(|port| !taken.contains(port))
        .unwrap_or(first)
}

/// The worker's settings as stored now, templates filled in: those it runs with may lag behind a
/// change just saved.
async fn current(egress: &Egress) -> Result<WorkerConfig, String> {
    let answer = (egress.engine())(
        "configuration::get".to_string(),
        json!({ "id": config_id() }),
    )
    .await
    .map_err(|error| format!("unavailable: the settings could not be read: {error}"))?;
    match answer.get("value").filter(|value| !value.is_null()) {
        Some(value) => WorkerConfig::from_json(value),
        None => Ok(WorkerConfig::default()),
    }
}

/// Changes the routes in the worker's stored settings, `${VAR}` templates and every other field
/// left as they are.
async fn store(
    egress: &Egress,
    change: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> Result<(), String> {
    let call = |function: &str, payload| (egress.engine())(function.to_string(), payload);
    let answer = call(
        "configuration::get",
        json!({ "id": config_id(), "raw": true }),
    )
    .await
    .map_err(|error| format!("unavailable: the settings could not be read: {error}"))?;
    let mut value = answer
        .get("value")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    // The settings may be stored under the worker's name (`WorkerConfig::from_json`).
    let settings = match value.get("tailscale") {
        Some(_) => &mut value["tailscale"],
        None => &mut value,
    };
    let routes = &mut settings["egress"]["routes"];
    if routes.is_null() {
        *routes = json!({});
    }
    change(
        routes
            .as_object_mut()
            .ok_or("invalid_configuration: egress.routes is not a map")?,
    );
    call(
        "configuration::set",
        json!({ "id": config_id(), "value": value }),
    )
    .await
    .map(drop)
    .map_err(|error| format!("unavailable: the settings could not be saved: {error}"))
}

/// Refuses to change a route that is locked: in the settings the worker runs with, whatever is
/// stored since, or in those stored now.
pub(super) fn unlocked(
    egress: &Egress,
    name: &str,
    stored: Option<&RouteConfig>,
) -> Result<(), String> {
    let running = egress.settings();
    let locked = |route: Option<&RouteConfig>| route.is_some_and(|route| route.locked);
    if locked(running.egress.routes.get(name)) || locked(stored) {
        return Err(format!(
            "refused: route `{name}` is locked; to change it, take `locked` off in the worker's settings and restart the worker"
        ));
    }
    Ok(())
}

pub async fn set(egress: &Egress, input: SetInput) -> Result<RouteSummary, String> {
    // Whoever asks for a confined route here must not get an open one without a word.
    // What it wrote is not repeated, here and below: it may be a key in the wrong place.
    if input.others.keys().any(|name| !name.starts_with('_')) {
        return Err(
            "invalid_request: a field is not one of this function's (`confined`, `ports` and `locked` are set in the worker's settings); nothing was changed"
                .to_string(),
        );
    }
    // These are stored, listed and sent to observers, so a key pasted here must go no further.
    if [&input.route]
        .into_iter()
        .chain(&input.exit_nodes)
        .chain(input.expected_exit_nodes.iter().flatten())
        .chain(&input.hostname)
        .chain(&input.tag)
        .any(|text| text.contains("tskey-"))
    {
        return Err(
            "invalid_request: no field takes a key's value; nothing was changed".to_string(),
        );
    }
    let name = input.route.trim().to_string();
    if !valid_route_name(&name) {
        return Err(
            "invalid_request: `route` is not a route name (lowercase letters, digits and `-`, starting with a letter, 32 at most)"
                .to_string(),
        );
    }
    let _saving = egress.saving.lock().await;
    let mut settings = current(egress).await?;
    let running = egress.settings();
    let stored = settings.egress.routes.remove(&name);
    unlocked(egress, &name, stored.as_ref())?;
    if let Some(expected) = &input.expected_exit_nodes {
        let Some(route) = &stored else {
            return Err("conflict: the route was removed meanwhile.".into());
        };
        if &route.exit_nodes != expected {
            return Err(
                "conflict: its exit nodes were changed meanwhile. Check the choice, then apply it again."
                    .into(),
            );
        }
    }
    let new = stored.is_none();
    let mut route = stored.unwrap_or_default();
    // What this call sets. The rest of a stored route stays as written, templates included.
    let mut changed = vec!["exit_nodes"];
    route.exit_nodes = input
        .exit_nodes
        .iter()
        .map(|node| node.trim().to_string())
        .collect();
    if let Some(auth_key) = &input.auth_key {
        // Never repeated: it may be the key itself.
        route.auth_key = secrets::reference(auth_key).ok_or(
            "invalid_request: auth_key names where the key is kept (secret://NAME), never the key itself; nothing was changed",
        )?;
        changed.push("auth_key");
    }
    if let Some(tag) = &input.tag {
        route.tag = tag.trim().to_string();
        changed.push("tag");
    }
    // A route has one or the other. The one this call does not name is written empty even when it
    // reads as empty now: a template stored there may not later.
    if input.auth_key.is_none() && input.tag.is_some() && !route.tag.is_empty() {
        route.auth_key.clear();
        changed.push("auth_key");
    } else if input.auth_key.is_some() && input.tag.is_none() {
        route.tag.clear();
        changed.push("tag");
    }
    if let Some(on_down) = input.on_down {
        route.on_down = on_down;
        changed.push("on_down");
    }
    if let Some(hostname) = input.hostname {
        route.hostname = hostname.trim().to_string();
        changed.push("hostname");
    }
    if let Some(port) = input.http_port {
        route.http_port = port;
        changed.push("http_port");
    }
    // A locked route keeps its ports while the worker runs, whatever is stored since.
    let locked = || running.egress.routes.values().filter(|route| route.locked);
    let others = || settings.egress.routes.values().chain(locked());
    if let Some(port) = input.socks5_port {
        route.socks5_port = port;
        changed.push("socks5_port");
    } else if new {
        let taken = others()
            .flat_map(|other| [other.socks5_port, other.http_port])
            .chain([route.http_port])
            .collect();
        route.socks5_port = free_from(FIRST_PROXY_PORT, &taken);
    }
    if let Some(port) = input.wireguard_port {
        route.wireguard_port = port;
        changed.push("wireguard_port");
    } else if new {
        let taken = others().map(|other| other.wireguard_port).collect();
        route.wireguard_port = free_from(FIRST_WIREGUARD_PORT, &taken);
    }
    settings.egress.routes.insert(name.clone(), route.clone());
    // As stored, which counts from the next start, and as this worker takes it on.
    let taken = settings
        .validate()
        .and_then(|()| guard::taken_on(&running, settings))
        .map_err(|error| format!("invalid_request: {error}; nothing was changed"))?;
    guard::allow_routes(&running, &taken)?;
    let stored = serde_json::to_value(&route).expect("a route serializes");
    store(egress, |routes| match routes.get_mut(&name) {
        Some(Value::Object(entry)) => {
            for field in changed {
                entry.insert(field.to_string(), stored[field].clone());
            }
        }
        _ => {
            routes.insert(name.clone(), stored);
        }
    })
    .await?;
    Ok(summary(egress, &name, &taken.egress.routes[&name]))
}

pub async fn remove(egress: &Egress, input: RemoveInput) -> Result<RemoveOutput, String> {
    let name = input.route.trim().to_string();
    let _saving = egress.saving.lock().await;
    let mut settings = current(egress).await?;
    let stored = settings.egress.routes.remove(&name);
    unlocked(egress, &name, stored.as_ref())?;
    if stored.is_none() {
        return Err(format!("unknown_route: no egress route `{name}`"));
    }
    let running = egress.settings();
    // Settings that do not fit beside a locked route are not taken on at all, and one route less
    // can only bring them closer to it.
    if let Ok(taken) = guard::taken_on(&running, settings) {
        guard::allow_routes(&running, &taken)?;
    }
    store(egress, |routes| {
        routes.remove(&name);
    })
    .await?;
    Ok(RemoveOutput {
        route: name,
        removed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_picked_past_those_taken() {
        let taken: HashSet<u16> = [1055, 1056, 0].into_iter().collect();
        assert_eq!(free_from(1055, &taken), 1057);
        assert_eq!(free_from(41642, &HashSet::new()), 41642);
    }
}
