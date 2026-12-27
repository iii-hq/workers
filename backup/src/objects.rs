//! Where `storage` keeps its objects. It says itself which entry holds its
//! settings, so none has to be guessed.
use crate::{
    Host,
    fault::{Fault, fault},
};
use anyhow::{Error, Result, ensure};
use iii_sdk::{CallRequest, CallRequestWithMetadata, IIIClient};
use serde_json::json;
use std::{env, fs, path::PathBuf};

fn unreadable(why: &str) -> Error {
    Fault {
        code: "STORAGE_UNREADABLE",
        message: format!(
            "cannot learn where `storage` keeps its objects ({why}); check that `storage` and `configuration` answer, and update `storage` if it is older than this worker"
        ),
    }
    .into()
}

/// Whether a line of a Compose file runs the package or the folder `storage`.
fn runs_storage(line: &str) -> bool {
    let line = line.trim_start();
    !line.starts_with('#')
        && ["package://", "path://"].iter().any(|scheme| {
            line.split_once(scheme).is_some_and(|(_, source)| {
                let end = |c: char| c.is_whitespace() || "\"',}#".contains(c);
                let source = source.split(end).next().unwrap_or_default();
                source.trim_end_matches('/').rsplit('/').next() == Some("storage")
            })
        })
}

/// Whether Compose says that this project has no `storage`. It lists the workers
/// that are down as well, by the names that the project gives them. So the file
/// must not run that worker under another name either.
async fn unused(iii: &IIIClient) -> bool {
    let set = |name: &str| env::var(name).ok().filter(|value| !value.trim().is_empty());
    // Without the file Compose would answer for its default project.
    let Some(file) = set("III_COMPOSE_FILE") else {
        return false;
    };
    let mut request = CallRequestWithMetadata::from(CallRequest {
        function_id: "compose::status".into(),
        payload: json!({"file":&file}),
        action: None,
        timeout_ms: Some(30000),
    });
    if let Some(namespace) = set("III_COMPOSE_NAMESPACE") {
        request = request.namespace(namespace);
    }
    let Ok(text) = fs::read_to_string(&file) else {
        return false;
    };
    if text.lines().any(runs_storage) {
        return false;
    }
    let Ok(status) = iii.call(request).await else {
        return false;
    };
    status["containers"].as_array().is_some_and(|workers| {
        workers
            .iter()
            .all(|worker| worker["container"] != "storage")
    })
}

/// Refuse a copy that would lack the objects of `storage`, or hold those of a
/// folder it no longer uses. What counts is the stored setting, which `storage`
/// follows unless it cannot.
pub async fn check(iii: &IIIClient, host: &Host) -> Result<()> {
    if host.omits("storage") {
        return Ok(());
    }
    let request = CallRequest {
        function_id: "storage::listBuckets".into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(30000),
    };
    let list = match iii.call(request).await {
        Ok(list) => list,
        Err(error) if error.code() == Some("function_not_found") => {
            ensure!(
                unused(iii).await,
                fault(
                    "STORAGE_NOT_RUNNING",
                    "`storage` does not run, so nobody can say where it keeps its objects; start it and try again. If this project does not use it, remove it with `compose::remove`, or name `storage` in BACKUP_OMIT_STORES in the environment of this worker and restart this worker; that leaves data/storage out"
                )
            );
            return Ok(());
        }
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

#[cfg(test)]
mod tests {
    use super::runs_storage;

    #[test]
    fn a_storage_worker_is_found_under_any_name() {
        for line in [
            "    worker: package://storage",
            "    worker: \"path://../storage/\" # ours",
            "  objects: {worker: package://storage, version: '^1'}",
        ] {
            assert!(runs_storage(line), "{line}");
        }
        for line in [
            "  storage:",
            "    # worker: package://storage",
            "    worker: package://storage-tools",
            "      URL: https://example.invalid/storage",
        ] {
            assert!(!runs_storage(line), "{line}");
        }
    }
}
