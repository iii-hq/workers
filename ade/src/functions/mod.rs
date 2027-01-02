//! Function registrations against the iii engine.
//!
//! `ade` is mostly an HTTP server + WS proxy, so the SDK surface is
//! deliberately small: one health/identity function (`ade::status`)
//! that returns the runtime knobs the worker booted with, the
//! injectable-UI debug surface (`ade::ui-manifest`), and the workspace
//! layout functions (`ade::workspace::*`) that let an agent show a
//! screen to the human.

pub mod mentions;
pub mod status;
pub mod subscribe;
pub mod working_directory;
pub mod workspace;

use std::net::SocketAddr;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::configuration::PortCell;
use crate::server;
use crate::ui_assets::{ManifestAsset, ManifestWorker, UiRegistry};
use crate::workspace_store::WorkspaceStore;
use status::{StatusInput, StatusOutput};

/// Register every `ade::*` function. Called once from `main` after
/// `register_worker` (and after `ui_assets::start`, which hosts the
/// `ade::ui::*` functions). Hooks are set by id before each observable
/// function registers (`workspace::register` for
/// `ade::workspace::on-changed`, `compose::register` for
/// `ade::compose::on-changed`). Each handler captures the live runtime
/// state without re-parsing the YAML.
pub fn register_all(
    iii: &Arc<IIIClient>,
    port: PortCell,
    engine_url: &str,
    ui: Option<Arc<UiRegistry>>,
    workspace: Arc<WorkspaceStore>,
    copy_id: Option<String>,
) {
    register_status(iii, port, engine_url);
    register_copy_id(iii, copy_id);
    register_ui_manifest(iii, ui.clone());
    register_ui_serve(iii, ui);
    working_directory::register(iii);
    working_directory::observe_hooks(iii);
    crate::onboarding::register(iii, workspace.clone());
    crate::context_tracking::register(iii, workspace.clone());
    workspace::register(iii, workspace);
    subscribe::register(iii);
    crate::conversations::register(iii);
    crate::compose::register(iii);
    mentions::register(iii);
    tracing::info!(
        "registered ade::status, ade::copy-id, ade::ui-manifest, ade::ui::serve, ade::subscribe, ade::working-directory::{{propose,inject-guidance}}, ade::workspace::{{get,set,list,open,close}}, ade::conversations::*, ade::onboarding::{{scan,get,set,prompts}}, ade::compose::*, ade::mentions::trace::{{search,get}}, ade::workspace::on-changed and ade::compose::on-changed"
    );
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CopyIdInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CopyIdOutput {
    /// `null` when this ADE has no data directory it can write to.
    pub id: Option<String>,
}

/// `ade::copy-id` — whose chats a browser saves ([`crate::copy_id`]), over the
/// engine: only an id that came by the same connection as the chats says that
/// they are this one's.
fn register_copy_id(iii: &Arc<IIIClient>, id: Option<String>) {
    iii.register_function(
        "ade::copy-id",
        RegisterFunction::new_async(move |_: CopyIdInput| {
            let id = id.clone();
            async move { Ok::<_, Error>(CopyIdOutput { id }) }
        })
        .description(
            "Internal: the id the console keeps this browser's saved chat list under. \
             It changes with the ADE's data directory, the engine's address and the namespace.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UiManifestInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UiManifestOutput {
    /// `true` when the `injectable_ui` kill switch is off — the
    /// `ade::ui::*` functions are not hosted and `/ui` + `/vendor` are
    /// not served.
    pub disabled: bool,
    /// The loadable set: assets of per-worker-disabled workers are held but
    /// excluded here (and from tab syncs) until re-enabled.
    pub assets: Vec<ManifestAsset>,
    /// Per-worker summary — includes disabled workers (their toggle state
    /// lives in the console configuration's `injectableUi.disabledWorkers`).
    pub workers: Vec<ManifestWorker>,
}

/// `ade::ui-manifest` — the authoritative *loadable* asset set (only
/// the ADE worker knows fetch results and hashes). Debug surface; the SPA
/// loader itself is fed by `ade::ui::on-assets-changed`, never this.
fn register_ui_manifest(iii: &Arc<IIIClient>, ui: Option<Arc<UiRegistry>>) {
    iii.register_function(
        "ade::ui-manifest",
        RegisterFunction::new_async(move |_: UiManifestInput| {
            let ui = ui.clone();
            async move {
                Ok::<_, Error>(match ui {
                    Some(registry) => UiManifestOutput {
                        disabled: false,
                        assets: registry.manifest(),
                        workers: registry.workers(),
                    },
                    None => UiManifestOutput {
                        disabled: true,
                        assets: Vec::new(),
                        workers: Vec::new(),
                    },
                })
            }
        })
        .description(
            "List the injected console UI assets currently loadable: path, kind \
             (script/style), content hash, and style-lint warnings.",
        )
        // console-only plumbing.
        .metadata(serde_json::json!({ "internal": true })),
    );
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UiServeInput {
    /// The asset's path, as `ade::ui::on-assets-changed` names it.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UiServeOutput {
    pub content: String,
    pub content_type: String,
    /// The content hash: the `hash` the asset feed announced.
    pub hash: String,
}

/// The asset bytes `GET /ui/<path>` serves, over the engine instead of HTTP.
/// A tab connected straight to this engine (the ADE's engine switcher) is
/// served by another engine's ADE worker, whose `/ui` holds that engine's
/// assets, not these; it reads them here.
fn ui_serve(ui: Option<&UiRegistry>, path: &str) -> Result<UiServeOutput, Error> {
    let (content, content_type, hash) = ui
        .and_then(|registry| registry.serve(path))
        .ok_or_else(|| Error::Handler(format!("no loadable injected UI asset at '{path}'")))?;
    Ok(UiServeOutput {
        content,
        content_type,
        hash,
    })
}

fn register_ui_serve(iii: &Arc<IIIClient>, ui: Option<Arc<UiRegistry>>) {
    iii.register_function(
        "ade::ui::serve",
        RegisterFunction::new_async(move |input: UiServeInput| {
            let ui = ui.clone();
            async move { ui_serve(ui.as_deref(), &input.path) }
        })
        .description(
            "Read one loadable injected console UI asset by path: \
             { content, content_type, hash }, what GET /ui/<path> serves.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
}

fn register_status(iii: &Arc<IIIClient>, port: PortCell, engine_url: &str) {
    let engine_url = engine_url.to_string();
    iii.register_function(
        "ade::status",
        RegisterFunction::new_async(move |_: StatusInput| {
            let port = port.clone();
            let engine_url = engine_url.clone();
            async move {
                // The bound port, not the configured one: a busy
                // `http_port` falls back to a later free port.
                let http_port = match server::bound_port() {
                    Some(bound) => bound,
                    None => *port.read().await,
                };
                Ok::<_, Error>(StatusOutput {
                    http_port,
                    // The host is pinned at boot; the port follows rebinds.
                    url: status::local_url(SocketAddr::new(server::bind_host(), http_port)),
                    engine_url,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                })
            }
        })
        .description(
            "Where this project's ADE listens: url (the base URL to open from this machine, for \
             example http://127.0.0.1:3113; a worker page is <url>/#/worker/<scope>/<page-id>), \
             http_port, engine_url, and version. Read-only; use it instead of assuming port 3113.",
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_serve_reads_what_the_http_route_serves() {
        let ui = Arc::new(UiRegistry::default());
        crate::ui_assets::test_support::insert_script(&ui, "state/page.js", "export {}", "t1");
        let served = ui_serve(Some(&ui), "state/page.js").expect("served");
        assert_eq!(served.content, "export {}");
        assert!(served.content_type.starts_with("text/javascript"));
        assert_eq!(served.hash, crate::ui_assets::content_hash("export {}"));
    }

    #[test]
    fn ui_serve_refuses_an_unknown_path_and_a_disabled_ui() {
        assert!(ui_serve(Some(&UiRegistry::default()), "nope.js").is_err());
        assert!(ui_serve(None, "state/page.js").is_err());
    }
}
