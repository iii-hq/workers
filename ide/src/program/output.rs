//! The output side of a program: reads both pipes and hands the pieces to the
//! output function, one at a time.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::process::Exit;
use super::protocol::{Output, Stream};
use super::{Shared, State};
use crate::calls::CallFwd;

/// The most raw bytes one call of the output function carries.
pub(super) const MAX_PIECE_BYTES: usize = 64 * 1024;
/// Once the program is over, a pipe can stay open in a process it left
/// running. Reading stops when the pipe is quiet for this long ...
const LEFTOVER_IDLE: Duration = Duration::from_secs(1);
/// ... or was waited on for this long altogether, or gave more than a pipe
/// holds: that is not the program's own output any more. Time spent on a slow
/// receiver does not count, so nothing the program wrote is lost to it.
const LEFTOVER_WAIT: Duration = Duration::from_secs(10);
const LEFTOVER_BYTES: usize = 1024 * 1024;

type Piece = (Stream, Vec<u8>);

/// Reads one pipe until its end. `pieces` holds one piece, so a slow receiver
/// stops the reading, the pipe fills and the program waits.
pub(super) async fn read(
    mut pipe: impl AsyncRead + Unpin + Send + 'static,
    stream: Stream,
    pieces: mpsc::Sender<Piece>,
    mut state: watch::Receiver<State>,
) {
    let mut chunk = vec![0_u8; MAX_PIECE_BYTES];
    let mut over = false;
    let mut wait = LEFTOVER_WAIT;
    let mut bytes = 0;
    loop {
        // `read` is cancel-safe: one that is dropped has taken no bytes.
        let read = if over {
            let started = Instant::now();
            let read = tokio::time::timeout(wait.min(LEFTOVER_IDLE), pipe.read(&mut chunk)).await;
            wait = wait.saturating_sub(started.elapsed());
            match read {
                Ok(read) if bytes <= LEFTOVER_BYTES => read,
                _ => {
                    // Keep it drained: a closed pipe would fail the next write
                    // of the process that holds it.
                    tokio::spawn(async move {
                        let _ = tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await;
                    });
                    return;
                }
            }
        } else {
            tokio::select! {
                read = pipe.read(&mut chunk) => read,
                _ = state.wait_for(|state| state.exit.is_some()) => {
                    over = true;
                    continue;
                }
            }
        };
        match read {
            Ok(0) | Err(_) => return,
            Ok(read) => {
                if over {
                    bytes += read;
                }
                if pieces.send((stream, chunk[..read].to_vec())).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Hands the pieces over in order and then says how the program ended.
pub(super) async fn deliver(
    mut receiver: Receiver,
    mut pieces: mpsc::Receiver<Piece>,
    shared: Arc<Shared>,
) {
    let mut sequence = 0;
    while let Some((stream, data)) = pieces.recv().await {
        let piece = Output::Piece {
            program_id: &receiver.program_id.clone(),
            sequence,
            stream,
            data: BASE64.encode(data),
        };
        receiver.hand(&piece, false).await;
        sequence += 1;
    }
    let mut state = shared.state.subscribe();
    let exit: Exit = match state.wait_for(|state| state.exit.is_some()).await {
        Ok(state) => state.exit.clone().unwrap_or_default(),
        Err(_) => return,
    };
    let end = Output::End {
        program_id: &receiver.program_id.clone(),
        sequence,
        exit: &exit,
    };
    receiver.hand(&end, true).await;
}

pub(super) struct Receiver {
    pub calls: Arc<dyn CallFwd>,
    pub function_id: String,
    pub program_id: String,
    /// The waits between the tries of one call.
    pub retries: &'static [Duration],
    pub state: watch::Receiver<State>,
    /// A call was given up. Until one gets through, each piece gets one try,
    /// so a program nobody listens to is not held up by the waits.
    pub deaf: bool,
}

impl Receiver {
    async fn hand(&mut self, output: &Output<'_>, last: bool) {
        let payload = match serde_json::to_value(output) {
            Ok(payload) => payload,
            Err(error) => {
                tracing::warn!(%error, "program output serialization failed");
                return;
            }
        };
        let retries = if self.deaf && !last {
            &[]
        } else {
            self.retries
        };
        let mut abandoned = self.state.clone();
        let (calls, function_id) = (&self.calls, &self.function_id);
        let tries = async {
            let mut retries = retries.iter();
            loop {
                let Err(error) = calls.call(function_id, payload.clone()).await else {
                    return true;
                };
                let Some(wait) = retries.next() else {
                    // The error's text can quote the payload: not logged.
                    tracing::warn!(
                        function_id,
                        program_id = %self.program_id,
                        code = error.code().unwrap_or("unknown"),
                        "program output was not taken"
                    );
                    return false;
                };
                tokio::time::sleep(*wait).await;
            }
        };
        let heard = tokio::select! {
            heard = tries => heard,
            _ = abandoned.wait_for(|state| state.abandoned) => false,
        };
        self.deaf = !heard;
    }
}
