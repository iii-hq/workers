//! The tickets the kanban board closed. A memory line whose every ticket key
//! is closed (in the board's done or canceled column) leaves turns at once,
//! instead of 7 days after it was stated ([`crate::types::Memory::expired`]);
//! a line that also names an open ticket stays. The set lives in RAM and
//! nothing is written to a memory, so a reopened ticket's lines come back.
//! `kanban::on-change` keeps it current; it is read whole from
//! `kanban::ticket::list` at boot and every [`REFRESH`] after, since an
//! observer misses what changed while this worker was down or disconnected,
//! and after the board's columns change. Without a kanban worker it stays
//! empty and hides nothing.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use iii_sdk::runtime::IIIConnectionState;
use regex::Regex;
use serde_json::{Value, json};

/// The `kanban::on-change` event that names no ticket: the board's columns
/// may have moved, so its done and canceled ones are read again.
const CONFIG_EVENT: &str = "config.updated";
/// Deleting a ticket does not reopen it: its key keeps its place.
const DELETED_EVENT: &str = "ticket.deleted";
/// Rows asked of each `kanban::ticket::list` page.
const PAGE: u64 = 500;
/// The wait between reads of the board while kanban is absent or failing.
const RETRY: Duration = Duration::from_secs(60);
/// The wait between reads of the board once one succeeded.
const REFRESH: Duration = Duration::from_secs(300);
/// How often a wait checks whether the connection came back.
const TICK: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Board {
    done: Option<String>,
    canceled: Option<String>,
    /// The board's `id_prefix`: its keys count in [`ClosedTickets::hides`]
    /// even when [`crate::types::ticket_keys`] misses them.
    prefix: Option<String>,
    closed: HashSet<String>,
    /// Each ticket's newest change applied: its event's `at` (deliveries are
    /// not ordered, so an older one arriving later is dropped) and the status
    /// it last moved to (`ticket.deleted` keeps its place, and that status).
    applied: HashMap<String, (String, Option<String>)>,
    /// Reads started and the newest committed: an older read never replaces
    /// a newer one.
    reads: u64,
    committed: u64,
}

impl Board {
    fn closes(&self, status: &str) -> bool {
        [&self.done, &self.canceled]
            .into_iter()
            .any(|column| column.as_deref() == Some(status))
    }
}

/// The board's closed ticket keys with its done and canceled columns, shared
/// by every clone.
#[derive(Clone, Default)]
pub struct ClosedTickets(Arc<RwLock<Board>>);

impl ClosedTickets {
    /// Whether `text` names a ticket key and every key it names is closed.
    pub fn hides(&self, text: &str) -> bool {
        // Any prefix kanban accepts (`PROJ2`, `K`, `ES`), kept when it is the board's.
        static KEY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\b([A-Z][A-Z0-9]*)-\d+\b").unwrap());
        let board = self.0.read().unwrap_or_else(|e| e.into_inner());
        if board.closed.is_empty() {
            return false;
        }
        let mut keys = crate::types::ticket_keys(text);
        keys.extend(
            KEY.captures_iter(text)
                .filter(|c| board.prefix.as_deref() == Some(&c[1]))
                .map(|c| c[0].to_string()),
        );
        !keys.is_empty() && keys.iter().all(|key| board.closed.contains(key))
    }

    /// A `kanban::on-change` ticket event: the ticket is closed when its
    /// status is the done or the canceled column, open otherwise.
    /// `ticket.deleted`, an event with no ticket, and one older than the
    /// ticket's last applied, leave the set as is.
    pub fn apply(&self, event: &Value) {
        let (Some(key), Some(status)) = (
            event["ticket_key"].as_str(),
            event["ticket"]["status"].as_str(),
        ) else {
            return;
        };
        // kanban writes every `at` as UTC milliseconds, so text order is time order.
        let at = event["at"].as_str().unwrap_or_default();
        let mut board = self.0.write().unwrap_or_else(|e| e.into_inner());
        if board
            .applied
            .get(key)
            .is_some_and(|(last, _)| last.as_str() > at)
        {
            return;
        }
        let moved = if event["event"] == DELETED_EVENT {
            board.applied.get(key).and_then(|(_, moved)| moved.clone())
        } else {
            Some(status.to_string())
        };
        board
            .applied
            .insert(key.to_string(), (at.to_string(), moved));
        if event["event"] == DELETED_EVENT {
            return;
        }
        if board.closes(status) {
            board.closed.insert(key.to_string());
        } else {
            board.closed.remove(key);
        }
    }

    /// Reads the board whole through `call` (`kanban::config::info`, then
    /// every page of the done and the canceled column) and replaces the
    /// columns and the set at once; a failed read, or one older than a read
    /// already committed, keeps the old ones. A ticket moved by an event
    /// applied during the read takes that event's status, judged by the
    /// columns just read, since the read's page may predate it. Returns how
    /// many tickets are closed.
    pub async fn rebuild<F, Fut>(&self, call: F) -> Result<usize, String>
    where
        F: Fn(&'static str, Value) -> Fut,
        Fut: Future<Output = Result<Value, String>>,
    {
        let (mine, before) = {
            let mut board = self.0.write().unwrap_or_else(|e| e.into_inner());
            board.reads += 1;
            (board.reads, board.applied.clone())
        };
        let info = call("kanban::config::info", json!({})).await?;
        let done = info["done_status"]
            .as_str()
            .ok_or("kanban::config::info returned no done_status")?
            .to_string();
        let canceled = info["canceled_status"].as_str().map(str::to_string);
        let mut closed = HashSet::new();
        for status in std::iter::once(&done).chain(&canceled) {
            let mut offset = 0;
            loop {
                // Deleted tickets too: deleting a ticket does not reopen it.
                let page = call(
                    "kanban::ticket::list",
                    json!({
                        "status": status,
                        "include_deleted": true,
                        "compact": true,
                        "limit": PAGE,
                        "offset": offset,
                    }),
                )
                .await?;
                let rows = page["tickets"]
                    .as_array()
                    .ok_or("kanban::ticket::list returned no tickets")?;
                closed.extend(
                    rows.iter()
                        .filter_map(|row| row["key"].as_str())
                        .map(str::to_string),
                );
                offset += rows.len() as u64;
                if rows.is_empty() || offset >= page["total"].as_u64().unwrap_or(0) {
                    break;
                }
            }
        }
        // The applied changes stay: an older delivery still in flight is dropped.
        let mut board = self.0.write().unwrap_or_else(|e| e.into_inner());
        if board.committed > mine {
            return Ok(board.closed.len());
        }
        board.committed = mine;
        board.done = Some(done);
        board.canceled = canceled;
        board.prefix = info["id_prefix"].as_str().map(str::to_string);
        for (key, change) in &board.applied {
            if before.get(key) == Some(change) {
                continue;
            }
            let Some(status) = &change.1 else { continue };
            if board.closes(status) {
                closed.insert(key.clone());
            } else {
                closed.remove(key);
            }
        }
        let count = closed.len();
        board.closed = closed;
        Ok(count)
    }

    /// One `kanban::on-change` delivery: `config.updated` reads the board
    /// again through `call`, any other event goes to [`Self::apply`].
    pub async fn changed<F, Fut>(&self, event: &Value, call: F)
    where
        F: Fn(&'static str, Value) -> Fut,
        Fut: Future<Output = Result<Value, String>>,
    {
        if event["event"] != CONFIG_EVENT {
            self.apply(event);
        } else if let Err(error) = self.rebuild(call).await {
            tracing::warn!(%error, "closed kanban tickets not read again after a config change");
        }
    }

    #[cfg(test)]
    pub(crate) fn of(keys: &[&str]) -> Self {
        let tickets = Self::default();
        let mut board = tickets.0.write().unwrap();
        board.closed.extend(keys.iter().map(|key| key.to_string()));
        let prefix = |key: &&str| key.split('-').next().map(str::to_string);
        board.prefix = keys.first().and_then(prefix);
        drop(board);
        tickets
    }
}

/// Calls a kanban function in this worker's namespace.
pub async fn kanban_call(
    iii: &IIIClient,
    function_id: &'static str,
    payload: Value,
) -> Result<Value, String> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .map_err(|e| e.to_string())
}

/// Reads the board at boot and every [`REFRESH`] after, every [`RETRY`] while
/// kanban is absent or failing (logged at debug only: a deployment without
/// kanban is normal), and at once when the connection comes back: events
/// sent while it was down are not replayed. The refresh also catches up on a
/// failed read after a column change.
pub fn read_at_boot(iii: Arc<IIIClient>, tickets: ClosedTickets) {
    tokio::spawn(async move {
        let mut first = true;
        loop {
            let wait = match tickets
                .rebuild(|function_id, payload| kanban_call(&iii, function_id, payload))
                .await
            {
                Ok(closed) if std::mem::take(&mut first) => {
                    tracing::info!(closed, "closed kanban tickets read");
                    REFRESH
                }
                Ok(closed) => {
                    tracing::debug!(closed, "closed kanban tickets read again");
                    REFRESH
                }
                Err(error) => {
                    tracing::debug!(%error, "kanban board not read; trying again");
                    RETRY
                }
            };
            rest(wait, TICK, || {
                iii.get_connection_state() == IIIConnectionState::Connected
            })
            .await;
        }
    });
}

/// Sleeps `wait`, checking `connected` every `tick`, and returns early once
/// the connection is back after it dropped.
async fn rest(wait: Duration, tick: Duration, connected: impl Fn() -> bool) {
    let mut dropped = false;
    let mut left = wait;
    while !left.is_zero() {
        let step = left.min(tick);
        tokio::time::sleep(step).await;
        left -= step;
        let up = connected();
        if dropped && up {
            return;
        }
        dropped |= !up;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{Ready, ready};

    /// A kanban that answers `info` and lists each column's keys at most two
    /// rows a page, whatever the limit asked.
    fn board(
        info: Value,
        columns: &[(&'static str, &[&'static str])],
    ) -> impl Fn(&'static str, Value) -> Ready<Result<Value, String>> {
        let columns = columns.to_vec();
        move |function_id, input| {
            ready(Ok(match function_id {
                "kanban::config::info" => info.clone(),
                "kanban::ticket::list" => {
                    assert_eq!(input["compact"], true);
                    let keys = columns
                        .iter()
                        .find(|(status, _)| input["status"] == *status)
                        .map_or(&[][..], |(_, keys)| keys);
                    let offset = input["offset"].as_u64().unwrap() as usize;
                    let rows: Vec<Value> = keys
                        .iter()
                        .skip(offset)
                        .take(2)
                        .map(|key| json!({ "id": "u", "key": key, "status": input["status"] }))
                        .collect();
                    json!({ "tickets": rows, "count": rows.len(), "total": keys.len() })
                }
                other => panic!("unexpected call {other}"),
            }))
        }
    }

    fn statuses(done: &str, canceled: Option<&str>) -> Value {
        json!({ "worker": "kanban", "done_status": done, "canceled_status": canceled })
    }

    fn event(event: &str, key: &str, status: &str) -> Value {
        json!({
            "event": event,
            "ticket_id": "u",
            "ticket_key": key,
            "ticket": { "id": "u", "key": key, "status": status },
            "at": "2026-11-30T00:00:00Z",
        })
    }

    #[tokio::test]
    async fn a_line_is_hidden_only_when_every_ticket_it_names_is_closed() {
        let tickets = ClosedTickets::default();
        let read = tickets
            .rebuild(board(
                statuses("done", Some("canceled")),
                &[
                    ("done", &["KAN-1", "KAN-2", "KAN-3"]),
                    ("canceled", &["KAN-9"]),
                    ("review", &["KAN-5"]),
                ],
            ))
            .await;
        assert_eq!(read, Ok(4));
        for hidden in [
            "KAN-3 shipped.",
            "KAN-9 was dropped.",
            "KAN-1 replaced KAN-2.",
        ] {
            assert!(tickets.hides(hidden), "{hidden}");
        }
        for told in [
            "KAN-1 waits on KAN-5.",
            "KAN-5 is in review.",
            "The tests need Docker running.",
            "MOT-1 is a ticket of another tracker.",
        ] {
            assert!(!tickets.hides(told), "{told}");
        }
    }

    #[tokio::test]
    async fn a_ticket_event_closes_or_reopens_its_key() {
        // Before the board is read, no column is known to close a ticket.
        let tickets = ClosedTickets::default();
        tickets.apply(&event("ticket.moved", "KAN-1", "done"));
        assert!(!tickets.hides("KAN-1"));

        let read = tickets
            .rebuild(board(statuses("done", Some("canceled")), &[]))
            .await;
        assert_eq!(read, Ok(0));
        tickets.apply(&event("ticket.moved", "KAN-1", "done"));
        tickets.apply(&event("ticket.updated", "KAN-2", "canceled"));
        tickets.apply(&event("ticket.created", "KAN-3", "todo"));
        assert!(tickets.hides("KAN-1") && tickets.hides("KAN-2"));
        assert!(!tickets.hides("KAN-3"));
        // Reopened: its lines come back.
        tickets.apply(&event("ticket.moved", "KAN-1", "review"));
        assert!(!tickets.hides("KAN-1"));
        // Deleted, or no ticket at all: the set stays.
        tickets.apply(&event("ticket.deleted", "KAN-2", "todo"));
        tickets.apply(&json!({ "event": "config.updated", "at": "2026-11-30T00:00:00Z" }));
        assert!(tickets.hides("KAN-2"));
        tickets.apply(&event("ticket.restored", "KAN-2", "todo"));
        assert!(!tickets.hides("KAN-2"));
    }

    #[tokio::test]
    async fn a_config_change_reads_the_moved_done_column_again() {
        let tickets = ClosedTickets::default();
        let before = board(
            statuses("done", Some("canceled")),
            &[("done", &["KAN-1"]), ("canceled", &["KAN-9"])],
        );
        tickets.rebuild(before).await.unwrap();
        assert!(tickets.hides("KAN-1"));

        // Done is now `shipped`, and the board has no canceled column.
        let after = board(
            statuses("shipped", None),
            &[
                ("shipped", &["KAN-2"]),
                ("done", &["KAN-1"]),
                ("canceled", &["KAN-9"]),
            ],
        );
        let config = json!({ "event": "config.updated", "at": "2026-11-30T00:00:00Z" });
        tickets.changed(&config, after).await;
        assert!(tickets.hides("KAN-2"));
        assert!(!tickets.hides("KAN-1") && !tickets.hides("KAN-9"));
        let unused = |_: &'static str, _: Value| ready(Err::<Value, _>("not called".to_string()));
        tickets
            .changed(&event("ticket.moved", "KAN-3", "done"), unused)
            .await;
        tickets
            .changed(&event("ticket.moved", "KAN-4", "shipped"), unused)
            .await;
        assert!(!tickets.hides("KAN-3") && tickets.hides("KAN-4"));
    }

    #[tokio::test]
    async fn a_failed_read_keeps_the_last_board() {
        let tickets = ClosedTickets::of(&["KAN-1"]);
        let down = |_: &'static str, _: Value| ready(Err::<Value, _>("no kanban".to_string()));
        assert!(tickets.rebuild(down).await.is_err());
        let no_list = |function_id: &'static str, _: Value| {
            ready(match function_id {
                "kanban::config::info" => Ok(statuses("done", None)),
                _ => Err("list failed".to_string()),
            })
        };
        assert!(tickets.rebuild(no_list).await.is_err());
        assert!(tickets.hides("KAN-1"));
    }

    #[tokio::test]
    async fn a_deleted_done_ticket_stays_closed_on_a_read() {
        // Like kanban, the list holds the deleted KAN-2 only when asked to.
        let kanban = |function_id: &'static str, input: Value| {
            let mut keys = vec!["KAN-1"];
            if input["include_deleted"] == true {
                keys.push("KAN-2");
            }
            let rows: Vec<Value> = keys.iter().map(|key| json!({ "key": key })).collect();
            ready(Ok::<_, String>(match function_id {
                "kanban::config::info" => statuses("done", None),
                _ => json!({ "tickets": rows, "count": keys.len(), "total": keys.len() }),
            }))
        };
        let tickets = ClosedTickets::default();
        assert_eq!(tickets.rebuild(kanban).await, Ok(2));
        assert!(tickets.hides("KAN-2 shipped the ledger export."));
    }

    #[tokio::test]
    async fn the_boards_own_prefix_counts_where_generic_keys_miss_it() {
        for (prefix, closed, open) in [
            ("PROJ2", "PROJ2-1", "PROJ2-5"),
            ("K", "K-1", "K-5"),
            ("ES", "ES-1", "ES-5"),
        ] {
            let info = json!({ "done_status": "done", "id_prefix": prefix });
            let tickets = ClosedTickets::default();
            tickets
                .rebuild(board(info, &[("done", &[closed])]))
                .await
                .unwrap();
            assert!(tickets.hides(&format!("{closed} is merged.")), "{prefix}");
            assert!(
                !tickets.hides(&format!("{closed} waits on {open}.")),
                "{prefix}"
            );
        }
    }

    #[tokio::test]
    async fn a_change_older_than_the_last_applied_is_dropped() {
        let at = |mut event: Value, at: &str| {
            event["at"] = json!(at);
            event
        };
        let empty = board(statuses("done", None), &[]);
        let tickets = ClosedTickets::default();
        tickets.rebuild(&empty).await.unwrap();
        // Moved to done, then reopened: the reopening is delivered first.
        tickets.apply(&at(
            event("ticket.moved", "KAN-3", "review"),
            "2026-11-30T00:00:00.002Z",
        ));
        tickets.apply(&at(
            event("ticket.moved", "KAN-3", "done"),
            "2026-11-30T00:00:00.001Z",
        ));
        assert!(!tickets.hides("KAN-3 shipped."));
        // A read of the board keeps what was applied.
        tickets.rebuild(&empty).await.unwrap();
        tickets.apply(&at(
            event("ticket.moved", "KAN-3", "done"),
            "2026-11-30T00:00:00.001Z",
        ));
        assert!(!tickets.hides("KAN-3 shipped."));
        tickets.apply(&at(
            event("ticket.moved", "KAN-3", "done"),
            "2026-11-30T00:00:00.003Z",
        ));
        assert!(tickets.hides("KAN-3 shipped."));
    }

    #[tokio::test]
    async fn a_change_applied_during_a_read_outlives_its_older_page() {
        let tickets = ClosedTickets::default();
        tickets
            .rebuild(board(statuses("done", None), &[("done", &["KAN-1"])]))
            .await
            .unwrap();
        // The page lists KAN-1 done and not KAN-7; while it is read, KAN-1
        // reopens and KAN-7 closes.
        let during = tickets.clone();
        let stale = board(statuses("done", None), &[("done", &["KAN-1", "KAN-2"])]);
        let kanban = move |function_id: &'static str, input: Value| {
            if function_id == "kanban::ticket::list" {
                during.apply(&event("ticket.moved", "KAN-1", "review"));
                during.apply(&event("ticket.moved", "KAN-7", "done"));
            }
            stale(function_id, input)
        };
        assert_eq!(tickets.rebuild(kanban).await, Ok(2));
        assert!(!tickets.hides("KAN-1 shipped."));
        assert!(tickets.hides("KAN-7 shipped."));
        assert!(tickets.hides("KAN-2 shipped."));
        // With no change during it, a read replaces the set as before.
        tickets
            .rebuild(board(statuses("done", None), &[("done", &["KAN-2"])]))
            .await
            .unwrap();
        assert!(!tickets.hides("KAN-7 shipped."));
    }

    #[tokio::test]
    async fn a_change_during_a_read_is_judged_by_the_columns_read() {
        // The first read: no columns known yet when KAN-5 moves to done.
        let tickets = ClosedTickets::default();
        let during = tickets.clone();
        // The page predates the moves of KAN-5 and KAN-9.
        let first = board(statuses("done", None), &[("done", &["KAN-6"])]);
        let kanban = move |function_id: &'static str, input: Value| {
            if function_id == "kanban::ticket::list" {
                during.apply(&event("ticket.moved", "KAN-5", "done"));
                during.apply(&event("ticket.deleted", "KAN-6", "done"));
                during.apply(&event("ticket.moved", "KAN-9", "done"));
                during.apply(&event("ticket.deleted", "KAN-9", "done"));
            }
            first(function_id, input)
        };
        tickets.rebuild(kanban).await.unwrap();
        assert!(tickets.hides("KAN-5 shipped."));
        assert!(tickets.hides("KAN-6 shipped."), "deleted keeps its place");
        assert!(tickets.hides("KAN-9 shipped."), "moved, then deleted");
        // The done column moves to shipped; KAN-8 reaches it during the read
        // and KAN-5 reopens in the same millisecond as its last change.
        let during = tickets.clone();
        let moved = board(statuses("shipped", None), &[("shipped", &["KAN-5"])]);
        let kanban = move |function_id: &'static str, input: Value| {
            if function_id == "kanban::ticket::list" {
                during.apply(&event("ticket.moved", "KAN-8", "shipped"));
                during.apply(&event("ticket.moved", "KAN-5", "review"));
            }
            moved(function_id, input)
        };
        tickets.rebuild(kanban).await.unwrap();
        assert!(tickets.hides("KAN-8 shipped."));
        assert!(!tickets.hides("KAN-5 shipped."));
    }

    #[tokio::test]
    async fn a_wait_ends_when_the_connection_comes_back() {
        let tick = Duration::from_millis(1);
        let checks = std::sync::atomic::AtomicUsize::new(0);
        let started = std::time::Instant::now();
        // Down on the second check, back on the third.
        rest(Duration::from_secs(30), tick, || {
            checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) != 1
        })
        .await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(checks.into_inner(), 3);
        // Never dropped: the whole wait.
        let started = std::time::Instant::now();
        rest(Duration::from_millis(30), tick, || true).await;
        assert!(started.elapsed() >= Duration::from_millis(30));
    }

    #[tokio::test]
    async fn an_older_read_never_replaces_a_newer_one() {
        let tickets = ClosedTickets::default();
        let gate = Arc::new(tokio::sync::Notify::new());
        let old = board(statuses("done", None), &[("done", &["KAN-1"])]);
        let slow = {
            let gate = gate.clone();
            move |function_id: &'static str, input: Value| {
                let wait = (function_id == "kanban::config::info").then(|| gate.clone());
                let page = old(function_id, input);
                async move {
                    if let Some(gate) = wait {
                        gate.notified().await;
                    }
                    page.await
                }
            }
        };
        let older = tokio::spawn({
            let tickets = tickets.clone();
            async move { tickets.rebuild(slow).await }
        });
        tokio::task::yield_now().await;
        tickets
            .rebuild(board(statuses("shipped", None), &[("shipped", &["KAN-2"])]))
            .await
            .unwrap();
        gate.notify_one();
        older.await.unwrap().unwrap();
        assert!(tickets.hides("KAN-2 shipped."));
        assert!(!tickets.hides("KAN-1 shipped."));
    }
}
