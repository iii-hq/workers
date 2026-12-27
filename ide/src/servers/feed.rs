//! `shell::servers::on-changed`: the list, live.
//!
//! While somebody observes, the machine is read every [`READ_EVERY`], once for
//! all observers. The function is called when the answer changed. While nobody
//! observes, nothing is read.
//!
//! There are two answers, with and without `all`. A call says in its metadata
//! which one it carries, `{ all }`, or for which one observer it is,
//! `{ for_observer }`: a new observer gets the answer as it is now, alone.
//!
//! No call says which chat a server belongs to: an agent may observe, and
//! `shell::servers::list` keeps the other chats from it. Who may know them asks
//! that function when a call comes. The chat still decides what is in the
//! answer without `all`.
//!
//! A server leaves the answer when it was missing twice, so that one that
//! restarts itself doesn't blink. One that took its place, or that was stopped
//! here, leaves no such gap.

use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{
    Call, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observer, RegisterFunction,
};
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify};

use super::{ListRequest, ON_CHANGED_FN, Server, Servers, ServersAnswer, localhost};

const READ_EVERY: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Feed {
    wake: Notify,
    /// `None` while nobody observes.
    observed: Mutex<Option<Observed>>,
    #[cfg(test)]
    has_observer: std::sync::atomic::AtomicBool,
    /// Stand in for calls that can't be sent.
    #[cfg(test)]
    cant_send: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    sent: std::sync::Mutex<Vec<(Value, ServersAnswer)>>,
}

/// What goes on from round to round while somebody observes. What is shown moves
/// on with every reading, whether or not the observers could be told.
struct Observed {
    shown: Shown,
    /// The last answer that was sent, without `all` and with it.
    told: [Option<ServersAnswer>; 2],
    /// New observers whose first answer couldn't be sent yet, each with its `all`.
    waiting: Vec<(String, bool)>,
}

impl Feed {
    /// `stopped` ended here: the next reading without them is enough.
    pub async fn expect_gone(&self, stopped: &[&Server]) {
        if let Some(observed) = self.observed.lock().await.as_mut() {
            for row in &mut observed.shown.rows {
                row.missing |= stopped.iter().any(|server| server.id == row.server.id);
            }
        }
        self.wake.notify_one();
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    server: Server,
    /// The last reading didn't have it.
    missing: bool,
}

/// What is shown after a reading.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    rows: Vec<Row>,
    supported: bool,
    /// The last reading failed; `rows` are from the one before.
    failed: bool,
    read_at_ms: u64,
}

impl Shown {
    /// `read` is what the machine has now, `None` when it couldn't be read.
    fn after(before: Option<&Self>, read: Option<Vec<Server>>, read_at_ms: u64) -> Self {
        let Some(now) = read else {
            return match before {
                Some(before) if before.supported && !before.failed => Self {
                    failed: true,
                    ..before.clone()
                },
                _ => Self {
                    rows: Vec::new(),
                    supported: false,
                    failed: true,
                    read_at_ms,
                },
            };
        };
        let before = before.map(|before| before.rows.as_slice()).unwrap_or(&[]);
        let had = |id: &str| before.iter().any(|row| row.server.id == id);
        let kept: Vec<Row> = before
            .iter()
            .filter(|row| !row.missing)
            .map(|row| &row.server)
            .filter(|old| {
                !now.iter().any(|new| {
                    // The same one, or the one that took its place.
                    new.id == old.id
                        || (!had(&new.id)
                            && new.port == old.port
                            && new.session_id == old.session_id
                            && new.folder == old.folder)
                })
            })
            .map(|server| Row {
                server: server.clone(),
                missing: true,
            })
            .collect();
        // While a server is only missing for now, the ones it ends with say so
        // as before. Else their rows would blink instead of its own.
        let as_before = |server: Server| {
            let old = before.iter().find(|row| row.server.id == server.id);
            match old.map(|row| &row.server) {
                Some(old)
                    if kept.iter().any(|row| {
                        let port = &row.server.port;
                        old.also_ends.contains(port) && !server.also_ends.contains(port)
                    }) =>
                {
                    // What was read now stays: another one may have come.
                    let mut also_ends = server.also_ends.clone();
                    also_ends.extend(
                        kept.iter()
                            .map(|row| row.server.port)
                            .filter(|port| old.also_ends.contains(port)),
                    );
                    also_ends.sort_unstable();
                    also_ends.dedup();
                    Server {
                        also_ends,
                        ask_first: server.ask_first || old.ask_first,
                        ..server
                    }
                }
                _ => server,
            }
        };
        let mut rows: Vec<Row> = now
            .into_iter()
            .map(|server| Row {
                server: as_before(server),
                missing: false,
            })
            .collect();
        rows.extend(kept);
        rows.sort_by(|a, b| (a.server.port, &a.server.id).cmp(&(b.server.port, &b.server.id)));
        Self {
            rows,
            supported: true,
            failed: false,
            read_at_ms,
        }
    }

    /// What an observer gets: no server's chat, see the module's text.
    fn answer(&self, all: bool) -> ServersAnswer {
        ServersAnswer {
            servers: self
                .rows
                .iter()
                .map(|row| &row.server)
                .filter(|server| all || server.session_id.is_some())
                .map(|server| server.clone().without_chat())
                .collect(),
            supported: self.supported,
            read_at_ms: self.read_at_ms,
            localhost: localhost(),
        }
    }
}

/// Whether two answers say the same; when they were read doesn't count.
fn same(a: &ServersAnswer, b: &ServersAnswer) -> bool {
    a.supported == b.supported && a.servers == b.servers
}

/// The match hook: whether observer `id`, with `args`, takes `call`.
fn wants(id: &str, args: &Value, call: &Call) -> bool {
    let Some(metadata) = &call.metadata else {
        return false;
    };
    if let Some(one) = metadata["for_observer"].as_str() {
        return one == id;
    }
    metadata["all"].as_bool() == Some(args["all"].as_bool().unwrap_or(false))
}

impl Servers {
    pub(super) fn is_observed(&self) -> bool {
        #[cfg(test)]
        if self.0.iii.is_none() {
            return self
                .0
                .feed
                .has_observer
                .load(std::sync::atomic::Ordering::Relaxed);
        }
        self.0
            .iii
            .as_ref()
            .is_some_and(|iii| iii.is_observed(ON_CHANGED_FN))
    }

    /// `false`: it wasn't sent, and is still to be.
    async fn send(&self, answer: &ServersAnswer, metadata: Value) -> bool {
        #[cfg(test)]
        {
            let feed = &self.0.feed;
            if feed.cant_send.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            if let Ok(mut sent) = feed.sent.lock() {
                sent.push((metadata.clone(), answer.clone()));
            }
        }
        let Some(iii) = &self.0.iii else {
            return true;
        };
        let Ok(payload) = serde_json::to_value(answer) else {
            return false;
        };
        let request = CallRequest::new(ON_CHANGED_FN, payload)
            .metadata(metadata)
            .action(CallAction::Void);
        let sent = iii.call(request).await;
        if let Err(error) = &sent {
            tracing::debug!(%error, "{ON_CHANGED_FN} call failed");
        }
        sent.is_ok()
    }

    /// The answer as it is now, to one observer.
    async fn send_first(&self, observer_id: &str, answer: &ServersAnswer) -> bool {
        self.send(answer, json!({ "for_observer": observer_id }))
            .await
    }

    async fn read_after(&self, before: Option<&Shown>) -> Shown {
        let read = self.read().await;
        let servers = read
            .found
            .map(|found| found.iter().map(|found| found.server.clone()).collect());
        Shown::after(before, servers, read.at_ms)
    }

    /// One round: a reading, and a call for each answer that isn't what was sent
    /// last. What can't be sent is due again in the next round. `false` when
    /// nobody observes, and then nothing was read.
    pub(super) async fn look(&self) -> bool {
        let mut observed = self.0.feed.observed.lock().await;
        if !self.is_observed() {
            *observed = None;
            self.0.reader.lock().await.scanner = None;
            return false;
        }
        let shown = self.read_after(observed.as_ref().map(|it| &it.shown)).await;
        let (told, waiting) = observed
            .take()
            .map(|before| (before.told, before.waiting))
            .unwrap_or_default();
        let now = observed.insert(Observed {
            shown,
            told,
            waiting,
        });
        for all in [false, true] {
            let answer = now.shown.answer(all);
            let told = &mut now.told[usize::from(all)];
            if told.as_ref().is_some_and(|told| same(told, &answer)) {
                continue;
            }
            let sent = self.send(&answer, json!({ "all": all })).await;
            if sent {
                // It reached the new ones as well.
                now.waiting.retain(|(_, wants_all)| *wants_all != all);
            }
            // After one that failed, not even the answer from before is sure to be
            // what everybody has: a new observer may have got this one by itself.
            *told = sent.then_some(answer);
        }
        for (observer_id, all) in std::mem::take(&mut now.waiting) {
            let answer = now.shown.answer(all);
            if !self.send_first(&observer_id, &answer).await {
                now.waiting.push((observer_id, all));
            }
        }
        true
    }

    /// The answer as it is now, to one new observer. Another observer's reading
    /// is used when there is one.
    pub(super) async fn send_current(&self, observer_id: &str, all: bool) {
        {
            let mut observed = self.0.feed.observed.lock().await;
            if observed.is_none() {
                let shown = self.read_after(None).await;
                // Every observer gets its first answer here, so nobody waits for
                // one that is sent to all.
                let told = [false, true].map(|all| Some(shown.answer(all)));
                *observed = Some(Observed {
                    shown,
                    told,
                    waiting: Vec::new(),
                });
            }
            if let Some(now) = observed.as_mut() {
                let answer = now.shown.answer(all);
                if !self.send_first(observer_id, &answer).await {
                    now.waiting.push((observer_id.to_string(), all));
                }
            }
        }
        self.0.feed.wake.notify_one();
    }

    async fn follow(self) {
        loop {
            let wake = self.0.feed.wake.notified();
            if self.look().await {
                let _ = tokio::time::timeout(READ_EVERY, wake).await;
            } else {
                wake.await;
            }
        }
    }
}

#[cfg(test)]
impl Servers {
    /// Stand in for an observer of the function, or for none.
    pub(super) fn observe_for_test(&self, observed: bool) {
        let feed = &self.0.feed;
        feed.has_observer
            .store(observed, std::sync::atomic::Ordering::Relaxed);
    }

    /// From now on calls fail to be sent, or no longer do.
    pub(super) fn cant_send_for_test(&self, cant: bool) {
        let feed = &self.0.feed;
        feed.cant_send
            .store(cant, std::sync::atomic::Ordering::Relaxed);
    }

    /// The calls so far: metadata and answer.
    pub(super) fn sent(&self) -> Vec<(Value, ServersAnswer)> {
        self.0.feed.sent.lock().unwrap().clone()
    }
}

pub(super) fn register(iii: &IIIClient, servers: Servers) {
    {
        let servers = servers.clone();
        iii.on_observer_added_for(ON_CHANGED_FN, move |observer: Observer| {
            let servers = servers.clone();
            async move {
                let ListRequest { all } = observer.args()?;
                // It becomes active once this hook returns; a call made before
                // that would not reach it.
                tokio::spawn(async move {
                    if observer.accepted().await.is_ok() {
                        servers.send_current(observer.id(), all).await;
                    }
                });
                Ok::<_, ObserveRejection>(())
            }
        });
    }
    iii.on_observation_match_for(
        ON_CHANGED_FN,
        Match::predicate(|observer, call| wants(observer.id(), observer.args_value(), call)),
    );
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|answer: ServersAnswer| Ok::<_, Error>(answer))
            .description(
                "Called when the running servers change; observers receive what \
                 shell::servers::list answers, { servers, supported, read_at_ms, localhost }, once when \
                 they are added and again after each change. No server's session_id and job_id \
                 are in it, for any observer: call shell::servers::list for them. Observe with \
                 args { all: true } for the servers started from no chat too. The machine is read \
                 every 3 seconds, and only while somebody observes.",
            )
            .args_format::<ListRequest>()
            .private(),
    );
    tokio::spawn(servers.follow());
}

#[cfg(test)]
mod tests;
