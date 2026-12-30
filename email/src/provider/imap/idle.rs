//! Real-time IDLE listener. Server pushes `EXISTS` → we fetch the new UIDs and
//! dispatch via [`crate::events::dispatcher`]. NO polling: the only timer
//! present is the RFC 2177 IDLE refresh (29 minutes), which is per-spec, not
//! application-level polling.

use anyhow::{Result, anyhow};
use async_imap::extensions::idle::IdleResponse;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use super::{Session, fetch};
use crate::events::Event;
use crate::events::dispatcher::EventDispatcher;
use crate::events::reader::{Next, Reader};

/// RFC 2177: re-issue IDLE every < 30 min.
const REFRESH: Duration = Duration::from_secs(29 * 60);

/// Park on IDLE until the server pushes data or shuts down. Returns the
/// underlying connection error so the supervisor (`connection::run_until_shutdown`)
/// can decide whether to reconnect.
pub async fn run(
    mut session: Session,
    dispatcher: Arc<dyn EventDispatcher>,
    account: String,
    folder: String,
) -> Result<()> {
    // Track highest UID we've already announced so EXISTS pushes only fetch the
    // new tail. On first IDLE, prime with the current mailbox UIDNEXT - 1.
    let (mut high_water, validity) = newest(&mut session, &folder).await?;
    // The control plane has its own mark, which outlives the connection.
    let mut reader = Reader::new(dispatcher.clone(), &account, &folder, validity);

    loop {
        // Each round looks first: a mail that arrived during the commands of
        // the last one was already told, and IDLE does not tell it again.
        let fresh = announce(&mut session, &*dispatcher, &account, &folder, high_water).await?;
        let announced = fresh.last_key_value().map(|(uid, _)| *uid);
        high_water = high_water.max(announced.unwrap_or(0));
        let wait = match reader.pass(&mut session, high_water, fresh).await? {
            Next::Look => continue,
            _ if announced.is_some() => continue,
            Next::Retry(wait) => wait,
            Next::Idle => REFRESH,
        };

        let mut idle = session.idle();
        idle.init()
            .await
            .map_err(|e| anyhow!("idle init failed: {e}"))?;
        // Return value resolves the INSTANT the server pushes data; the timeout
        // only fires if the server is silent, or to hand over a mail that waits.
        let (outcome, starts) = {
            let (idle_wait, interrupt) = idle.wait_with_timeout(wait);
            let mut idle_wait = std::pin::pin!(idle_wait);
            tokio::select! {
                outcome = &mut idle_wait => (outcome, false),
                () = reader.starts() => {
                    drop(interrupt);
                    (idle_wait.await, true)
                }
            }
        };
        session = idle
            .done()
            .await
            .map_err(|e| anyhow!("idle done failed: {e}"))?;
        if starts {
            reader.start(high_water).await;
        }
        match outcome {
            Ok(IdleResponse::NewData(_)) => {
                tracing::info!(account = %account, folder = %folder, "imap IDLE: server pushed data");
            }
            Ok(_) => tracing::debug!(account = %account, folder = %folder, "imap IDLE: refresh"),
            Err(e) => return Err(anyhow!("idle wait failed: {e}")),
        }
    }
}

/// Calls `email::on-new-mail` for each mail above `high_water` and gives them.
async fn announce(
    session: &mut Session,
    dispatcher: &dyn EventDispatcher,
    account: &str,
    folder: &str,
    high_water: u32,
) -> Result<BTreeMap<u32, Event>> {
    let mut fresh = BTreeMap::new();
    for uid in fetch::uids_above(session, high_water).await? {
        match fetch::new_message_summary(session, uid).await {
            Ok(summary) => {
                tracing::info!(
                    account = %account,
                    folder = %folder,
                    uid,
                    from = summary.from.as_deref().unwrap_or(""),
                    subject = summary.subject.as_deref().unwrap_or(""),
                    "imap IDLE: new message; dispatching email::on-new-mail"
                );
                let event = Event::of(account, folder, summary);
                dispatcher.dispatch(event.clone()).await;
                fresh.insert(uid, event);
            }
            Err(e) => {
                tracing::warn!(
                    account = %account,
                    folder = %folder,
                    uid,
                    error = %e,
                    "header_summary failed; skipping event for this uid"
                );
            }
        }
    }
    Ok(fresh)
}

/// The newest UID of the folder, and the validity of its UIDs.
async fn newest(session: &mut Session, folder: &str) -> Result<(u32, u32)> {
    let mailbox = session
        .select(folder)
        .await
        .map_err(|e| anyhow!("imap SELECT for uidnext failed: {e}"))?;
    Ok((
        mailbox.uid_next.unwrap_or(1).saturating_sub(1),
        mailbox.uid_validity.unwrap_or(0),
    ))
}

#[allow(dead_code)]
fn _suppress_unused(_: TlsStream<TcpStream>, _: serde_json::Value) {
    let _ = json!({});
}
