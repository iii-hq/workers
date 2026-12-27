//! The staged copy: how it is made, completed after a stop, checked and removed.
use crate::{
    Host, ensure_running,
    fault::{Explain, fault},
    now, save,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use std::{fs, path::Path, time::Instant};
use walkdir::WalkDir;

mod copy;
use copy::{
    OBJECTS, Source, below, broken_objects, check_links, copy_tree, is_sqlite, repair_objects,
};

/// The workers whose files only a stop can capture, by their folder in `data`.
pub const STORES: [&str; 2] = ["state", "queue"];

/// The stores that a coordinated snapshot will hold. Both create their folder
/// when they start, so without one a store is not used or keeps its data
/// elsewhere. Only the host knows which, and a snapshot must not hide it.
pub fn stores(host: &Host) -> Result<Vec<String>> {
    let mut held = Vec::new();
    for name in STORES {
        if host.omits(name) {
            continue;
        }
        ensure!(
            host.project.join("data").join(name).is_dir(),
            fault(
                "STORE_MISSING",
                format!(
                    "there is no folder data/{name}, so the snapshot would lack what `{name}` holds; if this project does not use `{name}`, or keeps its data elsewhere and backs that up another way, add it to BACKUP_OMIT_STORES in the environment of the worker and of `backup --checkpoint`"
                )
            )
        );
        held.push(name.to_owned());
    }
    Ok(held)
}

/// How long a preparation waits for the checkpoint, in seconds.
const PREPARED: u64 = 1800;

// Called by the same executable after a graceful stop, before any writer
// restarts. A failed capture cannot publish half of a new state/queue pair.
pub fn checkpoint(host: &Host) -> Result<()> {
    capture(host).explain("CHECKPOINT_FAILED", || {
        "cannot take the checkpoint; check the free space and owner of BACKUP_HOME, then call backup::prepare again before the next stop".into()
    })
}

fn capture(host: &Host) -> Result<()> {
    let _lock = host.lock()?;
    let start = Instant::now();
    let marker = host.home.join("armed");
    if !marker.try_exists()? {
        return Ok(());
    }
    let (id, prepared): (String, u64) = serde_json::from_slice(&fs::read(&marker)?)?;
    let status = host.status()?;
    ensure!(
        id.len() == 64
            && id == status.snapshot
            && (prepared..=prepared.saturating_add(PREPARED)).contains(&now()),
        fault(
            "STALE_PREPARATION",
            "the backup was prepared more than 30 minutes ago or a newer one exists; call backup::prepare again"
        )
    );
    let stores = stores(host)?;
    fs::remove_file(marker)?;
    let scratch = tempfile::tempdir_in(&host.home)?;
    let folders = || stores.iter().map(String::as_str).chain(["secrets"]);
    for name in folders() {
        copy_tree(
            &host.project.join("data").join(name),
            &scratch.path().join(name),
            Source {
                live: None,
                moving: false,
            },
        )?;
    }
    let elapsed = start.elapsed().as_millis() as u64;
    save(
        &scratch.path().join("checkpoint.json"),
        &(id, now(), elapsed, &stores),
    )?;
    let target = host.home.join("staged/project/data");
    ensure!(
        target.is_dir(),
        fault(
            "STALE_PREPARATION",
            "the prepared copy is gone; call backup::prepare again"
        )
    );
    for name in folders() {
        if target.join(name).is_dir() {
            fs::remove_dir_all(target.join(name))?;
        }
        if scratch.path().join(name).exists() {
            fs::rename(scratch.path().join(name), target.join(name))?;
        }
    }
    fs::rename(
        scratch.path().join("checkpoint.json"),
        host.home.join("staged/checkpoint.json"),
    )?;
    Ok(())
}

/// Remove scratch copies left by a killed worker. Call with the lock held.
pub fn sweep(host: &Host) -> Result<()> {
    remove_scratch(host).explain("HOST_SETUP", || {
        "cannot remove what an earlier run left in BACKUP_HOME; check its owner".into()
    })
}

fn remove_scratch(host: &Host) -> Result<()> {
    for entry in fs::read_dir(&host.home)? {
        let entry = entry?;
        // The prefix tempfile gives every scratch directory and unsaved file.
        if !entry.file_name().to_string_lossy().starts_with(".tmp") {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// The worker deletes what is in its directory, so no source may be there.
fn separate(host: &Host) -> Result<()> {
    let home = host.home.canonicalize()?;
    for path in host.extra.values() {
        let source = path.canonicalize().unwrap_or_else(|_| path.clone());
        ensure!(
            !home.starts_with(&source)
                && !source.starts_with(&home)
                && !source.starts_with(&host.home),
            fault(
                "SOURCE_OVERLAPS",
                "a path in BACKUP_EXTRA and BACKUP_HOME lie inside each other; keep them apart"
            )
        );
    }
    Ok(())
}

/// Remove the staged copy of a run that ended early. It is not encrypted. One
/// that waits for a checkpoint or for `finish` stays. Call with the lock held.
pub fn discard(host: &Host) -> Result<()> {
    if host.home.join("armed").try_exists()?
        || host.home.join("staged/checkpoint.json").try_exists()?
    {
        return Ok(());
    }
    clear(host)
}

pub fn clear(host: &Host) -> Result<()> {
    remove_copies(host).explain("HOST_SETUP", || {
        "cannot remove the unencrypted copy in BACKUP_HOME; check its owner, or delete the folder `staged` there".into()
    })
}

fn remove_copies(host: &Host) -> Result<()> {
    separate(host)?;
    for name in ["armed", "staged/checkpoint.json"] {
        let path = host.home.join(name);
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
    }
    let root = host.home.join("staged");
    if root.try_exists()? {
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

/// Copy the sources. Returns the browser profiles left out because they were
/// locked, relative to `data`.
pub fn stage(host: &Host) -> Result<Vec<String>> {
    ensure!(
        !host.home.join("staged/checkpoint.json").try_exists()?,
        fault(
            "CHECKPOINT_WAITING",
            "a checkpoint waits to be finished; call backup::finish, or discard it with `backup --disarm`"
        )
    );
    let marker = host.home.join("armed");
    if marker.try_exists()? {
        // No checkpoint can use it any more once its time is over, so an
        // abandoned preparation must not hold up the daily backup.
        let (_, prepared): (String, u64) = serde_json::from_slice(&fs::read(&marker)?)?;
        ensure!(
            now() > prepared.saturating_add(PREPARED),
            fault(
                "CHECKPOINT_WAITING",
                "a prepared backup waits up to 30 minutes for `backup --checkpoint`; run that, or discard it with `backup --disarm`"
            )
        );
        clear(host)?;
    }
    separate(host)?;
    for (label, path) in &host.extra {
        // Configured exports are required. A disappeared mount must not
        // turn a partial snapshot into the latest verified backup.
        let exists = path.try_exists().explain("SOURCE_UNREADABLE", || {
            format!(
                "cannot open the BACKUP_EXTRA path of `{label}`; check that the worker may read it"
            )
        })?;
        ensure!(exists, missing(label));
    }
    let root = host.home.canonicalize()?.join("staged");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    fs::create_dir_all(root.join("project/data"))?;
    for name in [
        "worker-compose.yaml",
        "worker-compose.lock",
        "config",
        "skills",
        "agents",
    ] {
        copy_tree(
            &host.project.join(name),
            &root.join("project").join(name),
            Source {
                live: None,
                moving: true,
            },
        )?;
    }
    ensure!(
        root.join("project/worker-compose.yaml").is_file(),
        fault(
            "NO_PROJECT",
            "there is no worker-compose.yaml in the project folder; start the worker with Compose, or in that folder"
        )
    );
    // Only a graceful stop can supply a coherent state and queue pair.
    let left_out = copy_tree(
        &host.project.join("data"),
        &root.join("project/data"),
        Source {
            live: Some(host),
            moving: true,
        },
    )?;
    let objects = Path::new("data").join(OBJECTS);
    repair_objects(
        &host.project.join(&objects),
        &root.join("project").join(&objects),
    )?;
    for (label, path) in &host.extra {
        let target = root.join("extra").join(label);
        let source = Source {
            live: None,
            moving: false,
        };
        copy_tree(path, &target, source)?;
        // An unmounted volume leaves an empty directory.
        let holds_files = WalkDir::new(&target)
            .into_iter()
            .any(|entry| entry.is_ok_and(|entry| entry.file_type().is_file()));
        ensure!(holds_files, missing(label));
    }
    check_links(&root)?;
    Ok(left_out)
}

fn missing(label: &str) -> anyhow::Error {
    fault(
        "SOURCE_MISSING",
        format!(
            "the BACKUP_EXTRA path of `{label}` is missing or holds no file; check that it is mounted and that its export ran"
        ),
    )
}

pub fn validate(root: &Path) -> Result<()> {
    let damaged = |path: &Path| {
        fault(
            "RESTORE_DAMAGED",
            format!(
                "{} is missing or damaged in the restored snapshot",
                below(root, path)
            ),
        )
    };
    let compose = root.join("project/worker-compose.yaml");
    ensure!(compose.is_file(), damaged(&compose));
    check_links(root)?;
    if let Some(object) = broken_objects(&root.join("project/data").join(OBJECTS))?.first() {
        return Err(damaged(object));
    }
    for entry in WalkDir::new(root) {
        ensure_running()?;
        let entry = entry?;
        let p = entry.path();
        if entry.file_type().is_file()
            && !p.starts_with(root.join("project/data/storage"))
            && is_sqlite(p)?
        {
            let check = || -> Result<String> {
                let conn = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                Ok(conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?)
            };
            let result = check().explain("RESTORE_DAMAGED", || {
                format!("cannot check the restored database {}; it is damaged, or has an index on a collation that only its program knows", below(root, p))
            })?;
            ensure!(result == "ok", damaged(p));
        }
    }
    Ok(())
}
