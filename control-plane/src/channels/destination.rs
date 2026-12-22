//! Where each channel sends what needs the person (`channel_bindings`). The
//! first `/start` or message connects a channel that sends nowhere; from then
//! on only the person changes it, in the Console (D-81). Anybody else who asks
//! becomes a request they accept or refuse, and until then nothing changes. A
//! channel they disconnected takes nobody until they press Connect.
//! A worker says where it could send with `channels::pair`, and is told where
//! it does send with `<c>::attention::connect`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use iii_activity::channel::{
    ConnectRequest, ConnectResponse, DestinationRequest, DestinationResponse, PairRequest,
    PairResponse, PairSender, PairedBy, unknown_destination,
};
use iii_activity::{AttentionSeverity, AttentionSubject, Authority, now_ms};
use iii_sdk::Error;
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    ChannelRequest, ChannelSendsTo, ConnectedResponse, Found, UnpairResponse, call_channel, find,
    the_channel,
};
use crate::ctx::Ctx;
use crate::functions::{db, remote};

/// The channels the person disconnected, and whether each one's worker knows it.
const DISCONNECTED: &str = "channels_disconnected";
/// The channels whose worker does not know yet where the person made it send.
const UNTOLD: &str = "channels_untold";
/// Where each worker's configuration last said its channel sends.
const CONFIGURED: &str = "channels_configured";
/// Who asked to receive instead of whoever does.
const REQUESTS: &str = "channel_requests";
/// The most requests of one channel that wait for the person, each an item of
/// theirs: anybody who opens a bot sends it `/start`. Refusing one makes room.
const MOST_WAITING: usize = 10;
/// The most kept of one channel, the refused ones included.
const MOST_REQUESTS: usize = 100;

const ONLY_YOU: &str = "Only you change where a channel sends, in the Console on this machine; \
neither an agent, nor a channel, nor iii cloud can.";

/// [`DISCONNECTED`].
type Off = BTreeMap<String, bool>;

/// What is kept under `key`; the default when nothing is. What cannot be read
/// is an error, never the default: taken for nothing kept, it would connect a
/// channel the person disconnected, and the next write would lose it.
fn read_kept<T: Default + DeserializeOwned>(c: &Connection, key: &str) -> rusqlite::Result<T> {
    let kept: Option<String> = c
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(kept) = kept else {
        return Ok(T::default());
    };
    serde_json::from_str(&kept).map_err(|error| {
        tracing::error!(key, %error, "what is kept of the channels cannot be read");
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, error.into())
    })
}

fn write_kept<T: Default + DeserializeOwned + Serialize, R>(
    c: &Connection,
    key: &str,
    change: impl FnOnce(&mut T) -> R,
) -> rusqlite::Result<R> {
    let mut value: T = read_kept(c, key)?;
    let out = change(&mut value);
    let text = serde_json::to_string(&value)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    c.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, &text],
    )?;
    Ok(out)
}

fn kept<T: Default + DeserializeOwned>(ctx: &Ctx, key: &str) -> Result<T, Error> {
    ctx.store.with_conn(|c| read_kept(c, key)).map_err(db)
}

fn change_kept<T: Default + DeserializeOwned + Serialize, R>(
    ctx: &Ctx,
    key: &str,
    change: impl FnOnce(&mut T) -> R,
) -> Result<R, Error> {
    ctx.store
        .with_tx(|c| write_kept(c, key, change))
        .map_err(db)
}

// --- where it sends ---------------------------------------------------------------

pub(super) struct Destination {
    pub sender_id: String,
    label: Option<String>,
    since: i64,
}

impl Destination {
    fn shown(self) -> ChannelSendsTo {
        ChannelSendsTo {
            label: self.label,
            since: self.since,
        }
    }
}

pub(super) fn read(c: &Connection, channel: &str) -> rusqlite::Result<Option<Destination>> {
    c.query_row(
        "SELECT sender_id, label, paired_at FROM channel_bindings WHERE channel = ?1",
        [channel],
        |r| {
            Ok(Destination {
                sender_id: r.get(0)?,
                label: r.get(1)?,
                since: r.get(2)?,
            })
        },
    )
    .optional()
}

pub(super) fn of(ctx: &Ctx, channel: &str) -> Result<Option<Destination>, Error> {
    ctx.store.with_conn(|c| read(c, channel)).map_err(db)
}

/// `channels::destination`: its worker asks before it takes a decision somebody
/// gives in a conversation.
pub(super) async fn answer(
    ctx: &Ctx,
    request: DestinationRequest,
) -> Result<DestinationResponse, Error> {
    the_channel(ctx, &request.channel).await?;
    Ok(DestinationResponse {
        sends_to: of(ctx, &request.channel)?.map(|to| to.sender_id),
        disconnected: awaits_connect(ctx, &request.channel)?,
    })
}

/// The person disconnected the channel: it takes nobody until they connect it.
pub(super) fn awaits_connect(ctx: &Ctx, channel: &str) -> Result<bool, Error> {
    Ok(kept::<Off>(ctx, DISCONNECTED)?.contains_key(channel))
}

/// What was sent to where the channel no longer sends is not answered there any
/// more, from this moment: it is taken back, and what is still open goes to
/// where the channel sends now, with what the old conversations asked themselves.
fn moved(c: &Connection, channel: &str) -> rusqlite::Result<Vec<String>> {
    c.execute(
        "UPDATE channel_deliveries SET state = 'moved' WHERE channel = ?1 AND state IN ('pending', 'sent', 'failed')",
        [channel],
    )?;
    let mut statement = c.prepare(
        "SELECT item_id FROM channel_deliveries WHERE channel = ?1 AND state IN ('moved', 'returned')
         UNION SELECT t.id FROM attention t JOIN activities a ON a.id = t.activity_id
           LEFT JOIN activities r ON r.id = a.root_id
         WHERE t.state = 'open' AND COALESCE(r.started_from, a.started_from) = ?1",
    )?;
    statement.query_map([channel], |r| r.get(0))?.collect()
}

fn look_again(ctx: &Ctx, items: Vec<String>) {
    for item in items {
        ctx.channels.item_changed(&item);
    }
}

/// How [`bind`] found the channel.
#[derive(Debug, PartialEq)]
enum Bound {
    /// It sent nowhere, or somewhere else, and sends here now.
    New,
    Same,
    /// It sends somewhere else, and nothing changed.
    Elsewhere(String),
    /// The person disconnected it, and nothing changed.
    Off,
}

/// The one place that writes where a channel sends, and the items to look at
/// again. `by_person` replaces who receives and connects a disconnected channel;
/// nothing else does, and the mark is read in the transaction that writes: a
/// Disconnect comes before all of this or after it.
fn write(
    c: &Connection,
    channel: &str,
    to: &PairSender,
    by_person: bool,
) -> rusqlite::Result<(Bound, Vec<String>)> {
    if by_person {
        write_kept(c, DISCONNECTED, |off: &mut Off| off.remove(channel))?;
    } else if read_kept::<Off>(c, DISCONNECTED)?.contains_key(channel) {
        return Ok((Bound::Off, Vec::new()));
    }
    let before = read(c, channel)?.map(|before| before.sender_id);
    let same = before.as_deref() == Some(&to.id);
    if let Some(before) = before.filter(|_| !same && !by_person) {
        return Ok((Bound::Elsewhere(before), Vec::new()));
    }
    c.execute(
        "INSERT INTO channel_bindings (channel, sender_id, label, paired_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (channel) DO UPDATE SET label = COALESCE(?3, CASE WHEN sender_id = ?2 THEN label END),
            sender_id = ?2, paired_at = CASE WHEN sender_id = ?2 THEN paired_at ELSE ?4 END",
        params![channel, to.id, to.label, now_ms()],
    )?;
    if same {
        return Ok((Bound::Same, Vec::new()));
    }
    Ok((Bound::New, moved(c, channel)?))
}

fn bind(ctx: &Ctx, channel: &str, to: &PairSender, by_person: bool) -> Result<Bound, Error> {
    let written = ctx.store.with_tx(|c| write(c, channel, to, by_person));
    let (bound, items) = written.map_err(db)?;
    look_again(ctx, items);
    Ok(bound)
}

/// The channel's worker says where it could send. It says it again at each
/// start, and that is still since when it sends there. Nothing it says undoes
/// the person's Disconnect, nor asks them anything about it.
pub(super) async fn pair(ctx: &Ctx, request: PairRequest) -> Result<PairResponse, Error> {
    let found = the_channel(ctx, &request.channel).await?;
    let channel = &request.channel;
    let to = PairSender {
        id: request.sender.id.trim().to_owned(),
        label: request.sender.label.as_deref().and_then(name),
    };
    // An older worker does not say what makes it.
    let by = request.by.unwrap_or(match found.manifest.pairing.as_str() {
        "config" => PairedBy::Config,
        _ => PairedBy::Request,
    });
    let no = |sends_to: Option<String>, pending| PairResponse {
        paired: false,
        machine_name: None,
        sends_to,
        pending,
    };
    if to.id.is_empty() {
        return Ok(no(of(ctx, channel)?.map(|to| to.sender_id), false));
    }
    let bound = bind(ctx, channel, &to, false)?;
    if matches!(bound, Bound::Off) {
        return Ok(no(None, false));
    }
    // Its configuration asks once, when it changes: not each time it starts.
    let configured = by == PairedBy::Config
        && change_kept(ctx, CONFIGURED, |said: &mut BTreeMap<String, String>| {
            said.insert(channel.clone(), to.id.clone()).as_ref() != Some(&to.id)
        })?;
    if configured {
        // What it said before is no longer so.
        forget_requests(ctx, |r| r.channel == *channel && r.by == PairedBy::Config).await?;
    }
    if let Bound::Elsewhere(sends_to) = bound {
        let asks = configured || by == PairedBy::Request;
        if asks {
            ask(ctx, &found.manifest.label, channel, to, by).await?;
        }
        return Ok(no(Some(sends_to), asks));
    }
    has_not_to_ask(ctx, channel, &to.id).await?;
    let new = matches!(bound, Bound::New);
    // Who the person set in the worker's configuration is no news to them.
    if new && by != PairedBy::Config {
        tell_who_receives(ctx, &found.manifest.label, &request).await;
    }
    Ok(PairResponse {
        paired: true,
        machine_name: Some(crate::federation::machine_name(&ctx.store)),
        sends_to: (!new).then_some(to.id),
        pending: false,
    })
}

/// The channel sends to `sender_id`.
async fn has_not_to_ask(ctx: &Ctx, channel: &str, sender_id: &str) -> Result<(), Error> {
    forget_requests(ctx, |r| r.channel == channel && r.sender_id == sender_id).await
}

// --- the person's functions ---------------------------------------------------------

async fn person_here(ctx: &Ctx) -> Result<(), Error> {
    crate::authority::person_here(ctx, ONLY_YOU).await
}

fn not_connected(channel: &str) -> Error {
    remote(
        "not_found",
        format!("No channel {channel} is connected. Start its worker and try again."),
    )
}

/// Disconnect: nothing is sent there any more, and the worker forgets it now or,
/// when it is not connected, as soon as it is back ([`tell`]).
pub(super) async fn unpair(ctx: &Ctx, request: ChannelRequest) -> Result<UnpairResponse, Error> {
    person_here(ctx).await?;
    disconnect(ctx, &request.channel).await?;
    tell(ctx).await;
    Ok(UnpairResponse { unpaired: true })
}

/// The channel sends nowhere, and takes nobody until the person's Connect.
async fn disconnect(ctx: &Ctx, channel: &str) -> Result<(), Error> {
    let items = ctx
        .store
        .with_tx(|c| {
            c.execute("DELETE FROM channel_bindings WHERE channel = ?1", [channel])?;
            write_kept(c, DISCONNECTED, |off: &mut Off| {
                off.insert(channel.to_owned(), false);
            })?;
            moved(c, channel)
        })
        .map_err(db)?;
    look_again(ctx, items);
    forget_who_receives(ctx, channel).await;
    Ok(())
}

/// Connect: a channel whose worker's configuration says where it sends says it
/// now; any other waits for the message that connects it, as a new one does.
/// One that sends somewhere keeps sending there. One that was disconnected
/// stays so when its worker does not take this.
pub(super) async fn connect(
    ctx: &Ctx,
    request: ChannelRequest,
) -> Result<ConnectedResponse, Error> {
    person_here(ctx).await?;
    let channel = &request.channel;
    let Some(found) = find(ctx, channel).await else {
        return Err(not_connected(channel));
    };
    let _guard = ONE_AT_A_TIME.lock().await;
    let before = of(ctx, channel)?.map(|to| to.sender_id);
    let connects = before.is_none();
    let was_off = change_kept(ctx, DISCONNECTED, |off: &mut Off| off.remove(channel))?.is_some();
    let request = ConnectRequest {
        connected: true,
        sends_to: before,
        ..ConnectRequest::default()
    };
    if let Err(error) = say(ctx, &found, request).await {
        if !was_off {
            return Err(error);
        }
        tracing::warn!(%channel, %error, "a channel's worker did not take the Connect");
        disconnect(ctx, channel).await?;
        return Err(remote(
            "not_connected",
            format!(
                "{}'s worker did not answer, so it stays disconnected. Try again in a minute.",
                found.manifest.label
            ),
        ));
    }
    let now = of(ctx, channel)?;
    if let Some(to) = now
        .as_ref()
        .filter(|_| connects && found.manifest.pairing == "config")
    {
        // Its configuration said this: that is no news when it starts again.
        change_kept(ctx, CONFIGURED, |said: &mut BTreeMap<String, String>| {
            said.insert(channel.clone(), to.sender_id.clone());
        })?;
    }
    Ok(ConnectedResponse {
        sends_to: now.map(Destination::shown),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangeRequestId {
    /// The `id` of one of the channel's `change_requests`.
    pub request_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RefusedResponse {
    pub refused: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangeRequest {
    pub channel: String,
    /// Where it sends from now on, as the person writes it: a Slack channel's
    /// or member's id, a Telegram chat's, a phone number, an address.
    pub to: String,
}

fn requested(ctx: &Ctx, id: &str) -> Result<Asked, Error> {
    kept::<Vec<Asked>>(ctx, REQUESTS)?
        .into_iter()
        .find(|request| request.id == id)
        .ok_or_else(|| {
            remote(
                "not_found",
                "This request is gone. See who receives now in Channels.",
            )
        })
}

/// The person accepts: whoever received stops, receiving and deciding, now.
pub(super) async fn accept(
    ctx: &Ctx,
    request: ChangeRequestId,
) -> Result<ConnectedResponse, Error> {
    person_here(ctx).await?;
    let asked = requested(ctx, &request.request_id)?;
    let to = PairSender {
        id: asked.sender_id,
        label: asked.label,
    };
    bind(ctx, &asked.channel, &to, true)?;
    // Closed before what is no longer so, so that it says the person did it.
    close(ctx, &asked.id, "resolved").await;
    sends_now(ctx, &asked.channel, &to.id).await?;
    change_kept(ctx, UNTOLD, |untold: &mut BTreeSet<String>| {
        untold.insert(asked.channel.clone());
    })?;
    tell(ctx).await;
    Ok(ConnectedResponse {
        sends_to: of(ctx, &asked.channel)?.map(Destination::shown),
    })
}

/// The person refuses: nothing changes, and asking again tells them nothing.
pub(super) async fn refuse(ctx: &Ctx, request: ChangeRequestId) -> Result<RefusedResponse, Error> {
    person_here(ctx).await?;
    let asked = requested(ctx, &request.request_id)?;
    change_kept(ctx, REQUESTS, |all: &mut Vec<Asked>| {
        for request in all.iter_mut().filter(|r| r.id == asked.id) {
            request.refused = true;
        }
    })?;
    close(ctx, &asked.id, "dismissed").await;
    Ok(RefusedResponse { refused: true })
}

/// The person says where the channel sends. Its worker, which knows the
/// platform, says which place that is.
pub(super) async fn change(ctx: &Ctx, request: ChangeRequest) -> Result<ConnectedResponse, Error> {
    person_here(ctx).await?;
    let channel = &request.channel;
    let Some(found) = find(ctx, channel).await else {
        return Err(not_connected(channel));
    };
    let _guard = ONE_AT_A_TIME.lock().await;
    let to = request.to.trim();
    let place = match to.is_empty() {
        true => None,
        false => {
            let request = ConnectRequest {
                check: true,
                ..sends_to_now(ctx, to)
            };
            say(ctx, &found, request).await?.sends_to
        }
    };
    let Some(place) = place.filter(|place| !place.id.trim().is_empty()) else {
        return Err(unknown_destination(&format!(
            "{} did not say which place that is. Check what you wrote and try again.",
            found.manifest.label
        )));
    };
    bind(ctx, channel, &place, true)?;
    sends_now(ctx, channel, &place.id).await?;
    Ok(ConnectedResponse {
        sends_to: of(ctx, channel)?.map(Destination::shown),
    })
}

/// The person made it send to `sender_id`.
async fn sends_now(ctx: &Ctx, channel: &str, sender_id: &str) -> Result<(), Error> {
    // "Slack now sends what needs you to …" is no longer so.
    forget_who_receives(ctx, channel).await;
    has_not_to_ask(ctx, channel, sender_id).await
}

// --- what the worker is told ----------------------------------------------------------

fn sends_to_now(ctx: &Ctx, to: &str) -> ConnectRequest {
    ConnectRequest {
        connected: true,
        sends_to: Some(to.to_owned()),
        machine_name: Some(crate::federation::machine_name(&ctx.store)),
        check: false,
    }
}

async fn say(ctx: &Ctx, found: &Found, request: ConnectRequest) -> Result<ConnectResponse, Error> {
    let Some(function) = &found.manifest.connect else {
        return Ok(ConnectResponse::default());
    };
    let answer = call_channel(ctx, found, function, &request).await?;
    serde_json::from_value(answer).map_err(|e| remote("invalid_response", e.to_string()))
}

/// What a worker is told of its channel, one at a time: a Disconnect that
/// reached it after the Connect that followed would undo it.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Tells each worker what it does not know yet: that its channel was
/// disconnected, or where the person made it send. Called when they do it, when
/// the engine's functions change and each minute.
pub async fn tell(ctx: &Ctx) {
    let _guard = ONE_AT_A_TIME.lock().await;
    // What cannot be read now is told in a minute.
    let off: Off = kept(ctx, DISCONNECTED).unwrap_or_default();
    for (channel, _) in off.into_iter().filter(|(_, told)| !told) {
        let Some(found) = find(ctx, &channel).await else {
            continue;
        };
        if let Err(error) = say(ctx, &found, ConnectRequest::default()).await {
            tracing::warn!(%channel, %error, "a channel's worker did not take the Disconnect");
            continue;
        }
        let _ = change_kept(ctx, DISCONNECTED, |off: &mut Off| {
            // It may have been connected again meanwhile.
            if let Some(told) = off.get_mut(&channel) {
                *told = true;
            }
        });
    }
    for channel in kept::<BTreeSet<String>>(ctx, UNTOLD).unwrap_or_default() {
        let Some(found) = find(ctx, &channel).await else {
            continue;
        };
        // Taken out first: the person may change it again meanwhile.
        let mine = change_kept(ctx, UNTOLD, |untold: &mut BTreeSet<String>| {
            untold.remove(&channel)
        });
        let (true, Ok(Some(to))) = (mine.unwrap_or(false), of(ctx, &channel)) else {
            continue;
        };
        if let Err(error) = say(ctx, &found, sends_to_now(ctx, &to.sender_id)).await {
            tracing::warn!(%channel, %error, "a channel's worker did not take where it sends");
            let _ = change_kept(ctx, UNTOLD, |untold: &mut BTreeSet<String>| {
                untold.insert(channel);
            });
        }
    }
}

// --- the requests -----------------------------------------------------------------------

/// Somebody who asked to receive what needs the person.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Asked {
    id: String,
    channel: String,
    sender_id: String,
    label: Option<String>,
    at: i64,
    by: PairedBy,
    #[serde(default)]
    refused: bool,
}

/// Somebody else who asked to receive, as the Console shows them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeRequestRow {
    pub id: String,
    pub who: String,
    /// Their id in the channel: two people may have one name.
    pub sender_id: String,
    pub asked_at: i64,
    /// `request` (somebody sent `/start`) or `config` (the worker's
    /// configuration changed).
    pub by: PairedBy,
    /// `waiting` or `refused`; a refused one may still be accepted.
    pub state: &'static str,
}

/// The requests of a channel: those that wait first, the newest first.
pub(super) fn requests_of(ctx: &Ctx, channel: &str) -> Result<Vec<ChangeRequestRow>, Error> {
    let mut requests: Vec<Asked> = kept(ctx, REQUESTS)?;
    requests.retain(|request| request.channel == channel);
    requests.sort_by_key(|request| (request.refused, std::cmp::Reverse(request.at)));
    Ok(requests
        .into_iter()
        .map(|request| ChangeRequestRow {
            who: request.label.unwrap_or_else(|| request.sender_id.clone()),
            id: request.id,
            sender_id: request.sender_id,
            asked_at: request.at,
            by: request.by,
            state: if request.refused {
                "refused"
            } else {
                "waiting"
            },
        })
        .collect())
}

/// A name somebody chose for themselves, on one line of the person's screen.
fn name(label: &str) -> Option<String> {
    let line: String = crate::messages::first_line(label)
        .chars()
        .take(80)
        .collect();
    Some(line).filter(|line| !line.is_empty())
}

/// Keeps who asks and tells the person, once for each: neither asking again nor
/// asking after a refusal makes another item.
async fn ask(
    ctx: &Ctx,
    label: &str,
    channel: &str,
    to: PairSender,
    by: PairedBy,
) -> Result<(), Error> {
    let asked = Asked {
        id: super::refs::new_item_ref(),
        channel: channel.to_owned(),
        sender_id: to.id,
        label: to.label,
        at: now_ms(),
        by,
        refused: false,
    };
    let new = change_kept(ctx, REQUESTS, |all: &mut Vec<Asked>| {
        let mine = || all.iter().filter(|r| r.channel == asked.channel);
        if mine().any(|r| r.sender_id == asked.sender_id) {
            return false;
        }
        if mine().filter(|r| !r.refused).count() >= MOST_WAITING {
            return false;
        }
        if mine().count() >= MOST_REQUESTS {
            let refused = all.iter().position(|r| r.channel == channel && r.refused);
            let Some(oldest) = refused else { return false };
            all.remove(oldest);
        }
        all.push(asked.clone());
        true
    })?;
    if !new {
        return Ok(());
    }
    let who = asked.label.as_deref().unwrap_or(&asked.sender_id);
    let mut item = crate::attention::item(
        format!("{REQUEST_PREFIX}{}", asked.id),
        None,
        "action_required",
        AttentionSeverity::Warning,
        match by {
            PairedBy::Config => {
                format!("{label} was set to {who}. What needs you goes there only if you accept.")
            }
            _ => format!("{who} wants to receive what needs you on {label}."),
        },
        "Until you accept, nothing changes: it keeps going where it goes now.".into(),
        vec![
            crate::attention::action("accept", "Accept", None),
            crate::attention::action("refuse", "Refuse", None),
        ],
    );
    item.subject = Some(about(label));
    crate::attention::raise(ctx, item).await.map_err(db)
}

/// These requests ask for nothing any more.
async fn forget_requests(ctx: &Ctx, gone: impl Fn(&Asked) -> bool) -> Result<(), Error> {
    if !kept::<Vec<Asked>>(ctx, REQUESTS)?.iter().any(&gone) {
        return Ok(());
    }
    let out = change_kept(ctx, REQUESTS, |all: &mut Vec<Asked>| {
        let (out, stay) = std::mem::take(all).into_iter().partition(&gone);
        *all = stay;
        out
    });
    let out: Vec<Asked> = out?;
    for request in out {
        let id = format!("{REQUEST_PREFIX}{}", request.id);
        let itself = crate::attention::itself();
        crate::attention::close_and_tell(ctx, &id, &itself, "resolved").await;
    }
    Ok(())
}

async fn close(ctx: &Ctx, request_id: &str, state: &str) {
    let id = format!("{REQUEST_PREFIX}{request_id}");
    let by = crate::authority::current();
    crate::attention::close_and_tell(ctx, &id, &by, state).await;
}

// --- what Needs you says ------------------------------------------------------------------

/// The items that say who asks to receive: `<prefix><request id>`.
const REQUEST_PREFIX: &str = "control-plane:channel-request:";
/// The items that say who a channel now sends to: `<prefix><channel>:<at>`.
const RECEIVES_PREFIX: &str = "control-plane:destination:";

fn about(label: &str) -> AttentionSubject {
    AttentionSubject {
        kind: "channel".into(),
        value: label.into(),
        words: None,
        words_cut: false,
    }
}

/// Tells the person, in Needs you, who receives what needs them from now on:
/// anybody who writes to a bot or a number may have become it.
async fn tell_who_receives(ctx: &Ctx, label: &str, request: &PairRequest) {
    let sender = &request.sender;
    let now = sender.label.as_deref().and_then(name);
    let now = now.as_deref().unwrap_or(&sender.id);
    let said = request.text.as_deref().map(crate::messages::first_line);
    let description = match said.filter(|said| !said.is_empty()) {
        Some(said) => format!("The message that connected it: “{said}”"),
        None => String::new(),
    };
    forget_who_receives(ctx, &request.channel).await;
    let mut item = crate::attention::item(
        format!("{RECEIVES_PREFIX}{}:{}", request.channel, now_ms()),
        None,
        "action_required",
        AttentionSeverity::Warning,
        format!("{label} now sends what needs you to {now}."),
        description,
        vec![
            crate::attention::action("dismiss", "Got it", None),
            crate::attention::action("disconnect", "Disconnect", None),
        ],
    );
    item.subject = Some(about(label));
    if let Err(error) = crate::attention::raise(ctx, item).await {
        tracing::warn!(channel = %request.channel, %error, "the person was not told who receives");
    }
}

/// What an earlier item said is no longer so.
async fn forget_who_receives(ctx: &Ctx, channel: &str) {
    let prefix = format!("{RECEIVES_PREFIX}{channel}:");
    crate::attention::resolve_prefix(ctx, &prefix, &crate::attention::itself()).await;
}

/// Whether an item is one of these, which only the person at this machine answers.
pub fn is_ours(item_id: &str) -> bool {
    item_id.starts_with(REQUEST_PREFIX) || item_id.starts_with(RECEIVES_PREFIX)
}

/// The person's answer to such an item: what the functions of the same name do.
pub async fn respond(
    ctx: &Arc<Ctx>,
    item_id: &str,
    action: &str,
    by: &Authority,
) -> Result<Value, Error> {
    person_here(ctx).await?;
    let request = |id: &str| ChangeRequestId {
        request_id: id.to_owned(),
    };
    match (
        action,
        item_id.strip_prefix(REQUEST_PREFIX),
        item_id.strip_prefix(RECEIVES_PREFIX),
    ) {
        ("accept", Some(id), _) => accept(ctx, request(id)).await.map(|_| ())?,
        ("refuse", Some(id), _) => refuse(ctx, request(id)).await.map(|_| ())?,
        ("dismiss", _, Some(_)) => {
            crate::attention::close_and_tell(ctx, item_id, by, "dismissed").await;
        }
        ("disconnect", _, Some(receives)) => {
            // Closed first, so that it says the person did it.
            crate::attention::close_and_tell(ctx, item_id, by, "resolved").await;
            let channel = receives.rsplit_once(':').map_or(receives, |(c, _)| c);
            let channel = channel.to_owned();
            unpair(ctx, ChannelRequest { channel }).await.map(|_| ())?;
        }
        _ => {
            return Err(remote("invalid_request", "This item has no such action."));
        }
    }
    Ok(json!({ "status": "completed" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// Whoever writes where a channel sends reads the mark there and then: what
    /// a caller read before may be from before the Disconnect.
    #[test]
    fn only_the_person_binds_a_disconnected_channel() {
        let store = Store::open_in_memory().unwrap();
        let binds = |who: &str, by_person| {
            let to = PairSender {
                id: who.into(),
                label: None,
            };
            let written = store.with_tx(|c| write(c, "slack", &to, by_person));
            written.unwrap().0
        };
        let mark = |off: bool| {
            let change = |all: &mut Off| match off {
                true => all.insert("slack".into(), false),
                false => all.remove("slack"),
            };
            store.with_tx(|c| write_kept(c, DISCONNECTED, change))
        };
        mark(true).unwrap();
        assert_eq!(binds("eve", false), Bound::Off);
        assert!(store.with_conn(|c| read(c, "slack")).unwrap().is_none());
        mark(false).unwrap();
        assert_eq!(binds("ada", false), Bound::New);
        assert_eq!(binds("eve", false), Bound::Elsewhere("ada".into()));
        mark(true).unwrap();
        assert_eq!(binds("ada", false), Bound::Off, "not even who received");
        assert_eq!(binds("bob", true), Bound::New);
        assert_eq!(binds("bob", false), Bound::Same);
    }
}
