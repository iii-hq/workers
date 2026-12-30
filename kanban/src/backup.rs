//! Copies of the board file: one before the first write of each day, kept for
//! `backups` days, and one whenever a person asks.
//!
//! A copy is the whole `board.json`, so restoring one is putting it back; the
//! board as it was is copied first. The members of a team board
//! ([`crate::members`]) are not in it: an old copy would let people back in
//! who were removed since.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::KanbanConfig;
use crate::functions::{Ctx, Empty};
use crate::store::{BOARD_VERSION, read_board};

const PREFIX: &str = "board-";
/// `board-2026-12-27.json`, the copy of a day; any other name was asked for.
const DAY: &str = "%Y-%m-%d";

fn daily_name(day: chrono::NaiveDate) -> String {
    format!("{PREFIX}{}.json", day.format(DAY))
}

fn day_of(name: &str) -> Option<chrono::NaiveDate> {
    let day = name.strip_prefix(PREFIX)?.strip_suffix(".json")?;
    chrono::NaiveDate::parse_from_str(day, DAY).ok()
}

/// Through a temp file, so a crash leaves no truncated copy to trust later.
/// `false` when there is no board yet.
async fn copy(board: &Path, to: &Path) -> std::io::Result<bool> {
    if !tokio::fs::try_exists(board).await? {
        return Ok(false);
    }
    if let Some(folder) = to.parent() {
        tokio::fs::create_dir_all(folder).await?;
    }
    let temp = PathBuf::from(format!("{}.tmp", to.display()));
    tokio::fs::copy(board, &temp).await?;
    tokio::fs::rename(&temp, to).await?;
    Ok(true)
}

/// Before a write, under the write lock: keep the board as the day found it,
/// and drop the daily copies that are too old. A backup that fails is logged
/// and never stops the write.
pub async fn daily(config: &KanbanConfig) {
    if config.backups == 0 {
        return;
    }
    let today = chrono::Utc::now().date_naive();
    let folder = config.backup_folder();
    let file = folder.join(daily_name(today));
    if tokio::fs::try_exists(&file).await.unwrap_or(false) {
        return;
    }
    match copy(&config.board_file(), &file).await {
        Ok(true) => prune(&folder, today, config.backups).await,
        Ok(false) => {}
        Err(error) => {
            tracing::error!(file = %file.display(), %error, "kanban could not back the board up");
        }
    }
}

async fn prune(folder: &Path, today: chrono::NaiveDate, keep: u32) {
    let oldest = today - chrono::Duration::days(i64::from(keep));
    for name in names(folder).await {
        if day_of(&name).is_some_and(|day| day <= oldest)
            && let Err(error) = tokio::fs::remove_file(folder.join(&name)).await
        {
            tracing::warn!(name, %error, "kanban could not remove an old backup");
        }
    }
}

/// The copies in the folder, and nothing else that is there.
async fn names(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(folder).await else {
        return found;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if let Ok(name) = entry.file_name().into_string()
            && name.starts_with(PREFIX)
            && name.ends_with(".json")
        {
            found.push(name);
        }
    }
    found
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Backup {
    pub name: String,
    pub bytes: u64,
    /// When the board was copied.
    pub at: String,
    /// The copy of a day, removed after `backups` days; one that was asked for stays.
    pub daily: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Backups {
    /// Newest first.
    pub backups: Vec<Backup>,
    /// The folder they are in.
    pub folder: String,
    /// How many days a daily copy is kept; 0: none is made.
    pub keep_days: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RestoreInput {
    /// The `name` of a backup, as kanban::backup::list gives it.
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Restored {
    pub name: String,
    /// Tickets on the board now.
    pub tickets: u64,
    /// The copy of the board as it was before; null when there was none.
    pub before: Option<String>,
}

async fn describe(folder: &Path, name: String) -> Option<Backup> {
    let about = tokio::fs::metadata(folder.join(&name)).await.ok()?;
    let at: chrono::DateTime<chrono::Utc> = about.modified().ok()?.into();
    Some(Backup {
        bytes: about.len(),
        at: at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        daily: day_of(&name).is_some(),
        name,
    })
}

pub async fn list(ctx: Arc<Ctx>, _: Empty) -> Result<Backups, Error> {
    let config = ctx.store.config();
    let folder = config.backup_folder();
    let mut backups = Vec::new();
    for name in names(&folder).await {
        backups.extend(describe(&folder, name).await);
    }
    backups.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.name.cmp(&a.name)));
    Ok(Backups {
        backups,
        folder: folder.display().to_string(),
        keep_days: config.backups,
    })
}

/// The board as it is, under a name of its own.
pub async fn now(config: &KanbanConfig) -> Result<Option<String>, String> {
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H%M%S%3fZ");
    let name = format!("{PREFIX}{stamp}.json");
    copy(&config.board_file(), &config.backup_folder().join(&name))
        .await
        .map(|copied| copied.then_some(name))
        .map_err(|error| format!("cannot back the board up: {error}"))
}

pub async fn create(ctx: Arc<Ctx>, _: Empty) -> Result<Backup, Error> {
    let config = ctx.store.config();
    let _still = ctx.store.exclusive().await;
    let name = now(&config)
        .await
        .map_err(Error::Handler)?
        .ok_or_else(|| Error::Handler("there is no board to back up yet".into()))?;
    describe(&config.backup_folder(), name)
        .await
        .ok_or_else(|| Error::Handler("the backup was removed as it was made".into()))
}

pub async fn restore(ctx: Arc<Ctx>, input: RestoreInput) -> Result<Restored, Error> {
    let config = ctx.store.config();
    let folder = config.backup_folder();
    // Only a name the list gives: never a path.
    if !names(&folder).await.contains(&input.name) {
        return Err(Error::Handler(format!("no backup named {}", input.name)));
    }
    let still = ctx.store.exclusive().await;
    let board = read_board(&folder.join(&input.name), &config)
        .await
        .map_err(Error::Handler)?;
    debug_assert_eq!(board.version, BOARD_VERSION);
    let before = now(&config).await.map_err(Error::Handler)?;
    still.replace(&board).await.map_err(Error::Handler)?;
    drop(still);
    tracing::info!(name = input.name, "kanban restored a backup");
    // The pages, here and on every machine of the team, read the board again.
    crate::events::announce_reload(&ctx).await;
    Ok(Restored {
        name: input.name,
        tickets: board
            .tickets
            .values()
            .filter(|ticket| ticket.deleted_at.is_none())
            .count() as u64,
        before,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(folder: &Path, backups: u32) -> KanbanConfig {
        KanbanConfig {
            data_path: folder.to_string_lossy().into_owned(),
            backups,
            ..KanbanConfig::default()
        }
    }

    #[test]
    fn only_a_day_is_a_daily_copy() {
        assert!(day_of("board-2026-12-27.json").is_some());
        for other in [
            "board-2026-12-27T101500000Z.json",
            "board.json",
            "board-latest.json",
        ] {
            assert!(day_of(other).is_none(), "{other}");
        }
    }

    #[tokio::test]
    async fn the_day_keeps_its_first_board_and_old_days_go() {
        let folder = tempfile::tempdir().unwrap();
        let config = config(folder.path(), 2);
        daily(&config).await;
        assert!(names(&config.backup_folder()).await.is_empty(), "no board");

        let today = chrono::Utc::now().date_naive();
        let backups = config.backup_folder();
        tokio::fs::create_dir_all(&backups).await.unwrap();
        let day = |back: i64| daily_name(today - chrono::Duration::days(back));
        for name in [day(1), day(2), day(9), "board-asked.json".into()] {
            tokio::fs::write(backups.join(name), "{}").await.unwrap();
        }
        tokio::fs::write(backups.join("notes.txt"), "mine")
            .await
            .unwrap();
        tokio::fs::write(config.board_file(), "first")
            .await
            .unwrap();
        daily(&config).await;
        tokio::fs::write(config.board_file(), "second")
            .await
            .unwrap();
        daily(&config).await;

        let kept = tokio::fs::read_to_string(backups.join(day(0)))
            .await
            .unwrap();
        assert_eq!(kept, "first");
        let mut left = names(&backups).await;
        left.sort();
        let mut wanted = vec![day(0), day(1), "board-asked.json".to_string()];
        wanted.sort();
        assert_eq!(left, wanted);
        assert!(backups.join("notes.txt").exists());
    }

    #[tokio::test]
    async fn zero_keeps_none() {
        let folder = tempfile::tempdir().unwrap();
        let config = config(folder.path(), 0);
        tokio::fs::write(config.board_file(), "{}").await.unwrap();
        daily(&config).await;
        assert!(!config.backup_folder().exists());
    }
}
