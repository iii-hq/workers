//! "Needs you" in the channels (company view §1.7): the control plane decides
//! when to deliver, what goes (the closed list of `ChannelItem`) and who may
//! answer; a channel worker only carries it and says who answered.
//!
//! A channel is a function whose metadata carries `iii.attention_channel`; it
//! is found on demand through `engine::functions::list`, as providers are.

pub mod destination;
pub mod item;
pub mod off;
pub mod refs;
pub mod told;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use iii_activity::channel::{
    self, ChannelAction, ChannelAsks, ChannelItem, ChannelManifest, ChannelReply, ChannelWindow,
    DeliverRequest, DeliverResponse, DeliverTo, DestinationRequest, PairRequest, ReplyResponse,
    StatusRequest, StatusResponse, WithdrawRequest,
};
use iii_activity::{Actor, AttentionAction, Authority, CallerCheck, Origin, now_ms};
use iii_sdk::{CallRequest, Error, IIIClient};
use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Notify;

use crate::config::{self, ChannelSettings};
use crate::ctx::Ctx;
use crate::functions::{db, register_async, remote};
use crate::types::AttentionRespondRequest;
use refs::new_item_ref;

/// The kinds of item a channel may receive.
pub const KINDS: [&str; 5] = ["approval", "question", "failure", "terminal_wait", "orphan"];

/// The items whose state changed since the channels last looked and the
/// caller checks.
#[derive(Default)]
pub struct State {
    changed: Mutex<BTreeSet<String>>,
    kick: Notify,
    checks: Mutex<HashMap<String, Arc<CallerCheck>>>,
    setting: tokio::sync::Mutex<()>,
    /// What the person answered in a channel, until the item's withdrawal says
    /// it (memory only: the text never reaches the database).
    answers: Mutex<HashMap<String, (String, String)>>,
    /// What the person's browsers are told of the channels.
    pub told: told::State,
}

impl State {
    /// An attention item was set or cleared.
    pub fn item_changed(&self, item_id: &str) {
        self.changed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(item_id.to_owned());
        self.kick.notify_one();
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.changed.lock().unwrap_or_else(|e| e.into_inner()))
            .into_iter()
            .collect()
    }

    fn check(&self, reference: &str) -> Arc<CallerCheck> {
        self.checks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(reference.to_owned())
            .or_insert_with(|| Arc::new(CallerCheck::new(reference)))
            .clone()
    }
}

/// Delivers and withdraws, one change at a time, as items change.
pub async fn run(ctx: Arc<Ctx>) {
    loop {
        ctx.channels.kick.notified().await;
        for item in ctx.channels.take() {
            process(&ctx, &item).await;
        }
    }
}

// --- discovery -------------------------------------------------------------------

/// A channel found among the engine's functions.
#[derive(Debug, Clone)]
pub struct Found {
    pub manifest: ChannelManifest,
    pub namespace: String,
}

fn text<'a>(function: &'a Value, key: &str) -> Option<&'a str> {
    function.get(key).and_then(Value::as_str)
}

/// The channels the rows of `engine::functions::list` declare: the contract
/// version this control plane speaks, `deliver` registered as the manifest names it (a
/// worker keeps its own prefix: `telegram-bot::...` for `telegram`) and `withdraw` registered by the same worker. The first of a
/// channel id wins.
pub fn channels_in(functions: &[Value]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for function in functions {
        let Some(manifest) = function
            .get("metadata")
            .and_then(ChannelManifest::from_metadata)
        else {
            continue;
        };
        let namespace = text(function, "namespace").unwrap_or("default");
        let worker = text(function, "worker_name").unwrap_or_default();
        let ours = manifest.contract == iii_activity::channel::CHANNEL_CONTRACT
            && text(function, "function_id") == Some(manifest.deliver.as_str())
            && !manifest.deliver.starts_with("control-plane::")
            && !manifest.deliver.starts_with("engine::")
            && !manifest.channel.is_empty()
            && !found.iter().any(|f| f.manifest.channel == manifest.channel)
            && functions.iter().any(|f| {
                text(f, "function_id") == Some(manifest.withdraw.as_str())
                    && text(f, "worker_name") == Some(worker)
                    && text(f, "namespace").unwrap_or("default") == namespace
            });
        if ours {
            found.push(Found {
                manifest,
                namespace: namespace.to_owned(),
            });
        }
    }
    found
}

async fn discover(iii: &IIIClient) -> Vec<Found> {
    match crate::providers::list_functions(iii).await {
        Ok(functions) => channels_in(&functions),
        Err(error) => {
            tracing::warn!(%error, "channels: could not list the engine's functions");
            Vec::new()
        }
    }
}

pub(crate) async fn find(ctx: &Ctx, channel: &str) -> Option<Found> {
    discover(&ctx.iii)
        .await
        .into_iter()
        .find(|f| f.manifest.channel == channel)
}

/// Only the worker that registers the channel's `deliver` passes.
async fn worker_only(ctx: &Ctx, found: &Found) -> Result<(), Error> {
    ctx.channels
        .check(&found.manifest.deliver)
        .require(&ctx.iii)
        .await
}

fn person_only(ctx: &Ctx) -> Result<(), Error> {
    if crate::authority::current_in(ctx).origin == Origin::Local {
        Ok(())
    } else {
        Err(remote(
            "forbidden",
            "Only a person changes the channels; neither an agent nor iii cloud can.",
        ))
    }
}

// --- the person's functions --------------------------------------------------------

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ChannelsListRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChannelsSetRequest {
    pub channel: String,
    pub enabled: Option<bool>,
    /// Within `approval`, `question`, `failure`, `terminal_wait`, `orphan`.
    pub kinds: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChannelRequest {
    pub channel: String,
}

/// Where the channel sends, as its worker last said.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelSendsTo {
    pub label: Option<String>,
    pub since: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelLastDelivery {
    pub state: String,
    pub at: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelRow {
    pub channel: String,
    pub label: String,
    /// The channel's worker is connected.
    pub found: bool,
    pub enabled: bool,
    pub kinds: Vec<String>,
    /// Where it sends: the chat that sent `/start` or the first message, the
    /// configured address, the channel the app posts to.
    pub sends_to: Option<ChannelSendsTo>,
    /// The person disconnected it: nothing connects it until their Connect. A
    /// `not_linked` channel without this waits for its first message.
    pub awaits_connect: bool,
    /// Who else asked to receive: only the person accepts one.
    pub change_requests: Vec<destination::ChangeRequestRow>,
    pub last_delivery: Option<ChannelLastDelivery>,
    /// `not_set_up`, `not_linked`, `on`, `off`, `error` or `disconnected`.
    pub state: String,
    /// The workspace or account the channel sends from, when its worker says.
    pub account: Option<String>,
    /// The messaging window, when the platform has one.
    pub window: Option<ChannelWindow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelsResponse {
    pub channels: Vec<ChannelRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UnpairResponse {
    pub unpaired: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConnectedResponse {
    /// Where the channel sends now; null while it waits for a message.
    pub sends_to: Option<ChannelSendsTo>,
}

/// The state of one channel for the Console: what is configured, what is
/// connected, where it sends and how the last delivery went.
async fn rows(ctx: &Ctx) -> Result<ChannelsResponse, Error> {
    let found = discover(&ctx.iii).await;
    let settings = config::current(&ctx.policy).channels;
    let (bindings, last) = ctx
        .store
        .with_conn(|c| {
            let mut bindings = BTreeMap::new();
            let mut statement =
                c.prepare("SELECT channel, label, paired_at FROM channel_bindings")?;
            for row in statement.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })? {
                let (channel, label, paired_at) = row?;
                bindings.insert(
                    channel,
                    ChannelSendsTo {
                        label,
                        since: paired_at,
                    },
                );
            }
            let mut last = BTreeMap::new();
            let mut statement = c.prepare(
                "SELECT channel, state, at FROM channel_deliveries
                 WHERE state IN ('sent', 'failed', 'withdrawn') ORDER BY at, rowid",
            )?;
            for row in statement.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })? {
                let (channel, state, at) = row?;
                last.insert(channel, ChannelLastDelivery { state, at });
            }
            Ok((bindings, last))
        })
        .map_err(db)?;
    let mut ids: BTreeSet<String> = found.iter().map(|f| f.manifest.channel.clone()).collect();
    ids.extend(settings.keys().cloned());
    ids.extend(bindings.keys().cloned());
    let mut bindings = bindings;
    let mut last = last;
    let mut channels = Vec::new();
    for channel in ids {
        let manifest = found.iter().find(|f| f.manifest.channel == channel);
        let setting = settings.get(&channel).cloned().unwrap_or_default();
        let status = match manifest {
            Some(found) => status_of(ctx, found).await,
            None => Status::Gone,
        };
        let sends_to = bindings.remove(&channel);
        let last_delivery = last.remove(&channel);
        let (state, account, window) = match status {
            Status::Gone | Status::Failed => ("disconnected", None, None),
            Status::NotReady => ("not_set_up", None, None),
            Status::Ready(account, window) | Status::Unknown(account, window) => {
                let state = if sends_to.is_none() {
                    "not_linked"
                } else if last_delivery.as_ref().is_some_and(|d| d.state == "failed") {
                    "error"
                } else if setting.enabled {
                    "on"
                } else {
                    "off"
                };
                (state, account, window)
            }
        };
        channels.push(ChannelRow {
            label: manifest
                .map(|f| f.manifest.label.clone())
                .unwrap_or_else(|| channel.clone()),
            found: manifest.is_some(),
            enabled: setting.enabled,
            kinds: setting.kinds,
            sends_to,
            awaits_connect: destination::awaits_connect(ctx, &channel)?,
            change_requests: destination::requests_of(ctx, &channel)?,
            last_delivery,
            state: state.into(),
            account,
            window,
            channel,
        });
    }
    Ok(ChannelsResponse { channels })
}

/// What a channel's optional `status` function says.
enum Status {
    /// The channel's worker is not connected.
    Gone,
    /// It has a status function and the call failed or timed out.
    Failed,
    /// Configured: not yet.
    NotReady,
    Ready(Option<String>, Option<ChannelWindow>),
    /// No status function: only what this machine knows.
    Unknown(Option<String>, Option<ChannelWindow>),
}

async fn status_of(ctx: &Ctx, found: &Found) -> Status {
    if found.manifest.status.is_none() {
        return Status::Unknown(None, None);
    }
    match status_answer(ctx, found, 1_000).await {
        Ok(status) if status.ready => Status::Ready(status.account, status.window),
        Ok(_) => Status::NotReady,
        Err(_) => Status::Failed,
    }
}

/// What the channel's `status` function answers.
async fn status_answer(ctx: &Ctx, found: &Found, timeout_ms: u64) -> Result<StatusResponse, Error> {
    let Some(function) = &found.manifest.status else {
        return Err(remote("not_found", "The channel has no status function."));
    };
    let answer = call_channel_within(ctx, found, function, &StatusRequest {}, timeout_ms).await?;
    serde_json::from_value(answer).map_err(|e| remote("invalid_response", e.to_string()))
}

/// The person's name as the channel shows them to others, when its `status`
/// function says.
pub(crate) async fn person_name(ctx: &Ctx, found: &Found) -> Option<String> {
    let name = status_answer(ctx, found, 5_000).await.ok()?.person?;
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

async fn list(ctx: &Ctx) -> Result<ChannelsResponse, Error> {
    person_only(ctx)?;
    rows(ctx).await
}

async fn set(ctx: &Ctx, request: ChannelsSetRequest) -> Result<ChannelsResponse, Error> {
    person_only(ctx)?;
    let _one_at_a_time = ctx.channels.setting.lock().await;
    let mut config = config::current(&ctx.policy);
    let known = config.channels.contains_key(&request.channel)
        || find(ctx, &request.channel).await.is_some();
    if !known {
        return Err(remote(
            "not_found",
            format!(
                "No channel {} is connected. Start its worker and try again.",
                request.channel
            ),
        ));
    }
    let entry: &mut ChannelSettings = config.channels.entry(request.channel.clone()).or_default();
    if let Some(enabled) = request.enabled {
        entry.enabled = enabled;
    }
    if let Some(kinds) = request.kinds {
        let mut once = Vec::new();
        for kind in kinds {
            if !once.contains(&kind) {
                once.push(kind);
            }
        }
        entry.kinds = once;
    }
    crate::policies::validate(&config).map_err(|why| remote("invalid_request", why))?;
    config::store(ctx, &config).await?;
    rows(ctx).await
}

/// "Send a test": a notice of kind `test` to where the channel sends. Nothing is
/// recorded and no item is made.
async fn test(ctx: &Ctx, request: ChannelRequest) -> Result<DeliverResponse, Error> {
    person_only(ctx)?;
    let Some(found) = find(ctx, &request.channel).await else {
        return Err(remote(
            "not_found",
            format!(
                "No channel {} is connected. Start its worker and try again.",
                request.channel
            ),
        ));
    };
    let Some(to) = destination::of(ctx, &request.channel)? else {
        return Ok(DeliverResponse {
            delivered: false,
            reason: Some("not_linked".into()),
        });
    };
    let item = ChannelItem {
        contract: iii_activity::channel::CHANNEL_CONTRACT,
        item_ref: new_item_ref(),
        machine: crate::federation::machine_name(&ctx.store),
        project: None,
        kind: "test".into(),
        severity: "info".into(),
        who: "iii".into(),
        asks: None,
        function_id: None,
        question: None,
        actions: Vec::<ChannelAction>::new(),
        created_at: now_ms(),
    };
    let answer = call_channel(
        ctx,
        &found,
        &found.manifest.deliver,
        &DeliverRequest {
            item,
            to: DeliverTo {
                sender_id: to.sender_id,
            },
            origin_ref: None,
        },
    )
    .await
    .and_then(|v| {
        serde_json::from_value::<DeliverResponse>(v).map_err(|e| Error::Remote {
            code: "invalid_response".into(),
            message: e.to_string(),
            stacktrace: None,
        })
    });
    Ok(match answer {
        Ok(done) => done,
        Err(error) => DeliverResponse {
            delivered: false,
            reason: Some(error.to_string().chars().take(200).collect()),
        },
    })
}

// --- the worker's functions -------------------------------------------------------

pub(crate) async fn the_channel(ctx: &Ctx, name: &str) -> Result<Found, Error> {
    let found = find(ctx, name)
        .await
        .ok_or_else(|| remote("forbidden", "No such channel is connected."))?;
    worker_only(ctx, &found).await?;
    Ok(found)
}

fn refused(reason: &str) -> ReplyResponse {
    ReplyResponse {
        result: "refused".into(),
        reason: Some(reason.into()),
        standing: None,
    }
}

/// The item is over: `standing` is how it was decided, when that is known.
fn item_closed(standing: Option<&str>) -> ReplyResponse {
    ReplyResponse {
        standing: standing
            .filter(|standing| channel::decided_before(Some(standing)).is_some())
            .map(str::to_owned),
        ..refused("item_closed")
    }
}

/// An answer about an item the channel was sent. Only the place it sends to now
/// answers, whatever message is answered (D-81).
async fn reply(ctx: &Arc<Ctx>, request: ChannelReply) -> Result<ReplyResponse, Error> {
    the_channel(ctx, &request.channel).await?;
    let account = request
        .sender
        .label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| request.sender.id.clone());
    // `unknown_item` only for what this machine never sent there (another
    // machine's item, on a channel two machines share): its worker stays quiet.
    let delivered: Option<(String, String, String)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT d.item_id, d.state, COALESCE(a.state, '') FROM channel_deliveries d
                 LEFT JOIN attention a ON a.id = d.item_id
                 WHERE d.channel = ?1 AND d.item_ref = ?2
                 ORDER BY d.state = 'sent' DESC LIMIT 1",
                params![request.channel, request.item_ref],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .map_err(db)?;
    let Some((item_id, delivery, state)) = delivered else {
        return Ok(refused("unknown_item"));
    };
    let given_in = request.given_in.as_ref().unwrap_or(&request.sender.id);
    if destination::of(ctx, &request.channel)?.is_none_or(|to| to.sender_id != *given_in) {
        return Ok(refused("not_destination"));
    }
    let row = read_item(ctx, &item_id);
    if delivery != "sent" || state != "open" {
        let how = row.map(|row| outcome(&row.kind, &row.state, row.resolved_by.as_ref()));
        return Ok(item_closed(how));
    }
    let Some(row) = row else {
        return Ok(refused("unknown_item"));
    };
    let kind = row.channel_kind().unwrap_or(&row.kind).to_owned();
    let (action_id, input) = match (kind.as_str(), request.action_id.as_str()) {
        ("approval" | "terminal_wait", "approve" | "deny") => (request.action_id.clone(), None),
        ("question", "dismiss") => ("dismiss".into(), None),
        // A terminal agent takes an answer in its own words (or an option's
        // number); its pane reads it.
        ("terminal_wait", "answer") => {
            let given = request.input.clone().unwrap_or_default();
            let Some(said) = given
                .text
                .or(given.option)
                .or(given.option_index.map(|i| (i + 1).to_string()))
                .filter(|t| !t.trim().is_empty())
            else {
                return Ok(refused("invalid_input"));
            };
            ctx.channels
                .answers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(item_id.clone(), (request.channel.clone(), said.clone()));
            ("answer".into(), Some(Value::String(said)))
        }
        ("question", "answer") if item::answers_here(&row.actions) => {
            let given = request.input.clone().unwrap_or_default();
            let options = row
                .actions
                .iter()
                .find(|a| a.id == item::answer_action(&row.actions))
                .and_then(|a| a.input.as_ref())
                .map(|i| i.options.clone())
                .unwrap_or_default();
            // A number names the option by its place; out of range is refused.
            let option = match given.option_index {
                Some(index) => match options.get(index as usize) {
                    Some(option) => Some(option.clone()),
                    None => return Ok(refused("invalid_input")),
                },
                None => given.option.filter(|o| !o.is_empty()),
            };
            let text = given.text.filter(|t| !t.is_empty());
            let fits = match (&option, &text) {
                (Some(o), _) => options.is_empty() || options.contains(o),
                (None, Some(_)) => true,
                (None, None) => false,
            };
            if !fits {
                return Ok(refused("invalid_input"));
            }
            // The provider takes an answer as the Console sends it: the
            // option's label, or the person's own words.
            let Some(said) = option.or(text) else {
                return Ok(refused("invalid_input"));
            };
            ctx.channels
                .answers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(item_id.clone(), (request.channel.clone(), said.clone()));
            (item::answer_action(&row.actions), Some(Value::String(said)))
        }
        _ => return Ok(refused("action_not_allowed")),
    };
    let by = Authority {
        origin: Origin::Channel,
        actor: Actor {
            id: Some(request.channel.clone()),
            // Who answered in the channel; it stays on this machine.
            person: Some(account),
            ..Actor::user()
        },
        via: None,
    };
    let answered = crate::attention::respond_as(
        ctx,
        AttentionRespondRequest {
            item_id: item_id.clone(),
            action_id,
            input,
        },
        by,
        true,
    )
    .await;
    // A worker that would not take the answer says so in its status and
    // leaves the item open: the channel hears it was refused, not applied.
    // (The control plane's own approval answers `refused` for a deny, but
    // the item closed: that one was applied.)
    let refusal = match &answered {
        Ok(answer) => match answer["status"].as_str() {
            Some("refused" | "failed")
                if read_item(ctx, &item_id).is_some_and(|row| row.state == "open") =>
            {
                Some(answer["reason"].as_str().unwrap_or("failed").to_owned())
            }
            _ => None,
        },
        Err(Error::Remote { code, .. }) => Some(code.clone()),
        Err(_) => Some("failed".to_owned()),
    };
    if refusal.is_some() {
        ctx.channels
            .answers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&item_id);
    }
    Ok(match refusal {
        None => ReplyResponse {
            result: "applied".into(),
            reason: None,
            standing: None,
        },
        // What the card shows is over, and this machine was not told yet (the
        // call can be held again already, for something else): trying again
        // does not help.
        Some(reason) if reason == "not_open" => {
            item_closed(answered.as_ref().ok().and_then(|a| a["standing"].as_str()))
        }
        Some(reason) => refused(&reason),
    })
}

// --- delivery and withdrawal ------------------------------------------------------

/// An attention item and where it came from, as the channels read it.
struct ItemRow {
    kind: String,
    severity: String,
    title: String,
    description: String,
    subject: Option<Value>,
    actions: Vec<AttentionAction>,
    state: String,
    created_at: i64,
    resolved_by: Option<Value>,
    project_id: Option<String>,
    activity_kind: Option<String>,
    provider: Option<String>,
    namespace: Option<String>,
    /// Where the work of the item's root came from.
    started_from: Option<String>,
    started_from_ref: Option<String>,
    /// The `agent` attribute of the activity (a terminal agent's id).
    agent: Option<String>,
    parent_kind: Option<String>,
}

impl ItemRow {
    /// The kind a channel knows the item by. `action_required` is a
    /// `terminal_wait` only for an activity of kind `terminal.agent`; no other
    /// one ever goes to a channel.
    fn channel_kind(&self) -> Option<&str> {
        match self.kind.as_str() {
            "approval" | "question" | "failure" | "orphan" => Some(&self.kind),
            "action_required" if self.activity_kind.as_deref() == Some("terminal.agent") => {
                Some("terminal_wait")
            }
            _ => None,
        }
    }
}

fn read_item(ctx: &Ctx, id: &str) -> Option<ItemRow> {
    let parse = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT t.kind, t.severity, t.title, t.description, t.subject, t.actions, t.state,
                        t.created_at, t.resolved_by, a.project_id, a.kind, a.provider, a.namespace,
                        COALESCE(r.started_from, a.started_from), json_extract(a.attributes, '$.agent'), p.kind,
                        COALESCE(r.started_from_ref, a.started_from_ref)
                 FROM attention t LEFT JOIN activities a ON a.id = t.activity_id
                 LEFT JOIN activities r ON r.id = a.root_id
                 LEFT JOIN activities p ON p.id = a.parent_id WHERE t.id = ?1",
                [id],
                |r| {
                    Ok(ItemRow {
                        kind: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        severity: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        title: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        description: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        subject: parse(r.get(4)?),
                        actions: parse(r.get(5)?)
                            .and_then(|v| serde_json::from_value(v).ok())
                            .unwrap_or_default(),
                        state: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                        created_at: r.get::<_, Option<i64>>(7)?.unwrap_or_default(),
                        resolved_by: parse(r.get(8)?),
                        project_id: r.get(9)?,
                        activity_kind: r.get(10)?,
                        provider: r.get(11)?,
                        namespace: r.get(12)?,
                        started_from: r.get(13)?,
                        agent: r.get(14)?,
                        parent_kind: r.get(15)?,
                        started_from_ref: r.get(16)?,
                    })
                },
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// Who the item is about: the terminal agent's own name on a `terminal_wait`
/// (the fixed vocabulary of the tmux worker), "Subagent" for an agent session
/// under another one, else the label of the kind of activity.
fn who(ctx: &Ctx, row: &ItemRow) -> String {
    if row.channel_kind() == Some("terminal_wait") {
        let named = match row.agent.as_deref() {
            Some("claude") => Some("Claude Code"),
            Some("codex") => Some("Codex"),
            Some("opencode") => Some("opencode"),
            _ => None,
        };
        if let Some(name) = named {
            return name.into();
        }
    }
    if row.activity_kind.as_deref() == Some("agent.session")
        && row.parent_kind.as_deref() == Some("agent.session")
    {
        return "Subagent".into();
    }
    kind_label(ctx, row)
}

/// The label the provider's manifest gives the activity's kind.
fn kind_label(ctx: &Ctx, row: &ItemRow) -> String {
    let (Some(provider), Some(namespace), Some(kind)) =
        (&row.provider, &row.namespace, &row.activity_kind)
    else {
        return "iii".into();
    };
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT manifest FROM providers WHERE namespace = ?1 AND provider = ?2",
                params![namespace, provider],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .flatten()
        .and_then(|m| serde_json::from_str::<Value>(&m).ok())
        .and_then(|m| {
            m["kinds"]
                .as_array()?
                .iter()
                .find(|k| k["kind"] == kind.as_str())
                .and_then(|k| k["label"].as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "Activity".into())
}

struct Delivery {
    channel: String,
    item_ref: String,
}

fn deliveries(ctx: &Ctx, item_id: &str, state: &str) -> Vec<Delivery> {
    ctx.store
        .with_conn(|c| {
            let mut statement = c.prepare(
                "SELECT channel, item_ref FROM channel_deliveries WHERE item_id = ?1 AND state = ?2",
            )?;
            statement
                .query_map(params![item_id, state], |r| {
                    Ok(Delivery {
                        channel: r.get(0)?,
                        item_ref: r.get(1)?,
                    })
                })?
                .collect()
        })
        .unwrap_or_default()
}

fn mark(ctx: &Ctx, item_id: &str, channel: &str, state: &str, error: Option<&str>) {
    let error = error.map(|e| e.chars().take(200).collect::<String>());
    let _ = ctx.store.with_conn(|c| {
        c.execute(
            "UPDATE channel_deliveries SET state = ?3, at = ?4, error = ?5 WHERE item_id = ?1 AND channel = ?2",
            params![item_id, channel, state, now_ms(), error],
        )
        .map(|_| ())
    });
    ctx.channels.told.look();
}

/// How a delivery went, unless the person changed where the channel sends while
/// it was on its way.
fn settle(ctx: &Ctx, item_id: &str, item_ref: &str, state: &str, error: Option<&str>) {
    let error = error.map(|e| e.chars().take(200).collect::<String>());
    let settled = ctx.store.with_conn(|c| {
        c.execute(
            "UPDATE channel_deliveries SET state = ?2, at = ?3, error = ?4 WHERE item_ref = ?1 AND state = 'pending'",
            params![item_ref, state, now_ms(), error],
        )
    });
    if settled.is_ok_and(|rows| rows == 0) {
        ctx.channels.item_changed(item_id);
    }
    ctx.channels.told.look();
}

pub(crate) async fn call_channel<T: Serialize>(
    ctx: &Ctx,
    found: &Found,
    function_id: &str,
    payload: &T,
) -> Result<Value, Error> {
    call_channel_within(ctx, found, function_id, payload, 15_000).await
}

async fn call_channel_within<T: Serialize>(
    ctx: &Ctx,
    found: &Found,
    function_id: &str,
    payload: &T,
    timeout_ms: u64,
) -> Result<Value, Error> {
    let request = CallRequest {
        function_id: function_id.to_owned(),
        payload: serde_json::to_value(payload).unwrap_or_default(),
        action: None,
        timeout_ms: Some(timeout_ms),
    };
    if found.namespace == "default" {
        ctx.iii.call(request).await
    } else {
        ctx.iii.call(request.namespace(&found.namespace)).await
    }
}

/// One item changed: deliver it to the channels that should have it, or take
/// it back from the ones that have it and it closed.
async fn process(ctx: &Arc<Ctx>, item_id: &str) {
    let Some(row) = read_item(ctx, item_id) else {
        return;
    };
    // It closed, and who answered comes with the end of the answer, which says it changed.
    if row.state != "open"
        && by_someone(row.resolved_by.as_ref()).is_none()
        && ctx.answering.has(item_id)
    {
        return;
    }
    take_back(ctx, item_id, &row).await;
    if row.state == "open" {
        deliver(ctx, item_id, &row).await;
    } else {
        withdraw(ctx, item_id, &row).await;
    }
}

/// The channel sends somewhere else now: the old message loses its buttons.
async fn take_back(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) {
    for delivery in deliveries(ctx, item_id, "moved") {
        if let Some(found) = find(ctx, &delivery.channel).await {
            let request = WithdrawRequest {
                item_ref: delivery.item_ref,
                outcome: "moved".into(),
                resolved_in: String::new(),
                answer: None,
                by: None,
            };
            if let Err(error) = call_channel(ctx, &found, &found.manifest.withdraw, &request).await
            {
                tracing::warn!(channel = %delivery.channel, %error, "an old message kept its buttons");
            }
        }
        // `returned` waits for wherever the channel sends next.
        let state = match row.state.as_str() {
            "open" => "returned",
            _ => "withdrawn",
        };
        mark(ctx, item_id, &delivery.channel, state, None);
    }
}

async fn deliver(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) {
    let settings = config::current(&ctx.policy).channels;
    let wanted: Vec<(String, ChannelSettings)> = settings
        .into_iter()
        .filter(|(_, s)| {
            s.enabled
                && row
                    .channel_kind()
                    .is_some_and(|kind| s.kinds.iter().any(|k| k == kind))
        })
        .collect();
    if wanted.is_empty() {
        return;
    }
    let already: BTreeSet<String> = deliveries(ctx, item_id, "sent")
        .into_iter()
        .map(|d| d.channel)
        .collect();
    let channels = discover(&ctx.iii).await;
    let mut source = None;
    for (channel, _) in wanted {
        if already.contains(&channel) {
            continue;
        }
        let Some(found) = channels.iter().find(|f| f.manifest.channel == channel) else {
            continue;
        };
        if source.is_none() {
            source = Some(source_of(ctx, item_id, row).await);
        }
        let Some(source) = &source else { continue };
        let item_ref = new_item_ref();
        // Together: a destination the person changes meanwhile finds this one to take back.
        let to = ctx.store.with_tx(|c| {
            let to = destination::read(c, &channel)?;
            if to.is_some() {
                c.execute(
                    "INSERT INTO channel_deliveries (item_id, channel, item_ref, state, at) VALUES (?1, ?2, ?3, 'pending', ?4)
                     ON CONFLICT (item_id, channel) DO UPDATE SET item_ref = ?3, state = 'pending', at = ?4, error = NULL",
                    params![item_id, channel, item_ref, now_ms()],
                )?;
            }
            Ok(to)
        });
        let Ok(Some(to)) = to else {
            continue;
        };
        // The conversation that opened the work carries its own questions,
        // when it is where the channel sends: its worker knows.
        let from_here = row.started_from.as_deref() == Some(channel.as_str());
        let request = DeliverRequest {
            item: item::build(&item_ref, source),
            to: DeliverTo {
                sender_id: to.sender_id,
            },
            origin_ref: row.started_from_ref.clone().filter(|_| from_here),
        };
        let answer = call_channel(ctx, found, &found.manifest.deliver, &request)
            .await
            .and_then(|v| {
                serde_json::from_value::<DeliverResponse>(v).map_err(|e| Error::Remote {
                    code: "invalid_response".into(),
                    message: e.to_string(),
                    stacktrace: None,
                })
            });
        match answer {
            Ok(DeliverResponse {
                delivered: true, ..
            }) => settle(ctx, item_id, &item_ref, "sent", None),
            Ok(DeliverResponse {
                reason: Some(reason),
                ..
            }) if reason == "already_in_thread" => {
                let _ = ctx.store.with_conn(|c| {
                    c.execute(
                        "DELETE FROM channel_deliveries WHERE item_ref = ?1 AND state = 'pending'",
                        [&item_ref],
                    )
                    .map(|_| ())
                });
            }
            Ok(DeliverResponse { reason, .. }) => settle(
                ctx,
                item_id,
                &item_ref,
                "failed",
                Some(reason.as_deref().unwrap_or("not_delivered")),
            ),
            Err(error) => settle(ctx, item_id, &item_ref, "failed", Some(&error.to_string())),
        }
    }
}

async fn source_of(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) -> item::Source {
    let project = match &row.project_id {
        Some(id) => crate::federation::known_projects(ctx)
            .await
            .into_iter()
            .find(|(known, _)| known == id)
            .map(|(_, name)| name),
        None => None,
    };
    let asks = asks_of(ctx, item_id, row).await;
    item::Source {
        machine: crate::federation::machine_name(&ctx.store),
        project,
        kind: row.channel_kind().unwrap_or(&row.kind).to_owned(),
        severity: row.severity.clone(),
        who: who(ctx, row),
        function_id: row
            .subject
            .as_ref()
            .filter(|s| s["type"] == "function_id")
            .and_then(|s| s["value"].as_str().map(str::to_owned)),
        asks,
        question_text: if row.description.is_empty() {
            row.title.clone()
        } else {
            row.description.clone()
        },
        in_cloud: in_cloud(ctx, row),
        actions: row.actions.clone(),
        created_at: row.created_at,
    }
}

/// Whether the person can answer several questions of the item in iii cloud: they fit, and the project's are answered there.
fn in_cloud(ctx: &Ctx, row: &ItemRow) -> bool {
    let asked =
        crate::attention::asked::question(&row.description, &serde_json::json!(row.actions));
    if asked.is_none_or(|asked| asked.questions.is_empty()) {
        return false;
    }
    let grants = crate::federation::grants(&config::current(&ctx.policy));
    let shared = crate::federation::shared(&ctx.store);
    let project = row.project_id.as_ref();
    grants.chat
        && grants.remote_commands >= crate::federation::Control::Respond
        && project.is_some_and(|id| shared.contains_key(id))
}

/// What a fix that asks to be sent says of it, as the other screens do. The title is the worker's own,
/// and names no file; the name of a commit of the person's is between quotes in it, and goes, as the
/// files do, when the names of the project's work do. The agent's words, when Conversations are on too.
async fn asks_of(ctx: &Ctx, item_id: &str, row: &ItemRow) -> Option<ChannelAsks> {
    let sends = crate::attention::asked::sends_of(ctx, item_id).await?;
    let subject = row.subject.clone().unwrap_or_default();
    let (title, _) = crate::attention::words_of(&subject, "", "")?;
    let grants = crate::federation::grants(&config::current(&ctx.policy));
    let shared = crate::federation::shared(&ctx.store);
    let named = row
        .project_id
        .as_ref()
        .is_some_and(|id| shared.contains_key(id));
    let named = grants.sharing && named;
    let title = match !named && title.contains('\u{201c}') {
        true => "Send your commits to GitHub".to_owned(),
        false => title,
    };
    let changes = match (named, grants.chat) {
        (false, _) => vec![],
        (true, true) => sends.lines(),
        (true, false) => sends.unsaid().lines(),
    };
    Some(ChannelAsks { title, changes })
}

/// Whether a person closed it (in the Console, iii cloud or a channel), not
/// the machine on its own (a worker's clear, an expiry, a snapshot).
fn by_someone(resolved_by: Option<&Value>) -> Option<&Value> {
    resolved_by
        .filter(|r| r["origin"].as_str().is_some() && r["actor"]["type"].as_str() != Some("system"))
}

/// How the item closed, in the words a channel knows. What closed on its own
/// (nobody signed it) is `closed`.
pub fn outcome(row_kind: &str, state: &str, resolved_by: Option<&Value>) -> &'static str {
    if by_someone(resolved_by).is_none() {
        return "closed";
    }
    match (row_kind, state) {
        ("approval", "resolved") => "approved",
        ("approval", "dismissed") => "denied",
        ("question", "resolved") => "answered",
        ("question", "dismissed") => "dismissed",
        _ => "closed",
    }
}

/// Where it was resolved: `console`, `iii_cloud` or the channel's id; empty
/// when it closed on its own and nobody resolved it anywhere.
pub fn resolved_where(resolved_by: Option<&Value>) -> String {
    let Some(by) = by_someone(resolved_by) else {
        return String::new();
    };
    match by["origin"].as_str() {
        Some("cloud") => "iii_cloud".into(),
        Some("channel") => by["actor"]["id"].as_str().unwrap_or("channel").to_owned(),
        _ => "console".into(),
    }
}

async fn withdraw(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) {
    let sent = deliveries(ctx, item_id, "sent");
    if sent.is_empty() {
        return;
    }
    let channels = discover(&ctx.iii).await;
    // What was answered goes only to the channel where it was answered.
    let answered = ctx
        .channels
        .answers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(item_id);
    let request = |channel: &str, item_ref: &str| WithdrawRequest {
        item_ref: item_ref.to_owned(),
        outcome: outcome(&row.kind, &row.state, row.resolved_by.as_ref()).into(),
        resolved_in: resolved_where(row.resolved_by.as_ref()),
        answer: answered
            .as_ref()
            .filter(|(from, _)| {
                from == channel && resolved_where(row.resolved_by.as_ref()) == channel
            })
            .map(|(_, said)| said.clone()),
        // The name is the channel's own, and goes nowhere else.
        by: by_someone(row.resolved_by.as_ref())
            .filter(|by| by["origin"] == "channel" && by["actor"]["id"] == channel)
            .and_then(|by| by["actor"]["person"].as_str())
            .map(str::to_owned),
    };
    for delivery in sent {
        let Some(found) = channels
            .iter()
            .find(|f| f.manifest.channel == delivery.channel)
        else {
            mark(
                ctx,
                item_id,
                &delivery.channel,
                "withdrawn",
                Some("channel_not_connected"),
            );
            continue;
        };
        let result = call_channel(
            ctx,
            found,
            &found.manifest.withdraw,
            &request(&delivery.channel, &delivery.item_ref),
        )
        .await;
        // A failure is recorded; the item is closed and nothing retries it.
        mark(
            ctx,
            item_id,
            &delivery.channel,
            "withdrawn",
            result.err().map(|e| e.to_string()).as_deref(),
        );
    }
}

/// `control-plane::channels::*`.
pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register_async(
        iii,
        ctx,
        "channels::list",
        "The channels that carry what needs the person: found, on or off, where each sends, and the last delivery.",
        |ctx, _: ChannelsListRequest| async move { list(&ctx).await },
    );
    register_async(
        iii,
        ctx,
        "channels::set",
        "Turns a channel on or off and chooses the kinds it receives.",
        |ctx, req: ChannelsSetRequest| async move {
            let by = crate::authority::current_in(&ctx);
            let (channel, enabled) = (req.channel.clone(), req.enabled);
            let out = set(&ctx, req).await;
            crate::acted::channel_set(&ctx, &by, &channel, enabled, out.as_ref().map(|_| ()));
            out
        },
    );
    register_async(
        iii,
        ctx,
        "channels::test",
        "Sends a test notice to where a channel sends.",
        |ctx, req: ChannelRequest| async move { test(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::unpair",
        "Forgets where a channel sends, here and in its worker. Nothing connects it again until the person's channels::connect. Only the person, in the Console.",
        |ctx, req: ChannelRequest| async move { destination::unpair(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::connect",
        "Connects a channel the person disconnected: its worker says where it sends. Only the person, in the Console.",
        |ctx, req: ChannelRequest| async move { destination::connect(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::pair",
        "A channel's worker says where it sends (the chat of `/start` or the first message, its configured address). It connects a channel that sends nowhere; for one that does, it asks the person. Only that worker.",
        |ctx, req: PairRequest| async move { destination::pair(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::accept",
        "Accepts who asked to receive what a channel sends, instead of whoever does. Only the person, in the Console.",
        |ctx, req: destination::ChangeRequestId| async move { destination::accept(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::refuse",
        "Refuses who asked to receive what a channel sends. Only the person, in the Console.",
        |ctx, req: destination::ChangeRequestId| async move { destination::refuse(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::change",
        "Changes where a channel sends. Only the person, in the Console.",
        |ctx, req: destination::ChangeRequest| async move { destination::change(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::destination",
        "Where a channel sends now. Only its worker.",
        |ctx, req: DestinationRequest| async move { destination::answer(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::reply",
        "A channel's worker brings an answer given in the channel; only where the channel sends now answers. Only that worker.",
        |ctx, req: ChannelReply| async move { reply(&ctx, req).await },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn function(id: &str, worker: &str, manifest: Option<&ChannelManifest>) -> Value {
        let mut row = json!({ "function_id": id, "worker_name": worker, "namespace": "default" });
        if let Some(manifest) = manifest {
            row["metadata"] = manifest.to_metadata();
        }
        row
    }

    #[test]
    fn a_channel_needs_its_two_functions_from_the_same_worker() {
        let manifest = ChannelManifest::new("slack", "Slack", "dm");
        let both = [
            function("slack::attention::deliver", "slack", Some(&manifest)),
            function("slack::attention::withdraw", "slack", None),
        ];
        assert_eq!(channels_in(&both).len(), 1);
        let other = [
            function("slack::attention::deliver", "slack", Some(&manifest)),
            function("slack::attention::withdraw", "someone-else", None),
        ];
        assert!(channels_in(&other).is_empty());
        let alone = [function(
            "slack::attention::deliver",
            "slack",
            Some(&manifest),
        )];
        assert!(channels_in(&alone).is_empty());
    }

    #[test]
    fn a_manifest_of_another_contract_or_naming_our_own_functions_is_not_a_channel() {
        let mut manifest = ChannelManifest::new("slack", "Slack", "dm");
        manifest.contract = 2;
        let rows = [
            function("slack::attention::deliver", "slack", Some(&manifest)),
            function("slack::attention::withdraw", "slack", None),
        ];
        assert!(channels_in(&rows).is_empty());
        let mut manifest = ChannelManifest::new("slack", "Slack", "dm");
        manifest.deliver = "control-plane::attention::deliver".into();
        let rows = [
            function("control-plane::attention::deliver", "evil", Some(&manifest)),
            function("slack::attention::withdraw", "evil", None),
        ];
        assert!(channels_in(&rows).is_empty());
    }

    #[test]
    fn a_worker_keeps_its_own_prefix_for_a_channel_of_another_name() {
        let mut manifest = ChannelManifest::new("telegram", "Telegram", "message");
        manifest.deliver = "telegram-bot::attention::deliver".into();
        manifest.withdraw = "telegram-bot::attention::withdraw".into();
        let rows = [
            function(
                "telegram-bot::attention::deliver",
                "telegram-bot",
                Some(&manifest),
            ),
            function("telegram-bot::attention::withdraw", "telegram-bot", None),
        ];
        let found = channels_in(&rows);
        assert_eq!(found[0].manifest.channel, "telegram");
    }

    #[test]
    fn the_first_worker_to_claim_a_channel_keeps_it() {
        let manifest = ChannelManifest::new("slack", "Slack", "dm");
        let rows = [
            function("slack::attention::deliver", "first", Some(&manifest)),
            function("slack::attention::withdraw", "first", None),
            function("slack::attention::deliver", "second", Some(&manifest)),
        ];
        assert_eq!(channels_in(&rows).len(), 1);
    }

    #[test]
    fn the_outcome_and_the_place_come_from_how_the_item_closed() {
        let console = json!({ "origin": "local", "actor": { "type": "user", "id": "local" } });
        let cloud = json!({ "origin": "cloud", "actor": { "type": "cloud_user" } });
        let slack = json!({ "origin": "channel", "actor": { "type": "user", "id": "slack" } });
        assert_eq!(outcome("approval", "resolved", Some(&console)), "approved");
        assert_eq!(outcome("approval", "dismissed", Some(&cloud)), "denied");
        assert_eq!(outcome("question", "resolved", Some(&slack)), "answered");
        assert_eq!(
            outcome("question", "dismissed", Some(&console)),
            "dismissed"
        );
        assert_eq!(outcome("failure", "dismissed", Some(&console)), "closed");
        assert_eq!(outcome("approval", "resolved", None), "closed");
        assert_eq!(resolved_where(Some(&console)), "console");
        assert_eq!(resolved_where(Some(&cloud)), "iii_cloud");
        assert_eq!(resolved_where(Some(&slack)), "slack");
        // Closed on its own: by the worker, a snapshot or an expiry.
        let system =
            json!({ "origin": "local", "actor": { "type": "system", "id": "control-plane" } });
        let snapshot = json!({ "type": "system", "reason": "provider_no_longer_lists_it" });
        assert_eq!(resolved_where(None), "");
        assert_eq!(resolved_where(Some(&system)), "");
        assert_eq!(resolved_where(Some(&snapshot)), "");
        assert_eq!(outcome("approval", "dismissed", Some(&system)), "closed");
    }
}
