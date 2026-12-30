//! `storage::thumbnail`: a light copy of a picture.

use super::{AppState, err_to_str, validate_key};
use crate::error::StorageError;
use crate::thumbnail::Thumbnail;
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::Arc;

/// The sizes there are, so that the same picture is not made at every size a
/// screen can have.
const EDGES: [u32; 3] = [320, 640, 1280];

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThumbnailReq {
    pub bucket: String,
    pub key: String,
    /// The thumbnail's longest side at most: 320, 640 or 1280.
    #[serde(default = "default_edge")]
    #[schemars(schema_with = "edge_schema")]
    pub edge: u32,
}

fn default_edge() -> u32 {
    640
}

fn edge_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
    let mut schema = generator.subschema_for::<u32>().into_object();
    schema.enum_values = Some(EDGES.iter().map(|edge| (*edge).into()).collect());
    schema.into()
}

pub async fn handle(state: &AppState, req: ThumbnailReq) -> Result<Thumbnail, String> {
    if !EDGES.contains(&req.edge) {
        return Err(err_to_str(StorageError::ConfigError {
            message: "edge must be 320, 640 or 1280".into(),
        }));
    }
    validate_key(&req.key).map_err(err_to_str)?;
    let backend = state.backend(&req.bucket).await.map_err(err_to_str)?;
    state
        .thumbnails
        .get(backend, &req.bucket, &req.key, req.edge)
        .await
        .map(Arc::unwrap_or_clone)
        .map_err(err_to_str)
}
