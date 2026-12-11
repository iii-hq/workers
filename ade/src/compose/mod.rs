//! The Workers page's reach into the compose project: what the compose file
//! declares, one container's entry to edit, registry versions and search, a
//! look at a directory before a worker points at it, and
//! `ade::compose::on-changed`, called when the daemon writes its state
//! or the compose file changes.
//!
//! Lifecycle stays the daemon's: the page calls `compose::*` itself. The one
//! write here, `ade::compose::edit`, merges a settings change with the
//! declared entry and hands the result to `compose::add`.

pub mod declaration;
pub mod entry;
pub mod inspect;
pub mod registry;
pub mod watch;

use std::path::Path;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, CallRequestWithMetadata, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use declaration::{ContainerSource, ProjectDeclaration, read_project};
use entry::{EditInput, container_object, read_entry};
use inspect::{InspectInput, Inspection, inspect};
use registry::{PackageVersion, RegistryWorker};
use watch::{ChangedEvent, StateWatcher, compose_status};

/// Called when the daemon writes state.json or the compose file changes.
pub const ON_CHANGED_FN: &str = "ade::compose::on-changed";

/// The Compose daemon's namespace, which Compose hands every worker it
/// starts as `III_COMPOSE_NAMESPACE`. It registers `compose::*` there only,
/// and it differs from this worker's namespace when the project joined a
/// daemon another project started.
pub fn daemon_namespace() -> Option<String> {
    std::env::var("III_COMPOSE_NAMESPACE")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// This worker's compose file (`III_COMPOSE_FILE`, absolute), the project
/// an install from this ADE belongs to. Without it a daemon running several
/// projects adds to the one in its own working directory.
pub fn project_file() -> Option<String> {
    std::env::var("III_COMPOSE_FILE")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// A `compose::*` request routed to the daemon's namespace when known.
pub fn compose_request(request: CallRequest) -> CallRequestWithMetadata {
    match daemon_namespace() {
        Some(namespace) => request.namespace(namespace),
        None => request.into(),
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ProjectInput {
    /// Compose file on the daemon host; defaults to the daemon project.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ContainerInput {
    pub container: String,
    /// Compose file on the daemon host; defaults to the daemon project.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct VersionsInput {
    /// A declared package container.
    pub container: Option<String>,
    /// Or a worker name on the default registry, for one not declared yet.
    pub name: Option<String>,
    /// Compose file on the daemon host; defaults to the daemon project.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SearchInput {
    pub query: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct VersionsResult {
    pub container: String,
    pub reference: String,
    /// The selector the compose file declares: an exact version or a channel.
    pub declared: Option<String>,
    /// Newest first, as the registry lists them.
    pub versions: Vec<PackageVersion>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SearchResult {
    pub workers: Vec<RegistryWorker>,
}

/// What `compose::add` answers once it accepts an edit.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EditAccepted {
    pub operation_id: String,
    pub requested: u64,
    pub status: String,
}

fn handler_error(prefix: &str, error: impl std::fmt::Display) -> Error {
    Error::Handler(format!("{prefix}: {error}"))
}

/// Errors that already carry a `CODE:` prefix pass through unchanged.
fn coded_error(fallback: &str, error: String) -> Error {
    match error.split_once(':') {
        Some((code, _))
            if !code.is_empty() && code.chars().all(|c| c.is_ascii_uppercase() || c == '_') =>
        {
            Error::Handler(error)
        }
        _ => handler_error(fallback, error),
    }
}

/// The compose file a request means: the one it names, else this ADE's own
/// project (`III_COMPOSE_FILE`), else whatever the daemon calls its default.
/// A daemon running several projects would otherwise edit the one in its
/// working directory, not the project this ADE belongs to.
async fn compose_file(iii: &IIIClient, file: Option<&str>) -> Result<String, Error> {
    let own = project_file();
    let file = file.or(own.as_deref());
    compose_status(iii, file).await?.file.ok_or_else(|| {
        Error::Handler(
            "COMPOSE_UNAVAILABLE: compose::status answered without a compose file".to_string(),
        )
    })
}

async fn read_compose_file(iii: &IIIClient, file: Option<&str>) -> Result<(String, String), Error> {
    let file = compose_file(iii, file).await?;
    let source = tokio::fs::read_to_string(&file)
        .await
        .map_err(|error| handler_error("PROJECT_READ_ERROR", error))?;
    Ok((file, source))
}

/// Register `ade::compose::on-changed` with the watch hooks, then every
/// other `ade::compose::*` function.
pub fn register(iii: &Arc<IIIClient>) {
    let watcher = StateWatcher::new(iii.clone());
    iii.on_observer_added_for(ON_CHANGED_FN, watcher.clone());
    iii.on_observer_removed_for(ON_CHANGED_FN, watcher);
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(
                "Called when the compose daemon writes state.json (kind: state) or the compose \
                 file changes (kind: file). Takes no args; filter on input.kind, input.file or \
                 input.namespace. The first observer starts the watch, the last one closes it.",
            )
            .private(),
    );

    {
        let iii = iii.clone();
        iii.clone().register_function(
            "ade::compose::project",
            RegisterFunction::new_async(move |input: ProjectInput| {
                let iii = iii.clone();
                async move {
                    let file = compose_file(&iii, input.file.as_deref()).await?;
                    read_project(Path::new(&file))
                        .await
                        .map_err(|error| handler_error("PROJECT_READ_ERROR", error))
                }
            })
            .description(
                "Read the compose file as declared: namespace, engine endpoint, timeouts, and each container's source, version (with the version the compose lock resolved it to), start_after, environment keys and run script.",
            ),
        );
    }

    {
        let iii = iii.clone();
        iii.clone().register_function(
            "ade::compose::versions",
            RegisterFunction::new_async(move |input: VersionsInput| {
                let iii = iii.clone();
                async move { versions(&iii, input).await }
            })
            .description(
                "List registry versions, newest first, with their release channels: of a declared package container, or of a worker name on the default registry.",
            ),
        );
    }

    iii.register_function(
        "ade::compose::search",
        RegisterFunction::new_async(|input: SearchInput| async move {
            registry::search(&input.query)
                .await
                .map(|workers| SearchResult { workers })
                .map_err(|error| handler_error("REGISTRY_ERROR", error))
        })
        .description(
            "Search the worker registry by name for workers Compose can declare (engine workers are left out).",
        ),
    );

    iii.register_function(
        "ade::compose::inspect",
        RegisterFunction::new_async(|input: InspectInput| async move {
            Ok::<Inspection, Error>(inspect(&input).await)
        })
        .description(
            "Inspect a directory on this host: its iii.worker.yaml, whether a relative run command is built, other git checkouts of the same worker, or the workers inside a plain folder.",
        ),
    );

    {
        let iii = iii.clone();
        iii.clone().register_function(
            "ade::compose::container",
            RegisterFunction::new_async(move |input: ContainerInput| {
                let iii = iii.clone();
                async move {
                    let (_, source) = read_compose_file(&iii, input.file.as_deref()).await?;
                    read_entry(&source, &input.container)
                        .map_err(|error| coded_error("PROJECT_READ_ERROR", error))
                }
            })
            .description(
                "Read one container's declaration for editing: worker, version, start_after, env_file, environment (credential-like literals masked), run script, and config_override as YAML.",
            ),
        );
    }

    {
        let iii = iii.clone();
        iii.clone().register_function(
            "ade::compose::edit",
            RegisterFunction::new_async(move |input: EditInput| {
                let iii = iii.clone();
                async move { edit(&iii, input).await }
            })
            .description(
                "Change one container's worker path, run script, start_after, environment, or config_override. Merges with the declared entry (masked secrets keep their file values) and hands it to compose::add; returns the accepted compose operation.",
            ),
        );
    }
}

async fn versions(iii: &IIIClient, input: VersionsInput) -> Result<VersionsResult, Error> {
    let container_name = match (input.container, input.name) {
        (Some(container), _) => container,
        (None, Some(name)) => {
            let (host, bare) = registry::split_reference(&name)
                .map_err(|error| handler_error("INVALID_INPUT", error))?;
            let versions = registry::versions(&name)
                .await
                .map_err(|error| handler_error("REGISTRY_ERROR", error))?;
            return Ok(VersionsResult {
                reference: format!("{host}/{bare}"),
                container: bare,
                declared: None,
                versions,
            });
        }
        (None, None) => return Err(handler_error("INVALID_INPUT", "pass container or name")),
    };
    let file = compose_file(iii, input.file.as_deref()).await?;
    let declaration: ProjectDeclaration = read_project(Path::new(&file))
        .await
        .map_err(|error| handler_error("PROJECT_READ_ERROR", error))?;
    let container = declaration
        .containers
        .into_iter()
        .find(|c| c.name == container_name)
        .ok_or_else(|| {
            handler_error(
                "UNKNOWN_CONTAINER",
                format!("{container_name} is not declared"),
            )
        })?;
    if container.source != ContainerSource::Package {
        return Err(handler_error(
            "NOT_A_PACKAGE",
            format!("{container_name} runs from a local path"),
        ));
    }
    let versions = registry::versions(&container.worker_ref)
        .await
        .map_err(|error| handler_error("REGISTRY_ERROR", error))?;
    Ok(VersionsResult {
        container: container.name,
        reference: container.worker_ref,
        declared: container.version,
        versions,
    })
}

async fn edit(iii: &IIIClient, input: EditInput) -> Result<EditAccepted, Error> {
    let (file, source) = read_compose_file(iii, input.file.as_deref()).await?;
    let object =
        container_object(&source, &input).map_err(|error| coded_error("INVALID_EDIT", error))?;
    let mut payload = serde_json::json!({ "file": file, "workers": [object] });
    if let Some(operation_id) = &input.operation_id {
        payload["operation_id"] = serde_json::json!(operation_id);
    }
    let accepted = iii
        .call(compose_request(CallRequest {
            function_id: "compose::add".to_string(),
            payload,
            action: None,
            timeout_ms: Some(60_000),
        }))
        .await?;
    serde_json::from_value(accepted)
        .map_err(|error| handler_error("INVALID_COMPOSE_RESPONSE", error))
}
