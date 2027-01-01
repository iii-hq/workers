//! Keeps the model file ([`ModelManifest`]) current, so a new model gets its
//! effort levels without a new router. Every hour the router downloads the
//! file from `settings.model_manifest_url`, keeps the last good copy in its
//! own state for the next start, and falls back to the copy it was built with.
//!
//! Nothing waits for it: reads use whatever copy is in memory. What main says
//! counts, so undoing an edit there undoes it. Only a copy older than the
//! built-in one is refused (a router built with the wrong edit needs the undo
//! to carry a later date), as is one that is unreachable, too large or broken;
//! each of these changes nothing.
use std::time::{Duration, Instant};

use iii_sdk::IIIClient;
use reqwest::Url;
use serde_json::Value;

use crate::catalog::model_manifest::ModelManifest;
use crate::provider_scaffold::http::client_builder;
use crate::register::RouterRefs;
use crate::state::{state_get, state_set};

const EVERY: Duration = Duration::from_secs(60 * 60);
/// How often the loop looks whether a download is due, so also the wait after
/// an unreachable address. A changed setting wakes it at once.
const TICK: Duration = Duration::from_secs(5 * 60);
const TIMEOUT: Duration = Duration::from_secs(10);
/// The bundled file is a few kilobytes.
const MAX_BYTES: usize = 64 * 1024;
const STATE_KEY: &str = "model_manifest";

/// Why a download changed nothing.
enum Failed {
    /// Worth another try soon.
    Unreachable(String),
    /// It is as bad in five minutes.
    Bad(String),
}

/// The file. Errors leave the address out: a mirror's may hold a token.
async fn download(http: &reqwest::Client, url: &str) -> Result<(String, ModelManifest), Failed> {
    let plain = |error: reqwest::Error| Failed::Unreachable(error.without_url().to_string());
    let response = http.get(url).timeout(TIMEOUT).send().await;
    let mut response = response
        .and_then(reqwest::Response::error_for_status)
        .map_err(plain)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(plain)? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(Failed::Bad(format!("larger than {MAX_BYTES} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(body).map_err(|e| Failed::Bad(e.to_string()))?;
    let manifest = parse_download(&text).map_err(Failed::Bad)?;
    Ok((text, manifest))
}

fn parse_download(text: &str) -> Result<ModelManifest, String> {
    let manifest = ModelManifest::parse(text)?;
    if manifest.is_older_than(&ModelManifest::bundled()) {
        return Err("older than the copy this router was built with".to_string());
    }
    Ok(manifest)
}

/// What was last said about downloads from one address, so that a day offline
/// is one line and not one every few minutes.
#[derive(Default)]
struct Said {
    url: String,
    error: String,
}

impl Said {
    fn warn(&mut self, url: &str, error: String) {
        if self.url == url && self.error == error {
            return;
        }
        let host = Url::parse(url).ok();
        let host = host.as_ref().and_then(Url::host_str).unwrap_or("?");
        tracing::warn!(%host, %error, "model file not updated; keeping the last copy");
        *self = Self {
            url: url.to_string(),
            error,
        };
    }
}

/// Keep `router`'s model file current for the life of the process.
pub fn spawn(iii: IIIClient, router: &RouterRefs) {
    let (catalog, events, config) = (
        router.catalog.clone(),
        router.events.clone(),
        router.config.clone(),
    );
    tokio::spawn(async move {
        let adopt = async |manifest: ModelManifest, source: &'static str| {
            let updated_at = manifest.updated_at().to_string();
            let another = !catalog.uses(&manifest);
            let changed = catalog.adopt_manifest(manifest).await;
            if another {
                let providers: Vec<&str> = changed.iter().map(|(id, _)| id.as_str()).collect();
                tracing::info!(%updated_at, source, ?providers, "another model file in use");
            }
            for (provider, count) in changed {
                events.models_changed(&provider, count).await;
            }
        };
        let http = match client_builder().build() {
            Ok(http) => http,
            Err(error) => {
                tracing::warn!(%error, "no model file downloads: the HTTP client did not build");
                return;
            }
        };
        // The text in the router's state. A build with as new a file of its own
        // starts on that one.
        let mut kept = match state_get(&iii, STATE_KEY).await {
            Ok(Value::String(text)) => Some(text),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(%error, "the kept model file was not read; starting on the built-in one");
                None
            }
        };
        match kept.as_deref().map(ModelManifest::parse) {
            Some(Ok(manifest)) if ModelManifest::bundled().is_older_than(&manifest) => {
                adopt(manifest, "kept copy").await;
            }
            Some(Err(error)) => {
                tracing::warn!(%error, "the kept model file is not usable; starting on the built-in one");
            }
            _ => {}
        }
        let mut edited = config.subscribe();
        let mut asked: Option<(String, Instant)> = None;
        let mut said = Said::default();
        loop {
            let url = edited
                .borrow_and_update()
                .settings()
                .model_manifest_url
                .clone();
            let due = |url: &String| {
                asked
                    .as_ref()
                    .is_none_or(|(from, at)| from != url || at.elapsed() >= EVERY)
            };
            if let Some(url) = url.filter(due) {
                match download(&http, &url).await {
                    Ok((text, manifest)) => {
                        adopt(manifest, "download").await;
                        if kept.as_ref() != Some(&text) {
                            let value = Value::String(text.clone());
                            match state_set(&iii, STATE_KEY, value).await {
                                Ok(()) => kept = Some(text),
                                Err(error) => {
                                    tracing::warn!(%error, "the model file was not kept for the next start");
                                }
                            }
                        }
                        said = Said::default();
                        asked = Some((url, Instant::now()));
                    }
                    Err(Failed::Bad(error)) => {
                        said.warn(&url, error);
                        asked = Some((url, Instant::now()));
                    }
                    Err(Failed::Unreachable(error)) => said.warn(&url, error),
                }
            }
            let _ = tokio::time::timeout(TICK, edited.changed()).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_may_go_back_but_not_behind_this_build() {
        let file = |updated_at: &str| {
            serde_json::json!({ "version": 1, "updated_at": updated_at, "providers": {} })
                .to_string()
        };
        assert!(parse_download(&file("2999-01-01T00:00:00Z")).is_ok());
        assert!(parse_download(include_str!("../../model-manifest.json")).is_ok());
        assert!(parse_download(&file("2020-01-01T00:00:00Z")).is_err());
    }
}
