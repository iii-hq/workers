//! `tailscale::egress::status`, `verify`, `use` and `exit-nodes::list`, and the `tailscale::egress::on-changed`
//! event.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::exit_address::{self, Expected, ExpectedBy};
use super::routes::{
    self, ListInput, ListOutput, RemoveInput, RemoveOutput, RouteSummary, SetInput,
};
use super::{Egress, Emit, RouteState, decide};
use crate::functions::{FunctionSpec, keys, spec};

pub const STATUS_ID: &str = "tailscale::egress::status";
pub const VERIFY_ID: &str = "tailscale::egress::verify";
pub const ON_CHANGED_ID: &str = "tailscale::egress::on-changed";
pub const USE_ID: &str = "tailscale::egress::use";
pub const EXIT_NODES_ID: &str = "tailscale::egress::exit-nodes::list";

const STATUS_DESC: &str = "Whether an egress route is up: its own userspace node runs, its exit node is in use and online. Returns the route's proxy (socks5h on loopback), which forwards only while the route is up and refuses otherwise. `listening` says the worker holds the route's ports, bound as soon as the route is defined, so nothing else on the host answers there. Call it before sending through the route; when `up` is false, `reason` says why.";
const VERIFY_DESC: &str = "Fetch the check page through an egress route and report the public address it saw, so a caller knows its traffic leaves at the exit node. The address must be one of the route's `expect_addresses`, or, when that list is empty, a public endpoint the route's own node sees for its exit node; `expected_by` says which. The page is also fetched straight from this machine (`direct_address`). `ok` is false when the route is down, the fetch fails, the address matches neither, nothing can prove it (an empty list never passes on its own), or the route's address is this machine's own, so the exit node cannot be told apart. When the page cannot be fetched from this machine, `direct_note` says why, and only an address in `expect_addresses` still passes.";
const USE_DESC: &str = "Send an egress route through one of its exit nodes by hand, whatever its order says, for hold_minutes (default 60); exit_node null hands the route back to its settings. The address the route's traffic leaves from changes; while that node is down the route stays down. A locked route is refused.";
const EXIT_NODES_DESC: &str = "The exit nodes an egress route can use: the devices its own node sees offering themselves as one, whether each is online or in use, and under which name the route lists it. For choosing what to put into the route's `exit_nodes`. `reason` says why when the route's node could not be asked; an empty list without it means that no device offers itself.";
const ON_CHANGED_DESC: &str = "Called with an egress route's state whenever it changes (up or down, exit node, reason). Observe it; only this worker calls it.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouteInput {
    /// Route name, as in the worker's `egress.routes` settings.
    pub route: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UseInput {
    /// Route name.
    pub route: String,
    /// One of the route's exit nodes; null hands the route back to its settings.
    #[serde(default)]
    pub exit_node: Option<String>,
    /// How long the choice holds, in minutes (1 to 10080).
    #[serde(default)]
    pub hold_minutes: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyOutput {
    /// Traffic through the route reached the check page from an address of the exit node. While
    /// `direct_note` is set, only the route's `expect_addresses` say it is not this machine's own.
    pub ok: bool,
    /// Route name.
    pub route: String,
    /// The public address the check page saw.
    pub address_seen: Option<String>,
    /// The exit node the route uses.
    pub exit_node: String,
    /// What the seen address was held against: `list` (the route's `expect_addresses`) or
    /// `tailnet` (the exit node's public endpoints, as the route's own node sees them); null
    /// when no address was seen or nothing could prove it.
    pub expected_by: Option<ExpectedBy>,
    /// Why `ok` is false.
    pub reason: Option<String>,
    /// The public address the check page saw when fetched straight from this machine, without
    /// the route; null when that fetch failed or no address was seen through the route. When
    /// it equals `address_seen`, the route cannot be told apart from this machine's own way
    /// out (the exit node shares this machine's public address) and `ok` is false. It is
    /// fetched over the same IP family as `address_seen`, so the two can be compared.
    pub direct_address: Option<String>,
    /// Why `direct_address` is null when a page was seen through the route: this machine has no
    /// way to reach the check page over that family, or the fetch failed. `ok` is then true only
    /// for an address in the route's `expect_addresses`.
    pub direct_note: Option<String>,
}

/// A device that offers itself as an exit node to a route's own node.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RouteExitNode {
    /// Its host name; two devices can share one.
    pub name: String,
    /// Its MagicDNS name, without the final dot.
    pub dns_name: String,
    /// Its Tailscale addresses.
    pub addresses: Vec<String>,
    /// Whether it is online.
    pub online: bool,
    /// Whether the route's node uses it now.
    pub in_use: bool,
    /// The first entry of the route's `exit_nodes` that names this device and no other; null when
    /// there is none.
    pub listed_as: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ExitNodesOutput {
    /// Route name.
    pub route: String,
    /// The devices, by MagicDNS name.
    pub exit_nodes: Vec<RouteExitNode>,
    /// Why the route's node could not be asked; null when it was.
    pub reason: Option<String>,
}

/// Why `verify` fails when the route's address is this machine's own.
pub const SAME_AS_DIRECT: &str = "the route's exit address is the same as this machine's own; the exit node cannot be told apart";

/// Why `verify` fails when the page could not be fetched without the route, and only the tailnet
/// says whose the address is.
pub const NOT_COMPARED: &str = "the check page could not be fetched without the route, so its exit address may be this machine's own; put it in the route's expect_addresses if you know it is the exit node's";

/// How long each fetch of the check page may take, through the route and straight out alike.
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

pub(super) fn check_timeout() -> std::time::Duration {
    CHECK_TIMEOUT
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<RouteInput, RouteState>(STATUS_ID, STATUS_DESC),
        spec::<RouteInput, VerifyOutput>(VERIFY_ID, VERIFY_DESC),
        spec::<UseInput, RouteState>(USE_ID, USE_DESC),
        spec::<RouteInput, ExitNodesOutput>(EXIT_NODES_ID, EXIT_NODES_DESC),
        spec::<ListInput, ListOutput>(routes::LIST_ID, routes::LIST_DESC),
        spec::<SetInput, RouteSummary>(routes::SET_ID, routes::SET_DESC),
        spec::<RemoveInput, RemoveOutput>(routes::REMOVE_ID, routes::REMOVE_DESC),
        spec::<RouteState, RouteState>(ON_CHANGED_ID, ON_CHANGED_DESC),
    ]
}

/// Registers the private event `tailscale::egress::on-changed` and returns its emitter, which
/// does not wait and is skipped while nobody observes. One task makes the calls, each after the
/// one before has ended, so a route's down reaches the engine before its up.
pub fn register_event(iii: &IIIClient) -> Emit {
    let function = iii.register_function(
        ON_CHANGED_ID,
        RegisterFunction::new(|event: serde_json::Value| Ok::<_, Error>(event))
            .description(ON_CHANGED_DESC)
            .request_format(
                serde_json::to_value(schemars::schema_for!(RouteState)).unwrap_or_default(),
            )
            .response_format(
                serde_json::to_value(schemars::schema_for!(RouteState)).unwrap_or_default(),
            )
            .private(),
    );
    let iii = iii.clone();
    let (changes, mut queue) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    tokio::spawn(async move {
        while let Some(payload) = queue.recv().await {
            // Not a void call: the SDK runs those side by side.
            let request = CallRequest {
                function_id: ON_CHANGED_ID.to_string(),
                payload,
                action: None,
                timeout_ms: None,
            };
            if let Err(error) = iii.call(request).await {
                tracing::warn!(%error, "an egress route's change was not emitted");
            }
        }
    });
    Arc::new(move |state: RouteState| {
        if function.is_observed() {
            let _ = changes.send(serde_json::to_value(&state).unwrap_or_default());
        }
    })
}

pub fn register(iii: &IIIClient, egress: &Arc<Egress>) {
    let shared = egress.clone();
    iii.register_function(
        STATUS_ID,
        RegisterFunction::new_async(move |input: RouteInput| {
            let egress = shared.clone();
            async move { status(&egress, input).map_err(Error::Handler) }
        })
        .description(STATUS_DESC),
    );
    let shared = egress.clone();
    iii.register_function(
        USE_ID,
        RegisterFunction::new_async(move |input: UseInput| {
            let egress = shared.clone();
            async move { use_exit_node(&egress, input).await.map_err(Error::Handler) }
        })
        .description(USE_DESC),
    );
    let shared = egress.clone();
    iii.register_function(
        EXIT_NODES_ID,
        RegisterFunction::new_async(move |input: RouteInput| {
            let egress = shared.clone();
            async move { exit_nodes(&egress, input).await.map_err(Error::Handler) }
        })
        .description(EXIT_NODES_DESC),
    );
    let shared = egress.clone();
    iii.register_function(
        routes::LIST_ID,
        RegisterFunction::new_async(move |input: ListInput| {
            let egress = shared.clone();
            async move { Ok::<_, Error>(routes::list(&egress, input)) }
        })
        .description(routes::LIST_DESC),
    );
    let shared = egress.clone();
    iii.register_function(
        routes::SET_ID,
        // As with `keys::*`: a key pasted in place of its secret's name is in no error, and
        // nobody may observe the function, since an observer would get a copy.
        RegisterFunction::new_async(move |input: serde_json::Value| {
            let egress = shared.clone();
            async move {
                let input = keys::parse::<SetInput>(input).map_err(Error::Handler)?;
                routes::set(&egress, input).await.map_err(Error::Handler)
            }
        })
        .description(routes::SET_DESC)
        .request_format(keys::schema::<SetInput>())
        .response_format(keys::schema::<RouteSummary>())
        .observable(false),
    );
    let shared = egress.clone();
    iii.register_function(
        routes::REMOVE_ID,
        RegisterFunction::new_async(move |input: RemoveInput| {
            let egress = shared.clone();
            async move { routes::remove(&egress, input).await.map_err(Error::Handler) }
        })
        .description(routes::REMOVE_DESC),
    );
    let shared = egress.clone();
    iii.register_function(
        VERIFY_ID,
        RegisterFunction::new_async(move |input: RouteInput| {
            let egress = shared.clone();
            async move { verify(&egress, input).await.map_err(Error::Handler) }
        })
        .description(VERIFY_DESC),
    );
}

pub async fn use_exit_node(egress: &Egress, input: UseInput) -> Result<RouteState, String> {
    known(egress, &input.route)?;
    let hold = input.hold_minutes.unwrap_or(60);
    if !(1..=10_080).contains(&hold) {
        return Err("invalid_request: hold_minutes is 1 to 10080".to_string());
    }
    let choice = input
        .exit_node
        .map(|node| (node, std::time::Duration::from_secs(hold * 60)));
    egress.set_by_hand(&input.route, choice).await?;
    egress.tick().await;
    status(egress, RouteInput { route: input.route })
}

pub async fn exit_nodes(egress: &Egress, input: RouteInput) -> Result<ExitNodesOutput, String> {
    known(egress, &input.route)?;
    let settings = egress.settings();
    let listed = settings.egress.routes.get(&input.route);
    let listed = listed.map_or(&[][..], |route| route.exit_nodes.as_slice());
    let (mut exit_nodes, reason) = match egress.seen_by(&input.route).await {
        Ok(status) => {
            let nodes = status.peers.iter().filter(|peer| peer.exit_option);
            let nodes = nodes.map(|peer| RouteExitNode {
                name: peer.host_name.clone(),
                dns_name: peer.dns_name.trim_end_matches('.').to_string(),
                addresses: peer.addresses.clone(),
                online: peer.online,
                in_use: peer.in_use,
                listed_as: listed
                    .iter()
                    .find(|name| {
                        decide::find_peer(&status, name).is_some_and(|p| std::ptr::eq(p, peer))
                    })
                    .cloned(),
            });
            (nodes.collect::<Vec<_>>(), None)
        }
        Err(reason) => (Vec::new(), Some(reason)),
    };
    exit_nodes.sort_by(|a, b| a.dns_name.cmp(&b.dns_name));
    Ok(ExitNodesOutput {
        route: input.route,
        exit_nodes,
        reason,
    })
}

fn known(egress: &Egress, route: &str) -> Result<(), String> {
    let settings = egress.settings();
    if settings.egress.routes.contains_key(route) {
        return Ok(());
    }
    let names: Vec<&str> = settings.egress.routes.keys().map(String::as_str).collect();
    Err(format!(
        "unknown_route: no egress route `{route}`; configured: {}",
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    ))
}

pub fn status(egress: &Egress, input: RouteInput) -> Result<RouteState, String> {
    known(egress, &input.route)?;
    egress.state(&input.route).ok_or_else(|| {
        format!(
            "starting: route `{}` has not been read yet; ask again in a few seconds",
            input.route
        )
    })
}

pub async fn verify(egress: &Egress, input: RouteInput) -> Result<VerifyOutput, String> {
    let state = status(
        egress,
        RouteInput {
            route: input.route.clone(),
        },
    )?;
    let settings = egress.settings();
    let route = settings
        .egress
        .routes
        .get(&input.route)
        .cloned()
        .unwrap_or_default();
    let fail = |reason: String| VerifyOutput {
        ok: false,
        route: input.route.clone(),
        address_seen: None,
        exit_node: state.exit_node.name.clone(),
        expected_by: None,
        reason: Some(reason),
        direct_address: None,
        direct_note: None,
    };
    if !state.up {
        return Ok(fail(
            state
                .reason
                .clone()
                .unwrap_or_else(|| "the route is down".into()),
        ));
    }
    if settings.egress.check_url.is_empty() {
        return Ok(fail("egress.check_url is empty".into()));
    }
    let Some(admission) = egress.admission(&input.route, &route) else {
        return Ok(fail("the route changed as it was read; ask again".into()));
    };
    let client = egress.client_for(route.socks5_port)?;
    let answer = match client.get(&settings.egress.check_url).send().await {
        Ok(answer) if answer.status().is_success() => answer.text().await.unwrap_or_default(),
        Ok(answer) => return Ok(fail(format!("the check page answered {}", answer.status()))),
        Err(error) => {
            return Ok(fail(format!(
                "the check page did not answer through the route: {}",
                error.without_url()
            )));
        }
    };
    let Some(seen) = exit_address::address_of(&answer) else {
        return Ok(fail(
            "the check page did not answer with an IP address".into(),
        ));
    };
    let expected = if route.expect_addresses.is_empty() {
        Expected::Tailnet(
            egress
                .exit_endpoints(&input.route, &state.exit_node.name)
                .await,
        )
    } else {
        Expected::List(route.expect_addresses.clone())
    };
    let verdict = exit_address::judge(seen, &expected, &state.exit_node.name);
    // An exit node that shares this machine's public address passes every check above while
    // proving nothing: the same page fetched without the route, over the same IP family, says so.
    // One deadline for all of it: looking up the page's name can hang as well as the fetch.
    let direct = direct_address(&settings.egress.check_url, seen);
    let (direct_address, direct_note) = match tokio::time::timeout(CHECK_TIMEOUT, direct).await {
        Ok(Ok(address)) => (Some(address), None),
        Ok(Err(note)) => (None, Some(note)),
        Err(_) => (
            None,
            Some("the check page did not answer this machine in time".to_string()),
        ),
    };
    // Last, after all that takes a while: the page may have been fetched through one exit node
    // and the endpoints read of another, or the route be down by now.
    let unchanged = admission.holds()
        && egress
            .state(&input.route)
            .is_some_and(|now| now.up && now.exit_node == state.exit_node);
    if !unchanged {
        return Ok(fail("the route changed during the check; ask again".into()));
    }
    let same = direct_address == Some(seen);
    // Without that page, an endpoint the tailnet shows may be one this machine shares; an address
    // in the route's list was named as the exit node's.
    let not_compared =
        verdict.ok && direct_address.is_none() && verdict.expected_by != Some(ExpectedBy::List);
    Ok(VerifyOutput {
        ok: verdict.ok && !same && !not_compared,
        route: input.route,
        address_seen: Some(seen.to_string()),
        exit_node: state.exit_node.name,
        expected_by: verdict.expected_by,
        reason: if same {
            Some(SAME_AS_DIRECT.to_string())
        } else if not_compared {
            Some(NOT_COMPARED.to_string())
        } else {
            verdict.reason
        },
        direct_address: direct_address.map(|address| address.to_string()),
        direct_note,
    })
}

/// The address the check page sees when fetched straight from this machine, with no proxy and
/// the same timeout as through the route, over the IP family of `seen` (the address it saw
/// through the route): an IPv4 address seen through the route is compared with this machine's
/// IPv4 one, never with its IPv6 one. `Err` says why there is none.
async fn direct_address(check_url: &str, seen: IpAddr) -> Result<IpAddr, String> {
    let url = url::Url::parse(check_url).map_err(|error| format!("check_url: {error}"))?;
    let port = url.port_or_known_default().ok_or("check_url has no port")?;
    let v4 = seen.is_ipv4();
    let addresses: Vec<SocketAddr> = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![SocketAddr::new(IpAddr::V4(ip), port)],
        Some(url::Host::Ipv6(ip)) => vec![SocketAddr::new(IpAddr::V6(ip), port)],
        Some(url::Host::Domain(host)) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|error| format!("check_url's host does not resolve here: {error}"))?
            .collect(),
        None => return Err("check_url has no host".to_string()),
    };
    let same: Vec<SocketAddr> = addresses
        .into_iter()
        .filter(|address| address.ip().to_canonical().is_ipv4() == v4)
        .collect();
    if same.is_empty() {
        let family = if v4 { "IPv4" } else { "IPv6" };
        return Err(format!(
            "the route's address is {family} and check_url has no {family} address to fetch it over from this machine, so the two cannot be compared"
        ));
    }
    let unspecified = if v4 {
        IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED)
    };
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(CHECK_TIMEOUT)
        .local_address(unspecified);
    if let Some(url::Host::Domain(host)) = url.host() {
        client = client.resolve_to_addrs(host, &same);
    }
    let client = client
        .build()
        .map_err(|error| format!("no client for the direct fetch: {error}"))?;
    let failed = |why: String| {
        format!("the check page could not be fetched straight from this machine: {why}")
    };
    let answer = client
        .get(check_url)
        .send()
        .await
        .map_err(|error| failed(error.without_url().to_string()))?;
    if !answer.status().is_success() {
        return Err(failed(format!("it answered {}", answer.status())));
    }
    let text = answer
        .text()
        .await
        .map_err(|error| failed(error.without_url().to_string()))?;
    exit_address::address_of(&text)
        .ok_or_else(|| failed("it did not answer with an IP address".to_string()))
}
