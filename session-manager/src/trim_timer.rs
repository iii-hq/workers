//! The timer behind the trims of the `fs` adapter: it alone starts them (see
//! [`FsStore::trim_files`](crate::store::FsStore::trim_files)).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::runtime::IIIConnectionState;

use crate::configuration::AppState;
use crate::store::Connected;

/// The first look comes this long after the start, out of the way of the
/// reads a start brings.
const FIRST_LOOK: Duration = Duration::from_secs(30);
/// From the end of one look to the next. The harness stores a streamed reply
/// whole every 150 ms, and all that piles up in between: 190 MB at 1 MB each,
/// in a chat that holds nothing else.
const BETWEEN_LOOKS: Duration = Duration::from_secs(30);

/// Trim the session files of the live runtime's store, as long as the worker
/// runs and is connected to its engine. One look at a time: the next one waits
/// for the last to end.
pub async fn trim_session_files(state: AppState) {
    let connected = connected(&state.ctx.iii);
    look_every(state, connected, FIRST_LOOK, BETWEEN_LOOKS).await;
}

/// Whether the worker has its engine, asked anew each time.
pub(crate) fn connected(iii: &IIIClient) -> Connected {
    let iii = iii.clone();
    Arc::new(move || iii.get_connection_state() == IIIConnectionState::Connected)
}

pub(crate) async fn look_every(
    state: AppState,
    connected: Connected,
    first: Duration,
    between: Duration,
) {
    let mut seen = HashMap::new();
    tokio::time::sleep(first).await;
    loop {
        // Asked for each time: a new `data_dir` brings another store, and with
        // a bridge there is none.
        let store = state.runtime.read().await.fs_store.clone();
        if let Some(store) = store {
            let connected = connected.clone();
            let look = tokio::task::spawn_blocking(move || {
                let looked = store.trim_files(&mut seen, &connected);
                (seen, looked)
            });
            let looked;
            (seen, looked) = look
                .await
                .unwrap_or_else(|e| (HashMap::new(), Err(crate::store::StoreError(e.to_string()))));
            if let Err(e) = looked {
                tracing::warn!(error = %e, "could not trim the session files");
            }
        }
        tokio::time::sleep(between).await;
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::configuration::apply_runtime;
    use crate::configuration::tests::{fs_config, fs_state};
    use crate::store::{FsStore, SessionStore};
    use crate::types::SessionEntry;

    /// Write a chat of 20 MiB, nearly all of it earlier versions of one entry.
    async fn write_mostly_dead(dir: &Path) -> std::path::PathBuf {
        let store = FsStore::new(dir).unwrap();
        for revision in 0..40 {
            let entry: SessionEntry = serde_json::from_value(serde_json::json!({
                "kind": "message",
                "id": "e_1",
                "timestamp": 1,
                "revision": revision,
                "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": "r".repeat(512 * 1024) }],
                    "timestamp": 1,
                },
            }))
            .unwrap();
            store.put_entry("s_1", &entry).await.unwrap();
        }
        dir.join("s_1.jsonl")
    }

    async fn trimmed(file: &Path) {
        for _ in 0..6_000 {
            if std::fs::metadata(file).unwrap().len() < 1024 * 1024 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} was not trimmed", file.display());
    }

    // Prevents: the timer staying with the folder the worker started on.
    #[tokio::test]
    async fn the_timer_follows_a_change_of_folder() {
        let (first, next) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let state = fs_state(first.path());
        let file = write_mostly_dead(first.path()).await;
        let between = Duration::from_millis(10);
        let timer = tokio::spawn(look_every(
            state.clone(),
            Arc::new(|| true),
            between,
            between,
        ));
        trimmed(&file).await;

        let file = write_mostly_dead(next.path()).await;
        apply_runtime(&state, fs_config(next.path())).await.unwrap();
        trimmed(&file).await;
        timer.abort();
    }
}
