//! Tailnet-wide administration through the admin API: DNS
//! (`tailscale::dns::config::*`; `dns::status` is this node's view), users
//! (`tailscale::users::*`) and tailnet settings (`tailscale::tailnet::settings::*`).

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{EmptyInput, FunctionSpec, register_api_fn, spec};
use crate::api::{Api, Request, segment, this_node};

pub const DNS_GET_ID: &str = "tailscale::dns::config::get";
pub const DNS_SET_ID: &str = "tailscale::dns::config::set";
pub const USERS_LIST_ID: &str = "tailscale::users::list";
pub const USERS_GET_ID: &str = "tailscale::users::get";
pub const USERS_APPROVE_ID: &str = "tailscale::users::approve";
pub const USERS_SUSPEND_ID: &str = "tailscale::users::suspend";
pub const USERS_RESTORE_ID: &str = "tailscale::users::restore";
pub const USERS_DELETE_ID: &str = "tailscale::users::delete";
pub const USERS_ROLE_SET_ID: &str = "tailscale::users::role::set";
pub const SETTINGS_GET_ID: &str = "tailscale::tailnet::settings::get";
pub const SETTINGS_SET_ID: &str = "tailscale::tailnet::settings::set";

/// Ends the description of every write that reads its subject back with `$get`.
macro_rules! read_back {
    ($get:literal) => {
        concat!(
            " Answers what is read back after the change. When that read fails the change has still applied: `refreshed` is null and `refresh_error` says why, so retry only ",
            $get,
            ", never the change."
        )
    };
}

const DNS_GET_DESC: &str = "The tailnet's DNS configuration from the admin API: global nameservers, split DNS, search paths, MagicDNS and whether it overrides local DNS.";
const DNS_SET_DESC: &str = concat!(
    "Replace the tailnet's whole DNS configuration; every field is required, so start from dns::config::get. Wrong nameservers break name resolution on every device; turning MagicDNS off breaks every device name and Serve link.",
    read_back!("dns::config::get")
);
const USERS_LIST_DESC: &str = "List the tailnet's users: login, name, role, status, devices and when last seen. Users of other tailnets that a device is shared with are left out unless type is `shared` or `all`.";
const USERS_GET_DESC: &str = "One user of the tailnet by id.";
const USERS_APPROVE_DESC: &str = concat!(
    "Approve a user waiting to join the tailnet.",
    read_back!("users::get")
);
const USERS_SUSPEND_DESC: &str = concat!(
    "Suspend a user: their devices lose access until restored.",
    read_back!("users::get")
);
const USERS_RESTORE_DESC: &str = concat!("Restore a suspended user.", read_back!("users::get"));
const USERS_DELETE_DESC: &str = "Delete a user and remove their devices from the tailnet. It cannot be undone; users::suspend can.";
const USERS_ROLE_SET_DESC: &str = concat!(
    "Change a user's role (owner, admin, network-admin, it-admin, billing-admin, auditor, member). A tailnet has exactly one owner: giving someone `owner` transfers it.",
    read_back!("users::get")
);
const SETTINGS_GET_DESC: &str = "The tailnet's settings: device and user approval, key duration, auto-updates, HTTPS, flow logging, route selection, admin console session timeout, who manages the policy. A setting the API does not answer, or this worker does not know, is left out.";
const SETTINGS_SET_DESC: &str = concat!(
    "Change the tailnet settings given; others stay. Turning device approval on holds every new device until approved; a short key duration signs devices out sooner; turning HTTPS off stops certificates and Serve links.",
    read_back!("tailnet::settings::get")
);

/// What a write that reads its subject back answers once the change has applied.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Change<T> {
    /// Always true when the call succeeds: the change has taken effect.
    pub applied: bool,
    /// What was read back after the change; `null` when that read failed.
    pub refreshed: Option<T>,
    /// Why the read back failed (`<code>: <reason>`); `null` when it worked. The change has
    /// applied all the same: retry only the read, never the change.
    pub refresh_error: Option<String>,
}

/// Send `write`, then `read`. A failed write is an error. A 2xx one has applied whatever
/// its body, so a failed read back is reported in the answer, never as a failure a
/// caller would retry the change for.
async fn change<T>(
    api: &Api,
    write: Request,
    read: impl Future<Output = Result<T, String>>,
) -> Result<Change<T>, String> {
    api.send(write.discard_body()).await?;
    let (refreshed, refresh_error) = match read.await {
        Ok(refreshed) => (Some(refreshed), None),
        Err(error) => {
            tracing::warn!(%error, "tailnet change applied; reading it back failed");
            (None, Some(error))
        }
    };
    Ok(Change {
        applied: true,
        refreshed,
        refresh_error,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nameserver {
    /// IPv4 or IPv6 address of the resolver.
    pub address: String,
    /// Also used while an exit node is in use.
    pub use_with_exit_node: bool,
}

/// The whole DNS configuration. Every field is required: `dns::config::set` replaces
/// all of it, so a field left out would turn MagicDNS off or drop split DNS.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DnsConfig {
    /// Global nameservers.
    pub nameservers: Vec<Nameserver>,
    /// Split DNS: domain -> nameservers for it. The API may answer `null` for a domain; send it back as it is.
    pub split_dns: BTreeMap<String, Option<Vec<Nameserver>>>,
    /// Search domains.
    pub search_paths: Vec<String>,
    /// MagicDNS on.
    pub magic_dns: bool,
    /// Devices use the global nameservers instead of their local DNS.
    pub override_local_dns: bool,
}

/// The API's shape of [`DnsConfig`]. It leaves out what is empty or off; anything
/// else that does not fit, a field this worker does not know included, is an error:
/// a caller sends the answer back whole, so whatever is dropped here would be erased.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct ApiDns {
    nameservers: Option<Vec<ApiNameserver>>,
    #[serde(rename = "splitDNS")]
    split_dns: Option<BTreeMap<String, Option<Vec<ApiNameserver>>>>,
    search_paths: Option<Vec<String>>,
    preferences: Option<ApiDnsPreferences>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ApiNameserver {
    address: String,
    #[serde(default)]
    use_with_exit_node: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ApiDnsPreferences {
    #[serde(rename = "magicDNS")]
    magic_dns: bool,
    #[serde(rename = "overrideLocalDNS")]
    override_local_dns: bool,
}

fn from_api_nameservers(list: Vec<ApiNameserver>) -> Vec<Nameserver> {
    list.into_iter()
        .map(|n| Nameserver {
            address: n.address,
            use_with_exit_node: n.use_with_exit_node,
        })
        .collect()
}

fn to_api_nameservers(list: &[Nameserver]) -> Value {
    list.iter()
        .map(|n| json!({ "address": n.address, "useWithExitNode": n.use_with_exit_node }))
        .collect()
}

impl From<ApiDns> for DnsConfig {
    fn from(api: ApiDns) -> Self {
        let preferences = api.preferences.unwrap_or_default();
        Self {
            nameservers: from_api_nameservers(api.nameservers.unwrap_or_default()),
            split_dns: api
                .split_dns
                .unwrap_or_default()
                .into_iter()
                .map(|(domain, list)| (domain, list.map(from_api_nameservers)))
                .collect(),
            search_paths: api.search_paths.unwrap_or_default(),
            magic_dns: preferences.magic_dns,
            override_local_dns: preferences.override_local_dns,
        }
    }
}

impl DnsConfig {
    fn to_api(&self) -> Value {
        let split_dns: Map<String, Value> = self
            .split_dns
            .iter()
            .map(|(domain, list)| {
                let list = list.as_deref().map_or(Value::Null, to_api_nameservers);
                (domain.clone(), list)
            })
            .collect();
        json!({
            "nameservers": to_api_nameservers(&self.nameservers),
            "splitDNS": split_dns,
            "searchPaths": self.search_paths,
            "preferences": { "magicDNS": self.magic_dns, "overrideLocalDNS": self.override_local_dns },
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DnsSetInput {
    /// The whole new configuration.
    pub config: DnsConfig,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct User {
    /// User id; pass it as `user` to the other functions.
    pub id: String,
    /// Login name.
    pub login_name: String,
    /// Display name.
    pub display_name: String,
    /// `owner`, `admin`, `network-admin`, `it-admin`, `billing-admin`, `auditor` or `member`.
    pub role: String,
    /// `active`, `idle`, `suspended`, `needs-approval` or `over-billing-limit`.
    pub status: String,
    /// `member` or `shared`.
    pub kind: String,
    /// Devices the user owns; `null` when the API does not say.
    pub device_count: Option<u64>,
    /// Whether any of their devices is connected now; `null` when the API does not say.
    pub currently_connected: Option<bool>,
    /// When last seen (RFC 3339).
    pub last_seen: Option<String>,
    /// When they joined (RFC 3339).
    pub created: Option<String>,
}

impl User {
    /// An answer without an id is not a user.
    fn from_api(value: &Value) -> Result<Self, String> {
        let opt = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && !s.starts_with("0001-01-01"))
                .map(ToOwned::to_owned)
        };
        let text = |field: &str| opt(field).unwrap_or_default();
        Ok(Self {
            id: opt("id").ok_or("api_error: unexpected user answer: no id")?,
            login_name: text("loginName"),
            display_name: text("displayName"),
            role: text("role"),
            status: text("status"),
            kind: text("type"),
            // Not 0 or false: a person may decide a users::delete by them.
            device_count: value.get("deviceCount").and_then(Value::as_u64),
            currently_connected: value.get("currentlyConnected").and_then(Value::as_bool),
            last_seen: opt("lastSeen"),
            created: opt("created"),
        })
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UsersListInput {
    /// `member` (the default), `shared` (users of other tailnets a device is shared with) or `all`.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    /// Only users with this role.
    #[serde(default)]
    pub role: Option<String>,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UsersListOutput {
    /// Users of the tailnet.
    pub users: Vec<User>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UserInput {
    /// User id from users::list.
    pub user: String,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoleInput {
    /// User id from users::list.
    pub user: String,
    /// New role: `owner`, `admin`, `network-admin`, `it-admin`, `billing-admin`, `auditor` or `member`.
    pub role: String,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

const ROLES: &[&str] = &[
    "owner",
    "admin",
    "network-admin",
    "it-admin",
    "billing-admin",
    "auditor",
    "member",
];

/// The answer of users::delete.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UserDeleteOutput {
    /// User id that was deleted.
    pub user: String,
    /// Always true when the call succeeds.
    pub deleted: bool,
}

/// Tailnet settings; in `settings::set`, only fields given change.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TailnetSettings {
    /// New devices wait for an admin's approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices_approval_on: Option<bool>,
    /// Clients update themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices_auto_updates_on: Option<bool>,
    /// Days until a device's key expires (1 to 180).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices_key_duration_days: Option<u64>,
    /// New users wait for an admin's approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users_approval_on: Option<bool>,
    /// Who may join other tailnets: `none`, `admin` or `member`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users_role_allowed_to_join_external_tailnets: Option<String>,
    /// Network flow logs are recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_flow_logging_on: Option<bool>,
    /// How devices choose between routers of the same route: `active-passive-failover`,
    /// `regional-routing`, `regional-routing-failover` or `magicroute`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_selection: Option<String>,
    /// Device posture identity collection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posture_identity_collection_on: Option<bool>,
    /// HTTPS certificates for MagicDNS names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub https_enabled: Option<bool>,
    /// Admin console session timeout in minutes (up to 43200); 0 disables it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_console_session_timeout_minutes: Option<u64>,
    /// The policy is managed outside the admin console (GitOps).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acls_externally_managed_on: Option<bool>,
    /// Where the externally managed policy lives, shown in the admin console.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acls_external_link: Option<String>,
}

/// (our field, the API's field)
const SETTINGS_FIELDS: &[(&str, &str)] = &[
    ("devices_approval_on", "devicesApprovalOn"),
    ("devices_auto_updates_on", "devicesAutoUpdatesOn"),
    ("devices_key_duration_days", "devicesKeyDurationDays"),
    ("users_approval_on", "usersApprovalOn"),
    (
        "users_role_allowed_to_join_external_tailnets",
        "usersRoleAllowedToJoinExternalTailnets",
    ),
    ("network_flow_logging_on", "networkFlowLoggingOn"),
    ("route_selection", "routeSelection"),
    (
        "posture_identity_collection_on",
        "postureIdentityCollectionOn",
    ),
    ("https_enabled", "httpsEnabled"),
    (
        "admin_console_session_timeout_minutes",
        "adminConsoleSessionTimeoutMinutes",
    ),
    ("acls_externally_managed_on", "aclsExternallyManagedOn"),
    ("acls_external_link", "aclsExternalLink"),
];

impl TailnetSettings {
    fn from_api(value: &Value) -> Result<Self, String> {
        let unexpected = |why: String| format!("api_error: unexpected settings answer: {why}");
        let answer = value
            .as_object()
            .ok_or_else(|| unexpected("not an object".to_string()))?;
        let known: Map<String, Value> = SETTINGS_FIELDS
            .iter()
            .filter_map(|(ours, theirs)| Some(((*ours).to_string(), answer.get(*theirs)?.clone())))
            .collect();
        serde_json::from_value(Value::Object(known)).map_err(|error| unexpected(error.to_string()))
    }

    /// Only the fields given, by the API's names.
    fn to_api(&self) -> Map<String, Value> {
        let given = serde_json::to_value(self).expect("settings serialize");
        SETTINGS_FIELDS
            .iter()
            .filter_map(|(ours, theirs)| Some(((*theirs).to_string(), given.get(*ours)?.clone())))
            .collect()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsSetInput {
    /// The settings to change; a `null` one counts as left out.
    pub settings: TailnetSettings,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<EmptyInput, DnsConfig>(DNS_GET_ID, DNS_GET_DESC),
        spec::<DnsSetInput, Change<DnsConfig>>(DNS_SET_ID, DNS_SET_DESC),
        spec::<UsersListInput, UsersListOutput>(USERS_LIST_ID, USERS_LIST_DESC),
        spec::<UserInput, User>(USERS_GET_ID, USERS_GET_DESC),
        spec::<UserInput, Change<User>>(USERS_APPROVE_ID, USERS_APPROVE_DESC),
        spec::<UserInput, Change<User>>(USERS_SUSPEND_ID, USERS_SUSPEND_DESC),
        spec::<UserInput, Change<User>>(USERS_RESTORE_ID, USERS_RESTORE_DESC),
        spec::<UserInput, UserDeleteOutput>(USERS_DELETE_ID, USERS_DELETE_DESC),
        spec::<RoleInput, Change<User>>(USERS_ROLE_SET_ID, USERS_ROLE_SET_DESC),
        spec::<EmptyInput, TailnetSettings>(SETTINGS_GET_ID, SETTINGS_GET_DESC),
        spec::<SettingsSetInput, Change<TailnetSettings>>(SETTINGS_SET_ID, SETTINGS_SET_DESC),
    ]
}

pub fn register(iii: &IIIClient, api: &Arc<Api>) {
    register_api_fn!(iii, api, DNS_GET_ID, DNS_GET_DESC, EmptyInput, dns_get);
    register_api_fn!(iii, api, DNS_SET_ID, DNS_SET_DESC, DnsSetInput, dns_set);
    register_api_fn!(
        iii,
        api,
        USERS_LIST_ID,
        USERS_LIST_DESC,
        UsersListInput,
        users_list
    );
    register_api_fn!(iii, api, USERS_GET_ID, USERS_GET_DESC, UserInput, users_get);
    register_api_fn!(
        iii,
        api,
        USERS_APPROVE_ID,
        USERS_APPROVE_DESC,
        UserInput,
        users_approve
    );
    register_api_fn!(
        iii,
        api,
        USERS_SUSPEND_ID,
        USERS_SUSPEND_DESC,
        UserInput,
        users_suspend
    );
    register_api_fn!(
        iii,
        api,
        USERS_RESTORE_ID,
        USERS_RESTORE_DESC,
        UserInput,
        users_restore
    );
    register_api_fn!(
        iii,
        api,
        USERS_DELETE_ID,
        USERS_DELETE_DESC,
        UserInput,
        users_delete
    );
    register_api_fn!(
        iii,
        api,
        USERS_ROLE_SET_ID,
        USERS_ROLE_SET_DESC,
        RoleInput,
        users_role_set
    );
    register_api_fn!(
        iii,
        api,
        SETTINGS_GET_ID,
        SETTINGS_GET_DESC,
        EmptyInput,
        settings_get
    );
    register_api_fn!(
        iii,
        api,
        SETTINGS_SET_ID,
        SETTINGS_SET_DESC,
        SettingsSetInput,
        settings_set
    );
}

pub async fn dns_get(api: &Api, _: EmptyInput) -> Result<DnsConfig, String> {
    let response = api
        .send(Request::get(api.tailnet_path("/dns/configuration")))
        .await?;
    // serde also reads a struct from an array, and `[]` would read as empty or off.
    let preferences = response.body.get("preferences").unwrap_or(&Value::Null);
    if !response.body.is_object() || !(preferences.is_object() || preferences.is_null()) {
        return Err("api_error: unexpected DNS answer: not an object".to_string());
    }
    serde_json::from_value::<ApiDns>(response.body)
        .map(DnsConfig::from)
        .map_err(|error| format!("api_error: unexpected DNS answer: {error}"))
}

pub async fn dns_set(api: &Api, input: DnsSetInput) -> Result<Change<DnsConfig>, String> {
    this_node::allow_off(api, "MagicDNS", !input.config.magic_dns)?;
    let write = Request::post(
        api.tailnet_path("/dns/configuration"),
        input.config.to_api(),
    );
    change(api, write, dns_get(api, EmptyInput {})).await
}

pub async fn users_list(api: &Api, input: UsersListInput) -> Result<UsersListOutput, String> {
    let mut request = Request::get(api.tailnet_path("/users"));
    if let Some(kind) = input.kind {
        request = request.query("type", kind);
    }
    if let Some(role) = input.role {
        request = request.query("role", role);
    }
    let response = api.send(request).await?;
    let users = response
        .body
        .get("users")
        .and_then(Value::as_array)
        .ok_or("api_error: unexpected users answer: no user list")?
        .iter()
        .map(User::from_api)
        .collect::<Result<_, _>>()?;
    Ok(UsersListOutput { users })
}

fn user_path(user: &str, rest: &str) -> Result<String, String> {
    Ok(format!("/users/{}{rest}", segment("user", user)?))
}

pub async fn users_get(api: &Api, input: UserInput) -> Result<User, String> {
    read_user(api, &input.user).await
}

async fn read_user(api: &Api, user: &str) -> Result<User, String> {
    let response = api.send(Request::get(user_path(user, "")?)).await?;
    User::from_api(&response.body)
}

async fn user_change(
    api: &Api,
    user: &str,
    action: &str,
    body: Value,
) -> Result<Change<User>, String> {
    let write = Request::post(user_path(user, action)?, body);
    change(api, write, read_user(api, user)).await
}

pub async fn users_approve(api: &Api, input: UserInput) -> Result<Change<User>, String> {
    user_change(api, &input.user, "/approve", json!({})).await
}

pub async fn users_suspend(api: &Api, input: UserInput) -> Result<Change<User>, String> {
    this_node::allow_user(api, &input.user).await?;
    user_change(api, &input.user, "/suspend", json!({})).await
}

pub async fn users_restore(api: &Api, input: UserInput) -> Result<Change<User>, String> {
    user_change(api, &input.user, "/restore", json!({})).await
}

pub async fn users_delete(api: &Api, input: UserInput) -> Result<UserDeleteOutput, String> {
    this_node::allow_user(api, &input.user).await?;
    let write = Request::post(user_path(&input.user, "/delete")?, json!({}));
    api.send(write.discard_body()).await?;
    Ok(UserDeleteOutput {
        user: input.user,
        deleted: true,
    })
}

pub async fn users_role_set(api: &Api, input: RoleInput) -> Result<Change<User>, String> {
    if !ROLES.contains(&input.role.as_str()) {
        return Err(format!(
            "invalid_request: `{}` is not a role ({})",
            input.role,
            ROLES.join(", ")
        ));
    }
    user_change(api, &input.user, "/role", json!({ "role": input.role })).await
}

pub async fn settings_get(api: &Api, _: EmptyInput) -> Result<TailnetSettings, String> {
    let response = api
        .send(Request::get(api.tailnet_path("/settings")))
        .await?;
    TailnetSettings::from_api(&response.body)
}

pub async fn settings_set(
    api: &Api,
    input: SettingsSetInput,
) -> Result<Change<TailnetSettings>, String> {
    let https_off = input.settings.https_enabled == Some(false);
    this_node::allow_off(api, "HTTPS certificates", https_off)?;
    let body = input.settings.to_api();
    if body.is_empty() {
        return Err("invalid_request: give at least one setting to change".to_string());
    }
    let write = Request::new(reqwest::Method::PATCH, api.tailnet_path("/settings"))
        .json(Value::Object(body));
    change(api, write, settings_get(api, EmptyInput {})).await
}
