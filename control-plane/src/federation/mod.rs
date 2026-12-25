//! The federation with iii cloud, this machine's side (ARCHITECTURE §7). This
//! worker knows nothing about iii cloud: it decides what is shared, builds the
//! one view that may leave ([`view`]), judges every command and every piece of
//! work that comes back ([`remote`]), and opens what is sealed for this
//! machine ([`seal`]). The `iii-cloud` worker carries.
//!
//! Nothing here is on until the person turns sharing on, and each thing iii
//! cloud may ask or send has a grant of its own, all off by default (§7.10).

pub mod chat;
pub mod cloud;
pub mod decided;
pub mod fixes;
pub mod names;
pub mod others;
pub mod remote;
pub mod seal;
pub mod view;

use std::collections::BTreeMap;
use std::sync::Mutex;

use iii_activity::{CallerCheck, IIICLOUD_REFERENCE, Origin, now_ms};
use iii_sdk::{CallRequest, Error};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::config::{self, AcceptWorkSettings, PolicyConfig};
use crate::ctx::Ctx;
use crate::ingest::Emit;
use crate::store::{Result as StoreResult, Store};
use crate::types::{
    AcceptWork, AppliedFlag, CloudLink, FederationBudgetsRequest, FederationChangedEvent,
    FederationResponse, FederationSetRequest, SharingProject,
};

pub const CHANGED: &str = "control-plane::on-federation-changed";
const STATUS_FN: &str = IIICLOUD_REFERENCE;
const STATUS_TIMEOUT_MS: u64 = 1_500;

pub(crate) const SHARED: &str = "shared_projects";
const HISTORY_SINCE: &str = "history_since_seq";
const NAME: &str = "machine_name";
/// When sharing was last turned on (ms): the iii-cloud worker reads a later one as "turned off
/// and on again", however quickly it happened.
const SHARING_SINCE: &str = "sharing_since";
pub const ALLOWANCE: &str = "fleet_allowance";
pub const ALLOWANCE_AT: &str = "fleet_allowance_received_at";

pub(crate) fn remote(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        stacktrace: None,
    }
}

fn db(error: impl std::fmt::Display) -> Error {
    remote("database_error", error.to_string())
}

/// What the runtime keeps between announcements of a changed view.
#[derive(Default)]
pub struct State {
    /// Wakes the announcer: something that may be in the view changed.
    pub kick: Notify,
    announced: Mutex<Announced>,
    /// The names of the work, sealed for the browsers.
    pub names: names::State,
    /// What iii cloud runs of the projects of this machine.
    pub cloud: cloud::State,
    /// What the questions the browsers are told of were answered.
    pub decided: decided::State,
    /// One `set` at a time: each reads, changes and writes the whole
    /// configuration, so two at once would each drop the other's change.
    setting: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Announced {
    structural: Option<String>,
    history_seq: i64,
    /// The `rev` of the set of names.
    names: Option<i64>,
}

impl State {
    /// Something the view shows may have changed; the announcer looks.
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    /// The next look announces, even when the view looks the same (the
    /// sharing settings changed).
    fn forget(&self) {
        *self.announced.lock().unwrap_or_else(|e| e.into_inner()) = Announced::default();
    }

    /// Announces though the view did not move: what changed goes beside it (a browser that
    /// reads the names, the counts of the other machines).
    fn announce_again(&self) {
        self.forget();
        self.kick();
    }
}

// --- the grants -----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Control {
    Off,
    Respond,
    RespondAndControl,
}

/// What iii cloud may do, as the person set it. Turning sharing off turns
/// every grant off (§7.10).
#[derive(Debug, Clone, PartialEq)]
pub struct Grants {
    pub sharing: bool,
    pub remote_commands: Control,
    pub accept_work: Vec<String>,
    pub accept_work_on: bool,
    /// The chat from iii cloud: its own switch, on only with work of agent sessions accepted.
    pub chat: bool,
    pub fleet_budgets: bool,
    pub history_sync: bool,
}

pub fn grants(config: &PolicyConfig) -> Grants {
    let f = &config.federation;
    let on = f.sharing;
    Grants {
        sharing: on,
        remote_commands: match (on, f.remote_commands.as_str()) {
            (true, "respond") => Control::Respond,
            (true, "respond_and_control") => Control::RespondAndControl,
            _ => Control::Off,
        },
        accept_work_on: on && f.accept_work.enabled,
        accept_work: if on && f.accept_work.enabled {
            f.accept_work.allowed()
        } else {
            vec![]
        },
        chat: on && f.chat,
        fleet_budgets: on && f.fleet_budgets,
        history_sync: on && f.history_sync,
    }
}

/// The kinds of work of iii cloud's contract.
const WORK_KINDS: [&str; 3] = ["agent.session", "shell.job", "workflow.run"];

impl AcceptWorkSettings {
    /// What the person lets iii cloud send. Whether what starts it is connected now is for the offer to say.
    fn allowed(&self) -> Vec<String> {
        match self.all {
            true => WORK_KINDS.map(str::to_owned).to_vec(),
            false => self.kinds.clone(),
        }
    }
}

// --- what the person chose to show ----------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedProject {
    pub name: String,
    /// The history `seq` at which it started to be shared: nothing before it leaves.
    pub since_seq: i64,
    /// The hour of it, which versions before the decisions did not keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_at: Option<i64>,
}

pub fn shared(store: &Store) -> BTreeMap<String, SharedProject> {
    store
        .setting(SHARED)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_shared(store: &Store, projects: &BTreeMap<String, SharedProject>) -> StoreResult<()> {
    store.set_setting(SHARED, &json!(projects).to_string())
}

pub fn max_seq(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM history", [], |r| {
        r.get(0)
    })
}

/// Keeps where the history starts true to the switch, whoever turned it: the
/// entry is also written outside [`set`] (the configuration form, the
/// `configuration` worker, a restored one), and an on with no start sent nothing
/// (D-105). It starts now, never at what is before, and an off forgets it.
fn settle_history(ctx: &Ctx, on: bool) -> StoreResult<()> {
    ctx.store.with_conn(|c| {
        match on {
            true => c.execute(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                rusqlite::params![HISTORY_SINCE, max_seq(c)?.to_string()],
            ),
            false => c.execute("DELETE FROM settings WHERE key = ?1", [HISTORY_SINCE]),
        }
        .map(|_| ())
    })
}

/// The configuration entry was read again: what depends on it follows. Under the
/// lock of [`set`], so a read never lands in the middle of a change.
pub async fn reload(ctx: &Ctx) {
    let _one_at_a_time = ctx.federation.setting.lock().await;
    let Some(config) = config::reload(&ctx.iii, &ctx.policy).await else {
        return;
    };
    if let Err(error) = settle_history(ctx, grants(&config).history_sync) {
        tracing::error!(%error, "could not keep where the synced history starts");
    }
    ctx.channels.told.look();
    ctx.federation.kick();
}

/// The seq at which the history sync was turned on, while it is on.
pub fn history_since(store: &Store) -> Option<i64> {
    store.setting(HISTORY_SINCE).ok().flatten()?.parse().ok()
}

fn hostname() -> String {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "This machine".into())
}

pub fn machine_name(store: &Store) -> String {
    store.setting(NAME).ok().flatten().unwrap_or_else(hostname)
}

/// The harness's projects, cached until it says they changed. A read that
/// fails (the harness is not up yet, as at boot) is not kept: the next one
/// asks again, so a project does not stay shown by its id.
pub async fn project_list(ctx: &Ctx) -> Vec<Value> {
    match ctx.projects_cache() {
        Some(list) => list,
        None => read_projects(ctx).await.unwrap_or_default(),
    }
}

/// Asks the harness, whatever the cache holds, and keeps the answer.
async fn read_projects(ctx: &Ctx) -> Option<Vec<Value>> {
    let list = ctx
        .iii
        .call(CallRequest {
            function_id: "harness::projects::list".into(),
            payload: json!({ "version": 2 }),
            action: None,
            timeout_ms: Some(2_000),
        })
        .await
        .ok()
        .and_then(|answer| answer["projects"].as_array().cloned())?;
    ctx.set_projects_cache(list.clone());
    Some(list)
}

/// The projects the harness knows (`id`, `name`).
pub async fn known_projects(ctx: &Ctx) -> Vec<(String, String)> {
    named(&project_list(ctx).await)
}

/// The same, read again: the harness says that its projects changed after it answers who
/// created one, so a person's next step may name a project the cache does not have yet.
pub(crate) async fn known_projects_now(ctx: &Ctx) -> Vec<(String, String)> {
    match read_projects(ctx).await {
        Some(list) => named(&list),
        None => known_projects(ctx).await,
    }
}

fn named(projects: &[Value]) -> Vec<(String, String)> {
    projects
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?.to_owned(), p["name"].as_str()?.to_owned())))
        .collect()
}

/// The folders of a project on this machine; they never leave it. The list is
/// read again for a project it does not have, which may have just been made
/// ([`known_projects_now`]): work there would start outside its folder.
pub async fn folders_of(ctx: &Ctx, project: &str) -> Vec<String> {
    let find = |list: Vec<Value>| list.into_iter().find(|p| p["id"].as_str() == Some(project));
    let mut found = find(project_list(ctx).await);
    if found.is_none() {
        found = read_projects(ctx).await.and_then(find);
    }
    found
        .and_then(|p| p["folders"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| f.as_str().map(str::to_owned))
        .collect()
}

// --- the link ---------------------------------------------------------------

const LINK_STATES: [&str; 7] = [
    "signed_out",
    "off",
    "linking",
    "linked",
    "offline",
    "removed",
    "error",
];

/// What the `iii-cloud` worker says about the link; where it is not
/// installed, `worker_missing`.
pub(crate) async fn link(ctx: &Ctx) -> CloudLink {
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: STATUS_FN.into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(STATUS_TIMEOUT_MS),
        })
        .await;
    let blank = |state: &str, error: Option<String>| CloudLink {
        state: state.into(),
        url: None,
        machine_id: None,
        last_push_at: None,
        error,
        pending: vec![],
    };
    match answer {
        Err(Error::Remote { code, .. }) if code == "function_not_found" => {
            blank("worker_missing", None)
        }
        Err(error) => blank(
            "error",
            Some(format!("The iii-cloud worker did not answer: {error}")),
        ),
        Ok(status) => {
            let text = |key: &str| status[key].as_str().map(str::to_owned);
            let state = text("state").unwrap_or_default();
            if LINK_STATES.contains(&state.as_str()) {
                CloudLink {
                    state,
                    url: text("url")
                        .filter(|u| u.starts_with("https://") || u.starts_with("http://")),
                    machine_id: text("machine_id"),
                    last_push_at: text("last_push_at"),
                    error: text("error"),
                    pending: status["pending"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str().map(str::to_owned))
                        .collect(),
                }
            } else {
                blank(
                    "error",
                    Some(
                        "The iii-cloud worker reported a state this control plane does not know."
                            .into(),
                    ),
                )
            }
        }
    }
}

// --- federation::get / ::set ---------------------------------------------------

/// What is shared and allowed, from the store: it answers while the control
/// plane is still starting, because iii cloud's worker reads it to decide
/// whether sharing is on and a failure there must never look like "off".
pub async fn get(ctx: &Ctx) -> Result<FederationResponse, Error> {
    let config = config::current(&ctx.policy).federation;
    let chosen = shared(&ctx.store);
    let mut projects: Vec<SharingProject> = known_projects(ctx)
        .await
        .into_iter()
        .map(|(id, name)| SharingProject {
            shared: chosen.contains_key(&id),
            id,
            name,
        })
        .collect();
    for (id, project) in &chosen {
        if !projects.iter().any(|p| p.id == *id) {
            projects.push(SharingProject {
                id: id.clone(),
                name: project.name.clone(),
                shared: true,
            });
        }
    }
    Ok(FederationResponse {
        sharing: config.sharing,
        machine_id: ctx.store.machine_id().map_err(db)?,
        machine_name: machine_name(&ctx.store),
        public_key: seal::public_key(&ctx.store),
        projects,
        remote_commands: config.remote_commands,
        accept_work: AcceptWork {
            enabled: config.accept_work.enabled,
            all: config.accept_work.all,
            kinds: config.accept_work.allowed(),
        },
        chat: grants(&config::current(&ctx.policy)).chat,
        fleet_budgets: config.fleet_budgets,
        history_sync: config.history_sync,
        sharing_since: config
            .sharing
            .then(|| ctx.store.setting(SHARING_SINCE).ok().flatten())
            .flatten()
            .and_then(|text| text.parse().ok()),
        fleet_allowance: ctx
            .store
            .setting(ALLOWANCE)
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|mut allowance| {
                // When it arrived, so the UI can show its age against `fleet_budgets_stale_s`.
                allowance["received_at"] = json!(
                    ctx.store
                        .setting(ALLOWANCE_AT)
                        .ok()
                        .flatten()
                        .and_then(|t| t.parse::<i64>().ok())
                );
                allowance
            }),
        chat_keys: chat::keys(&ctx.store).map_err(db)?,
        link: link(ctx).await,
    })
}

/// A connected provider that accepts work of a kind (§7.11).
#[derive(Debug, Clone)]
pub struct Startable {
    pub namespace: String,
    pub provider: String,
    /// `<p>::activities::start`.
    pub start: String,
    /// The closed schema of the input.
    pub schema: Value,
}

/// The kinds a connected provider accepts work for (§7.11): they declare
/// `start_input` and register `start`.
pub fn startable(store: &Store) -> BTreeMap<String, Startable> {
    let mut found = BTreeMap::new();
    for provider in store.providers().unwrap_or_default() {
        if provider.status != "connected" {
            continue;
        }
        let Some(manifest) = store
            .with_conn(|c| {
                crate::store::rows::provider_get(c, &provider.namespace, &provider.provider)
            })
            .ok()
            .flatten()
            .and_then(|p| p.manifest)
        else {
            continue;
        };
        let Some(start) = manifest["start"].as_str() else {
            continue;
        };
        for kind in manifest["kinds"].as_array().into_iter().flatten() {
            if let (Some(name), schema) = (kind["kind"].as_str(), &kind["start_input"])
                && schema.is_object()
            {
                found.insert(
                    name.to_owned(),
                    Startable {
                        namespace: provider.namespace.clone(),
                        provider: provider.provider.clone(),
                        start: start.to_owned(),
                        schema: schema.clone(),
                    },
                );
            }
        }
    }
    found
}

fn person_only(ctx: &Ctx) -> Result<(), Error> {
    if crate::authority::current_in(ctx).origin == Origin::Local {
        Ok(())
    } else {
        Err(remote(
            "forbidden",
            "Only a person changes what is shared; neither an agent nor iii cloud can.",
        ))
    }
}

/// A conversation of the person acts as them, and iii cloud can open one: it does not give a
/// browser back what they took from it.
const ONLY_YOU_ALLOW: &str = "Only you allow a blocked browser again, in Sharing on this machine; neither an agent nor iii cloud can.";

/// The person links a project of this machine to projects of iii cloud, or takes one out, from
/// the chat: what [`set`] does with `cloud_links`.
pub(crate) async fn link_cloud(ctx: &Ctx, changes: cloud::Changes) -> Result<(), Error> {
    let _one_at_a_time = ctx.federation.setting.lock().await;
    cloud::set_links(ctx, changes).await
}

/// Changes what is shared, and what iii cloud may do. People only.
pub async fn set(ctx: &Ctx, req: FederationSetRequest) -> Result<FederationResponse, Error> {
    person_only(ctx)?;
    if req.chat_key.as_ref().is_some_and(|change| !change.blocked) {
        crate::authority::person_here(ctx, ONLY_YOU_ALLOW).await?;
    }
    let _one_at_a_time = ctx.federation.setting.lock().await;
    if let Some(change) = &req.chat_key {
        chat::set_blocked(ctx, &change.id, change.blocked)?;
    }
    if let Some(changes) = req.cloud_links {
        cloud::set_links(ctx, changes).await?;
    }
    let mut config = config::current(&ctx.policy);
    let before = grants(&config);
    let turning_on = req.sharing.unwrap_or(config.federation.sharing);
    // Only a grant switched on needs sharing: switching one off along with
    // sharing is what turning sharing off does anyway.
    let grant_asked = req
        .remote_commands
        .as_deref()
        .is_some_and(|mode| mode != "off")
        || req.accept_work.as_ref().is_some_and(|work| {
            work.enabled == Some(true)
                || work.all == Some(true)
                || work.kinds.as_ref().is_some_and(|k| !k.is_empty())
        })
        || req.chat == Some(true)
        || req.fleet_budgets == Some(true)
        || req.history_sync == Some(true);
    if grant_asked && !turning_on {
        return Err(remote(
            "sharing_off",
            "Turn sharing on first: every permission for iii cloud needs it.",
        ));
    }
    let first_on = turning_on && !before.sharing;
    let f = &mut config.federation;
    f.sharing = turning_on;
    if first_on {
        // Linking the machine turns on everything iii cloud can do for the
        // person, unless the same request says otherwise: acting from iii
        // cloud, work of every kind, the chat, and every project (SPEC,
        // "Liberar tudo primeiro"). Each one is switched off in Sharing.
        if req.remote_commands.is_none() {
            f.remote_commands = "respond_and_control".into();
        }
        if req.accept_work.is_none() {
            f.accept_work.enabled = true;
            f.accept_work.all = true;
        }
        if req.chat.is_none() {
            f.chat = true;
        }
    }
    if !turning_on {
        // Turning sharing off turns every grant off with it.
        f.remote_commands = "off".into();
        f.accept_work = AcceptWorkSettings::default();
        f.chat = false;
        f.fleet_budgets = false;
        f.history_sync = false;
    }
    if let Some(value) = req.remote_commands {
        if !matches!(value.as_str(), "off" | "respond" | "respond_and_control") {
            return Err(remote(
                "invalid_request",
                "remote_commands is `off`, `respond` or `respond_and_control`.",
            ));
        }
        f.remote_commands = value;
    }
    if let Some(change) = req.accept_work {
        if let Some(enabled) = change.enabled {
            f.accept_work.enabled = enabled;
        }
        if change.all == Some(true) {
            f.accept_work.all = true;
            f.accept_work.kinds.clear();
        } else if let Some(kinds) = change.kinds {
            // One that is allowed already is not chosen now: taking another off never waits for its provider.
            let mut accepted = f.accept_work.allowed();
            accepted.extend(startable(&ctx.store).into_keys());
            if let Some(bad) = kinds.iter().find(|k| !accepted.contains(k)) {
                return Err(remote(
                    "kind_not_startable",
                    format!(
                        "{bad} cannot be started from iii cloud: no connected provider accepts work of that kind."
                    ),
                ));
            }
            f.accept_work.kinds = kinds;
            f.accept_work.all = false;
        }
    }
    if let Some(value) = req.chat {
        f.chat = value;
    }
    if let Some(value) = req.fleet_budgets {
        f.fleet_budgets = value;
    }
    if let Some(value) = req.history_sync {
        f.history_sync = value;
    }
    if let Some(name) = req.machine_name {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(remote(
                "invalid_request",
                "The machine's name is 1 to 64 characters.",
            ));
        }
        ctx.store.set_setting(NAME, name).map_err(db)?;
    }
    if turning_on && !before.sharing {
        ctx.store
            .set_setting(SHARING_SINCE, &now_ms().to_string())
            .map_err(db)?;
    }
    let seq = ctx.store.with_conn(max_seq).map_err(db)?;
    let choice = match req.projects {
        Some(choice) => Some(choice),
        None if first_on => Some(
            known_projects_now(ctx)
                .await
                .into_iter()
                .map(|(id, _)| (id, true))
                .collect(),
        ),
        None => None,
    };
    if let Some(choice) = choice {
        let mut chosen = shared(&ctx.store);
        let mut known = known_projects(ctx).await;
        if choice
            .iter()
            .any(|(id, on)| *on && !chosen.contains_key(id) && !known.iter().any(|(k, _)| k == id))
        {
            known = known_projects_now(ctx).await;
        }
        for (id, on) in choice {
            if !on {
                chosen.remove(&id);
            } else if let std::collections::btree_map::Entry::Vacant(slot) =
                chosen.entry(id.clone())
            {
                let name = known
                    .iter()
                    .find(|(known_id, _)| *known_id == id)
                    .map(|(_, name)| name.clone())
                    .ok_or_else(|| {
                        remote("not_found", format!("The harness has no project {id}."))
                    })?;
                slot.insert(SharedProject {
                    name,
                    since_seq: seq,
                    since_at: Some(now_ms()),
                });
            }
        }
        save_shared(&ctx.store, &chosen).map_err(db)?;
    }
    if !config.federation.fleet_budgets {
        ctx.store
            .with_conn(|c| {
                c.execute(
                    "DELETE FROM settings WHERE key IN (?1, ?2)",
                    [ALLOWANCE, ALLOWANCE_AT],
                )
                .map(|_| ())
            })
            .map_err(db)?;
    }
    config::store(ctx, &config).await?;
    // After it: a switch that could not be stored keeps where its history starts.
    settle_history(ctx, grants(&config).history_sync).map_err(db)?;
    ctx.federation.names.renew();
    ctx.federation.forget();
    ctx.federation.kick();
    crate::admission::promote(ctx).await;
    get(ctx).await
}

// --- federation::budgets -------------------------------------------------------

fn valid_allowance(allowance: &Value) -> bool {
    allowance["budgets"].as_array().is_some_and(|budgets| {
        budgets.iter().all(|b| {
            b["scope"].is_string()
                && matches!(
                    b["kind"].as_str(),
                    Some("daily_cost_usd" | "max_concurrent_agents")
                )
                && b["limit"].is_number()
                && b["used_elsewhere"].is_number()
        })
    })
}

/// The limits across machines, sent by iii cloud's worker. Stored only while
/// the person lets this machine count in them; they only ever tighten (§7.12).
pub async fn budgets(ctx: &Ctx, req: FederationBudgetsRequest) -> Result<AppliedFlag, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    let allowance = req.allowance.0;
    if !grants(&config::current(&ctx.policy)).fleet_budgets || !valid_allowance(&allowance) {
        return Ok(AppliedFlag { applied: false });
    }
    ctx.store
        .set_setting(ALLOWANCE, &allowance.to_string())
        .map_err(db)?;
    ctx.store
        .set_setting(ALLOWANCE_AT, &now_ms().to_string())
        .map_err(db)?;
    crate::admission::promote(ctx).await;
    Ok(AppliedFlag { applied: true })
}

// --- the announcer ----------------------------------------------------------------

/// Tells whoever observes `on-federation-changed` when the view changed: the
/// hash of the view without the resource numbers, at most once per
/// `federation.debounce_ms`; new history entries announce themselves too, and
/// so does a name that changed alone.
pub async fn run(ctx: std::sync::Arc<Ctx>) {
    let mut again = None;
    loop {
        // A big set of names that changed too soon after the last one is looked at again.
        match again {
            Some(wait) => {
                let _ = tokio::time::timeout(wait, ctx.federation.kick.notified()).await;
            }
            None => ctx.federation.kick.notified().await,
        }
        let debounce = config::current(&ctx.policy).federation.debounce_ms;
        tokio::time::sleep(std::time::Duration::from_millis(u64::from(debounce))).await;
        again = announce(&ctx).await;
    }
}

/// Gives how long until a set of names left as it was may be made again.
async fn announce(ctx: &Ctx) -> Option<std::time::Duration> {
    let built = view::build(ctx).ok()?;
    let structural = view::structural_hash(&built.json);
    let history_seq = built.history_seq;
    let (names, wait) = ctx.federation.names.refresh(built.names, now_ms());
    let changed = {
        let mut announced = ctx.federation.announced();
        let same = announced.structural.as_deref() == Some(structural.as_str())
            && announced.names == Some(names);
        let more_history = history_seq > announced.history_seq;
        if same && !more_history {
            false
        } else {
            announced.structural = Some(structural);
            announced.names = Some(names);
            announced.history_seq = announced.history_seq.max(history_seq);
            true
        }
    };
    if !changed || !ctx.iii.is_observed(CHANGED) {
        return wait;
    }
    let revision = view::revision_of(&ctx.store, &built.json).unwrap_or(0);
    ctx.send(vec![Emit {
        function: CHANGED,
        payload: json!(FederationChangedEvent {
            revision,
            history_seq: (history_seq > 0).then_some(history_seq),
        }),
    }])
    .await;
    wait
}

impl State {
    fn announced(&self) -> std::sync::MutexGuard<'_, Announced> {
        self.announced.lock().unwrap_or_else(|e| e.into_inner())
    }
}
