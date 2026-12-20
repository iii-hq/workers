//! "Needs you" in the channels (company view §1.7): the control plane decides
//! when to deliver, what goes (the closed list of `ChannelItem`) and who may
//! answer; a channel worker only carries it and says who answered.
//!
//! A channel is a function whose metadata carries `iii.attention_channel`; it
//! is found on demand through `engine::functions::list`, as providers are.

pub mod item;
pub mod pairing;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use iii_activity::channel::{
    ChannelManifest, ChannelReply, DeliverRequest, DeliverResponse, DeliverTo, PairRequest,
    PairResponse, ReplyInput, ReplyResponse, WithdrawRequest,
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

/// The kinds of item a channel may receive.
pub const KINDS: [&str; 5] = [
    "approval",
    "question",
    "action_required",
    "failure",
    "orphan",
];

/// The items whose state changed since the channels last looked, the open
/// pairing codes and the caller checks.
#[derive(Default)]
pub struct State {
    changed: Mutex<BTreeSet<String>>,
    kick: Notify,
    codes: pairing::Codes,
    checks: Mutex<HashMap<String, Arc<CallerCheck>>>,
    setting: tokio::sync::Mutex<()>,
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

async fn find(ctx: &Ctx, channel: &str) -> Option<Found> {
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

fn person_only() -> Result<(), Error> {
    if crate::authority::current().origin == Origin::Local {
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
    /// `notify` or `answer`.
    pub level: Option<String>,
    /// Within `approval`, `question`, `action_required`, `failure`, `orphan`.
    pub kinds: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChannelRequest {
    pub channel: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelPaired {
    pub label: Option<String>,
    pub paired_at: i64,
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
    pub level: String,
    pub kinds: Vec<String>,
    pub paired: Option<ChannelPaired>,
    pub last_delivery: Option<ChannelLastDelivery>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelsResponse {
    pub channels: Vec<ChannelRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PairStartResponse {
    pub code: String,
    pub expires_at: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UnpairResponse {
    pub unpaired: bool,
}

/// The state of one channel for the Console: what is configured, what is
/// connected, who it is paired with and how the last delivery went.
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
                bindings.insert(channel, ChannelPaired { label, paired_at });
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
    let channels = ids
        .into_iter()
        .map(|channel| {
            let manifest = found.iter().find(|f| f.manifest.channel == channel);
            let setting = settings.get(&channel).cloned().unwrap_or_default();
            ChannelRow {
                label: manifest
                    .map(|f| f.manifest.label.clone())
                    .unwrap_or_else(|| channel.clone()),
                found: manifest.is_some(),
                enabled: setting.enabled,
                level: setting.level,
                kinds: setting.kinds,
                paired: bindings.remove(&channel),
                last_delivery: last.remove(&channel),
                channel,
            }
        })
        .collect();
    Ok(ChannelsResponse { channels })
}

async fn list(ctx: &Ctx) -> Result<ChannelsResponse, Error> {
    person_only()?;
    rows(ctx).await
}

async fn set(ctx: &Ctx, request: ChannelsSetRequest) -> Result<ChannelsResponse, Error> {
    person_only()?;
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
    if let Some(level) = request.level {
        entry.level = level;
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

async fn pair_start(ctx: &Ctx, request: ChannelRequest) -> Result<PairStartResponse, Error> {
    person_only()?;
    if find(ctx, &request.channel).await.is_none() {
        return Err(remote(
            "not_found",
            format!(
                "No channel {} is connected. Start its worker and try again.",
                request.channel
            ),
        ));
    }
    let (code, expires_at) = ctx.channels.codes.start(&request.channel, now_ms());
    Ok(PairStartResponse { code, expires_at })
}

async fn unpair(ctx: &Ctx, request: ChannelRequest) -> Result<UnpairResponse, Error> {
    person_only()?;
    ctx.channels.codes.forget(&request.channel);
    ctx.store
        .with_conn(|c| {
            c.execute(
                "DELETE FROM channel_bindings WHERE channel = ?1",
                [&request.channel],
            )
            .map(|_| ())
        })
        .map_err(db)?;
    Ok(UnpairResponse { unpaired: true })
}

// --- the worker's functions -------------------------------------------------------

async fn the_channel(ctx: &Ctx, name: &str) -> Result<Found, Error> {
    let found = find(ctx, name)
        .await
        .ok_or_else(|| remote("forbidden", "No such channel is connected."))?;
    worker_only(ctx, &found).await?;
    Ok(found)
}

async fn pair(ctx: &Ctx, request: PairRequest) -> Result<PairResponse, Error> {
    the_channel(ctx, &request.channel).await?;
    let sender = request.sender.id.trim();
    let right = ctx
        .channels
        .codes
        .take(&request.channel, &request.code, now_ms());
    if !right || sender.is_empty() {
        return Ok(PairResponse {
            paired: false,
            machine_name: None,
        });
    }
    ctx.store
        .with_conn(|c| {
            c.execute(
                "INSERT INTO channel_bindings (channel, sender_id, label, paired_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (channel) DO UPDATE SET sender_id = ?2, label = ?3, paired_at = ?4",
                params![request.channel, sender, request.sender.label, now_ms()],
            )
            .map(|_| ())
        })
        .map_err(db)?;
    Ok(PairResponse {
        paired: true,
        machine_name: Some(crate::federation::machine_name(&ctx.store)),
    })
}

fn refused(reason: &str) -> ReplyResponse {
    ReplyResponse {
        result: "refused".into(),
        reason: Some(reason.into()),
    }
}

/// What the channel's person says about an item they were sent.
async fn reply(ctx: &Arc<Ctx>, request: ChannelReply) -> Result<ReplyResponse, Error> {
    let found = the_channel(ctx, &request.channel).await?;
    let setting = config::current(&ctx.policy)
        .channels
        .get(&request.channel)
        .cloned()
        .unwrap_or_default();
    if !setting.enabled {
        return Ok(refused("channel_off"));
    }
    let binding: Option<String> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT sender_id FROM channel_bindings WHERE channel = ?1",
                [&request.channel],
                |r| r.get(0),
            )
            .optional()
        })
        .map_err(db)?;
    let Some(bound) = binding else {
        return Ok(refused("not_paired"));
    };
    if request.sender.id != bound {
        return Ok(refused("wrong_sender"));
    }
    if found.manifest.pairing == "email" && !request.sender.verified {
        return Ok(refused("unverified_sender"));
    }
    let delivered: Option<(String, String)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT d.item_id, a.state FROM channel_deliveries d JOIN attention a ON a.id = d.item_id
                 WHERE d.channel = ?1 AND d.item_ref = ?2 AND d.state = 'sent'",
                params![request.channel, request.item_ref],
                |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())),
            )
            .optional()
        })
        .map_err(db)?;
    let Some((item_id, state)) = delivered else {
        return Ok(refused("unknown_item"));
    };
    if state != "open" {
        return Ok(refused("item_closed"));
    }
    let Some(row) = read_item(ctx, &item_id) else {
        return Ok(refused("unknown_item"));
    };
    let (action_id, input) = match (row.kind.as_str(), request.action_id.as_str()) {
        ("approval", "approve" | "deny") => (request.action_id.clone(), None),
        ("question", "dismiss") if setting.level == "answer" => ("dismiss".into(), None),
        ("question", "answer") if setting.level == "answer" => {
            let given = request.input.clone().unwrap_or_default();
            let option = given.option.filter(|o| !o.is_empty());
            let text = given.text.filter(|t| !t.is_empty());
            let options = row
                .actions
                .iter()
                .find(|a| a.id == item::answer_action(&row.actions))
                .and_then(|a| a.input.as_ref())
                .map(|i| i.options.clone())
                .unwrap_or_default();
            let fits = match (&option, &text) {
                (Some(o), _) => options.is_empty() || options.contains(o),
                (None, Some(_)) => true,
                (None, None) => false,
            };
            if !fits {
                return Ok(refused("invalid_input"));
            }
            (
                item::answer_action(&row.actions),
                Some(
                    serde_json::to_value(ReplyInput {
                        option,
                        option_index: None,
                        text,
                    })
                    .unwrap_or_default(),
                ),
            )
        }
        _ => return Ok(refused("action_not_allowed")),
    };
    let by = Authority {
        origin: Origin::Channel,
        actor: Actor {
            id: Some(request.channel.clone()),
            ..Actor::user()
        },
        via: None,
    };
    let answered = crate::attention::respond_as(
        ctx,
        AttentionRespondRequest {
            item_id,
            action_id,
            input,
        },
        by,
        true,
    )
    .await;
    Ok(match answered {
        Ok(_) => ReplyResponse {
            result: "applied".into(),
            reason: None,
        },
        Err(Error::Remote { code, .. }) => refused(&code),
        Err(_) => refused("failed"),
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
}

fn read_item(ctx: &Ctx, id: &str) -> Option<ItemRow> {
    let parse = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT t.kind, t.severity, t.title, t.description, t.subject, t.actions, t.state,
                        t.created_at, t.resolved_by, a.project_id, a.kind, a.provider, a.namespace,
                        COALESCE(r.started_from, a.started_from)
                 FROM attention t LEFT JOIN activities a ON a.id = t.activity_id
                 LEFT JOIN activities r ON r.id = a.root_id WHERE t.id = ?1",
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
                    })
                },
            )
            .optional()
        })
        .ok()
        .flatten()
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
}

async fn call_channel<T: Serialize>(
    ctx: &Ctx,
    found: &Found,
    function_id: &str,
    payload: &T,
) -> Result<Value, Error> {
    let request = CallRequest {
        function_id: function_id.to_owned(),
        payload: serde_json::to_value(payload).unwrap_or_default(),
        action: None,
        timeout_ms: Some(15_000),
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
    if row.state == "open" {
        deliver(ctx, item_id, &row).await;
    } else {
        withdraw(ctx, item_id, &row).await;
    }
}

async fn deliver(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) {
    let settings = config::current(&ctx.policy).channels;
    let wanted: Vec<(String, ChannelSettings)> = settings
        .into_iter()
        .filter(|(_, s)| s.enabled && s.kinds.contains(&row.kind))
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
    for (channel, setting) in wanted {
        if already.contains(&channel) {
            continue;
        }
        // The thread that opened the work carries its own questions.
        if row.started_from.as_deref() == Some(channel.as_str()) {
            continue;
        }
        let sender: Option<String> = ctx
            .store
            .with_conn(|c| {
                c.query_row(
                    "SELECT sender_id FROM channel_bindings WHERE channel = ?1",
                    [&channel],
                    |r| r.get(0),
                )
                .optional()
            })
            .ok()
            .flatten();
        let (Some(sender), Some(found)) = (
            sender,
            channels.iter().find(|f| f.manifest.channel == channel),
        ) else {
            continue;
        };
        if source.is_none() {
            source = Some(source_of(ctx, row).await);
        }
        let Some(source) = &source else { continue };
        let item_ref = pairing::new_item_ref();
        let written = ctx.store.with_conn(|c| {
            c.execute(
                "INSERT INTO channel_deliveries (item_id, channel, item_ref, state, at) VALUES (?1, ?2, ?3, 'pending', ?4)
                 ON CONFLICT (item_id, channel) DO UPDATE SET item_ref = ?3, state = 'pending', at = ?4, error = NULL",
                params![item_id, channel, item_ref, now_ms()],
            )
            .map(|_| ())
        });
        if written.is_err() {
            continue;
        }
        let request = DeliverRequest {
            item: item::build(&item_ref, source, setting.level == "answer"),
            to: DeliverTo { sender_id: sender },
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
            }) => mark(ctx, item_id, &channel, "sent", None),
            Ok(DeliverResponse {
                reason: Some(reason),
                ..
            }) if reason == "already_in_thread" => {
                let _ = ctx.store.with_conn(|c| {
                    c.execute(
                        "DELETE FROM channel_deliveries WHERE item_id = ?1 AND channel = ?2",
                        params![item_id, channel],
                    )
                    .map(|_| ())
                });
            }
            Ok(DeliverResponse { reason, .. }) => mark(
                ctx,
                item_id,
                &channel,
                "failed",
                Some(reason.as_deref().unwrap_or("not_delivered")),
            ),
            Err(error) => mark(ctx, item_id, &channel, "failed", Some(&error.to_string())),
        }
    }
}

async fn source_of(ctx: &Arc<Ctx>, row: &ItemRow) -> item::Source {
    let project = match &row.project_id {
        Some(id) => crate::federation::known_projects(ctx)
            .await
            .into_iter()
            .find(|(known, _)| known == id)
            .map(|(_, name)| name),
        None => None,
    };
    item::Source {
        machine: crate::federation::machine_name(&ctx.store),
        project,
        kind: row.kind.clone(),
        severity: row.severity.clone(),
        who: kind_label(ctx, row),
        function_id: row
            .subject
            .as_ref()
            .filter(|s| s["type"] == "function_id")
            .and_then(|s| s["value"].as_str().map(str::to_owned)),
        question_text: if row.description.is_empty() {
            row.title.clone()
        } else {
            row.description.clone()
        },
        actions: row.actions.clone(),
        created_at: row.created_at,
    }
}

/// How the item closed, in the words a channel knows. What closed on its own
/// (nobody signed it) is `closed`.
pub fn outcome(row_kind: &str, state: &str, resolved_by: Option<&Value>) -> &'static str {
    if resolved_by.is_none() {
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

/// Where it was resolved: `console`, `iii_cloud` or the channel's id.
pub fn resolved_where(resolved_by: Option<&Value>) -> String {
    match resolved_by.and_then(|r| r["origin"].as_str()) {
        Some("cloud") => "iii_cloud".into(),
        Some("channel") => resolved_by
            .and_then(|r| r["actor"]["id"].as_str())
            .unwrap_or("channel")
            .to_owned(),
        _ => "console".into(),
    }
}

async fn withdraw(ctx: &Arc<Ctx>, item_id: &str, row: &ItemRow) {
    let sent = deliveries(ctx, item_id, "sent");
    if sent.is_empty() {
        return;
    }
    let channels = discover(&ctx.iii).await;
    let request = |item_ref: &str| WithdrawRequest {
        item_ref: item_ref.to_owned(),
        outcome: outcome(&row.kind, &row.state, row.resolved_by.as_ref()).into(),
        resolved_in: resolved_where(row.resolved_by.as_ref()),
        answer: None,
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
            &request(&delivery.item_ref),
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
        "The channels that carry what needs the person: found, on or off, paired, and the last delivery. People only.",
        |ctx, _: ChannelsListRequest| async move { list(&ctx).await },
    );
    register_async(
        iii,
        ctx,
        "channels::set",
        "Turns a channel on or off and chooses its level and the kinds it receives. People only.",
        |ctx, req: ChannelsSetRequest| async move { set(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::pair_start",
        "Starts pairing a channel: a code the person sends from their own account. People only.",
        |ctx, req: ChannelRequest| async move { pair_start(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::unpair",
        "Forgets who the person is in a channel. People only.",
        |ctx, req: ChannelRequest| async move { unpair(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::pair",
        "A channel's worker tells that a message carried the pairing code. Only that worker.",
        |ctx, req: PairRequest| async move { pair(&ctx, req).await },
    );
    register_async(
        iii,
        ctx,
        "channels::reply",
        "A channel's worker brings the answer of the person it paired. Only that worker.",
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
        assert_eq!(resolved_where(None), "console");
    }
}
