// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One volatile supervisor per reserved boot. Its control reader is the only owner of
//! ready state and history. No lookup by PID, reconstruction from disk or reconnection.

#![allow(dead_code)] // Internal seam for WorkerVms; not an advertised start path.

use std::future::Future;

use iii_network::seal as journal;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use super::control;
use crate::wire::{
    SealBoundary, SealRun, WorkerSealBreach, WorkerSealEventsRequest, WorkerSealEventsResponse,
    WorkerStartSealedResponse,
};

mod history;
#[cfg(test)]
mod tests;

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

/// Supplied by the process owner, before any release. `request` must synchronously
/// initiate an idempotent stop of the *captured instance* (not a VM-id lookup), without
/// blocking or spawning a cancellable cleanup future. An independent waiter owns the
/// child/claims and sends `reaped` only after positive wait; sender loss is NOT a reap.
/// Dropping this guard, even in an unpolled/aborted task, still requests the stop.
#[must_use]
pub(crate) struct StopAndReap {
    request: Option<Box<dyn FnOnce() + Send>>,
    reaped: oneshot::Receiver<()>,
}

impl StopAndReap {
    pub(crate) fn new(
        request: impl FnOnce() + Send + 'static,
        reaped: oneshot::Receiver<()>,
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
    cancel: oneshot::Sender<()>,
    queries: mpsc::Sender<Query>,
    finished: JoinHandle<Result<()>>,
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
        let finished = tokio::spawn(async move {
            let mut teardown = teardown;
            let mut ready = Some(ready);
            let drive = async {
                let run =
                    journal::SealRun::try_from(&expected).map_err(|_| control::Error::Protocol)?;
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
                let history = history::History::new(receipt);
                if !ready.take().is_some_and(|tx| tx.send(Ok(())).is_ok()) {
                    return Err(Error::Closed);
                }
                serve(parent, history, requests, notices).await
            };
            // Dropping drive closes the private endpoint AND the query receiver before
            // requesting stop. No evidence can be read while a slow reap is pending.
            let (failure, waited) = tokio::select! {
                biased;
                r = &mut teardown.reaped => (if r.is_ok() { Error::Closed } else { Error::Unreaped }, Some(r)),
                _ = cancelled => (Error::Closed, None),
                result = drive => (result.err().unwrap_or(Error::Closed), None),
            };
            if matches!(waited, Some(Ok(()))) {
                // Already positively reaped; never signal a recycled PID.
                teardown.request.take();
            } else {
                teardown.stop();
            }
            if let Some(ready) = ready {
                let _ = ready.send(Err(failure));
            } else if !matches!(failure, Error::Closed) {
                tracing::warn!(error = %failure, "sealed supervision ended");
            }
            let status = match waited {
                Some(r) => r,
                None => (&mut teardown.reaped).await,
            };
            status.map_err(|_| {
                tracing::error!("sealed worker reap unconfirmed; reconciliation required");
                Error::Unreaped
            })
        });
        let supervisor = Self {
            cancel,
            queries,
            finished,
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

    async fn query<T>(&self, make: impl FnOnce(oneshot::Sender<Result<T>>) -> Query) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.queries
            .send(make(tx))
            .await
            .map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }

    /// Success confirms reap only, never a complete journal or clean worker exit.
    pub(crate) async fn close(self) -> Result<()> {
        let _ = self.cancel.send(());
        self.finished.await.map_err(|_| Error::Unreaped)?
    }
}

async fn serve<S: AsyncRead + Unpin>(
    mut parent: control::Parent<S>,
    mut history: history::History,
    mut requests: mpsc::Receiver<Query>,
    notices: broadcast::Sender<WorkerSealBreach>,
) -> Result<()> {
    loop {
        // Keep the SAME in-flight frame across queries, including a partial length prefix.
        let read = parent.next_page();
        tokio::pin!(read);
        loop {
            tokio::select! {
                biased;
                result = &mut read => {
                    let (p, page) = result?;
                    history.ingest(page, &notices)?;
                    parent = p;
                    break;
                }
                query = requests.recv() => match query.ok_or(Error::Closed)? {
                    Query::Confirm(run, selected, reply) => { let _ = reply.send(history.confirm(&run, selected)); }
                    Query::Events(run, after, reply) => { let _ = reply.send(history.snapshot(&run, after)); }
                },
            }
        }
    }
}
