//! `tailscale::devices::*`: every device of the tailnet, through the admin API.
//! `peers::list` is what this node sees; these are what the control plane knows.

use std::sync::Arc;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{FunctionSpec, register_api_fn, spec};
use crate::api::{Api, Request, segment, this_node};

pub const LIST_ID: &str = "tailscale::devices::list";
pub const GET_ID: &str = "tailscale::devices::get";
pub const ROUTES_LIST_ID: &str = "tailscale::devices::routes::list";
pub const AUTHORIZE_ID: &str = "tailscale::devices::authorize";
pub const DELETE_ID: &str = "tailscale::devices::delete";
pub const EXPIRE_ID: &str = "tailscale::devices::expire";
pub const RENAME_ID: &str = "tailscale::devices::rename";
pub const TAGS_SET_ID: &str = "tailscale::devices::tags::set";
pub const ROUTES_SET_ID: &str = "tailscale::devices::routes::set";
pub const KEY_EXPIRY_SET_ID: &str = "tailscale::devices::key-expiry::set";
pub const IP_SET_ID: &str = "tailscale::devices::ip::set";

/// Ends the description of every write that reads the device back afterwards.
macro_rules! read_back {
    () => {
        " Answers the device as read back after the change. When that read fails the change has still applied: `refreshed` is null and `refresh_error` says why, so retry only devices::get, never the change."
    };
}

const LIST_DESC: &str = "List every device in the tailnet from the admin API: name, addresses, owner, OS, tags, whether it is connected to the control plane, last seen, key expiry, and the routes and exit node it offers and has enabled.";
const GET_DESC: &str = "One device of the tailnet by id, as devices::list describes it.";
const ROUTES_LIST_DESC: &str = "The subnet routes and exit-node routes (0.0.0.0/0, ::/0) a device advertises, and which of them are enabled.";
const AUTHORIZE_DESC: &str = concat!(
    "Authorize a device waiting for approval, or with authorized=false take its authorization away (it drops off the tailnet).",
    read_back!()
);
const DELETE_DESC: &str = "Remove a device from the tailnet. It must sign in again to come back; anything reaching it, or through it, stops.";
const EXPIRE_DESC: &str = concat!(
    "Expire a device's node key now: it is disconnected until it signs in again.",
    read_back!()
);
const RENAME_DESC: &str = concat!(
    "Set a device's machine name (its MagicDNS name). Links using the old name stop resolving.",
    read_back!()
);
const TAGS_SET_DESC: &str = concat!(
    "Replace a device's tags. Tags change what the access policy lets it reach and what reaches it, and a tagged device no longer belongs to its user: check what the access policy grants the new tags first.",
    read_back!()
);
const ROUTES_SET_DESC: &str = "Set which of a device's advertised routes are enabled; routes left out are disabled. Leaving out 0.0.0.0/0 and ::/0 stops it serving as an exit node, and devices using it lose their internet until they switch.";
const KEY_EXPIRY_SET_DESC: &str = concat!(
    "Turn a device's key expiry off (disabled=true) or back on.",
    read_back!()
);
const IP_SET_DESC: &str = concat!(
    "Set a device's Tailscale IPv4 address. Anything addressing it by the old IP stops reaching it.",
    read_back!()
);

/// A device as the control plane knows it. Public node and machine keys are left out.
#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Device {
    /// Stable node id; pass it as `device` to the other functions.
    pub id: String,
    /// MagicDNS name (FQDN).
    pub name: String,
    /// Host name the device reports.
    pub hostname: String,
    /// Tailscale IP addresses.
    pub addresses: Vec<String>,
    /// Owner's login name (for a tagged device, the user who tagged it).
    pub user: String,
    /// Operating system.
    pub os: String,
    /// Tailscale client version.
    pub client_version: String,
    /// Tags (`tag:…`); a tagged device belongs to its tags, not a user.
    pub tags: Vec<String>,
    /// Whether the device is authorized on the tailnet.
    pub authorized: bool,
    /// Whether the device is shared in from another tailnet.
    pub is_external: bool,
    /// Whether the device is connected to the control plane now.
    pub connected: Option<bool>,
    /// When the device was last seen (RFC 3339).
    pub last_seen: Option<String>,
    /// When the device was added (RFC 3339).
    pub created: Option<String>,
    /// When its key expires (RFC 3339); `null` when expiry is disabled.
    pub expires: Option<String>,
    /// Whether key expiry is disabled.
    pub key_expiry_disabled: bool,
    /// Whether a client update is available.
    pub update_available: bool,
    /// Whether it refuses incoming connections (shields up).
    pub blocks_incoming_connections: bool,
    /// Routes it advertises (subnets, and 0.0.0.0/0 + ::/0 when offering an exit node).
    pub advertised_routes: Vec<String>,
    /// Advertised routes an admin has enabled.
    pub enabled_routes: Vec<String>,
    /// Whether it offers to be an exit node.
    pub offers_exit_node: bool,
    /// Whether it serves as an exit node now: it advertises the default routes and they are enabled.
    pub exit_node_enabled: bool,
}

impl Device {
    pub fn from_api(value: &Value) -> Self {
        let text = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let opt = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && !s.starts_with("0001-01-01"))
                .map(ToOwned::to_owned)
        };
        let flag = |field: &str| value.get(field).and_then(Value::as_bool).unwrap_or(false);
        let advertised_routes = strings(value, "advertisedRoutes");
        let enabled_routes = strings(value, "enabledRoutes");
        let id = Some(text("nodeId"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text("id"));
        Self {
            id,
            name: text("name"),
            hostname: text("hostname"),
            addresses: strings(value, "addresses"),
            user: text("user"),
            os: text("os"),
            client_version: text("clientVersion"),
            tags: strings(value, "tags"),
            authorized: flag("authorized"),
            is_external: flag("isExternal"),
            connected: value.get("connectedToControl").and_then(Value::as_bool),
            last_seen: opt("lastSeen"),
            created: opt("created"),
            expires: opt("expires").filter(|_| !flag("keyExpiryDisabled")),
            key_expiry_disabled: flag("keyExpiryDisabled"),
            update_available: flag("updateAvailable"),
            blocks_incoming_connections: flag("blocksIncomingConnections"),
            offers_exit_node: is_exit(&advertised_routes),
            exit_node_enabled: serves_exit(&advertised_routes, &enabled_routes),
            advertised_routes,
            enabled_routes,
        }
    }
}

pub(crate) fn strings(value: &Value, field: &str) -> Vec<String> {
    value
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect()
}

fn is_exit(routes: &[String]) -> bool {
    routes.iter().any(|r| r == "0.0.0.0/0" || r == "::/0")
}

/// An exit node serves only routes it advertises: an approval alone is not enough.
fn serves_exit(advertised: &[String], enabled: &[String]) -> bool {
    enabled
        .iter()
        .any(|r| (r == "0.0.0.0/0" || r == "::/0") && advertised.contains(r))
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// Only devices connected to the control plane now.
    #[serde(default)]
    pub online_only: bool,
    /// Only devices carrying this tag (`tag:…`).
    #[serde(default)]
    pub tag: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// Devices in the tailnet.
    pub devices: Vec<Device>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeviceInput {
    /// Device id from devices::list.
    pub device: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuthorizeInput {
    /// Device id from devices::list.
    pub device: String,
    /// `true` authorizes; `false` takes authorization away.
    #[serde(default = "yes")]
    pub authorized: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenameInput {
    /// Device id from devices::list.
    pub device: String,
    /// New machine name (lowercase letters, digits and hyphens).
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TagsInput {
    /// Device id from devices::list.
    pub device: String,
    /// The full new tag list (`tag:…`); `[]` removes every tag.
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RoutesInput {
    /// Device id from devices::list.
    pub device: String,
    /// Advertised routes to enable; every other advertised route is disabled.
    pub routes: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyExpiryInput {
    /// Device id from devices::list.
    pub device: String,
    /// `true` turns key expiry off; `false` turns it back on.
    pub disabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IpInput {
    /// Device id from devices::list.
    pub device: String,
    /// New IPv4 address inside the tailnet's range (100.64.0.0/10 by default).
    pub ipv4: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RoutesOutput {
    /// Device id.
    pub device: String,
    /// Routes the device advertises.
    pub advertised_routes: Vec<String>,
    /// Routes enabled for it.
    pub enabled_routes: Vec<String>,
    /// Whether it serves as an exit node now.
    pub exit_node_enabled: bool,
}

/// What a write that reads the device back answers once the change has applied.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeOutput {
    /// Device id that was changed.
    pub device: String,
    /// Always true when the call succeeds: the change has taken effect.
    pub applied: bool,
    /// The device as read back after the change; `null` when that read failed.
    pub refreshed: Option<Device>,
    /// Why the read back failed (`<code>: <reason>`); `null` when it worked. The change has
    /// applied all the same: retry only devices::get, never the change.
    pub refresh_error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteOutput {
    /// Device id that was removed.
    pub device: String,
    /// Always true when the call succeeds.
    pub deleted: bool,
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ListInput, ListOutput>(LIST_ID, LIST_DESC),
        spec::<DeviceInput, Device>(GET_ID, GET_DESC),
        spec::<DeviceInput, RoutesOutput>(ROUTES_LIST_ID, ROUTES_LIST_DESC),
        spec::<AuthorizeInput, ChangeOutput>(AUTHORIZE_ID, AUTHORIZE_DESC),
        spec::<DeviceInput, DeleteOutput>(DELETE_ID, DELETE_DESC),
        spec::<DeviceInput, ChangeOutput>(EXPIRE_ID, EXPIRE_DESC),
        spec::<RenameInput, ChangeOutput>(RENAME_ID, RENAME_DESC),
        spec::<TagsInput, ChangeOutput>(TAGS_SET_ID, TAGS_SET_DESC),
        spec::<RoutesInput, RoutesOutput>(ROUTES_SET_ID, ROUTES_SET_DESC),
        spec::<KeyExpiryInput, ChangeOutput>(KEY_EXPIRY_SET_ID, KEY_EXPIRY_SET_DESC),
        spec::<IpInput, ChangeOutput>(IP_SET_ID, IP_SET_DESC),
    ]
}

pub fn register(iii: &IIIClient, api: &Arc<Api>) {
    register_api_fn!(iii, api, LIST_ID, LIST_DESC, ListInput, list);
    register_api_fn!(iii, api, GET_ID, GET_DESC, DeviceInput, get);
    register_api_fn!(
        iii,
        api,
        ROUTES_LIST_ID,
        ROUTES_LIST_DESC,
        DeviceInput,
        routes_list
    );
    register_api_fn!(
        iii,
        api,
        AUTHORIZE_ID,
        AUTHORIZE_DESC,
        AuthorizeInput,
        authorize,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        DELETE_ID,
        DELETE_DESC,
        DeviceInput,
        delete,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        EXPIRE_ID,
        EXPIRE_DESC,
        DeviceInput,
        expire,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        RENAME_ID,
        RENAME_DESC,
        RenameInput,
        rename,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        TAGS_SET_ID,
        TAGS_SET_DESC,
        TagsInput,
        tags_set,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        ROUTES_SET_ID,
        ROUTES_SET_DESC,
        RoutesInput,
        routes_set,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        KEY_EXPIRY_SET_ID,
        KEY_EXPIRY_SET_DESC,
        KeyExpiryInput,
        key_expiry_set,
        needs_human: true
    );
    register_api_fn!(
        iii,
        api,
        IP_SET_ID,
        IP_SET_DESC,
        IpInput,
        ip_set,
        needs_human: true
    );
}

fn device_path(device: &str, rest: &str) -> Result<String, String> {
    Ok(format!("/device/{}{rest}", segment("device", device)?))
}

pub async fn list(api: &Api, input: ListInput) -> Result<ListOutput, String> {
    let response = api
        .send(Request::get(api.tailnet_path("/devices")).query("fields", "all"))
        .await?;
    let devices = response
        .body
        .get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(Device::from_api)
        .filter(|d| !input.online_only || d.connected == Some(true))
        .filter(|d| input.tag.as_ref().is_none_or(|tag| d.tags.contains(tag)))
        .collect();
    Ok(ListOutput { devices })
}

pub async fn get(api: &Api, input: DeviceInput) -> Result<Device, String> {
    let response = api
        .send(Request::get(device_path(&input.device, "")?).query("fields", "all"))
        .await?;
    Ok(Device::from_api(&response.body))
}

pub async fn routes_list(api: &Api, input: DeviceInput) -> Result<RoutesOutput, String> {
    let response = api
        .send(Request::get(device_path(&input.device, "/routes")?))
        .await?;
    Ok(routes_output(&input.device, &response.body))
}

fn routes_output(device: &str, body: &Value) -> RoutesOutput {
    let enabled_routes = strings(body, "enabledRoutes");
    let advertised_routes = strings(body, "advertisedRoutes");
    RoutesOutput {
        device: device.to_string(),
        exit_node_enabled: serves_exit(&advertised_routes, &enabled_routes),
        advertised_routes,
        enabled_routes,
    }
}

/// POST `body` to the device's `rest`, then read the device back. A failed POST is an
/// error, and a 2xx POST has applied whatever its body; once it has succeeded the change stands, so a failed read back is reported in
/// the answer, never as a failure a caller would retry the change for.
async fn change(api: &Api, device: &str, rest: &str, body: Value) -> Result<ChangeOutput, String> {
    this_node::allow_device(api, device).await?;
    // The POST's answer is never read: a 2xx status alone means the change applied.
    api.send(Request::post(device_path(device, rest)?, body).discard_body())
        .await?;
    let read = get(
        api,
        DeviceInput {
            device: device.to_string(),
        },
    )
    .await;
    let (refreshed, refresh_error) = match read {
        Ok(refreshed) => (Some(refreshed), None),
        Err(error) => {
            tracing::warn!(%error, "device change applied; reading it back failed");
            (None, Some(error))
        }
    };
    Ok(ChangeOutput {
        device: device.to_string(),
        applied: true,
        refreshed,
        refresh_error,
    })
}

pub async fn authorize(api: &Api, input: AuthorizeInput) -> Result<ChangeOutput, String> {
    change(
        api,
        &input.device,
        "/authorized",
        json!({ "authorized": input.authorized }),
    )
    .await
}

pub async fn delete(api: &Api, input: DeviceInput) -> Result<DeleteOutput, String> {
    this_node::allow_device(api, &input.device).await?;
    api.send(Request::new(
        reqwest::Method::DELETE,
        device_path(&input.device, "")?,
    ))
    .await?;
    Ok(DeleteOutput {
        device: input.device,
        deleted: true,
    })
}

pub async fn expire(api: &Api, input: DeviceInput) -> Result<ChangeOutput, String> {
    change(api, &input.device, "/expire", json!({})).await
}

pub async fn rename(api: &Api, input: RenameInput) -> Result<ChangeOutput, String> {
    change(api, &input.device, "/name", json!({ "name": input.name })).await
}

pub async fn tags_set(api: &Api, input: TagsInput) -> Result<ChangeOutput, String> {
    if let Some(bad) = input
        .tags
        .iter()
        .find(|t| !t.starts_with("tag:") || t.len() <= 4)
    {
        return Err(format!(
            "invalid_request: `{bad}` is not a tag (tags look like `tag:server`)"
        ));
    }
    change(api, &input.device, "/tags", json!({ "tags": input.tags })).await
}

pub async fn routes_set(api: &Api, input: RoutesInput) -> Result<RoutesOutput, String> {
    this_node::allow_device(api, &input.device).await?;
    let response = api
        .send(Request::post(
            device_path(&input.device, "/routes")?,
            json!({ "routes": input.routes }),
        ))
        .await?;
    Ok(routes_output(&input.device, &response.body))
}

pub async fn key_expiry_set(api: &Api, input: KeyExpiryInput) -> Result<ChangeOutput, String> {
    change(
        api,
        &input.device,
        "/key",
        json!({ "keyExpiryDisabled": input.disabled }),
    )
    .await
}

pub async fn ip_set(api: &Api, input: IpInput) -> Result<ChangeOutput, String> {
    if input.ipv4.parse::<std::net::Ipv4Addr>().is_err() {
        return Err(format!(
            "invalid_request: `{}` is not an IPv4 address",
            input.ipv4
        ));
    }
    change(api, &input.device, "/ip", json!({ "ipv4": input.ipv4 })).await
}
