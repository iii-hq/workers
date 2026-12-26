//! Where `storage` keeps its objects. It says itself which entry holds its
//! settings, so none has to be guessed.
use crate::{
    Host,
    fault::{Fault, fault},
};
use anyhow::{Error, Result, ensure};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;
use std::path::PathBuf;

fn unreadable(why: &str) -> Error {
    Fault {
        code: "STORAGE_UNREADABLE",
        message: format!(
            "cannot learn where `storage` keeps its objects ({why}); check that `storage` and `configuration` answer, and update `storage` if it is older than this worker"
        ),
    }
    .into()
}

/// Refuse a copy that would lack the objects of `storage`, or hold those of a
/// folder it no longer uses. Without that worker there is nobody to ask. What
/// counts is the stored setting, which `storage` follows unless it cannot.
pub async fn check(iii: &IIIClient, host: &Host) -> Result<()> {
    let request = CallRequest {
        function_id: "storage::listBuckets".into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(30000),
    };
    let list = match iii.call(request).await {
        Ok(list) => list,
        Err(error) if error.code() == Some("function_not_found") => return Ok(()),
        Err(error) => return Err(unreadable(error.code().unwrap_or("no code"))),
    };
    let buckets = list["buckets"]
        .as_array()
        .ok_or_else(|| unreadable("no list of buckets"))?;
    let kept = buckets
        .iter()
        .filter(|bucket| bucket["provider"] == "local")
        .filter_map(|bucket| bucket["bucket"].as_str())
        .find(|name| !host.omit_buckets.iter().any(|omit| omit == name));
    let Some(bucket) = kept else {
        return Ok(());
    };
    let entry = list["config_id"]
        .as_str()
        .ok_or_else(|| unreadable("no settings entry"))?;
    // They can hold credentials, so nothing of them is ever told.
    let settings = iii_config_client::fetch(iii, entry)
        .await
        .map_err(|_| unreadable("no settings"))?
        .unwrap_or_default();
    let folder = settings["providers"]["local"]["data_dir"]
        .as_str()
        .unwrap_or("data/storage");
    let real = |path: PathBuf| path.canonicalize().unwrap_or(path);
    ensure!(
        real(iii_worker_paths::resolve_path(folder)) == real(host.project.join("data/storage")),
        fault(
            "STORAGE_MOVED",
            format!(
                "`storage` keeps its local bucket {bucket} outside data/storage, where this backup looks. Either move its objects there, by the steps under `Objects in another folder` in the README of this worker (its settings entry is {entry}), or name the local buckets in BACKUP_OMIT_BUCKETS, restart this worker and back them up another way"
            )
        )
    );
    Ok(())
}
