//! What the harness says of a chat's own folder, so that nobody has to tell
//! it by its name: `fs_scope { root, own: true, shared_root }`, in the chat's
//! metadata and in the metadata of each of its turns. A client that shows the
//! chat reads `own`; memory reads `shared_root`.

use std::path::Path;

use serde_json::{Map, Value};

use super::{is_own, named_root, wants_one};
use crate::clients::session::{MetaPatch, SessionClient};
use crate::config::WorkerConfig;
use crate::types::turn::{
    FS_SCOPE_KEY, FS_SCOPE_OWN_KEY, FS_SCOPE_ROOT_KEY, FS_SCOPE_SHARED_ROOT_KEY, TurnOptions,
    own_fs_scope,
};

/// The folder that `root` shares with those of the other chats without a
/// project, when it is the own one of the chat with this metadata: as the
/// metadata says, else by its name, since a client may have sent it back alone.
fn shared_root(
    cfg: &WorkerConfig,
    metadata: Option<&Map<String, Value>>,
    root: &str,
) -> Option<String> {
    let metadata = metadata?;
    if let Some(scope) = metadata.get(FS_SCOPE_KEY)
        && scope[FS_SCOPE_ROOT_KEY] == root
        && scope[FS_SCOPE_OWN_KEY] == true
        && let Some(shared) = scope[FS_SCOPE_SHARED_ROOT_KEY].as_str()
        && !shared.is_empty()
    {
        return Some(shared.to_string());
    }
    if !wants_one(metadata) || !is_own(cfg, root) {
        return None;
    }
    // `<shared>/scratch/<name>`
    let shared = Path::new(root).parent()?.parent()?;
    Some(shared.to_str()?.to_string())
}

/// The `fs_scope` of the chat with this metadata, when `root` is its own.
pub fn scope(
    cfg: &WorkerConfig,
    metadata: Option<&Map<String, Value>>,
    root: &str,
) -> Option<Value> {
    shared_root(cfg, metadata, root).map(|shared| own_fs_scope(root, &shared))
}

/// Say in a turn's metadata whose its folder is.
pub fn mark_turn(
    cfg: &WorkerConfig,
    metadata: Option<&Map<String, Value>>,
    options: &mut TurnOptions,
) {
    let shared = options
        .filesystem_root()
        .and_then(|root| shared_root(cfg, metadata, root));
    options.set_shared_root(shared.as_deref());
}

/// Say it in the metadata a session is created with, beside a root the client
/// sent alone.
pub fn mark_metadata(cfg: &WorkerConfig, mut metadata: Option<Value>) -> Option<Value> {
    let read = metadata.as_ref().and_then(Value::as_object);
    let own = read.and_then(|read| scope(cfg, Some(read), named_root(read)?));
    let sent = metadata
        .as_mut()
        .and_then(|metadata| metadata.get_mut(FS_SCOPE_KEY))
        .and_then(Value::as_object_mut);
    if let (Some(Value::Object(own)), Some(sent)) = (own, sent) {
        sent.extend(own);
    }
    metadata
}

/// Write a chat's own folder (`scope`) into its stored `metadata`, unless that
/// names one: a person may have picked theirs since it was read, and that one
/// holds. `metadata` is what the session has afterwards.
///
/// Best effort: without it the turn runs all the same, and a later message
/// finds the folder by its name.
pub async fn settle(
    session: &SessionClient,
    session_id: &str,
    metadata: &mut Map<String, Value>,
    scope: &Value,
) {
    if named_root(metadata).is_some() {
        return;
    }
    let patch = MetaPatch::set_new(FS_SCOPE_KEY, scope.clone()).quiet();
    match session.patch_meta(session_id, &patch).await {
        Ok(meta) => {
            if let Some(now) = meta.get("metadata").and_then(Value::as_object) {
                *metadata = now.clone();
            }
        }
        Err(error) => tracing::warn!(
            session_id,
            %error,
            "a chat's own folder could not be written into its metadata"
        ),
    }
}
