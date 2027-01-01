//! Registers the reads for working on one pull request or issue.

use iii_sdk::IIIClient;

use super::code::{self, CommitFilesRequest, CommitFilesResponse, FileRequest, FileResponse};
use super::gh::coded;
use super::reactions::{self, ReactionsRequest, ReactionsResponse};
use super::register;
use super::templates::{self, TemplatesRequest, TemplatesResponse};
use crate::configuration::ConfigCell;
use crate::functions::comments::{self, ReadRequest, ReadResponse};
use crate::functions::{FunctionSpec, spec};

/// Keep in lockstep with [`catalog`].
pub(super) fn register_all(iii: &IIIClient, cell: &ConfigCell) {
    register(
        iii,
        cell,
        comments::READ_ID,
        comments::READ_DESC,
        |c, r| async move { comments::read(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        reactions::REACTIONS_ID,
        reactions::REACTIONS_DESC,
        |c, r| async move { reactions::reactions(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        templates::TEMPLATES_ID,
        templates::TEMPLATES_DESC,
        |c, r| async move { templates::templates(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        code::FILE_ID,
        code::FILE_DESC,
        |c, r| async move { code::file(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        code::COMMIT_ID,
        code::COMMIT_DESC,
        |c, r| async move { code::commit_files(&c, &r).await.map_err(coded) },
    );
}

pub(super) fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ReadRequest, ReadResponse>(comments::READ_ID, comments::READ_DESC),
        spec::<ReactionsRequest, ReactionsResponse>(
            reactions::REACTIONS_ID,
            reactions::REACTIONS_DESC,
        ),
        spec::<TemplatesRequest, TemplatesResponse>(
            templates::TEMPLATES_ID,
            templates::TEMPLATES_DESC,
        ),
        spec::<FileRequest, FileResponse>(code::FILE_ID, code::FILE_DESC),
        spec::<CommitFilesRequest, CommitFilesResponse>(code::COMMIT_ID, code::COMMIT_DESC),
    ]
}

pub(super) fn documents() -> Vec<(&'static str, String)> {
    vec![
        ("reactions", reactions::query(2)),
        ("templates", templates::TEMPLATES_QUERY.into()),
        ("file", code::FILE_QUERY.into()),
    ]
}

/// Something was written: what is kept is no longer new.
pub(super) fn forget() {
    reactions::KEPT.forget();
    templates::KEPT.forget();
}
