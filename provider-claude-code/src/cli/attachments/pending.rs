//! Inline pictures waiting for a stream to start, or behind a card. They
//! have no saved prompt yet and may have no attachment id to fetch again.

use super::{SavedCopy, create_private_dir};
use crate::cli::link::{pictures::image_blocks, way::Way};
use crate::cli::sess::SavedSession;
use crate::cli::worker::Worker;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

const COPY: &str = "pending_picture";

fn waiting(s: &mut SavedSession) -> impl Iterator<Item = &mut Value> {
    let first = s
        .began
        .iter_mut()
        .filter(|b| b.prepared.is_none())
        .map(|b| &mut b.message);
    first
        .chain(s.behind.iter_mut().map(|b| &mut b.message))
        .flat_map(image_blocks)
}

impl Worker {
    /// Runs on the state writer, outside the conversation lock. A copy kept
    /// across several writes is recorded once and ages out with the others.
    pub(crate) fn keep_inline(&self, session: &mut SavedSession) {
        if session.way != Way::Stream {
            return;
        }
        let id = session.session_id.clone();
        let mut kept = Vec::new();
        for block in waiting(session) {
            let Some(fields) = block.as_object_mut() else {
                continue;
            };
            fields.remove(COPY);
            let Some(Value::String(data)) = fields.remove("data") else {
                continue;
            };
            let Ok(bytes) = STANDARD.decode(data) else {
                continue;
            };
            let key = format!("pending-{:x}", Sha256::digest(&bytes));
            let known = self.with(&id, |s| s.copies.iter().any(|c| c.path().ends_with(&key)));
            if known != Some(true) {
                let dir = self
                    .config
                    .attach_dir()
                    .join(format!("{:x}", Sha256::digest(id.as_bytes())));
                let path = dir.join(&key);
                let save = || {
                    create_private_dir(&dir)?;
                    let mut file = std::fs::File::options()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)?;
                    file.write_all(&bytes)?;
                    SavedCopy::of(&path)
                };
                let Ok(copy) = save() else {
                    tracing::warn!("could not keep a picture for the next worker");
                    continue;
                };
                self.with(&id, |s| s.copies.push(copy.clone()));
                kept.push(copy);
            }
            fields.insert(COPY.into(), Value::String(key));
        }
        session.copies.extend(kept);
    }

    /// Only a file recorded for this conversation, still as it was written.
    pub(crate) async fn restore_inline(&self, session: &mut SavedSession) {
        if session.way != Way::Stream {
            return;
        }
        let copies = &session.copies;
        let pending = copies.iter().filter(|c| {
            c.path()
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"pending-"))
        });
        let pending: Vec<_> = pending.cloned().collect();
        for block in waiting(session) {
            let Some(fields) = block.as_object_mut() else {
                continue;
            };
            let Some(Value::String(key)) = fields.remove(COPY) else {
                continue;
            };
            let Some(copy) = pending.iter().find(|c| c.path().ends_with(&key)) else {
                continue;
            };
            if !self.is_ours(copy.path()) {
                continue;
            }
            let copy = copy.clone();
            let read = move || {
                copy.read_copy(usize::MAX)
                    .map(|bytes| STANDARD.encode(bytes))
            };
            if let Ok(Some(data)) = tokio::task::spawn_blocking(read).await {
                fields.insert("data".into(), Value::String(data));
            }
        }
    }
}
