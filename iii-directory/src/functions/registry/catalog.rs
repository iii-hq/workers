//! Read-only kit discovery; neither operation needs a project or a plan.
use super::{Pagination, RegistryCache};
use crate::config::SharedConfig;
use crate::functions::kits::RegistryCell;
use crate::kits::kitref::{VersionRef, validate_kit_id};
use crate::kits::registry::{
    Author, HttpKitRegistry, KitCounts, KitDetail, KitRegistry, KitVersion,
};
use crate::kits::service::resolve_version;
use iii_sdk::{IIIClient, RegisterFunction, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Default, Deserialize, JsonSchema)]
struct ListInput {
    search: Option<String>,
    /// Opaque pagination.next_cursor from the same search.
    cursor: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Summary {
    id: String,
    author: Author,
    name: String,
    description: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    version: String,
    counts: KitCounts,
    published_at: Option<String>,
    total_downloads: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Page {
    kits: Vec<Summary>,
    pagination: Pagination,
}

#[derive(Deserialize, JsonSchema)]
struct InfoInput {
    /// author/name, without a version suffix.
    kit: String,
    /// Exact version, tag or range. Defaults to latest.
    version: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Info {
    kit: KitDetail,
    versions: Vec<KitVersion>,
}

pub(super) fn register(iii: &Arc<IIIClient>, cfg: &SharedConfig, cache: RegistryCache) {
    let list_cfg = cfg.clone();
    let list_cache = cache.clone();
    iii.register_function("directory::registry::kits::list", RegisterFunction::new_async(move |input: ListInput| {
        let cfg = list_cfg.load_full();
        let cache = list_cache.clone();
        async move { list(cfg.registry_base(),cfg.download_timeout_ms,&cache,input).await.map_err(Error::Handler) }
    }).description(
        "Browse published kits by optional search. Pass pagination.next_cursor as cursor for the next page.",
    ),
    );
    let cfg = cfg.clone();
    let client = iii.clone();
    let cell = Arc::new(RegistryCell::default());
    iii.register_function("directory::registry::kits::info", RegisterFunction::new_async(move |input: InfoInput| {
        let cfg = cfg.load_full();
        let cache = cache.clone();
        let client = client.clone();
        let cell = cell.clone();
        async move {
            let reg = cell.client_for(&client,&cfg).await;
            info(cfg.registry_base(),&reg,&cache,input).await.map_err(Error::Handler)
        }
    }).description(
        "Read a published author/name kit's selected release and versions for this engine, without planning or installing.",
    ),
    );
}

async fn list(
    base: &str,
    timeout: u64,
    cache: &RegistryCache,
    input: ListInput,
) -> Result<Page, String> {
    let search = input
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cursor = input.cursor.as_deref().filter(|s| !s.is_empty());
    let key = serde_json::json!(["kit-list", base, search, cursor]).to_string();
    if let Some(page) = cache.cached(&key).await {
        return Ok(page);
    }
    let mut query = Vec::new();
    if let Some(s) = search {
        query.push(("search", s));
    }
    if let Some(c) = cursor {
        query.push(("cursor", c));
    }
    let page: Page = HttpKitRegistry::new(base, timeout, None)
        .catalog(&query)
        .await?;
    cache.put(key, &page).await;
    Ok(page)
}

async fn info(
    base: &str,
    reg: &HttpKitRegistry,
    cache: &RegistryCache,
    input: InfoInput,
) -> Result<Info, String> {
    let id = input.kit.trim();
    let invalid = |e: String| format!("D511 invalid_input: {e}");
    validate_kit_id(id).map_err(invalid)?;
    let version =
        VersionRef::parse(input.version.as_deref().unwrap_or("latest")).map_err(invalid)?;
    let key =
        serde_json::json!(["kit-info", base, reg.iii_version(), id, version.as_str()]).to_string();
    if let Some(data) = cache.cached(&key).await {
        return Ok(data);
    }
    let kit = resolve_version(reg, id, &version).await?;
    if kit.id != id
        || semver::Version::parse(&kit.version).is_err()
        || version.matches(&kit.version) == Some(false)
    {
        return Err("D520 registry_error: unexpected kit or release in registry response.".into());
    }
    let versions = reg
        .versions(id)
        .await?
        .ok_or_else(|| format!("D510 not_found: no versions for {id}."))?
        .versions;
    let data = Info { kit, versions };
    cache.put(key, &data).await;
    Ok(data)
}

#[cfg(test)]
mod tests;
