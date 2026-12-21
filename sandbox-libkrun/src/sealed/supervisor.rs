// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One volatile supervisor per reserved boot. Its control reader is the only owner of
//! ready state and history. No lookup by PID, reconstruction from disk or reconnection.
//! A run that ended in order keeps its history, read to EOF, as its final page: after an
//! obeyed stop, or after the boot owner's end record of its own exit code (0 too).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use iii_network::seal as journal;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout, timeout_at};

use super::control;
use crate::wire::{
    FX_SEAL_MEMORY_LIMIT, SealBoundary, SealRun, WorkerEndReason, WorkerSealBreach,
    WorkerSealEventsRequest, WorkerSealEventsResponse, WorkerStartSealedResponse,
};

mod history;
#[cfg(test)]
mod tests;

/// After the confirmed reap, how long the rest of the stream may take to reach EOF.
const DRAIN_AFTER_REAP: Duration = Duration::from_secs(1);
/// How long a finished run serves its final page.
pub(crate) const FINAL_PAGE_TTL: Duration = Duration::from_secs(120);
/// How long a read of a reaped run waits for its drain to end: twice its bound.
pub(crate) const FINAL_PAGE_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    Control(#[from] control::Error),
    #[error("sealed run or boundary does not match this boot")]
    Mismatch,
    #[error("seal event cursor exceeds received history")]
    Cursor,
    #[error("sealed control is no longer live")]
    Closed,
    #[error("sealed process reap not confirmed")]
    Unreaped,
}

type Result<T> = std::result::Result<T, Error>;

/// What the process owner sends after a positive wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reaped {
    /// The manager stopped the run, and no grant provider was lost: its
    /// control stream ended in order.
    InOrder,
    /// The boot owner exited by itself with this code (0 too), with no provider
    /// loss and no escalation: its backend's code, or its own failure. In order
    /// only with the boot owner's end record of the same code.
    Exited(u8),
    /// Any other end, such as a signal or a provider loss: no final page.
    Lost,
}

/// Supplied by the process owner, before any release. `request` must synchronously
/// initiate an idempotent stop of the *captured instance* (not a VM-id lookup), without
/// blocking or spawning a cancellable cleanup future. An independent waiter owns the
/// child/claims and sends `reaped` only after positive wait; sender loss is NOT a reap.
/// Dropping this guard, even in an unpolled/aborted task, still requests the stop.
#[must_use]
pub(crate) struct StopAndReap {
    request: Option<Box<dyn FnOnce() + Send>>,
    reaped: oneshot::Receiver<Reaped>,
}

impl StopAndReap {
    pub(crate) fn new(
        request: impl FnOnce() + Send + 'static,
        reaped: oneshot::Receiver<Reaped>,
    ) -> Self {
        Self {
            request: Some(Box::new(request)),
            reaped,
        }
    }

    fn stop(&mut self) {
        if let Some(request) = self.request.take() {
            request();
        }
    }
}

impl Drop for StopAndReap {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
enum Final {
    /// Live, or its reap or drain is pending: no evidence yet.
    Pending,
    /// Read to EOF and reaped in order; served until the instant.
    Ready(Arc<history::History>, Instant),
    /// No final page: the stream failed, the reap is unconfirmed or the end was not in order.
    Withheld,
}

/// The final page of one run, and its typed end. It outlives the run's supervisor.
#[derive(Clone)]
pub(crate) struct Ending(
    watch::Receiver<Final>,
    Arc<std::sync::OnceLock<WorkerEndReason>>,
);

impl Ending {
    /// The run's typed end, from the boot owner's end record: the memory
    /// watchdog's (P42). `None` for any other end.
    pub(crate) fn reason(&self) -> Option<WorkerEndReason> {
        self.1.get().cloned()
    }

    /// Waits up to `wait` for the run's drain to end, once its reap is sent:
    /// then [`Self::reason`] holds every end record the run sent.
    pub(crate) async fn settled(&self, wait: Duration) {
        let mut state = self.0.clone();
        let _ = timeout(wait, state.wait_for(|f| !matches!(f, Final::Pending))).await;
    }

    /// The page after `request.after` of a run whose reap is confirmed and whose stream
    /// was read to EOF. Waits up to `wait` for that end; `Closed` when no page holds.
    /// The caller must already have authorized auth/state_key and selected the slot.
    pub(crate) async fn page(
        &self,
        request: &WorkerSealEventsRequest,
        wait: Duration,
    ) -> Result<WorkerSealEventsResponse> {
        let mut state = self.0.clone();
        let ended = timeout(wait, state.wait_for(|f| !matches!(f, Final::Pending))).await;
        let Ok(Ok(ended)) = ended else {
            return Err(Error::Closed);
        };
        match &*ended {
            Final::Ready(history, until) if Instant::now() < *until => {
                history.snapshot(&request.run, request.after)
            }
            _ => Err(Error::Closed),
        }
    }
}

enum Query {
    Confirm(
        SealRun,
        SealBoundary,
        oneshot::Sender<Result<WorkerStartSealedResponse>>,
    ),
    Events(
        SealRun,
        u64,
        oneshot::Sender<Result<WorkerSealEventsResponse>>,
    ),
}

/// Store this owner in the exact instance's slot. Drop closes the cancel sender;
/// the monitor is detached, not aborted, and completes teardown without the caller.
#[must_use]
pub(crate) struct Supervisor {
    /// Its drop is the cancel; `close` (tests) sends it.
    #[cfg_attr(not(test), allow(dead_code))]
    cancel: oneshot::Sender<()>,
    queries: mpsc::Sender<Query>,
    #[cfg_attr(not(test), allow(dead_code))]
    finished: JoinHandle<Result<()>>,
    ending: Ending,
}

impl Supervisor {
    /// Transfer ownership synchronously, including if the returned future is never polled.
    /// `io` must be the fresh private parent endpoint. `selected` and `expected` come from
    /// local auto selection and the reservation, never worker messages. Subscribe to the
    /// manager's `notices` bus before starting; notifications are hints, not evidence.
    pub(crate) fn start<S>(
        io: S,
        expected: SealRun,
        selected: SealBoundary,
        deadline: Instant,
        teardown: StopAndReap,
        notices: broadcast::Sender<WorkerSealBreach>,
    ) -> impl Future<Output = Result<Self>>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (cancel, cancelled) = oneshot::channel();
        let (queries, requests) = mpsc::channel(8);
        let (ready, started) = oneshot::channel();
        let (end, ending) = watch::channel(Final::Pending);
        let reason = Arc::new(std::sync::OnceLock::new());
        let link = Link {
            teardown,
            cancelled,
            requests: Some(requests),
            reaped: None,
            reason: reason.clone(),
        };
        let finished = tokio::spawn(async move {
            let handshake = handshake(io, expected, selected, deadline);
            link.supervise(handshake, ready, notices, end).await
        });
        let supervisor = Self {
            cancel,
            queries,
            finished,
            ending: Ending(ending, reason),
        };
        async move {
            started.await.map_err(|_| Error::Closed)??;
            Ok(supervisor)
        }
    }

    /// Confirm against the current local reservation AND the backend actually selected.
    pub(crate) async fn confirm(
        &self,
        expected: &SealRun,
        selected: SealBoundary,
    ) -> Result<WorkerStartSealedResponse> {
        self.query(|reply| Query::Confirm(expected.clone(), selected, reply))
            .await
    }

    /// Caller must already have authorized auth/state_key and selected the live slot.
    /// Return the adapter's received high-water mark, not a synchronous child-side fence.
    pub(crate) async fn events(
        &self,
        request: &WorkerSealEventsRequest,
    ) -> Result<WorkerSealEventsResponse> {
        self.query(|reply| Query::Events(request.run.clone(), request.after, reply))
            .await
    }

    /// This run's final page; keep it past this owner.
    pub(crate) fn ending(&self) -> Ending {
        self.ending.clone()
    }

    async fn query<T>(&self, make: impl FnOnce(oneshot::Sender<Result<T>>) -> Query) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.queries
            .send(make(tx))
            .await
            .map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }

    /// Success confirms reap only, never a complete journal or clean worker exit.
    #[cfg(test)]
    pub(crate) async fn close(self) -> Result<()> {
        let _ = self.cancel.send(());
        self.finished.await.map_err(|_| Error::Unreaped)?
    }
}

/// Install and release within `deadline`; no history exists before the receipt.
async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    expected: SealRun,
    selected: SealBoundary,
    deadline: Instant,
) -> Result<(control::Parent<S>, history::History)> {
    let run = journal::SealRun::try_from(&expected).map_err(|_| control::Error::Protocol)?;
    let handshake = async {
        let pending = control::await_install(io, run).await?;
        if pending.boundary() != selected {
            return Err(Error::Mismatch);
        }
        Ok(pending.release().await?)
    };
    if Instant::now() >= deadline {
        return Err(control::Error::Timeout.into());
    }
    let parent = timeout_at(deadline, handshake)
        .await
        .map_err(|_| control::Error::Timeout)??;
    // timeout_at can poll a ready reply first when both it and the timer wake.
    if Instant::now() >= deadline {
        return Err(control::Error::Timeout.into());
    }
    let (run, boundary) = parent.receipt();
    let receipt = WorkerStartSealedResponse {
        run: run
            .clone()
            .try_into()
            .map_err(|_| control::Error::Protocol)?,
        boundary,
    };
    Ok((parent, history::History::new(receipt)))
}

/// The monitor's hold on the run: its stop and reap, and its live queries.
struct Link {
    teardown: StopAndReap,
    cancelled: oneshot::Receiver<()>,
    /// `None` once the run is no longer live: from then on no query is answered.
    requests: Option<mpsc::Receiver<Query>>,
    reaped: Option<std::result::Result<Reaped, oneshot::error::RecvError>>,
    /// The typed end the boot owner recorded, for `worker::status`.
    reason: Arc<std::sync::OnceLock<WorkerEndReason>>,
}

impl Link {
    async fn supervise<S: AsyncRead + AsyncWrite + Unpin>(
        mut self,
        handshake: impl Future<Output = Result<(control::Parent<S>, history::History)>>,
        ready: oneshot::Sender<Result<()>>,
        notices: broadcast::Sender<WorkerSealBreach>,
        end: watch::Sender<Final>,
    ) -> Result<()> {
        // The handshake (and its control stream) ends with this block.
        let started = {
            tokio::pin!(handshake);
            tokio::select! {
                biased;
                r = &mut self.teardown.reaped => {
                    let failure = if r.is_ok() { Error::Closed } else { Error::Unreaped };
                    self.reaped = Some(r);
                    // A handshake failure ready by now is the first cause: keep it.
                    match futures::FutureExt::now_or_never(&mut handshake) {
                        Some(Err(e)) => Err(e),
                        _ => Err(failure),
                    }
                }
                _ = &mut self.cancelled => Err(Error::Closed),
                result = &mut handshake => result,
            }
        };
        let (parent, mut history) = match started {
            Ok(started) => {
                if ready.send(Ok(())).is_err() {
                    drop(started);
                    return self.close(None, None, &end).await;
                }
                started
            }
            Err(failure) => {
                tracing::warn!(error = %failure, "sealed start failed");
                self.end_serving();
                let _ = ready.send(Err(failure));
                return self.close(None, None, &end).await;
            }
        };
        let (parent, write) = parent.split();
        let eof = self.drain(parent, write, &mut history, &notices).await;
        if let Err(failure) = &eof {
            tracing::warn!(error = %failure, "sealed supervision ended");
        }
        self.close(eof.ok(), Some(history), &end).await
    }

    /// Serve queries and read pages until the run is no longer live, then read on
    /// to EOF: until its reap is confirmed, the run may still send pages. `Ok` when
    /// the stream ended in EOF with every frame valid, with the end record's code
    /// when the boot owner sent one; else the failure to log.
    async fn drain<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        &mut self,
        parent: control::Parent<R>,
        mut write: W,
        history: &mut history::History,
        notices: &broadcast::Sender<WorkerSealBreach>,
    ) -> std::result::Result<Option<u8>, Error> {
        let mut drained_by = None;
        let mut parent = Some(parent);
        let mut ended = None;
        loop {
            // Keep the SAME in-flight frame across queries, including a partial length prefix.
            let read = parent.take().expect("one reader").next();
            tokio::pin!(read);
            let result = loop {
                tokio::select! {
                    biased;
                    r = &mut self.teardown.reaped, if self.reaped.is_none() => {
                        self.reaped = Some(r);
                        self.end_serving();
                        let by = Instant::now() + DRAIN_AFTER_REAP;
                        drained_by = Some(by);
                        // The child is gone; end our side too, for any EOF still owed.
                        let _ = timeout_at(by, write.shutdown()).await;
                    }
                    _ = &mut self.cancelled, if self.requests.is_some() => self.end_serving(),
                    () = sleep_until(drained_by.unwrap_or_else(Instant::now)), if drained_by.is_some() => {
                        return Err(control::Error::Timeout.into());
                    }
                    result = &mut read => break result,
                    query = recv(&mut self.requests), if self.requests.is_some() => match query {
                        Some(query) => answer(query, history),
                        None => self.end_serving(),
                    },
                }
            };
            match result {
                Ok((next, control::Next::Page(page))) => {
                    history.ingest(page, notices)?;
                    parent = Some(next);
                }
                // The parent takes it once, at its cursor; only EOF may follow.
                Ok((next, control::Next::Ended(code))) => {
                    ended = Some(code);
                    parent = Some(next);
                }
                // P42 (macOS): a typed end; the boot owner exits with its code.
                Ok((next, control::Next::MemoryOver(over))) => {
                    tracing::warn!(reason = %over, "sealed run ended by the memory watchdog");
                    let _ = self.reason.set(WorkerEndReason {
                        code: FX_SEAL_MEMORY_LIMIT.into(),
                        message: over.to_string(),
                    });
                    ended = Some(control::MEMORY_OVER_EXIT);
                    parent = Some(next);
                }
                // EOF between pages: while live, the run's own end or a lost
                // stream, which its exit tells apart; after the stop, its end.
                Err(control::Error::Disconnected) => {
                    if self.requests.is_some() {
                        tracing::debug!("sealed control stream ended while live");
                    }
                    return Ok(ended);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// No evidence while the reap is pending: refuse every live query, then request
    /// the stop, unless the run is already reaped.
    fn end_serving(&mut self) {
        if self.requests.take().is_none() {
            return;
        }
        if matches!(self.reaped, Some(Ok(_))) {
            // Already positively reaped; never signal a recycled PID.
            self.teardown.request.take();
        } else {
            self.teardown.stop();
        }
    }

    /// End the run and wait for its reap. A stream read cleanly to EOF (`eof`, with
    /// the end record's code) of a run reaped in order is its final page; any other
    /// end has none.
    async fn close(
        mut self,
        eof: Option<Option<u8>>,
        history: Option<history::History>,
        end: &watch::Sender<Final>,
    ) -> Result<()> {
        self.end_serving();
        let status = match self.reaped.take() {
            Some(r) => r,
            None => (&mut self.teardown.reaped).await,
        };
        end.send_replace(match history {
            Some(history) if in_order(&status, eof) => {
                Final::Ready(Arc::new(history), Instant::now() + FINAL_PAGE_TTL)
            }
            _ => Final::Withheld,
        });
        status.map(|_| ()).map_err(|_| {
            tracing::error!("sealed worker reap unconfirmed; reconciliation required");
            Error::Unreaped
        })
    }
}

/// Whether a run's end keeps its final page: its stream read to a clean EOF, and
/// reaped in order, or the boot owner's own exit with the code of its end record.
fn in_order(
    reaped: &std::result::Result<Reaped, oneshot::error::RecvError>,
    eof: Option<Option<u8>>,
) -> bool {
    match (reaped, eof) {
        (Ok(Reaped::InOrder), Some(_)) => true,
        (Ok(Reaped::Exited(code)), Some(Some(recorded))) => *code == recorded,
        _ => false,
    }
}

async fn recv(requests: &mut Option<mpsc::Receiver<Query>>) -> Option<Query> {
    match requests {
        Some(requests) => requests.recv().await,
        None => std::future::pending().await,
    }
}

fn answer(query: Query, history: &history::History) {
    match query {
        Query::Confirm(run, selected, reply) => {
            let _ = reply.send(history.confirm(&run, selected));
        }
        Query::Events(run, after, reply) => {
            let _ = reply.send(history.snapshot(&run, after));
        }
    }
}
