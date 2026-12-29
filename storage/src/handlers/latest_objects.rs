//! `storage::latestObjects`: the newest files of every bucket.

use super::{AppState, err_to_str};
use crate::error::StorageError;
use crate::latest::State;
use crate::latest::page::{Cursor, Query};
use crate::uri::object_uri;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const DEFAULT_LIMIT: u32 = 60;
const MAX_LIMIT: u32 = 200;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LatestObjectsReq {
    /// Only these buckets. Every configured one without it.
    #[serde(default)]
    pub buckets: Option<Vec<String>>,
    /// The most files to answer.
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 200))]
    pub limit: u32,
    /// At most this many of each bucket.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub per_bucket: Option<u32>,
    /// `next_cursor` of the answer before: the files that come after it.
    #[serde(default)]
    pub before: Option<String>,
    /// Read the buckets again now, whatever the age of what is known.
    #[serde(default)]
    pub refresh: bool,
}

fn default_limit() -> u32 {
    DEFAULT_LIMIT
}

/// A file, newest first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestObject {
    pub bucket: String,
    pub key: String,
    pub size: u64,
    pub etag: String,
    pub last_modified: DateTime<Utc>,
    /// Absent when the bucket's listing does not have it (S3, R2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// `iii://storage/<bucket>/<key>`: show the person this. Absent for a key
    /// no reference can name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// This file stands for others that are not in the answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<LatestRest>,
}

/// The files an entry stands for besides itself: older ones of its folder.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestRest {
    /// The folder, for `storage::listObjects`; empty at the bucket's root.
    pub prefix: String,
    pub files: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LatestState {
    /// Read: the answer has its newest files.
    Ready,
    /// Being read: the answer has what is known so far. Ask again, or
    /// observe `storage::on-latest-changed`.
    Reading,
    /// It could not be read: see `error`.
    Failed,
}

/// What is known of a bucket. `files`, `all` and `folders` are absent when
/// nothing is.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestBucket {
    pub bucket: String,
    pub state: LatestState,
    /// The files counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<u64>,
    /// Whether that is every file of the bucket. When not, the newest are the
    /// newest among those counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    /// When the bucket was last read to the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime<Utc>>,
    /// When its newest file was written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_at: Option<DateTime<Utc>>,
    /// Its first-level folders, the one with the newest file first, at most
    /// 50.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<LatestFolder>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<LatestError>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestFolder {
    pub prefix: String,
    /// The files counted in it, those of its subfolders included.
    pub files: u64,
    pub latest_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LatestObjectsResp {
    pub objects: Vec<LatestObject>,
    pub buckets: Vec<LatestBucket>,
    /// Pass it as `before` for the files that come next; null at the end.
    pub next_cursor: Option<String>,
}

pub async fn handle(state: &AppState, req: LatestObjectsReq) -> Result<LatestObjectsResp, String> {
    let refuse = |message: String| Err(err_to_str(StorageError::ConfigError { message }));
    if req.limit == 0 || req.limit > MAX_LIMIT {
        return refuse(format!("limit must be between 1 and {MAX_LIMIT}"));
    }
    if req.per_bucket == Some(0) {
        return refuse("per_bucket must be at least 1".into());
    }
    let before = match &req.before {
        None => None,
        Some(text) => match Cursor::decode(text) {
            Some(cursor) => Some(cursor),
            None => return refuse("before is not a next_cursor of storage::latestObjects".into()),
        },
    };
    if state.latest.is_off() {
        return Err(err_to_str(StorageError::LatestOff {}));
    }
    let buckets = {
        // The backend a reading begins with and the configuration it belongs
        // to are the same: publishing another one waits for this.
        let _gate = state.reconfigure_gate.read().await;
        let backends = state.backends.read().await;
        let buckets = match req.buckets {
            Some(mut names) => {
                let mut seen = std::collections::HashSet::new();
                names.retain(|name| seen.insert(name.clone()));
                names
            }
            None => {
                let catalog = state.catalog.read().await;
                let mut names: Vec<String> = backends
                    .keys()
                    .chain(catalog.config.buckets.keys())
                    .chain(catalog.config.invalid.keys())
                    .cloned()
                    .collect();
                names.sort();
                names.dedup();
                names
            }
        };
        for name in &buckets {
            if let Some(backend) = backends.get(name) {
                state.latest.want(name, backend.clone(), req.refresh);
            }
        }
        buckets
    };
    state.latest.settle(&buckets, req.refresh).await;
    let query = Query {
        limit: req.limit as usize,
        per_bucket: req.per_bucket,
        before,
    };
    let (entries, summaries, next) = state.latest.answer(&buckets, &query);
    Ok(LatestObjectsResp {
        objects: entries
            .into_iter()
            .map(|entry| LatestObject {
                uri: object_uri(&entry.bucket, &entry.file.key),
                bucket: entry.bucket,
                key: entry.file.key.to_string(),
                size: entry.file.size,
                etag: entry.file.etag,
                last_modified: entry.file.last_modified,
                content_type: entry.file.content_type,
                rest: entry.rest.map(|rest| LatestRest {
                    prefix: rest.prefix,
                    files: rest.files,
                }),
            })
            .collect(),
        buckets: summaries
            .into_iter()
            .map(|summary| {
                let known = summary.known;
                LatestBucket {
                    bucket: summary.bucket,
                    state: match summary.state {
                        State::Ready => LatestState::Ready,
                        State::Reading => LatestState::Reading,
                        State::Failed => LatestState::Failed,
                    },
                    files: known.as_ref().map(|known| known.files),
                    all: known.as_ref().map(|known| known.all),
                    read_at: known.as_ref().and_then(|known| known.read_at),
                    latest_at: known.as_ref().and_then(|known| known.latest_at),
                    folders: known.map(|known| {
                        known
                            .folders
                            .into_iter()
                            .map(|folder| LatestFolder {
                                prefix: folder.prefix.to_string(),
                                files: folder.files,
                                latest_at: folder.latest_at,
                            })
                            .collect()
                    }),
                    error: summary
                        .error
                        .map(|(code, message)| LatestError { code, message }),
                }
            })
            .collect(),
        next_cursor: next.map(|cursor| cursor.encode()),
    })
}
