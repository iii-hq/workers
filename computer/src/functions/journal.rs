//! `computer::journal::list` / `picture` / `keep` — what was done on each
//! computer, with the screen before and after (see [`crate::journal`]).

use std::sync::Arc;

use base64::Engine as _;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::clock::now_ms;
use crate::journal::{Act, Computer, Conversation, Journal, Keeps, Picture, Query};
use crate::session::{Session, Sessions};

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;
/// Most bytes one `picture` read hands out: a frame of the engine's socket.
const MAX_READ: u64 = 1024 * 1024;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// Acts made at or after this moment (ms since the epoch).
    #[serde(default)]
    pub since: Option<i64>,
    /// Acts of the last this many ms, by this worker's clock: for a caller
    /// whose own clock may be another one. With `since`, the later of the two.
    #[serde(default)]
    pub within_ms: Option<u64>,
    /// Acts made before this moment.
    #[serde(default)]
    pub until: Option<i64>,
    /// Only those of this session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Only those of this computer (`computer` of an act): a `session_id` can
    /// come back for another one.
    #[serde(default)]
    pub computer: Option<String>,
    /// The page after this act: the last `id` of the page before.
    #[serde(default)]
    pub before: Option<String>,
    /// The other way: the acts made right after this one. Their newest comes
    /// first here too, and `more` says that newer ones are left.
    #[serde(default)]
    pub after: Option<String>,
    /// Most acts to answer (default 100, at most 500).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// The newest first.
    pub acts: Vec<Act>,
    /// Older ones are left: ask again with `before`. With `after`, newer ones.
    pub more: bool,
    /// The computers those acts were made on, open or not.
    pub computers: Vec<Computer>,
    pub keeps: Keeps,
    /// This worker's clock as it answers: what `timestamp` is counted by.
    pub now_ms: i64,
}

pub fn list(journal: &Journal, req: ListInput) -> ListOutput {
    let now = now_ms();
    let within = req
        .within_ms
        .map(|ms| now.saturating_sub(i64::try_from(ms).unwrap_or(i64::MAX)));
    let (acts, more, computers) = journal.list(&Query {
        since: req.since.max(within),
        until: req.until,
        before: req.before,
        after: req.after,
        session_id: req.session_id,
        computer: req.computer,
        limit: req.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
    });
    ListOutput {
        acts,
        more,
        computers,
        keeps: journal.keeps(),
        now_ms: now,
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PictureInput {
    /// The `id` of an act's `before` or `after`, or of the picture
    /// `computer::look` answered.
    pub id: String,
    /// First byte wanted. Default 0.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Most bytes wanted (at most 1 MiB, the default).
    #[serde(default)]
    pub length: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PictureOutput {
    /// Those bytes, in base64.
    pub data: String,
    /// Bytes of the whole picture.
    pub size: u64,
    pub mime: String,
}

/// Also one of what a person did at the wheel, which no conversation gets, then
/// or later.
pub async fn picture(sessions: &Sessions, req: PictureInput) -> Result<PictureOutput, Error> {
    if Conversation::calling().is_some() {
        return Err(invalid(
            "the kept pictures are for people who look at what was done: \
             take a computer::screenshot",
        ));
    }
    let kept = match sessions.journal().shot(&req.id) {
        Some(shot) => Some(shot),
        None => sessions.shown(&req.id).await,
    };
    let shot = kept.ok_or_else(|| Error::Remote {
        code: "not_found".to_string(),
        message: "this picture is no longer kept".to_string(),
        stacktrace: None,
    })?;
    let size = shot.bytes.len() as u64;
    let from = req.offset.unwrap_or(0).min(size);
    let to = from
        .saturating_add(req.length.unwrap_or(MAX_READ).min(MAX_READ))
        .min(size);
    Ok(PictureOutput {
        data: base64::engine::general_purpose::STANDARD
            .encode(&shot.bytes[from as usize..to as usize]),
        size,
        mime: shot.mime.clone(),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LookInput {
    pub session_id: String,
    /// The newest picture there is will do when it is at most this old
    /// (default 2000 ms) and nothing was done on the screen since.
    #[serde(default)]
    pub max_age_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LookOutput {
    /// Its bytes come from `computer::journal::picture`.
    pub picture: Picture,
}

const LOOK_MAX_AGE_MS: u64 = 2_000;

pub async fn look(session: &Session, max_age_ms: Option<u64>) -> Result<LookOutput, Error> {
    let max_age = max_age_ms.unwrap_or(LOOK_MAX_AGE_MS).min(600_000) as i64;
    let picture = session.glance(max_age).await.map_err(Error::Handler)?;
    Ok(LookOutput { picture })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct KeepInput {
    /// Days to keep the pictures on the disk of the machine the worker runs
    /// on; 0 deletes the ones there and keeps them in memory alone.
    #[serde(default)]
    pub picture_days: Option<u64>,
    /// False forgets everything and stops remembering; true starts again.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Most days pictures may stay on disk.
const MAX_PICTURE_DAYS: u64 = 30;

/// Write the choice to the worker's configuration and follow it at once.
pub async fn keep(
    iii: &iii_sdk::IIIClient,
    config: &crate::config::SharedConfig,
    journal: &Arc<Journal>,
    req: KeepInput,
) -> Result<Keeps, Error> {
    if Conversation::calling().is_some() {
        return Err(invalid(
            "how long pictures of a screen are kept is for a person to say",
        ));
    }
    if req.picture_days.is_some_and(|days| days > MAX_PICTURE_DAYS) {
        return Err(invalid(format!(
            "picture_days is at most {MAX_PICTURE_DAYS}"
        )));
    }
    let mut changes = serde_json::Map::new();
    if let Some(days) = req.picture_days {
        changes.insert("journal_picture_days".into(), days.into());
    }
    if let Some(enabled) = req.enabled {
        changes.insert("journal".into(), enabled.into());
    }
    if !changes.is_empty() {
        crate::configuration::change(iii, changes)
            .await
            .map_err(|e| Error::Handler(format!("the configuration was not saved: {e}")))?;
        let mut now = (*config.load_full()).clone();
        now.journal_picture_days = req.picture_days.unwrap_or(now.journal_picture_days);
        now.journal = req.enabled.unwrap_or(now.journal);
        config.store(Arc::new(now));
        journal.apply();
        tracing::info!(at = now_ms(), keeps = ?journal.keeps(), "what the journal keeps changed");
    }
    Ok(journal.keeps())
}
