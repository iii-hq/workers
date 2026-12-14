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
) {
    register_status(iii, port, engine_url);
    register_ui_manifest(iii, ui);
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
        "registered ade::status, ade::ui-manifest, ade::subscribe, ade::working-directory::{{propose,inject-guidance}}, ade::workspace::{{get,set,list,open,close}}, ade::conversations::*, ade::onboarding::{{scan,get,set,prompts}}, ade::compose::*, ade::mentions::trace::{{search,get}}, ade::workspace::on-changed and ade::compose::on-changed"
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
