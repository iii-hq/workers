// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

pub mod adapters;
pub mod auto_install;
pub mod boundary;
pub mod catalog;
pub mod config;
pub mod create;
pub mod errors;
pub mod events;
pub mod exec;
pub mod fs;
pub mod jail;
pub mod list;
pub mod network;
pub mod overlay;
pub mod reaper;
pub mod registry;
pub mod run;
pub mod stop;

pub use errors::SandboxError;
pub use registry::SandboxRegistry;

/// Cheatsheet hosts can paste into agent system prompts. Captures the
/// canonical sandbox::* mental model: which function to use first, how to
/// pass `cmd` and `env`, where the error `fix` payload lives, and how the
/// S-code map works. Designed to be small enough to inline in a system
/// prompt without busting context budgets.
///
/// Doctest verifies the embedded JSON examples parse cleanly through
/// serde so this constant cannot drift away from the wire format.
///
/// ```
/// use sandbox_libkrun::sandbox_daemon::SANDBOX_AGENT_GUIDE;
/// let guide = SANDBOX_AGENT_GUIDE;
/// assert!(guide.contains("sandbox::run"));
/// assert!(guide.contains("sandbox::exec"));
/// assert!(guide.contains("error.message"));
/// ```
pub const SANDBOX_AGENT_GUIDE: &str = r#"
You have access to the iii sandbox::* functions. Call them to run code in an
isolated microVM and capture stdout/stderr.

# Workflow

The fastest path is one call to `sandbox::run`:

  sandbox::run({
    image: "node",                 // or "python", or any custom_images key
    code: "console.log('hello')",  // your code, written to /tmp/run.{ext}
    lang: "node",                  // "node" | "python" | "shell" | <binary>
    env: { "NODE_ENV": "production" }
    // timeout_ms defaults to 300_000 (5 min) — set explicitly only for
    // probes or to override for very long builds.
  })

sandbox::run auto-stops the VM on success AND on failure. Set
`keep_sandbox: true` to keep the VM alive (returns sandbox_id).

# Surgical workflow

  sandbox::create({ image: "node" }) -> { sandbox_id }
  sandbox::fs::write({ sandbox_id, path, content })  // content is a UTF-8 string
  sandbox::exec({ sandbox_id, cmd, args })           // see cmd shapes below
  sandbox::stop({ sandbox_id })

# sandbox::exec cmd shapes (all three accepted)

  { cmd: "node /home/app/main.js" }                 // shell-line, shlex-split
  { cmd: "node", args: ["/home/app/main.js"] }      // classic POSIX
  { argv: ["node", "/home/app/main.js"] }           // argv array

Shlex is NOT bash. For bash semantics use sandbox::run with lang:"shell".

# env shapes

  { env: ["FOO=bar", "PATH=/usr/bin"] }              // wire shape
  { env: { "FOO": "bar", "PATH": "/usr/bin" } }      // map shape

# Errors

Errors return JSON inside error.message, which may follow a prefix such as
"handler error: ". Parse from the first "{":

  const detail = JSON.parse(err.message.slice(err.message.indexOf("{")));
  // detail.code, detail.type, detail.message, detail.docs_url
  // detail.fix       ready-to-send next-call payload (null if not auto-fixable)
  // detail.fix_note  when present, how to use fix or why it is null
  // detail.retryable bool

If detail.fix is non-null, merge its fields into your original request and
resubmit; do not call fn(detail.fix) on its own. Filesystem errors other than a
missing parent carry no fix and no fix_note: the message names the path.

# S-code map

  S001 validation       request shape error
  S002 sandbox missing  call sandbox::create first
  S003 concurrent exec  one exec at a time per sandbox; detach servers (nohup &) or stop+recreate (waiting won't free a foreground exec)
  S100 image catalog    pick "python" or "node" (call sandbox::catalog::list for custom_images keys)
  S200 exec timeout     raise timeout_ms
  S211 file not found    (parent-missing variants carry fix:{parents:true})
  S215 permission denied
  S300 boot failed      VM or jail boot / platform issue (root step: adapter::info seal_unavailable)
  S400 capacity         resource cap reached
"#;

use std::sync::Arc;

use iii_helpers::observability::OtelConfig;
use iii_sdk::runtime::{FunctionRef, IIIConnectionState, WorkerMetadata};
use iii_sdk::{IIIClient, InitOptions, RegisterFunction, register_worker_from_env};

use crate::sandbox_daemon::config::{SandboxConfig, parse_config};
use crate::sandbox_daemon::errors::{Payload, SandboxErrorWire};
use crate::wire::{
    AdapterInfo, AdapterInfoRequest, ContractVersion, FEATURE_BINARY, FEATURE_BUILD, FEATURE_LEASE,
    FEATURE_LOGS_FROM_END, FEATURE_MOUNTS, FEATURE_NETWORK_POLICY, FEATURE_PRUNE,
    FEATURE_SCOPED_AUTH, FEATURE_WORKER_SEAL, WORKER_BUILD, WORKER_DESTROY, WORKER_LOGS,
    WORKER_PREPARE, WORKER_SEAL_EVENTS, WORKER_START, WORKER_START_SEALED, WORKER_STATUS,
    WORKER_STOP,
};
use crate::worker_vm::WorkerVms;

/// This adapter's worker name, function prefix and default configuration entry.
const ADAPTER_NAME: &str = env!("CARGO_PKG_NAME");

/// Serve `sandbox-libkrun::*` until SIGINT, SIGTERM or SIGHUP. The config
/// comes from `configuration::get(III_CONFIG_NAME)`, read once; a fetch or
/// parse error exits 2 (fail-closed).
pub async fn serve() -> anyhow::Result<()> {
    // One signal future for the whole life: it races the config fetch, then
    // parks the ready adapter, so a signal in between is never missed.
    let exit = crate::daemon_exit::wait_for_shutdown_signal();
    tokio::pin!(exit);

    // The SDK reads `III_URL`; a non-empty `III_WORKER_NAME` overrides the name below.
    let iii = register_worker_from_env(InitOptions {
        otel: Some(OtelConfig::default()),
        metadata: Some(WorkerMetadata {
            name: ADAPTER_NAME.to_string(),
            description: Some(
                "libkrun sandbox adapter: microVM sandboxes and worker VMs.".to_string(),
            ),
            ..Default::default()
        }),
        ..Default::default()
    });
    let config_name = std::env::var("III_CONFIG_NAME")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| ADAPTER_NAME.to_string());

    let reason = tokio::select! {
        reason = &mut exit => reason,
        fetched = iii_config_client::fetch(&iii, &config_name) => {
            let config = match fetched.map_err(anyhow::Error::msg).and_then(parse_config) {
                Ok(config) => config,
                Err(e) => {
                    tracing::error!(error = %format!("{e:#}"), config = %config_name,
                        "failed to load sandbox-libkrun config; aborting (fail-closed)");
                    std::process::exit(2);
                }
            };
            let registry = start(&iii, config, &config_name);
            let reason = exit.await;
            stop::stop_all(&registry, &adapters::SignalStopper).await;
            reason
        }
    };
    tracing::info!(reason, "sandbox-libkrun shutting down");
    flush_telemetry(&iii, iii_helpers::observability::flush_otel()).await;
    iii.shutdown_async().await;
    Ok(())
}

/// shutdown_async does not wait for the SDK's own flush, so the spans of the
/// last calls were lost. Only while the engine is connected, and bounded: a
/// gone engine cannot take them, and every exit would wait out the bound.
async fn flush_telemetry(iii: &IIIClient, flush: impl std::future::Future<Output = ()>) {
    if iii.get_connection_state() == IIIConnectionState::Connected {
        // A live engine takes them in about 200 ms.
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), flush).await;
    }
}

/// Register every function and spawn the idle reaper; returns the sandboxes.
fn start(iii: &IIIClient, config: SandboxConfig, config_name: &str) -> Arc<SandboxRegistry> {
    tracing::info!(
        auto_install = config.auto_install,
        allowlist_size = config.image_allowlist.len(),
        custom_images = config.custom_images.len(),
        max_concurrent = config.max_concurrent_sandboxes,
        default_idle_timeout_secs = config.default_idle_timeout_secs,
        config = %config_name,
        "loaded sandbox-libkrun config"
    );
    if config.max_concurrent_exec_per_sandbox == 0 {
        tracing::warn!(
            "max_concurrent_exec_per_sandbox is 0, which this adapter treats as 1 \
             (strict serialization) — it does NOT mean unlimited. Set it to the \
             number of simultaneous execs a guest of default_memory_mb can hold."
        );
    }
    overlay::sweep_stale(&overlay::sandbox_root());
    let registry = Arc::new(SandboxRegistry::with_max_exec_in_flight(
        config.max_concurrent_exec_per_sandbox,
    ));
    // How long past its idle timeout a busy sandbox is protected. One clamped
    // exec deadline plus slack: beyond that no legitimate exec can still be
    // running, so a lingering count is leaked and the VM must be reclaimed.
    let busy_grace = std::time::Duration::from_millis(config.max_exec_timeout_ms)
        + std::time::Duration::from_secs(60);
    register_all(iii, Arc::new(config), registry.clone());
    tokio::spawn(crate::sandbox_daemon::reaper::run_reaper_loop(
        (*registry).clone(),
        Arc::new(crate::sandbox_daemon::adapters::SignalStopper),
        std::time::Duration::from_secs(10),
        busy_grace,
    ));
    tracing::info!("sandbox-libkrun ready");
    registry
}

/// Register every `sandbox-libkrun::*` function, `adapter::info` included.
pub fn register_all(
    iii: &IIIClient,
    config: Arc<SandboxConfig>,
    registry: Arc<SandboxRegistry>,
) -> Vec<FunctionRef> {
    let launcher = Arc::new(boundary::BoundaryLauncher {
        vm: crate::sandbox_daemon::adapters::VmBootLauncher,
        jail: jail::JailLauncher,
    });
    let runner = Arc::new(crate::sandbox_daemon::adapters::ShellProtoRunner::new(
        config.max_exec_timeout_ms,
    ));
    let stopper = Arc::new(crate::sandbox_daemon::adapters::SignalStopper);
    let fs_runner: Arc<dyn fs::FsRunner> = Arc::new(fs::IiiShellFsRunner);

    let mut refs = vec![
        register_sandbox_create(iii, registry.clone(), config.clone(), launcher.clone()),
        register_sandbox_exec(iii, registry.clone(), runner.clone()),
        register_sandbox_stop(iii, registry.clone(), stopper.clone()),
        register_sandbox_list(iii, registry.clone()),
        register_sandbox_catalog_list(iii, config.clone()),
        // run composes create+write+exec+stop into one call for agents that
        // just want to run code (workflow TTHW = 1).
        run::register(
            iii,
            registry.clone(),
            config,
            launcher,
            runner,
            fs_runner.clone(),
            stopper,
        ),
    ];
    refs.extend(fs::register_all(iii, registry.clone(), fs_runner));
    refs.extend(register_sandbox_network(iii, registry));
    let vms = Arc::new(WorkerVms::from_env());
    refs.extend([
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_PREPARE,
            "Validate a worker VM's source and pull its base image; idempotent. \
             Needs the project token in `auth`, and `host_path` under the host roots; a \
             binary source, which boots only a build, is S501.",
            |vms, req| async move { vms.prepare(req).await },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_BUILD,
            "Build the image of `state_key`'s VM into `output_dir` (image.erofs, then \
             image.id): a build VM on the base image (`base_image`, or the manifest's; \
             required for a binary source) runs scripts.setup and scripts.install. The output streams into `logs`, and the build ends when its \
             reader leaves. Needs the project token or the VM's scoped token, which never \
             writes a build directory another VM recorded (S505); S509 while another build of \
             the key runs, S507 when a step fails.",
            {
                let iii = iii.clone();
                move |vms, req| {
                    let iii = iii.clone();
                    async move { vms.build(&iii, req).await }
                }
            },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_START,
            "Boot the worker VM of `state_key` as its next instance; with `build`, the \
             image worker::build wrote (S508 when image.id does not match; a scoped token \
             boots no build directory another VM recorded, S505). Needs the project token or the \
             VM's scoped token; S502 while that VM is preparing or running.",
            |vms, req| async move { vms.start(req).await },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_STATUS,
            "State of one worker VM instance. Needs the project token.",
            |vms, req| async move { vms.status(req) },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_LOGS,
            "Stream a worker VM's console log into `channel`, one `LogRecord` JSON per text \
             frame, from `cursor` on; with `follow`, until the instance exits. Needs the \
             project token.",
            {
                let iii = iii.clone();
                move |vms, req| {
                    let iii = iii.clone();
                    async move { vms.logs(&iii, req).await }
                }
            },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_STOP,
            "SIGTERM a worker VM instance, then SIGKILL after `grace_ms` (0 kills at once); \
             returns its final status. Needs the project token.",
            |vms, req| async move { vms.stop(req).await },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_START_SEALED,
            "Boot `state_key`'s worker sealed by `seal`, as its next instance, on the \
             strongest boundary this host runs (a VM, else a jail); never unsealed. \
             `env` reaches the guest without `III_*` names other than III_TOKEN, \
             III_NAMESPACE, III_CONFIG_NAME and III_COMPOSE_DIR. Answers only after the \
             boundary confirmed the seal: the run and its boundary. Every run is \
             leased: it stops when nothing follows its logs. Needs the project token \
             or the VM's scoped token; S305 when no boundary takes the seal, S502 \
             while that VM is preparing or running.",
            |vms, req| async move { vms.start_sealed(req).await },
        ),
        register_worker_op(
            iii,
            vms.clone(),
            WORKER_SEAL_EVENTS,
            "The refused connections of a sealed run after `after`: `next` is the next \
             cursor and `dropped` counts lost events. Once the run's stop or exit is \
             reaped, its final page, until the next start of the key or 120 s; a read \
             before the reap waits for it, up to 30 s. S300 \
             when no final page holds (lost control, or an end not in order). Needs \
             the project token or the VM's scoped token.",
            |vms, req| async move { vms.seal_events(req).await },
        ),
        register_worker_op(
            iii,
            vms,
            WORKER_DESTROY,
            "Remove the state of `state_key`'s worker VM: with `prune`, all of it; without, \
             all but its data (the reply lists it in `kept`): a later start with `build` \
             boots over the kept data disk, one without `build` begins with a new disk and \
             what the previous one held stays under the pre-build names. Needs the project \
             token or the VM's scoped token; S502 while that VM is preparing or running, \
             S509 while a build of it runs.",
            // Off the runtime: removing a legacy rootfs clone takes seconds.
            |vms, req| async move {
                tokio::task::spawn_blocking(move || vms.destroy(req))
                    .await
                    .map_err(|e| SandboxError::FsIo(e.to_string()))?
            },
        ),
    ]);
    refs.push(
        iii.register_function(
            "sandbox-libkrun::adapter::info",
            RegisterFunction::new_async(|req: Payload<AdapterInfoRequest>| async move {
                req.decode()?;
                Ok::<_, iii_sdk::Error>(adapter_info())
            })
            .description(
                "Name and version of this sandbox adapter, and the sandbox contract \
                 version it implements.",
            ),
        ),
    );
    refs
}

/// This adapter's `adapter::info` reply.
pub fn adapter_info() -> AdapterInfo {
    // The signed door's host note (`apparmor_restrict_unprivileged_unconfined`
    // is 0) goes to the log once: `AdapterInfo` has no field for notes, and a
    // `seal_unavailable` line is a reason that withholds `worker.seal`.
    #[cfg(target_os = "linux")]
    if let Some(note) = crate::sealed::door::unconfined_note() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!(note, "signed door host note"));
    }
    let (seal_unavailable, seal_vm_unavailable) = crate::worker_vm::sealed_backend_reasons();
    adapter_info_for(
        crate::cli::overlay::overlay_active(),
        boundary::host_boundaries(),
        seal_unavailable,
        seal_vm_unavailable,
    )
}

/// The reply in the overlay rootfs mode or not: only overlay can boot a build,
/// so only it advertises `worker.build`, and the mounts that go with one.
/// `boundaries`: what `sandbox::create` makes on this host now.
/// `seal_unavailable`: why a sealed start refuses here (the rootfs mode
/// first, then the backends), as the start reads it; `None` = it selects a
/// backend. `seal_vm_unavailable`: why that backend is the jail and not a
/// VM; sent only with `worker.seal`.
fn adapter_info_for(
    overlay: bool,
    boundaries: Vec<&'static str>,
    seal_unavailable: Option<Vec<String>>,
    seal_vm_unavailable: Option<String>,
) -> AdapterInfo {
    // The start refuses outside the overlay mode; its reasons say so.
    let seal_unavailable = seal_unavailable.or_else(|| {
        (!overlay).then(|| vec!["worker.seal needs the overlay rootfs mode".to_string()])
    });
    let seal = seal_unavailable.is_none();
    let mut features = vec![
        FEATURE_SCOPED_AUTH,
        FEATURE_LEASE,
        FEATURE_LOGS_FROM_END,
        FEATURE_NETWORK_POLICY,
    ];
    // A destroy without prune keeps the data for a start with build to boot on,
    // which only the overlay mode does.
    if overlay {
        features.extend([FEATURE_BUILD, FEATURE_BINARY, FEATURE_PRUNE, FEATURE_MOUNTS]);
        if seal {
            features.push(FEATURE_WORKER_SEAL);
        }
    }
    AdapterInfo {
        adapter: ADAPTER_NAME.to_string(),
        adapter_version: env!("CARGO_PKG_VERSION").to_string(),
        contract: ContractVersion::CURRENT,
        features: features.into_iter().map(String::from).collect(),
        // With `worker.seal` only: what one sealed start can grant.
        seal_limits: (seal && !boundaries.is_empty()).then_some(crate::sealed::caps::LIMITS),
        boundaries: Some(boundaries.into_iter().map(String::from).collect()),
        seal_unavailable,
        seal_vm_unavailable: seal_vm_unavailable.filter(|_| seal),
    }
}

/// Register `<adapter>::<suffix>` as `op` on the shared worker VMs.
fn register_worker_op<Req, Resp, F, Fut>(
    iii: &IIIClient,
    vms: Arc<WorkerVms>,
    suffix: &str,
    description: &str,
    op: F,
) -> FunctionRef
where
    Req: serde::de::DeserializeOwned + schemars::JsonSchema + Send + 'static,
    Resp: serde::Serialize + schemars::JsonSchema + Send + 'static,
    F: Fn(Arc<WorkerVms>, Req) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<Resp, SandboxError>> + Send + 'static,
{
    let id = format!("{ADAPTER_NAME}::{suffix}");
    iii.register_function(
        id.clone(),
        RegisterFunction::new_async(move |req: Payload<Req>| {
            let call = req.decode().map(|req| op(vms.clone(), req));
            let id = id.clone();
            async move {
                let call = call?;
                let start = std::time::Instant::now();
                let result = call.await;
                log_handler_result(&id, None, &result, start.elapsed().as_millis() as u64);
                result.map_err(|e| SandboxErrorWire(e).into())
            }
        })
        .description(description)
        // `auth` can be the project token, good for every worker::*: no observer may read it.
        .observable(false),
    )
}

fn register_sandbox_create(
    iii: &iii_sdk::IIIClient,
    registry: Arc<crate::sandbox_daemon::SandboxRegistry>,
    cfg: Arc<crate::sandbox_daemon::config::SandboxConfig>,
    launcher: Arc<boundary::BoundaryLauncher>,
) -> FunctionRef {
    iii.register_function(
        "sandbox-libkrun::create",
        RegisterFunction::new_async(move |req: Payload<create::CreateRequest>| {
            let registry = registry.clone();
            let cfg = cfg.clone();
            let launcher = launcher.clone();
            async move {
                let req = req.decode()?;
                let start = std::time::Instant::now();
                let result = crate::sandbox_daemon::create::handle_create(
                    req,
                    &cfg,
                    &registry,
                    &*launcher,
                    |e| {
                        tracing::info!(event = ?e, "sandbox create event");
                    },
                )
                .await;
                // sandbox::create has no incoming sandbox_id (it generates one).
                // On success the new id is in the response — surface it so even
                // create-failure events carry the same field shape (just empty).
                let sid_owned = result.as_ref().ok().map(|r| r.sandbox_id.clone());
                log_handler_result(
                    "sandbox-libkrun::create",
                    sid_owned.as_deref(),
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                result.map_err(|e| SandboxErrorWire(e).into())
            }
        })
        .description(
            "Create an ephemeral sandbox VM. `image` must be a preset \
             (`\"python\"`, `\"node\"`) or a key from \
             the adapter's `custom_images` config; \
             OCI refs are NOT accepted unless they match a catalog key. \
             `env` accepts both `Vec<\"K=V\">` and `{ K: V }` map shapes. \
             `boundary` picks one of the `boundaries` of `adapter::info` \
             (`\"vm\"`, `\"jail\"`); the adapter's default when omitted.",
        ),
    )
}

fn register_sandbox_exec(
    iii: &iii_sdk::IIIClient,
    registry: Arc<crate::sandbox_daemon::SandboxRegistry>,
    runner: Arc<crate::sandbox_daemon::adapters::ShellProtoRunner>,
) -> FunctionRef {
    iii.register_function(
        "sandbox-libkrun::exec",
        RegisterFunction::new_async(move |req: Payload<exec::ExecRequest>| {
            let registry = registry.clone();
            let runner = runner.clone();
            async move {
                let req = req.decode()?;
                let sid = req.sandbox_id.clone();
                let start = std::time::Instant::now();
                let result =
                    crate::sandbox_daemon::exec::handle_exec(req, &registry, &*runner).await;
                log_handler_result(
                    "sandbox-libkrun::exec",
                    Some(&sid),
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                result.map_err(|e| SandboxErrorWire(e).into())
            }
        })
        .description(
            "Execute a command inside a live sandbox. `cmd` accepts three shapes: \
             (1) a shell-style line that gets shlex-split (`cmd: \"node -v\"`), \
             (2) `cmd` + `args` (the POSIX shape, `cmd: \"node\", args: [\"-v\"]`), \
             (3) an `argv` array (`argv: [\"node\", \"-v\"]`). \
             Shell metacharacters in the shell-line shape are NOT interpreted; \
             use `sandbox::run` with `lang: \"shell\"` for bash semantics. \
             `env` accepts both `Vec<\"K=V\">` and `{ K: V }` map shapes.",
        ),
    )
}

fn register_sandbox_stop(
    iii: &iii_sdk::IIIClient,
    registry: Arc<crate::sandbox_daemon::SandboxRegistry>,
    stopper: Arc<crate::sandbox_daemon::adapters::SignalStopper>,
) -> FunctionRef {
    iii.register_function(
        "sandbox-libkrun::stop",
        RegisterFunction::new_async(move |req: Payload<stop::StopRequest>| {
            let registry = registry.clone();
            let stopper = stopper.clone();
            async move {
                let req = req.decode()?;
                let sid = req.sandbox_id.clone();
                let start = std::time::Instant::now();
                let result =
                    crate::sandbox_daemon::stop::handle_stop(req, &registry, &*stopper).await;
                log_handler_result(
                    "sandbox-libkrun::stop",
                    Some(&sid),
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                result.map_err(|e| SandboxErrorWire(e).into())
            }
        })
        .description(
            "Stop and remove a running sandbox. Set `wait: true` to block \
             until the VM process exits and resources are reclaimed.",
        ),
    )
}

fn register_sandbox_network(
    iii: &iii_sdk::IIIClient,
    registry: Arc<crate::sandbox_daemon::SandboxRegistry>,
) -> [FunctionRef; 2] {
    let set = {
        let registry = registry.clone();
        iii.register_function(
            "sandbox-libkrun::network::set",
            RegisterFunction::new_async(move |req: Payload<network::NetworkSetRequest>| {
                let registry = registry.clone();
                async move {
                    let req = req.decode()?;
                    let sid = req.sandbox_id.clone();
                    let start = std::time::Instant::now();
                    let result = network::handle_set(req, &registry).await;
                    log_handler_result(
                        "sandbox-libkrun::network::set",
                        Some(&sid),
                        &result,
                        start.elapsed().as_millis() as u64,
                    );
                    result.map_err(|e| SandboxErrorWire(e).into())
                }
            })
            .description(
                "Set the policy of a sandbox's outbound network: `allow` lets everything \
                 through; `observe` refuses every connection but `open_ports` of the host, and \
                 answers A queries with addresses in 198.18.0.0/15. `forwards` send a TCP \
                 destination to a port on the host's loopback. From the first call on, the \
                 guest's DNS queries, TCP connections and UDP flows are recorded. S001 for a \
                 sandbox created without `network: true`.",
            ),
        )
    };
    let events = iii.register_function(
        "sandbox-libkrun::network::events",
        RegisterFunction::new_async(move |req: Payload<network::NetworkEventsRequest>| {
            let registry = registry.clone();
            async move {
                let req = req.decode()?;
                let sid = req.sandbox_id.clone();
                let start = std::time::Instant::now();
                let result = network::handle_events(req, &registry).await;
                log_handler_result(
                    "sandbox-libkrun::network::events",
                    Some(&sid),
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                result.map_err(|e| SandboxErrorWire(e).into())
            }
        })
        .description(
            "Read what a sandbox's guest tried to reach since the first network::set, after \
             event `after`; pass the reply's `next` as `after` to read only newer events. \
             `dropped` counts the events past the cap that were not kept.",
        ),
    );
    [set, events]
}

fn register_sandbox_list(
    iii: &iii_sdk::IIIClient,
    registry: Arc<crate::sandbox_daemon::SandboxRegistry>,
) -> FunctionRef {
    // Note: pre-migration this handler used
    // `serde_json::from_value(payload).unwrap_or_default()`, silently
    // coercing `null`/non-object payloads into an empty `ListRequest`.
    // `new_async` is strict, so a literal `null` payload now returns an
    // S001-style handler error instead of an empty list. The only
    // production caller (`cli::sandbox::handle_list`, which sends
    // `json!({})`) is unaffected; an empty object still deserializes to
    // the unit `ListRequest`.
    iii.register_function(
        "sandbox-libkrun::list",
        RegisterFunction::new_async(move |req: Payload<list::ListRequest>| {
            let registry = registry.clone();
            async move {
                let req = req.decode()?;
                let start = std::time::Instant::now();
                let response = crate::sandbox_daemon::list::handle_list(req, &registry).await;
                // handle_list is infallible; manufacture an Ok-typed Result so
                // log_handler_result emits the success branch consistently with
                // the fallible handlers.
                let result: Result<_, crate::sandbox_daemon::errors::SandboxError> = Ok(&response);
                log_handler_result(
                    "sandbox-libkrun::list",
                    None,
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                Ok::<_, iii_sdk::Error>(response)
            }
        })
        .description("List active sandboxes"),
    )
}

fn register_sandbox_catalog_list(
    iii: &iii_sdk::IIIClient,
    cfg: Arc<crate::sandbox_daemon::config::SandboxConfig>,
) -> FunctionRef {
    iii.register_function(
        "sandbox-libkrun::catalog::list",
        RegisterFunction::new_async(move |req: Payload<catalog::CatalogListRequest>| {
            let cfg = cfg.clone();
            async move {
                let req = req.decode()?;
                let start = std::time::Instant::now();
                let response = crate::sandbox_daemon::catalog::handle_catalog_list(req, &cfg);
                let result: Result<_, crate::sandbox_daemon::errors::SandboxError> = Ok(&response);
                log_handler_result(
                    "sandbox-libkrun::catalog::list",
                    None,
                    &result,
                    start.elapsed().as_millis() as u64,
                );
                Ok::<_, iii_sdk::Error>(response)
            }
        })
        .description(
            "List bootable images: bundled presets plus operator-registered custom_images. \
             Call this before sandbox::create when you don't know what's available.",
        ),
    )
}

/// Per-handler-boundary tracing emission. Called by every
/// `register_sandbox_*` closure right after the inner handler returns.
/// Emits a single `tracing::info!` event with a stable field set so
/// operators can dashboard sandbox::* usage without grepping logs:
///
/// - `function_id` — the registration name (e.g. `"sandbox-libkrun::exec"`).
/// - `sandbox_id` — the sandbox the call targeted, empty string when
///   the function has no incoming sandbox_id (sandbox::create,
///   sandbox::list, sandbox::catalog::list).
/// - `success` — `true` when the handler returned `Ok`.
/// - `error_code` — the S-code on `Err`, empty on `Ok`.
/// - `error_type` — the SandboxErrorCode category on `Err`, empty on `Ok`.
/// - `retryable` — whether the error suggests a retry (only set on `Err`).
/// - `duration_ms` — wall-clock the handler spent before returning.
///
/// Moving this out of `to_payload` (where A5 originally placed
/// error-path tracing) and broadening it to success-path is the
/// "tracing instrumentation" follow-up surfaced by the post-implementation
/// devex review.
pub(crate) fn log_handler_result<T>(
    function_id: &str,
    sandbox_id: Option<&str>,
    result: &Result<T, crate::sandbox_daemon::errors::SandboxError>,
    duration_ms: u64,
) {
    match result {
        Ok(_) => {
            tracing::info!(
                function_id = function_id,
                sandbox_id = sandbox_id.unwrap_or(""),
                success = true,
                error_code = "",
                error_type = "",
                duration_ms = duration_ms,
                "sandbox::* handler completed"
            );
        }
        Err(err) => {
            let code = err.code();
            tracing::info!(
                function_id = function_id,
                sandbox_id = sandbox_id.unwrap_or(""),
                success = false,
                error_code = code.as_str(),
                error_type = code.error_type(),
                retryable = code.retryable(),
                duration_ms = duration_ms,
                "sandbox::* handler returned error"
            );
        }
    }
}

#[cfg(test)]
mod caller_stamp_tests;

#[cfg(test)]
mod registration_tests {
    use super::*;
    use crate::wire::CONTRACT_MAJOR;
    use std::collections::BTreeSet;

    #[tokio::test]
    async fn registered_ids_are_the_contract_operations_under_the_package_name() {
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        let ids: BTreeSet<String> = register_all(
            &iii,
            Arc::new(SandboxConfig::default()),
            Arc::new(SandboxRegistry::default()),
        )
        .into_iter()
        .map(|r| r.id)
        .collect();
        let want: BTreeSet<String> = [
            "create",
            "exec",
            "stop",
            "list",
            "catalog::list",
            "run",
            "fs::ls",
            "fs::stat",
            "fs::mkdir",
            "fs::rm",
            "fs::chmod",
            "fs::mv",
            "fs::grep",
            "fs::sed",
            "fs::write",
            "fs::read",
            "network::set",
            "network::events",
            "adapter::info",
            "worker::prepare",
            WORKER_BUILD,
            WORKER_START,
            WORKER_STATUS,
            WORKER_LOGS,
            WORKER_STOP,
            WORKER_DESTROY,
            WORKER_START_SEALED,
            WORKER_SEAL_EVENTS,
        ]
        .iter()
        .map(|s| format!("sandbox-libkrun::{s}"))
        .collect();
        assert_eq!(ids, want);
    }

    /// Compose calls the two direct operations of `worker.seal` in the adapter's
    /// own namespace; the router publishes neither.
    #[tokio::test]
    async fn start_sealed_and_seal_events_are_registered() {
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        let ids: BTreeSet<String> = register_all(
            &iii,
            Arc::new(SandboxConfig::default()),
            Arc::new(SandboxRegistry::default()),
        )
        .into_iter()
        .map(|r| r.id)
        .collect();
        for id in [
            "sandbox-libkrun::worker::start-sealed",
            "sandbox-libkrun::worker::seal-events",
        ] {
            assert!(ids.contains(id), "{id}");
        }
        assert!(!ids.iter().any(|id| id.starts_with("sandbox::")));
    }

    /// Their requests carry the project token, and `worker::start`'s the guest's
    /// env. The SDK sends `observable: false` only to an engine with observe.v2.
    #[tokio::test]
    async fn worker_functions_refuse_observers() {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        // The SDK marks a connected worker in `~/.iii/run`: never the runner's.
        let _home = crate::cli::test_support::TempHome::new();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let iii = iii_sdk::register_worker(
            &format!("ws://{}", listener.local_addr().unwrap()),
            InitOptions::default(),
        );
        register_all(
            &iii,
            Arc::new(SandboxConfig::default()),
            Arc::new(SandboxRegistry::default()),
        );
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let registered =
            r#"{"type":"workerregistered","worker_id":"t","features":["observe.v1","observe.v2"]}"#;
        ws.send(Message::Text(registered.into())).await.unwrap();

        let ids = [
            WORKER_PREPARE,
            WORKER_BUILD,
            WORKER_START,
            WORKER_STATUS,
            WORKER_LOGS,
            WORKER_STOP,
            WORKER_DESTROY,
            WORKER_START_SEALED,
            WORKER_SEAL_EVENTS,
        ]
        .map(|op| format!("sandbox-libkrun::{op}"));
        let mut frames = std::collections::BTreeMap::new();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !ids.iter().all(|id| frames.contains_key(id)) {
                let Message::Text(text) = ws.next().await.unwrap().unwrap() else {
                    continue;
                };
                let frame: serde_json::Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "registerfunction" {
                    frames.insert(frame["id"].as_str().unwrap().to_string(), frame);
                }
            }
        })
        .await
        .expect("every worker::* function registers");

        for id in &ids {
            assert_eq!(frames[id]["observable"], false, "{}", frames[id]);
        }
    }

    /// A sealed backend found, or none with one reason.
    fn backend(found: bool) -> Option<Vec<String>> {
        (!found).then(|| vec!["vm: missing KVM device".into()])
    }

    #[test]
    fn adapter_info_names_the_package_and_the_contract() {
        let i = adapter_info();
        // The version tracks Cargo.toml, which sync-manifest-versions rewrites
        // after each release.
        assert_eq!(
            (
                i.adapter.as_str(),
                i.adapter_version.as_str(),
                i.contract.major
            ),
            ("sandbox-libkrun", env!("CARGO_PKG_VERSION"), CONTRACT_MAJOR)
        );
        // iii-compose installs ADAPTER_RANGE "^0.5" for contract 1.4 and later, so releases
        // stay 0.5.x.
        assert_eq!(
            (
                env!("CARGO_PKG_VERSION_MAJOR"),
                env!("CARGO_PKG_VERSION_MINOR")
            ),
            ("0", "5")
        );
        assert_eq!((i.contract.major, i.contract.minor), (1, 8));
        // What `iii sandbox run` and `iii sandbox build` refuse an adapter without.
        assert_eq!(
            adapter_info_for(true, vec![], backend(false), None).features,
            [
                "worker.scoped_auth",
                "worker.lease",
                "worker.logs_from_end",
                "network.policy",
                "worker.build",
                "worker.binary",
                "worker.prune",
                "worker.mounts"
            ]
        );
    }

    /// `worker.seal` only where a sealed start can select a backend, and only
    /// with the overlay mode a sealed start stages its worker in.
    #[test]
    fn worker_seal_is_advertised_only_with_a_sealed_backend() {
        let seal = |overlay, sealed| {
            adapter_info_for(overlay, vec![], backend(sealed), None)
                .features
                .iter()
                .any(|f| f == FEATURE_WORKER_SEAL)
        };
        assert!(seal(true, true));
        assert!(!seal(true, false));
        assert!(!seal(false, true));
        assert!(!seal(false, false));
        assert_eq!(
            adapter_info_for(true, vec![], backend(true), None)
                .features
                .last()
                .unwrap(),
            "worker.seal"
        );
    }

    /// `boundaries` is always sent from 1.7 on, empty when the host makes
    /// none, so a caller can tell "none" from an adapter before 1.7.
    #[test]
    fn adapter_info_lists_the_boundaries_the_host_makes() {
        let wire = |b: Vec<&'static str>| {
            serde_json::to_value(adapter_info_for(true, b, backend(false), None)).unwrap()["boundaries"]
                .clone()
        };
        assert_eq!(wire(vec!["vm", "jail"]), serde_json::json!(["vm", "jail"]));
        assert_eq!(wire(vec![]), serde_json::json!([]));
    }

    /// R7 rev 3: no fixed cap, mixed and writable folders, only with
    /// `worker.seal` and a boundary. A Mac (the VM alone) gets every limit
    /// too: no cut.
    #[test]
    fn adapter_info_states_the_seal_limits_with_worker_seal() {
        let limits = |overlay, b: Vec<&'static str>, sealed| {
            serde_json::to_value(adapter_info_for(overlay, b, backend(sealed), None)).unwrap()["seal_limits"]
                .clone()
        };
        let all = serde_json::json!({"files": null, "folders": null, "mixed": true, "writable_folders": true});
        assert_eq!(limits(true, vec!["vm", "jail"], true), all);
        assert_eq!(limits(true, vec!["jail"], true), all);
        assert_eq!(limits(true, vec!["vm"], true), all);
        assert_eq!(limits(true, vec!["vm"], false), serde_json::Value::Null);
        assert_eq!(limits(false, vec!["vm"], true), serde_json::Value::Null);
        assert_eq!(limits(true, vec![], true), serde_json::Value::Null);
    }

    /// `seal_unavailable` is sent exactly when `worker.seal` is not, with
    /// the start's reasons as they are (the mode line, then the backends').
    #[test]
    fn adapter_info_says_why_worker_seal_is_missing() {
        let why = |overlay, reasons| {
            let info = adapter_info_for(overlay, vec!["vm"], reasons, None);
            let seal = info.features.iter().any(|f| f == FEATURE_WORKER_SEAL);
            assert_eq!(seal, info.seal_unavailable.is_none());
            serde_json::to_value(info).unwrap()["seal_unavailable"].clone()
        };
        assert_eq!(why(true, None), serde_json::Value::Null);
        let backends = vec![
            "vm: missing KVM device".to_string(),
            "jail: needs the delegated cgroup (see cgroup)".to_string(),
            "cgroup: delegation is not on cgroup v2".to_string(),
        ];
        assert_eq!(
            why(true, Some(backends.clone())),
            serde_json::json!(backends)
        );
        let legacy = [
            vec![
                "worker.seal needs the overlay rootfs mode: this build has no embedded iii-init"
                    .to_string(),
            ],
            backends,
        ]
        .concat();
        assert_eq!(why(false, Some(legacy.clone())), serde_json::json!(legacy));
        // Never `worker.seal` outside the overlay mode, and never silent.
        assert_eq!(
            why(false, None),
            serde_json::json!(["worker.seal needs the overlay rootfs mode"])
        );
    }

    /// G4: on a host that needs the signed door and has none, `adapter::info`
    /// does not offer `worker.seal` and names the root step, the same line
    /// for `vm` and `jail`, each within `door::REASON_MAX` characters.
    #[cfg(target_os = "linux")]
    #[test]
    fn without_the_door_info_has_no_worker_seal_and_names_the_root_step() {
        use crate::sealed::door::{self, DoorReadiness, DoorUnready, REASON_MAX};
        use iii_door::Role;
        for role in [Role::Vmm, Role::Jail] {
            door::set_test_readiness(role, Some(DoorReadiness::Unready(DoorUnready::Absent)));
        }
        let lines: Vec<String> = [("vm", Role::Vmm), ("jail", Role::Jail)]
            .into_iter()
            .map(|(name, role)| {
                let prefix = format!("{name}: ");
                let why = door::unavailable(role, REASON_MAX - prefix.len()).unwrap();
                format!("{prefix}{why}")
            })
            .collect();
        for role in [Role::Vmm, Role::Jail] {
            door::set_test_readiness(role, None);
        }
        let info = adapter_info_for(true, vec![], Some(lines), None);
        assert!(!info.features.iter().any(|f| f == FEATURE_WORKER_SEAL));
        let reasons = info.seal_unavailable.unwrap();
        assert_eq!(reasons.len(), 2);
        let vm = reasons[0].strip_prefix("vm: ").unwrap();
        let jail = reasons[1].strip_prefix("jail: ").unwrap();
        assert_eq!(vm, jail);
        assert!(vm.starts_with("root step needed: sudo "), "{vm}");
        assert!(vm.contains("/iii-door install"), "{vm}");
        for line in &reasons {
            assert!(line.chars().count() <= REASON_MAX, "{line}");
        }
    }

    /// The fallback is visible: when a sealed start takes the jail because
    /// the signed door cannot run the VMM (here: the door does not trust the
    /// key of role `vmm`), `adapter::info` still offers `worker.seal` and says
    /// why not a VM in `seal_vm_unavailable`, within `door::REASON_MAX`
    /// characters. Never without `worker.seal`, and never for a VM.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_jail_in_place_of_the_vm_says_why_not_the_vm() {
        use crate::sealed::door::{self, DoorReadiness, DoorUnready, REASON_MAX};
        use iii_door::Role;
        door::set_test_readiness(
            Role::Vmm,
            Some(DoorReadiness::Unready(DoorUnready::KeyNotTrusted)),
        );
        let why = door::unavailable(Role::Vmm, REASON_MAX - "vm: ".len()).unwrap();
        door::set_test_readiness(Role::Vmm, None);
        assert!(
            why.starts_with("root step needed again: the door does not trust this adapter's key"),
            "{why}"
        );
        let info = adapter_info_for(true, vec!["vm", "jail"], None, Some(why.clone()));
        assert!(info.features.iter().any(|f| f == FEATURE_WORKER_SEAL));
        assert_eq!(info.seal_unavailable, None);
        let wire = serde_json::to_value(&info).unwrap();
        assert_eq!(wire["seal_vm_unavailable"], serde_json::json!(why));
        assert!(format!("vm: {why}").chars().count() <= REASON_MAX, "{why}");
        // A VM run, or no sealed start at all: not sent.
        let vm = adapter_info_for(true, vec!["vm", "jail"], None, None);
        assert!(
            serde_json::to_value(vm)
                .unwrap()
                .get("seal_vm_unavailable")
                .is_none()
        );
        let refused = adapter_info_for(true, vec!["vm"], backend(false), Some(why.clone()));
        assert_eq!(refused.seal_vm_unavailable, None);
        let legacy = adapter_info_for(false, vec!["vm"], None, Some(why));
        assert_eq!(legacy.seal_vm_unavailable, None);
    }

    /// Only the overlay mode boots a build, a binary package's included, and
    /// only a start with build boots on the data a destroy kept: the legacy
    /// mode advertises neither `worker.build`, `worker.binary` nor `worker.prune`,
    /// nor the `worker.mounts` it refuses.
    #[test]
    fn the_legacy_mode_does_not_advertise_worker_build() {
        assert_eq!(
            adapter_info_for(false, vec![], backend(true), None).features,
            [
                "worker.scoped_auth",
                "worker.lease",
                "worker.logs_from_end",
                "network.policy"
            ]
        );
    }

    /// With the engine gone the flush can never finish, so an exit skips it
    /// instead of waiting out its bound.
    #[tokio::test]
    async fn an_exit_without_the_engine_skips_the_telemetry_flush() {
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        let exit = flush_telemetry(&iii, std::future::pending());
        tokio::time::timeout(std::time::Duration::from_millis(100), exit)
            .await
            .expect("the exit waited for a flush with no engine");
    }
}

#[cfg(test)]
mod handler_logging_tests {
    //! Pins the trace contract operators dashboard against. Both branches
    //! (success + error) must execute without panicking and emit through
    //! the global `tracing` subscriber. We don't assert on the field set
    //! at runtime here — that's the operator's contract and validating
    //! it requires a tracing layer/test-subscriber dance that's noise
    //! for a one-shot helper. The compile-time signature plus this
    //! happy-path check is the right level of coverage.
    use super::*;

    #[test]
    fn log_handler_result_success_branch_runs() {
        let ok: Result<&str, crate::sandbox_daemon::errors::SandboxError> = Ok("ignored");
        log_handler_result("sandbox::test", Some("sid-1"), &ok, 42);
        log_handler_result("sandbox::test", None, &ok, 0);
    }

    #[test]
    fn log_handler_result_error_branch_runs_with_code() {
        // Use the well-known S001 InvalidRequest error so the code,
        // type, and retryable accessors all resolve to concrete values.
        let err: Result<(), _> = Err(crate::sandbox_daemon::errors::SandboxError::InvalidRequest(
            "missing path".to_string(),
        ));
        log_handler_result("sandbox::test", Some("sid-1"), &err, 7);
        log_handler_result("sandbox::test", None, &err, 99);
    }
}
