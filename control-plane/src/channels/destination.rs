//! Where each channel sends what needs the person. This machine keeps it
//! (`channel_bindings`); a worker says it with `channels::pair` and forgets it
//! when the control plane says so (`<c>::attention::connect`).

use std::collections::BTreeMap;
use std::sync::Mutex;

use iii_activity::channel::{ConnectRequest, PairRequest, PairResponse, PairedBy};
use iii_activity::now_ms;
use iii_sdk::Error;
use rusqlite::{OptionalExtension, params};

use super::{
    ChannelRequest, ChannelSendsTo, ConnectedResponse, Found, UnpairResponse, call_channel, find,
    person_only, the_channel,
};
use crate::ctx::Ctx;
use crate::functions::{db, remote};

/// The channels the person disconnected, and whether each one's worker knows it.
const DISCONNECTED: &str = "channels_disconnected";

fn disconnected(ctx: &Ctx) -> BTreeMap<String, bool> {
    ctx.store
        .setting(DISCONNECTED)
        .ok()
        .flatten()
        .and_then(|kept| serde_json::from_str(&kept).ok())
        .unwrap_or_default()
}

fn change_disconnected(
    ctx: &Ctx,
    change: impl FnOnce(&mut BTreeMap<String, bool>),
) -> Result<(), Error> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut channels = disconnected(ctx);
    change(&mut channels);
    let text = serde_json::to_string(&channels).expect("a map of names");
    ctx.store.set_setting(DISCONNECTED, &text).map_err(db)
}

/// Disconnect: nothing is sent there any more, and the worker forgets it now or,
/// when it is not connected, as soon as it is back ([`tell`]).
pub(super) async fn unpair(ctx: &Ctx, request: ChannelRequest) -> Result<UnpairResponse, Error> {
    person_only(ctx)?;
    ctx.store
        .with_conn(|c| {
            c.execute(
                "DELETE FROM channel_bindings WHERE channel = ?1",
                [&request.channel],
            )
            .map(|_| ())
        })
        .map_err(db)?;
    change_disconnected(ctx, |off| {
        off.insert(request.channel, false);
    })?;
    tell(ctx).await;
    Ok(UnpairResponse { unpaired: true })
}

/// Tells each worker that does not know yet that its channel was disconnected.
/// Called by Disconnect, when the engine's functions change and each minute.
pub async fn tell(ctx: &Ctx) {
    let untold = disconnected(ctx).into_iter().filter(|(_, told)| !told);
    for (channel, _) in untold.collect::<Vec<_>>() {
        let Some(found) = find(ctx, &channel).await else {
            continue;
        };
        if let Err(error) = say(ctx, &found, false).await {
            tracing::warn!(%channel, %error, "a channel's worker did not take the Disconnect");
            continue;
        }
        let _ = change_disconnected(ctx, |off| {
            // It may have been connected again meanwhile.
            if let Some(told) = off.get_mut(&channel) {
                *told = true;
            }
        });
    }
}

async fn say(ctx: &Ctx, found: &Found, connected: bool) -> Result<(), Error> {
    let Some(function) = &found.manifest.connect else {
        return Ok(());
    };
    call_channel(ctx, found, function, &ConnectRequest { connected })
        .await
        .map(|_| ())
}

/// Connect: a channel whose worker's configuration says where it sends says it
/// now; any other waits for the message that connects it.
pub(super) async fn connect(
    ctx: &Ctx,
    request: ChannelRequest,
) -> Result<ConnectedResponse, Error> {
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
    say(ctx, &found, true).await?;
    let sends_to = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT label, paired_at FROM channel_bindings WHERE channel = ?1",
                [&request.channel],
                |r| {
                    Ok(ChannelSendsTo {
                        label: r.get(0)?,
                        since: r.get(1)?,
                    })
                },
            )
            .optional()
        })
        .map_err(db)?;
    Ok(ConnectedResponse { sends_to })
}

/// The channel's worker says where it sends; the newest one wins. A worker says
/// it again at each start, and that is still since when it sends there. What a
/// worker's configuration says does not undo the person's Disconnect.
pub(super) async fn pair(ctx: &Ctx, request: PairRequest) -> Result<PairResponse, Error> {
    let found = the_channel(ctx, &request.channel).await?;
    let sender = request.sender.id.trim();
    let off = disconnected(ctx).contains_key(&request.channel);
    let on_its_own = match request.by {
        Some(by) => by == PairedBy::Config,
        None => found.manifest.pairing == "config",
    };
    if sender.is_empty() || (on_its_own && off) {
        return Ok(PairResponse {
            paired: false,
            machine_name: None,
        });
    }
    ctx.store
        .with_conn(|c| {
            c.execute(
                "INSERT INTO channel_bindings (channel, sender_id, label, paired_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (channel) DO UPDATE SET label = ?3, sender_id = ?2,
                    paired_at = CASE WHEN sender_id = ?2 THEN paired_at ELSE ?4 END",
                params![request.channel, sender, request.sender.label, now_ms()],
            )
            .map(|_| ())
        })
        .map_err(db)?;
    if off {
        change_disconnected(ctx, |off| {
            off.remove(&request.channel);
        })?;
    }
    Ok(PairResponse {
        paired: true,
        machine_name: Some(crate::federation::machine_name(&ctx.store)),
    })
}
