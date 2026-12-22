//! The reads behind the native UI: each answers a whole screen with one or two
//! gh calls and typed facts, where the wrappers in [`crate::functions`] hand
//! gh's own JSON on.
//!
//! They call nothing after they run: a screen left open reads every minute,
//! and a video comes in a hundred parts, which would bury what agents did in
//! `github::on-called`'s feed.

pub mod artifacts;
pub mod facts;
pub mod files;
pub mod gh;
pub mod item;
mod kept;
pub mod media;
pub mod overview;
pub mod pending;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::functions::{FunctionSpec, spec};

/// What a kept answer is an answer to: the question, and who asked GitHub.
async fn question(cfg: &Config, of: &Value) -> String {
    let epoch = crate::token::installed().epoch_for(&cfg.token).await;
    format!("{epoch}\n{}\n{of}", cfg.gh_bin())
}

/// Something was written to GitHub: every list is read again.
pub(crate) fn forget() {
    pending::KEPT.forget();
    overview::KEPT.forget();
    item::KEPT.forget();
    files::KEPT.forget();
}

fn register<Req, Resp, F, Fut>(
    iii: &IIIClient,
    cell: &ConfigCell,
    id: &'static str,
    desc: &'static str,
    read: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Config>, Req) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send,
{
    let cell = cell.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let (cell, read) = (cell.clone(), read.clone());
            async move {
                let cfg = cell.read().await.clone();
                read(cfg, req).await
            }
        })
        .description(desc),
    );
}

/// Register the reads. Keep in lockstep with [`catalog`].
pub fn register_all(iii: &IIIClient, cell: &ConfigCell) {
    register(
        iii,
        cell,
        pending::PENDING_ID,
        pending::PENDING_DESC,
        |c, r| async move { pending::pending(&c, &r).await },
    );
    register(
        iii,
        cell,
        pending::RECENT_ID,
        pending::RECENT_DESC,
        |c, r| async move { pending::recent(&c, &r).await },
    );
    register(
        iii,
        cell,
        overview::OVERVIEW_ID,
        overview::OVERVIEW_DESC,
        |c, r| async move { overview::overview(&c, &r).await },
    );
    register(
        iii,
        cell,
        overview::CHOICES_ID,
        overview::CHOICES_DESC,
        |c, r| async move { overview::choices(&c, &r).await },
    );
    register(
        iii,
        cell,
        item::ITEM_ID,
        item::ITEM_DESC,
        |c, r| async move { item::item(&c, &r).await },
    );
    register(
        iii,
        cell,
        files::FILES_ID,
        files::FILES_DESC,
        |c, r| async move { files::files(&c, &r).await },
    );
    register(
        iii,
        cell,
        files::FAILED_LOG_ID,
        files::FAILED_LOG_DESC,
        |c, r| async move { files::failed_log(&c, &r).await },
    );
    register(
        iii,
        cell,
        artifacts::ARTIFACTS_ID,
        artifacts::ARTIFACTS_DESC,
        |c, r| async move { artifacts::artifacts(&c, &r).await },
    );
    register(
        iii,
        cell,
        artifacts::ARTIFACT_ID,
        artifacts::ARTIFACT_DESC,
        |c, r| async move { artifacts::artifact(&c, &r).await },
    );
    register(
        iii,
        cell,
        media::MEDIA_ID,
        media::MEDIA_DESC,
        |c, r| async move { media::media(&c, &r).await },
    );
}

/// The wire surface of the reads, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<pending::PendingRequest, pending::PendingResponse>(
            pending::PENDING_ID,
            pending::PENDING_DESC,
        ),
        spec::<pending::RecentRequest, pending::RecentResponse>(
            pending::RECENT_ID,
            pending::RECENT_DESC,
        ),
        spec::<overview::OverviewRequest, overview::OverviewResponse>(
            overview::OVERVIEW_ID,
            overview::OVERVIEW_DESC,
        ),
        spec::<overview::ChoicesRequest, overview::ChoicesResponse>(
            overview::CHOICES_ID,
            overview::CHOICES_DESC,
        ),
        spec::<item::ItemRequest, item::ItemResponse>(item::ITEM_ID, item::ITEM_DESC),
        spec::<files::FilesRequest, files::FilesResponse>(files::FILES_ID, files::FILES_DESC),
        spec::<files::FailedLogRequest, files::FailedLogResponse>(
            files::FAILED_LOG_ID,
            files::FAILED_LOG_DESC,
        ),
        spec::<artifacts::ArtifactsRequest, artifacts::ArtifactsResponse>(
            artifacts::ARTIFACTS_ID,
            artifacts::ARTIFACTS_DESC,
        ),
        spec::<artifacts::ArtifactRequest, artifacts::ArtifactResponse>(
            artifacts::ARTIFACT_ID,
            artifacts::ARTIFACT_DESC,
        ),
        spec::<media::MediaRequest, media::MediaResponse>(media::MEDIA_ID, media::MEDIA_DESC),
    ]
}

/// The GraphQL documents, for a test against GitHub's schema.
#[doc(hidden)]
pub fn documents() -> Vec<(&'static str, String)> {
    vec![
        ("pending", pending::query(2)),
        ("pending, nothing chosen", pending::query(0)),
        ("recent", pending::RECENT_QUERY.into()),
        ("overview", overview::query(false)),
        ("overview, searched", overview::query(true)),
        ("choices", overview::CHOICES_QUERY.into()),
        ("item", item::query()),
        ("files", files::query()),
        ("files, more", files::VIEWED.into()),
        ("pull id", crate::functions::writes::PULL_ID_QUERY.into()),
        ("viewed", crate::functions::writes::viewed_mutation(true)),
        (
            "not viewed",
            crate::functions::writes::viewed_mutation(false),
        ),
        ("artifacts", artifacts::COMMITS_QUERY.into()),
    ]
}
