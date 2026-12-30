//! Where each channel sends what needs the person (`channel_bindings`). The
//! first `/start` or message connects a channel that sends nowhere; from then
//! on only the person changes it, in the Console (D-81). Anybody else who asks
//! becomes a request they accept or refuse, and until then nothing changes. A
//! channel they disconnected takes nobody until they press Connect: who waited
//! for an answer waits no more, and not even they accept anybody before that.
//! A worker says where it could send with `channels::pair`, and is told where
//! it does send with `<c>::attention::connect`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use iii_activity::channel::{
    ConnectRequest, ConnectResponse, DestinationRequest, DestinationResponse, PairRequest,
    PairResponse, PairSender, PairedBy, unknown_destination,
};
use iii_activity::{AttentionRecord, AttentionSeverity, AttentionSubject, Authority, now_ms};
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
use crate::types::AttentionEvent;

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

/// `resolved_by.reason` of a request the person's Disconnect closed: nobody
/// answered it.
const CLOSED_BY_DISCONNECT: &str = "channel_disconnected";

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
    ctx.channels.told.look();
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
/// again. `by_person` replaces who receives; nothing else does. A channel they
/// disconnected takes nobody, not even from them: only [`connect`] takes the
/// mark off. It is read in the transaction that writes: a Disconnect comes
/// before all of this or after it.
fn write(
    c: &Connection,
    channel: &str,
    to: &PairSender,
    by_person: bool,
) -> rusqlite::Result<(Bound, Vec<String>)> {
    if read_kept::<Off>(c, DISCONNECTED)?.contains_key(channel) {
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
    disconnect(ctx, &request.channel, Some(&crate::authority::current())).await?;
    tell(ctx).await;
    Ok(UnpairResponse { unpaired: true })
}

async fn disconnect(ctx: &Ctx, channel: &str, by: Option<&Authority>) -> Result<(), Error> {
    let done = ctx.store.with_tx(|c| cut(c, channel, by));
    let (items, closed) = done.map_err(db)?;
    look_again(ctx, items);
    crate::attention::tell(ctx, closed).await;
    forget_who_receives(ctx, channel).await;
    Ok(())
}

/// The channel sends nowhere, and takes nobody until the person's Connect. Who
/// waited for their answer waits no more, from the same moment, and nothing
/// says that they refused them; those they did refuse stay refused. Their own
/// Disconnect, `by` them, goes in the audit with what it closed.
fn cut(
    c: &Connection,
    channel: &str,
    by: Option<&Authority>,
) -> rusqlite::Result<(Vec<String>, Vec<AttentionEvent>)> {
    c.execute("DELETE FROM channel_bindings WHERE channel = ?1", [channel])?;
    let already = write_kept(c, DISCONNECTED, |off: &mut Off| {
        off.insert(channel.to_owned(), false).is_some()
    })?;
    let gone: Vec<Asked> = write_kept(c, REQUESTS, |all: &mut Vec<Asked>| {
        let waits = |r: &Asked| r.channel == channel && !r.refused;
        let (gone, stay) = std::mem::take(all).into_iter().partition(waits);
        *all = stay;
        gone
    })?;
    let why = json!({ "type": "system", "reason": CLOSED_BY_DISCONNECT });
    let mut closed = Vec::new();
    for request in &gone {
        let id = format!("{REQUEST_PREFIX}{}", request.id);
        closed.extend(crate::attention::close_in(c, &id, &why, "resolved")?);
    }
    if let Some(by) = by.filter(|_| !already) {
        let gone = gone
            .iter()
            .map(|r| json!({ "who": r.who(), "sender_id": r.sender_id }));
        let gone: Vec<Value> = gone.collect();
        let target = json!({ "type": "channel", "id": channel, "closed": gone });
        crate::commands::record_done(c, by, "channel.disconnect", &target, None)?;
    }
    Ok((moved(c, channel)?, closed))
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
        disconnect(ctx, channel, None).await?;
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

/// Why there is no such request any more.
fn gone(ctx: &Ctx, id: &str) -> Error {
    let why = closed_by_disconnect(ctx, &format!("{REQUEST_PREFIX}{id}"));
    remote(
        "not_found",
        why.unwrap_or_else(|| "This request is gone. See who receives now in Channels.".into()),
    )
}

/// What whoever answers an item hears when it is a request that a Disconnect
/// closed first.
pub fn closed_by_disconnect(ctx: &Ctx, item_id: &str) -> Option<String> {
    let label: Option<String> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT json_extract(subject, '$.value') FROM attention
                 WHERE id = ?1 AND state != 'open' AND json_extract(resolved_by, '$.reason') = ?2",
                [item_id, CLOSED_BY_DISCONNECT],
                |r| r.get(0),
            )
            .optional()
        })
        .ok()?;
    label.map(|label| {
        format!(
            "You disconnected {label}, and that closed this request. \
After Connect, whoever wants to receive asks again."
        )
    })
}

/// The person disconnected the channel, so it takes nobody.
async fn only_connect(ctx: &Ctx, channel: &str) -> Error {
    let label = find(ctx, channel).await.map(|f| f.manifest.label);
    remote(
        "disconnected",
        format!(
            "You disconnected {}, so nobody can receive there. Press Connect first.",
            label.as_deref().unwrap_or(channel)
        ),
    )
}

/// What the person's Accept did: who receives now, the items to look at again
/// and the one that closed.
struct Accepted {
    asked: Asked,
    items: Vec<String>,
    closed: Option<AttentionEvent>,
}

/// Why it did nothing.
#[derive(Debug, PartialEq)]
enum NotAccepted {
    /// The person disconnected its channel, this one.
    Off(String),
    /// Answered already, or closed by a Disconnect.
    Gone,
}

/// The person's yes. The request is read in the transaction that writes: a
/// Disconnect comes before all of this, and it is gone, or after it, and the
/// channel sends nowhere.
fn take(
    c: &Connection,
    id: &str,
    by: &Authority,
) -> rusqlite::Result<Result<Accepted, NotAccepted>> {
    let all: Vec<Asked> = read_kept(c, REQUESTS)?;
    let Some(asked) = all.into_iter().find(|r| r.id == id) else {
        return Ok(Err(NotAccepted::Gone));
    };
    let to = PairSender {
        id: asked.sender_id.clone(),
        label: asked.label.clone(),
    };
    let (bound, items) = write(c, &asked.channel, &to, true)?;
    if bound == Bound::Off {
        return Ok(Err(NotAccepted::Off(asked.channel)));
    }
    write_kept(c, REQUESTS, |all: &mut Vec<Asked>| {
        all.retain(|r| r.id != id);
    })?;
    let closed = crate::attention::close_in(c, &format!("{REQUEST_PREFIX}{id}"), by, "resolved")?;
    Ok(Ok(Accepted {
        asked,
        items,
        closed,
    }))
}

/// The person accepts: whoever received stops, receiving and deciding, now.
pub(super) async fn accept(
    ctx: &Ctx,
    request: ChangeRequestId,
) -> Result<ConnectedResponse, Error> {
    person_here(ctx).await?;
    let (id, by) = (&request.request_id, crate::authority::current());
    let taken = ctx.store.with_tx(|c| take(c, id, &by)).map_err(db)?;
    let Accepted {
        asked,
        items,
        closed,
    } = match taken {
        Ok(accepted) => accepted,
        Err(NotAccepted::Off(channel)) => return Err(only_connect(ctx, &channel).await),
        Err(NotAccepted::Gone) => return Err(gone(ctx, id)),
    };
    look_again(ctx, items);
    crate::attention::tell(ctx, closed).await;
    sends_now(ctx, &asked.channel, &asked.sender_id).await?;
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
    let id = &request.request_id;
    let refused = change_kept(ctx, REQUESTS, |all: &mut Vec<Asked>| {
        let Some(asked) = all.iter_mut().find(|r| r.id == *id) else {
            return false;
        };
        asked.refused = true;
        true
    })?;
    if !refused {
        return Err(gone(ctx, id));
    }
    let (item, by) = (format!("{REQUEST_PREFIX}{id}"), crate::authority::current());
    crate::attention::close_and_tell(ctx, &item, &by, "dismissed").await;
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
    if awaits_connect(ctx, channel)? {
        return Err(only_connect(ctx, channel).await);
    }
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
    // They may have disconnected it while its worker looked for the place.
    if bind(ctx, channel, &place, true)? == Bound::Off {
        return Err(only_connect(ctx, channel).await);
    }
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

impl Asked {
    fn who(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.sender_id)
    }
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
            who: request.who().to_owned(),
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
    let who = asked.who();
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
    let told = ctx.store.with_tx(|c| keep(c, asked, &item)).map_err(db)?;
    crate::attention::tell(ctx, told).await;
    Ok(())
}

/// A new request, with its item. The channel may have been disconnected, or
/// begun to send to them, since they were told no: then they ask for nothing.
fn keep(
    c: &Connection,
    asked: Asked,
    item: &AttentionRecord,
) -> rusqlite::Result<Option<AttentionEvent>> {
    if read(c, &asked.channel)?.is_none_or(|to| to.sender_id == asked.sender_id) {
        return Ok(None);
    }
    let new = write_kept(c, REQUESTS, |all: &mut Vec<Asked>| {
        let mine = || all.iter().filter(|r| r.channel == asked.channel);
        if mine().any(|r| r.sender_id == asked.sender_id) {
            return false;
        }
        if mine().filter(|r| !r.refused).count() >= MOST_WAITING {
            return false;
        }
        if mine().count() >= MOST_REQUESTS {
            let mut kept = all.iter();
            let refused = kept.position(|r| r.channel == asked.channel && r.refused);
            let Some(oldest) = refused else { return false };
            all.remove(oldest);
        }
        all.push(asked);
        true
    })?;
    match new {
        true => crate::attention::raise_in(c, item),
        false => Ok(None),
    }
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
    /// a caller read before may be from before the Disconnect. Not even the
    /// person's word connects it: only Connect does.
    #[test]
    fn nobody_is_bound_to_a_disconnected_channel() {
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
        assert_eq!(binds("bob", true), Bound::Off, "nor the person's word");
        assert!(store.with_conn(|c| read(c, "slack")).unwrap().is_none());
        mark(false).unwrap();
        assert_eq!(binds("ada", false), Bound::New);
        assert_eq!(binds("eve", false), Bound::Elsewhere("ada".into()));
        mark(true).unwrap();
        assert_eq!(binds("ada", false), Bound::Off, "not even who received");
        mark(false).unwrap();
        assert_eq!(binds("bob", true), Bound::New);
        assert_eq!(binds("bob", false), Bound::Same);
    }

    /// Telegram, which sends to ada while bob asks and eve was refused.
    struct Telegram(Store);

    impl Telegram {
        fn new() -> Self {
            let telegram = Self(Store::open_in_memory().unwrap());
            telegram.binds("ada");
            assert!(telegram.asks("bob") && telegram.asks("eve"));
            telegram
                .0
                .with_tx(|c| {
                    write_kept(c, REQUESTS, |all: &mut Vec<Asked>| all[1].refused = true)?;
                    let you = Authority::local_user();
                    crate::attention::close_in(c, &item_of("eve"), &you, "dismissed")
                })
                .unwrap();
            telegram
        }

        fn binds(&self, who: &str) {
            let to = PairSender {
                id: who.into(),
                label: None,
            };
            let bound = self.0.with_tx(|c| write(c, "telegram", &to, false));
            assert_eq!(bound.unwrap().0, Bound::New);
        }

        /// The item it raised, if any: the last step of a `pair` that was told no.
        fn asks(&self, who: &str) -> bool {
            let asked = Asked {
                id: who.into(),
                channel: "telegram".into(),
                sender_id: who.into(),
                label: None,
                at: 1,
                by: PairedBy::Request,
                refused: false,
            };
            let (title, warning) = (format!("{who} asks"), AttentionSeverity::Warning);
            let mut item = crate::attention::item(
                item_of(who),
                None,
                "action_required",
                warning,
                title,
                String::new(),
                vec![],
            );
            item.subject = Some(about("Telegram"));
            let kept = self.0.with_tx(|c| keep(c, asked, &item));
            kept.unwrap().is_some()
        }

        fn disconnect(&self) -> usize {
            let you = Authority::local_user();
            let cut = self.0.with_tx(|c| cut(c, "telegram", Some(&you)));
            cut.unwrap().1.len()
        }

        fn connect(&self) {
            let on = |off: &mut Off| off.remove("telegram");
            let was = self.0.with_tx(|c| write_kept(c, DISCONNECTED, on));
            assert!(was.unwrap().is_some());
        }

        fn accept(&self, who: &str) -> Result<(), NotAccepted> {
            let you = Authority::local_user();
            let taken = self.0.with_tx(|c| take(c, who, &you)).unwrap();
            taken.map(|_| ())
        }

        fn sends_to(&self) -> Option<String> {
            let to = self.0.with_conn(|c| read(c, "telegram")).unwrap();
            to.map(|to| to.sender_id)
        }

        /// The state of the item of who asked, and why it closed.
        fn item(&self, who: &str) -> (String, Option<String>) {
            let read =
                "SELECT state, json_extract(resolved_by, '$.reason') FROM attention WHERE id = ?1";
            let row =
                |c: &Connection| c.query_row(read, [item_of(who)], |r| Ok((r.get(0)?, r.get(1)?)));
            self.0.with_conn(row).unwrap()
        }

        fn waiting(&self) -> Vec<String> {
            let all = self.0.with_conn(|c| read_kept::<Vec<Asked>>(c, REQUESTS));
            let waiting = all.unwrap().into_iter().filter(|r| !r.refused);
            waiting.map(|r| r.id).collect()
        }
    }

    fn item_of(who: &str) -> String {
        format!("{REQUEST_PREFIX}{who}")
    }

    /// A Disconnect and an Accept of the same instant: each is one transaction,
    /// so one is all before the other, and either way the channel ends off.
    #[test]
    fn whichever_comes_first_a_disconnect_and_an_accept_end_with_the_channel_off() {
        let closed = ("resolved".to_owned(), Some(CLOSED_BY_DISCONNECT.to_owned()));
        // The Disconnect first: the Accept finds nothing to accept.
        let t = Telegram::new();
        assert_eq!(t.disconnect(), 1, "bob's, and not the refused one");
        assert_eq!(t.accept("bob"), Err(NotAccepted::Gone));
        assert_eq!(t.item("bob"), closed);
        assert_eq!((t.sends_to(), t.waiting()), (None, vec![]));
        // One they had refused is still there, and is accepted only once they connect it.
        assert_eq!(t.accept("eve"), Err(NotAccepted::Off("telegram".into())));
        assert_eq!(t.item("eve"), ("dismissed".into(), None));
        assert_eq!(t.sends_to(), None);
        // Nor does an Accept that arrives after they connected it again bring bob back.
        t.connect();
        assert_eq!(t.accept("bob"), Err(NotAccepted::Gone));
        assert_eq!(t.sends_to(), None);

        // The Accept first: it sends to bob, and then nowhere.
        let t = Telegram::new();
        assert_eq!(t.accept("bob"), Ok(()));
        assert_eq!(t.sends_to().as_deref(), Some("bob"));
        assert_eq!(
            t.item("bob"),
            ("resolved".into(), None),
            "the person did it"
        );
        assert_eq!(t.disconnect(), 0);
        assert_eq!(t.item("bob"), ("resolved".into(), None));
        assert_eq!(t.sends_to(), None);
        assert_eq!(t.accept("bob"), Err(NotAccepted::Gone));
    }

    /// Somebody who was told no while a Disconnect came: it is no request.
    #[test]
    fn a_request_that_arrives_after_the_disconnect_is_nothing_to_accept() {
        let t = Telegram::new();
        t.disconnect();
        assert!(!t.asks("kim"));
        assert_eq!(t.waiting(), Vec::<String>::new());
        t.connect();
        assert!(
            !t.asks("kim"),
            "it takes the first who writes, as a new one"
        );
        t.binds("ada");
        assert!(t.asks("kim"), "whoever wants to receive asks again");
        assert_eq!(t.waiting(), ["kim"]);
        // They were accepted meanwhile: there is nothing left to ask.
        assert_eq!(t.accept("kim"), Ok(()));
        assert!(!t.asks("kim"));
    }
}
