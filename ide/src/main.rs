use anyhow::{Context, Result};
use clap::Parser;
use iii_helpers::observability::OtelConfig;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, RegisterFunction, register_worker};
use serde_json::Value;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

mod background;
mod calls;
mod code;
mod config;
mod configuration;
mod events;
mod exec;
mod exec_dispatch;
mod filesystem_access;
mod fs;
mod functions;
mod git_events;
mod job_events;
mod jobs;
mod kept_secrets;
mod observed;
mod path;
mod pty;
mod quiet_git;
mod repository;
mod scode;
mod target;
mod telemetry;
mod turn_events;
mod turn_observe;
mod turn_snapshot;
mod turns;
mod ui;
mod ui_state;
mod worktree;
mod worktree_follow;

use configuration::AppState;
use functions::types::{KillRequest, StatusRequest};

#[derive(Parser, Debug)]
#[command(
    name = "ide",
    version,
    about = "Unix shell execution worker for iii agents"
)]
struct Cli {
    /// Seed config registered as `initial_value` with the `configuration` worker
    /// on first registration. Defaults to ./config.yaml. The live value from the
    /// configuration worker takes precedence once an entry exists.
    #[arg(long, default_value = "./config.yaml")]
    config: String,

    /// WebSocket URL of the iii engine. Also read from the III_URL env var.
    /// The worker retries the connection forever (2s backoff); when the engine
    /// is unreachable at boot, a single loud error from the pre-connect probe
    /// says so.
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
}

/// Host/port of a ws(s):// engine URL, for the pre-connect probe. `None` when
/// the URL does not parse or has no host; `port_or_known_default` maps
/// ws→80 / wss→443 when no explicit port is given.
fn ws_host_port(url_str: &str) -> Option<(String, u16)> {
    let u = url::Url::parse(url_str).ok()?;
    // host_str keeps IPv6 brackets ("[::1]"), which ToSocketAddrs rejects.
    let host = u.host_str()?.trim_matches(['[', ']']).to_string();
    let port = u.port_or_known_default()?;
    Some((host, port))
}

/// One loud, actionable ERROR when the engine is unreachable, BEFORE the SDK's
/// silent infinite 2s-backoff reconnect loop makes the failure look quiet.
/// Runs DETACHED (spawned thread): it only logs, never gates boot, so neither
/// the synchronous DNS lookup (unbounded — system resolver) nor the 2s TCP
/// connect attempts can delay startup. Never fails fast — supervised
/// deployments rely on the SDK retry. Parse/resolve failures just skip the
/// probe: the SDK is the authority on what URLs it accepts. Log lines carry
/// host:port, not the raw URL — a wss:// URL can embed credentials.
fn probe_engine_reachable(url_str: &str) {
    let Some((host, port)) = ws_host_port(url_str) else {
        tracing::warn!("could not parse engine URL; skipping reachability probe");
        return;
    };
    std::thread::spawn(move || {
        use std::net::{TcpStream, ToSocketAddrs};
        let addrs = match (host.as_str(), port).to_socket_addrs() {
            Ok(a) => a.collect::<Vec<_>>(),
            Err(e) => {
                tracing::warn!(host = %host, port, error = %e, "engine host did not resolve");
                return;
            }
        };
        let reachable = addrs
            .iter()
            .take(2)
            .any(|a| TcpStream::connect_timeout(a, std::time::Duration::from_secs(2)).is_ok());
        if !reachable {
            tracing::error!(
                host = %host,
                port,
                "engine unreachable at {host}:{port} — is the iii engine running? Set --url \
                 or the III_URL env var if it listens elsewhere. Continuing to retry in the \
                 background every 2s."
            );
        }
    });
}

/// Identify this worker to the engine as `ide` (name, runtime, version, pid)
/// so it appears as `ide` in `engine::workers::list` and the `worker`
/// lifecycle stream — not the default `Host:<pid>` identity. Console surfaces
/// gate the working-directory picker on this name, mirroring `approval-gate`.
fn worker_metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: "ide".to_string(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        telemetry: None,
        ..WorkerMetadata::default()
    }
}

/// JSON Schema for a typed request/response struct, attached to a `Value`
/// handler via `request_format`/`response_format` so the engine publishes the
/// full contract while the handler keeps its legacy `S210` deserialization.
fn schema_value<T: schemars::JsonSchema>() -> Value {
    let root = schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<T>();
    serde_json::to_value(root).expect("schema serializes")
}

/// Raises the soft open-file limit, which every command this worker runs
/// inherits. macOS hands processes started from a terminal a soft limit of 256,
/// which a Rust build or test run exhausts, and the engine's own raise does not
/// reach the workers Compose starts.
#[cfg(unix)]
fn raise_nofile_limit() {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit only read and write the owned struct.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return;
    }
    let Some(target) = nofile_target(lim.rlim_cur, lim.rlim_max) else {
        return;
    };
    let raised = libc::rlimit {
        rlim_cur: target,
        ..lim
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
        tracing::info!(from = lim.rlim_cur, to = target, "raised open file limit");
    } else {
        tracing::warn!(
            limit = lim.rlim_cur,
            error = %std::io::Error::last_os_error(),
            "could not raise open file limit; commands may hit EMFILE"
        );
    }
}

/// The soft limit to raise to, or `None` when it is already there. macOS caps at
/// `OPEN_MAX` (10240), the value setrlimit(2) documents as always accepted there.
/// Elsewhere the target stops short of the hard limit, which can be a billion in
/// a container, because some programs loop over every possible descriptor.
#[cfg(unix)]
fn nofile_target(soft: libc::rlim_t, hard: libc::rlim_t) -> Option<libc::rlim_t> {
    let cap = if cfg!(target_os = "macos") {
        10_240
    } else {
        65_536
    };
    let target = hard.min(cap);
    (soft < target).then_some(target)
}

/// Logs what `filter` asks for, without the websocket library's own lines
/// and the terminal library's, which stay off whatever it says: the first are
/// whole messages, the second a command line that did not start.
fn log_subscriber(filter: EnvFilter) -> impl tracing::Subscriber + Send + Sync {
    let no_websocket = filter_fn(|meta| {
        let library = meta.target().split("::").next();
        !matches!(
            library,
            Some("tungstenite" | "tokio_tungstenite" | "portable_pty")
        )
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .finish()
        .with(no_websocket)
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    log_subscriber(filter).init();

    #[cfg(unix)]
    raise_nofile_limit();

    let cli = Cli::parse();
    tracing::info!(url = %cli.url, seed_config = %cli.config, "connecting to IIIClient engine");
    probe_engine_reachable(&cli.url);

    let iii = register_worker(
        &cli.url,
        InitOptions {
            otel: Some(OtelConfig::default()),
            metadata: Some(worker_metadata()),
            ..Default::default()
        },
    );

    // Build the per-call metric instruments once (and register the
    // shell.jobs.running observable gauge) now that the OTel meter provider is
    // installed. Idempotent and a silent no-op when no collector is attached.
    telemetry::init();

    // Seed policy: a MISSING file is the zero-config path (warn + fall through
    // to the stored value or built-in seed), and so is a FOREIGN file — one
    // with no shell keys at all, like the engine's project roster that
    // `./config.yaml` resolves to in a managed install (MOT-4252). A file
    // that is shell-shaped but fails to parse (or carries removed keys)
    // aborts boot: on first registration the fallback would silently replace
    // the operator's intended policy with the permissive dev seed —
    // fail-open — and with 0.7.0's removed-key rejection every un-migrated
    // 0.6.x config file hits exactly this path. Mirrors the stored-value
    // story: reject loudly, never degrade to a wider policy.
    let seed = match config::ShellConfig::load_seed_file(&cli.config) {
        Ok(config::SeedFile::Seed(cfg)) => {
            tracing::info!(path = %cli.config, "loaded seed config for initial registration");
            Some(*cfg)
        }
        Ok(config::SeedFile::Missing) => {
            tracing::warn!(path = %cli.config, "no --config seed file; using the stored configuration value if present, else the built-in zero-config default");
            None
        }
        Ok(config::SeedFile::Foreign { keys }) => {
            tracing::warn!(
                path = %cli.config,
                keys = %keys.join(", "),
                "--config file has no shell config keys (managed installs resolve \
                 ./config.yaml to the engine's project roster); ignoring it — using the \
                 stored configuration value if present, else the built-in zero-config default"
            );
            None
        }
        Err(e) => {
            anyhow::bail!(
                "--config seed {} exists but failed to parse: {e}. Refusing to boot: falling \
                 back would seed the permissive built-in default in place of the intended \
                 policy. Fix the file (see the migration hint above) or remove it to opt \
                 into the zero-config default.",
                cli.config
            );
        }
    };

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering shell configuration schema")?;

    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading shell configuration")?;

    // The engine answered, so the SDK's tracer provider is in place.
    iii_quiet_traces::install(&pty::TERMINALS_OWN);

    let runtime = configuration::build_runtime(&cfg, &iii)
        .map_err(anyhow::Error::msg)
        .context("building initial shell runtime")?;

    // ONE advisory reminder at boot (not per-reload): an operator might mistake
    // the exec denylist for a hard boundary. It is advisory regex over
    // argv.join(" "); the real security boundary is the sandbox backend.
    if !runtime.config.denylist_patterns.is_empty() {
        tracing::warn!(
            target: "sandbox",
            count = runtime.config.denylist_patterns.len(),
            "exec denylist is ADVISORY: regex matched against argv.join(\" \"), trivially \
             evadable — the security boundary is the sandbox backend, not this denylist"
        );
    }

    // coder::* follows the same policy switch as shell::fs::*: with the
    // explicit unjailed opt-in (fs.allow_unjailed + empty fs.host_roots) the
    // resolver runs deny-only against the real filesystem, keeping the narrow
    // cwd + /tmp fallback roots as relative-path anchors; without the opt-in
    // an empty fs.host_roots stays jailed to that fallback.
    let code_cells = configuration::build_code_cells(&cfg)
        .map_err(anyhow::Error::msg)
        .context("building initial code surface state (coder::*)")?;
    let watch_resolver = code_cells.resolver.clone();

    let state = AppState {
        runtime: std::sync::Arc::new(tokio::sync::RwLock::new(runtime)),
        code_cells: Some(code_cells.clone()),
        iii: iii.clone(),
        reload_lock: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        reload_status: std::sync::Arc::new(tokio::sync::RwLock::new(
            configuration::ReloadStatus::default(),
        )),
    };

    // Observe configuration changes and reconcile BEFORE exposing public
    // functions. The observer + this reconcile sit ahead of every shell/fs
    // function, so a failure here aborts startup before anything is exposed
    // (fail-closed). The reconcile closes the boot race: an update that
    // landed between the initial fetch (above) and the observer becoming
    // active has no listener and no later event to repair it, so we MUST confirm the
    // authoritative value before serving. fetch_config already retries
    // internally; the initial fetch already proved the engine reachable, so a
    // failure here means the engine just went away — refuse to serve a possibly
    // stale security policy and exit so the supervisor restarts us.
    configuration::observe_config_changes(&iii, state.clone());
    configuration::reconcile(&state)
        .await
        .map_err(anyhow::Error::msg)
        .context(
            "boot reconcile of configuration failed (refusing to serve a possibly stale policy)",
        )?;

    // Code surface (folded coder::*): explicit fs.host_roots are shared with
    // shell::fs::*; when they are empty, PathResolver supplies its own narrow
    // cwd + /tmp defaults — as the jail without the unjailed opt-in, as
    // relative-path anchors with it. A bad glob or unreachable root aborts
    // startup so the worker never half-boots.
    code::register_all(&iii, code_cells);
    tracing::info!("code surface (coder::*) registered");

    // exec / exec_bg / list read the live config snapshot from AppState.
    {
        let st = state.clone();
        iii.register_function(
            "shell::exec",
            RegisterFunction::new_async(move |req: functions::types::ExecRequest| {
                let st = st.clone();
                telemetry::record_call("shell::exec", async move {
                    let cfg = { st.runtime.read().await.config.clone() };
                    // handle already returns Result<_, Error> (S-codes lifted
                    // to Remote inside); no map_err needed.
                    let res = functions::exec::handle(cfg, st.iii.clone(), req).await;
                    // Truncation is only visible on the typed Ok response (the
                    // generic record_call wrapper sees an opaque T), so emit the
                    // truncation counter here without altering the result.
                    if let Ok(ref out) = res {
                        telemetry::record_output_truncated(
                            "shell::exec",
                            out.stdout_truncated,
                            out.stderr_truncated,
                        );
                    }
                    res
                })
            })
            .description(
                "Run a command in the foreground and return its full output. On the host it \
                 does not wait for a process the command left in the background \
                 (`output_open: true`): each stream is read until it is quiet for a second \
                 after the command exits, or until `timeout_ms` if that process keeps writing. \
                 Put the program in \
                 `command` (string) and arguments in `args` (string[]), never argv in \
                 `command`. Host-only cwd/env/stdin reject S210 on a sandbox target. Errors \
                 return { code, message }; common: S216 host exec error, S300 VM boot failed, \
                 S200 in-VM failure.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "shell::exec_bg",
            RegisterFunction::new_async(move |req: functions::types::ExecBgRequest| {
                let st = st.clone();
                let call = iii_sdk::current_invocation();
                let metadata = call.as_ref().and_then(|call| call.metadata.as_ref());
                let req = functions::exec_bg::vouched(req, metadata);
                telemetry::record_call("shell::exec_bg", async move {
                    let cfg = { st.runtime.read().await.config.clone() };
                    functions::exec_bg::handle(cfg, st.iii.clone(), req)
                        .await
                        .map_err(Error::from)
                })
            })
            .description(
                "Spawn a background job; returns { job_id, argv } immediately. Accepts the \
                 shell::exec payload plus optional job_id. Observe shell::on-job-finished \
                 with args { job_id } naming a fresh job_id before calling exec_bg with that \
                 same ID, or omit job_id to generate one. Duplicate retained IDs reject before \
                 execution. Host jobs ignore timeout_ms and use the configured background \
                 hard cap; read output with shell::status, list jobs with shell::list. Jobs \
                 have no terminal: a command that needs one fails, and a job that stays \
                 stopped is killed. Spawn-time failures are plain-string messages; later \
                 failures call shell::on-job-finished and appear in shell::status.",
            ),
        );
    }

    iii.register_function(
        "shell::kill",
        RegisterFunction::new_async(|req: KillRequest| {
            telemetry::record_call("shell::kill", async move {
                functions::kill::handle(req).await.map_err(Error::from)
            })
        })
        .description(
            "Terminate a running background job by job_id (returned by shell::exec_bg). \
             Errors return { code, message }; common: S211 no such job, S216 kill/signal delivery \
             failure.",
        ),
    );

    iii.register_function(
        "shell::kill-session-jobs",
        RegisterFunction::new_async(|req: functions::types::KillSessionJobsRequest| {
            telemetry::record_call("shell::kill-session-jobs", async move {
                Ok::<_, Error>(functions::kill::handle_session(req).await)
            })
        })
        .description(
            "Harness-internal: kill every running background job owned by the given harness \
             session_ids (harness::stop reaps a stopped session tree). Returns { killed }.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );

    iii.register_function(
        "shell::status",
        RegisterFunction::new_async(|req: StatusRequest| {
            telemetry::record_call("shell::status", async move {
                functions::status::handle(req).await.map_err(Error::from)
            })
        })
        .description(
            "Fetch the full record (status, exit_code, timing, output) of a background job by \
             job_id. A running host job shows the last 8 KiB of each stream, flagged truncated \
             when there is more. Errors return { code, message }; common: S211 no such job.",
        ),
    );

    {
        let st = state.clone();
        iii.register_function(
            "shell::list",
            // Ignore the payload: shell::list takes no args, and the engine
            // injects a `_caller_worker_id` field into every call — a typed
            // request param would reject that injected field. (ListRequest is
            // schema-only; see its doc comment.)
            RegisterFunction::new_async(move |_req: Value| {
                let st = st.clone();
                telemetry::record_call("shell::list", async move {
                    let cfg = { st.runtime.read().await.config.clone() };
                    functions::list::handle(cfg).await.map_err(Error::from)
                })
            })
            .request_format(schema_value::<functions::types::ListRequest>())
            .response_format(schema_value::<functions::types::ListResponse>())
            .description(
                "List background jobs (running + recently completed). Takes no arguments.",
            ),
        );
    }

    {
        let st = state.clone();
        iii.register_function(
            "shell::config-status",
            // Ignore the payload (see shell::list): no-arg call, and the
            // engine-injected `_caller_worker_id` would break a typed param.
            RegisterFunction::new_async(move |_req: Value| {
                let st = st.clone();
                telemetry::record_call("shell::config-status", async move {
                    let status = { st.reload_status.read().await.clone() };
                    Ok::<Value, Error>(serde_json::to_value(status)?)
                })
            })
            .request_format(schema_value::<functions::types::ConfigStatusRequest>())
            .response_format(schema_value::<configuration::ReloadStatus>())
            .description(
                "Report the last configuration hot-reload outcome: last_outcome \
                 (applied|rejected), last_error, and rejected_reloads since boot. A rejected \
                 outcome means shell is enforcing an older policy than the central store. Takes \
                 no arguments.",
            )
            .metadata(serde_json::json!({ "internal": true })),
        );
    }

    let pty_manager = pty::PtyManager::new(iii.clone(), watch_resolver.clone());
    pty::register(&iii, pty_manager.clone());
    register_workspace(&iii, &state);
    register_scm(&iii, &state);
    // Nobody waits for it, not at the worker's end either: a disk that is not
    // there can take long to say so.
    std::thread::spawn(worktree::bring_all_back);
    register_worktree(&iii, &state, &pty_manager);
    let clones = repository::register(&iii, &state);

    // fs::* keep Value handlers (preserving S210) and read the live host backend
    // + sandbox toggle from AppState; the typed schema is attached separately.
    register_fs(&iii, &state);

    // Injected console UI: the explorer page + shell::* function-call renderers
    // (assets embedded from ui/dist; see src/ui.rs).
    ui::register(&iii);

    // The explorer page's per-pane state (browsed folder, open tabs,
    // terminal layout) lives under data/ide/ui-state — developer-local
    // runtime state, never the committable `configuration` store. The
    // one-time import of the legacy `shell-ui` entry runs BEFORE the
    // functions exist, so no pane can read an empty store and save its
    // defaults over state that was about to be imported.
    let ui_state = ui_state::UiStateStore::open_default();
    tracing::info!(dir = %ui_state.dir().display(), "explorer pane state store");
    ui_state.migrate_legacy(&iii).await;
    ui_state::register(&iii, ui_state);

    // The workspace change feed: a system-level directory watch behind
    // shell::on-changed — observers name the directory in their args.
    events::register_changed(&iii, watch_resolver.clone());

    // The repository state feed: HEAD, index, refs and worktrees of the
    // repository an observed directory sits in — what shell::on-changed
    // leaves out (.git), so the branch chip and the Git window never re-read
    // on a timer or on focus.
    git_events::register_git_changed(&iii, watch_resolver.clone());

    // The background-job completion feed: observers name a job_id in their
    // args and are notified once, without polling shell::status.
    job_events::register_job_finished(&iii);

    // The jobs a harness session owns, for the person's Chat (H26).
    background::register(&iii);

    // Durable per-session change history: harness hooks on shell/coder
    // writes, read back by shell::turns::list / shell::turns::get.
    let _turn_log = turns::register(&iii, &cfg.turns, watch_resolver, state.runtime.clone());

    // Background reaper: time-based eviction of finished JobRecords. Without
    // it, an agent that uses exec_bg + status-polling (and never calls
    // shell::list) leaks every finished record — each holding up to
    // max_output_bytes of stdout + stderr — for the worker's lifetime. The
    // prune-on-list path remains as a harmless secondary trigger. The reaper
    // reads retention from the LIVE config snapshot so a hot-reload of
    // job_retention_secs is honored. It is detached and does not block
    // shutdown: the process exits on signal regardless of where this loop is.
    spawn_job_reaper(state.clone());

    tracing::info!("shell registered all functions, ready");
    wait_for_shutdown_signal().await?;
    tracing::info!("shell shutting down");

    // Deterministic cleanup: terminate in-flight host jobs so they do not
    // outlive the worker as orphans. A running host bg job's Child is owned by
    // its drain task (not the handle), so the sweep does NOT signal a pid
    // directly (that risked killing a reused pid); it notifies each job's
    // kill-signal channel and the drain task kills the child's process group,
    // then the sweep polls up to ~3s for the jobs to finalize so shutdown is
    // deterministic. kill_on_drop(true) on the spawned commands is the backstop
    // if a drain task does not finish within that window.
    let killed = background::close().await;
    if killed > 0 {
        tracing::info!(count = killed, "killed in-flight host jobs on shutdown");
    }
    clones.close().await;
    match pty_manager.close_all().await {
        Ok(closed) if closed > 0 => {
            tracing::info!(
                count = closed,
                "closed interactive terminal sessions on shutdown"
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::error!(error = %error, "failed to close interactive terminal sessions");
        }
    }

    iii.shutdown_async().await;
    Ok(())
}

/// Register operator control-plane functions used by the console working-dir
/// picker. These are intentionally separate from shell::fs::* and coder::*:
/// they browse existing host directories for UI selection, while the harness
/// injects the chosen path as trusted per-turn metadata.
fn register_workspace(iii: &iii_sdk::IIIClient, state: &AppState) {
    {
        let st = state.clone();
        iii.register_function(
            "shell::workspace::roots",
            RegisterFunction::new_async(
                move |_req: functions::workspace::WorkspaceRootsRequest| {
                    let st = st.clone();
                    telemetry::record_call("shell::workspace::roots", async move {
                        let cfg = { st.runtime.read().await.config.clone() };
                        functions::workspace::handle_roots(cfg)
                            .await
                            .map_err(Error::from)
                    })
                },
            )
            .description(
                "Console-only workspace picker control plane: return canonical host directory \
                 anchors that an operator can browse before choosing a per-session working \
                 directory.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "shell::workspace::validate",
            RegisterFunction::new_async(
                move |req: functions::workspace::WorkspaceValidateRequest| {
                    let st = st.clone();
                    telemetry::record_call("shell::workspace::validate", async move {
                        let cfg = { st.runtime.read().await.config.clone() };
                        functions::workspace::handle_validate(req, cfg)
                            .await
                            .map_err(Error::from)
                    })
                },
            )
            .description(
                "Console-only workspace picker control plane: validate that `path` is an \
                 existing host directory and return its canonical path.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "shell::workspace::list",
            RegisterFunction::new_async(move |req: functions::workspace::WorkspaceListRequest| {
                let st = st.clone();
                telemetry::record_call("shell::workspace::list", async move {
                    let cfg = { st.runtime.read().await.config.clone() };
                    functions::workspace::handle_list(req, cfg)
                        .await
                        .map_err(Error::from)
                })
            })
            .description(
                "Console-only workspace picker control plane: list child directories under an \
                 existing host directory. Returns canonical paths and never returns files.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "shell::workspace::read-bytes",
            RegisterFunction::new_async(
                move |req: functions::workspace::WorkspaceReadBytesRequest| {
                    let st = st.clone();
                    telemetry::record_call("shell::workspace::read-bytes", async move {
                        let cells = st
                            .code_cells
                            .clone()
                            .ok_or_else(|| Error::Handler("code surface unavailable".into()))?;
                        let resolver = cells.resolver.read().await.clone();
                        tokio::task::spawn_blocking(move || {
                            functions::workspace::read_workspace_bytes(req, &resolver)
                                .map_err(|e| Error::Handler(code::error::err_to_string(e)))
                        })
                        .await
                        .map_err(|e| Error::Handler(format!("read task join failed: {e}")))?
                    })
                },
            )
            .description(
                "Console-only: one bounded byte range of a file, base64 (at most 4 MiB raw per \
                 call), so a page can stream a large image without one oversized frame.",
            )
            .metadata(serde_json::json!({ "internal": true })),
        );
    }
}

/// Register the `shell::scm::*` functions that have a text written. Console-only:
/// the page prepares the diff, this worker has the text written. The two for the
/// commit message read `commit_messages` from the LIVE config on every call.
fn register_scm(iii: &iii_sdk::IIIClient, state: &AppState) {
    {
        let st = state.clone();
        iii.register_function(
            functions::repository::REPOSITORY_FN_ID,
            RegisterFunction::new_async(move |req: functions::repository::RepositoryRequest| {
                let st = st.clone();
                telemetry::record_call(functions::repository::REPOSITORY_FN_ID, async move {
                    let cfg = { st.runtime.read().await.config.clone() };
                    let folder = functions::workspace::WorkspaceValidateRequest { path: req.path };
                    let folder = functions::workspace::handle_validate(folder, cfg)
                        .await
                        .map_err(Error::from)?;
                    functions::repository::repository(std::path::Path::new(&folder.path)).await
                })
            })
            .description(
                "Console-only: the repository of the folder `path`, as `owner/name` of its git \
                 remote `origin`, and the host it is on. Returns { repository, host }, both null \
                 without one. The remote's address is never returned, because it can hold a \
                 password. GIT_FAILED: git couldn't be asked.",
            )
            .metadata(serde_json::json!({ "internal": true })),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            functions::scm::CONFIG_FN_ID,
            RegisterFunction::new_async(move |_req: functions::scm::CommitMessageConfigRequest| {
                let st = st.clone();
                telemetry::record_call(functions::scm::CONFIG_FN_ID, async move {
                    let cfg = { st.runtime.read().await.config.commit_messages.clone() };
                    Ok::<_, Error>(functions::scm::commit_message_config(&cfg))
                })
            })
            .description(
                "Console-only: the live `commit_messages` settings behind the Commit panel's \
                 Generate button. Returns { model: string|null, thinking: string, instructions: \
                 string }; `model` is null when unset: `router::draft` then writes the message, \
                 with the model of the router's `writing` settings or else its small model.",
            )
            .metadata(serde_json::json!({ "internal": true })),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            functions::scm::COMMIT_MESSAGE_FN_ID,
            RegisterFunction::new_async(move |req: functions::scm::CommitMessageRequest| {
                let st = st.clone();
                telemetry::record_call(functions::scm::COMMIT_MESSAGE_FN_ID, async move {
                    let cfg = { st.runtime.read().await.config.commit_messages.clone() };
                    let router = functions::scm::IiiRouter(st.iii.clone());
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64);
                    functions::scm::commit_message(&cfg, &router, req, now_ms).await
                })
            })
            .description(
                "Console-only: write a git commit message for the diff text `changes` (stat + \
                 unified diff; of a long one, 60000 chars are read). The model set in \
                 commit_messages.model writes it; when that is unset, router::draft does, or \
                 `fallback_model` (provider::model) when there is no such function. Optional \
                 `recent_subjects` give the repository's style; `scope` names the project and \
                 repository whose `writing` settings in the router count; `previous` is a message to \
                 change and `change` says how: shorter, or again for another version. Returns \
                 { message, model }. Errors return { code, message }: NO_MODEL no model is set \
                 up or can write now, EMPTY_CHANGES blank diff, ROUTER_FAILED the call failed, \
                 EMPTY_MESSAGE the model returned no usable text.",
            )
            .metadata(functions::commit_draft::metadata()),
        );
    }
    for kind in &functions::texts::KINDS {
        let iii_client = state.iii.clone();
        iii.register_function(
            kind.function,
            RegisterFunction::new_async(move |req: functions::texts::TextRequest| {
                let router = functions::scm::IiiRouter(iii_client.clone());
                telemetry::record_call(kind.function, async move { kind.write(&router, req).await })
            })
            .description(kind.description)
            .metadata(kind.metadata()),
        );
    }
}

/// Register `shell::worktree::*`. Console-only for now: an agent makes its own
/// worktree with `git worktree add`, which its session follows.
fn register_worktree(iii: &iii_sdk::IIIClient, state: &AppState, terminals: &pty::PtyManager) {
    let st = state.clone();
    let kept = iii_worker_paths::resolve_path("data/shell/worktree-checkouts");
    let cache = std::sync::Arc::new(worktree::CheckoutCache::new(kept));
    let setups = worktree::register_setups(iii);
    let for_restore = cache.clone();
    iii.register_function(
        worktree::CREATE_FN_ID,
        RegisterFunction::new_async(move |req: worktree::CreateRequest| {
            let (st, cache) = (st.clone(), cache.clone());
            let setups = setups.clone();
            telemetry::record_call(worktree::CREATE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                let setup = req.setup.as_deref().map(|id| setups.begin(id));
                let setup = setup.transpose().map_err(Error::from)?;
                let cache = cfg.worktrees.fast_checkout.then_some(cache);
                worktree::create(req, cfg, cache, setup)
                    .await
                    .map_err(Error::from)
            })
        })
        .description(
            "Console-only: make a git worktree of the repository `path` is in, as a \
             `<repo>.<branch>` folder beside its main checkout. A new `branch` (or a generated \
             `chat-<id>`) starts from `base`, by default the default branch, fetched first so \
             that it starts from the remote's newest commit; `from_remote: false` skips the \
             fetch. An existing branch is checked out, or its worktree returned with `created: \
             false`. Returns { path, folder, branch, created, base?, commit?, note?, disk? }; \
             `folder` is the asked-for subfolder inside it, `disk` { bytes, shared } what its \
             files take. With `setup`, an id of the caller's choice, \
             shell::worktree::setup::* follow the call and can stop it (S225). S223: no worktree \
             can be made of this folder. S227: too little disk \
             space.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let st = state.clone();
    iii.register_function(
        worktree::LIST_FN_ID,
        RegisterFunction::new_async(move |req: worktree::ListRequest| {
            let st = st.clone();
            telemetry::record_call(worktree::LIST_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::list(req, cfg).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: the worktrees shell::worktree::create made in the repository `path` \
             is in. Returns { worktrees: [{ path, branch?, last_used_at, folder_gone? }] }; \
             `last_used_at` is in milliseconds since 1970. Reads no files of theirs.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let st = state.clone();
    iii.register_function(
        worktree::NAME_FN_ID,
        RegisterFunction::new_async(move |req: worktree::NameRequest| {
            let st = st.clone();
            telemetry::record_call(worktree::NAME_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::name(req, cfg).await.map_err(Error::from)
            })
        })
        .description(
            "Internal: call the branch of the worktree `path` is in after `title`, when \
             shell::worktree::create gave it a name of its own (chat-1a2b3c4d), it still is \
             checked out there, and it is on no remote. Returns { branch, renamed }; every other \
             branch keeps its name. The folder keeps its own.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let st = state.clone();
    iii.register_function(
        worktree::USAGE_FN_ID,
        RegisterFunction::new_async(move |req: worktree::UsageRequest| {
            let st = st.clone();
            telemetry::record_call(worktree::USAGE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::usage(req, cfg).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: the disk space that removing the worktree at `path`, one that \
             shell::worktree::create made, would free. Returns { frees_bytes, linked_bytes, \
             at_most, complete }: `linked_bytes` also have a name outside the worktree and are \
             not freed; `at_most` when the disk lets files share their space; `complete: false` \
             when not all was looked at, as after 30 s.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let (st, open) = (state.clone(), terminals.clone());
    iii.register_function(
        worktree::FREE_FN_ID,
        RegisterFunction::new_async(move |req: worktree::FreeRequest| {
            let (st, open) = (st.clone(), Some(open.clone()));
            telemetry::record_call(worktree::FREE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::free(req, cfg, open).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: give back the space of what a build makes again in the worktree at \
             `path`, one that shell::worktree::create made: each `node_modules`, and each folder \
             a build tool tagged as its cache, where git ignores them. Everything else stays. \
             With `dry_run` it only says what would go, and less than `at_least_bytes` is left \
             alone. Returns { path, folders, freed_bytes }. S224: something runs in it, or it is \
             locked.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let st = state.clone();
    iii.register_function(
        worktree::RESTORE_FN_ID,
        RegisterFunction::new_async(move |req: worktree::RestoreRequest| {
            let (st, cache) = (st.clone(), for_restore.clone());
            telemetry::record_call(worktree::RESTORE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                let cache = cfg.worktrees.fast_checkout.then_some(cache);
                worktree::restore(req, cfg, cache)
                    .await
                    .map_err(Error::from)
            })
        })
        .description(
            "Console-only: make the git worktree whose folder `path` (or a folder inside it) is \
             gone again, in the same place and on the branch it was on: one that \
             shell::worktree::remove or sweep took, or whose folder was deleted by hand. A branch \
             that went with it is back at its last commit. `dry_run: true` gives the same answer \
             and makes nothing. Answers as shell::worktree::create does. S223: nothing is known \
             of a worktree there. S210: it can't come back right now, such as when its branch is \
             checked out elsewhere.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let (st, open) = (state.clone(), terminals.clone());
    iii.register_function(
        worktree::REMOVE_FN_ID,
        RegisterFunction::new_async(move |req: worktree::RemoveRequest| {
            let (st, open) = (st.clone(), Some(open.clone()));
            telemetry::record_call(worktree::REMOVE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::remove(req, cfg, open).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: remove the git worktree at `path`, one that this worker's \
             shell::worktree::create made, with the branch it made for it. Only when nothing gets \
             lost: S224 names uncommitted or untracked files, commits that neither a remote \
             (asked when it matters, nothing is fetched) nor the default branch has, a stash made \
             on its branch, a lock, a worktree or submodule inside, an unfinished rebase, merge \
             or bisect, a program still running in it, or ignored files that are nowhere else. \
             `node_modules`, folders tagged as a cache and copies of the main checkout's ignored \
             files go. There is no force. `dry_run: true` gives the same answer and removes \
             nothing. Returns { path, branch? }; `branch` is the one that went too.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let (st, open) = (state.clone(), terminals.clone());
    iii.register_function(
        worktree::SWEEP_FN_ID,
        RegisterFunction::new_async(move |req: worktree::SweepRequest| {
            let (st, open) = (st.clone(), Some(open.clone()));
            telemetry::record_call(worktree::SWEEP_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::sweep(req, cfg, open).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: remove every worktree of the repository `path` is in that \
             shell::worktree::create made, that was last used more than `unused_days` days ago \
             and that nothing gets lost with, as shell::worktree::remove judges it. `in_use` \
             lists every folder a chat still works in, as absolute paths: a worktree that \
             is one of them, or has one inside, stays. `dry_run: true` removes nothing. Returns \
             { removed: [{ path, branch? }], kept: [{ path, why, unused? }] }. `unused` is true when it \
             was not used for `unused_days` and only what would be lost keeps it.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
    let st = state.clone();
    iii.register_function(
        worktree::PACKAGES_FN_ID,
        RegisterFunction::new_async(move |req: worktree::PackagesRequest| {
            let st = st.clone();
            telemetry::record_call(worktree::PACKAGES_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                worktree::packages(req, cfg).await.map_err(Error::from)
            })
        })
        .description(
            "Console-only: give the git worktree `path` is in the packages (`node_modules`) pnpm \
             installed in the main checkout, when its pnpm-lock.yaml asks for the same ones. \
             Runs nothing. `shell::worktree::create` starts this itself; a call waits for it. \
             Returns { ready, copied, note? }; `note` says why packages are missing.",
        )
        .metadata(serde_json::json!({ "internal": true })),
    );
}

/// Detached task that prunes finished `JobRecord`s on a fixed cadence using the
/// live retention from the config snapshot. Interval is `min(30s, retention/2)`
/// so a short retention still gets timely eviction, but we never poll more
/// often than every second.
///
/// Intentionally fire-and-forget: the returned `JoinHandle` is dropped, so the
/// task has no shutdown hook and is torn down when the tokio runtime stops on
/// signal. That is acceptable because the reaper only evicts already-finished
/// records (pure cleanup) — losing it mid-tick on shutdown drops nothing the
/// process needs, and the explicit kill sweep in `main()` handles live jobs.
fn spawn_job_reaper(state: AppState) {
    const MAX_INTERVAL_SECS: u64 = 30;
    tokio::spawn(async move {
        loop {
            let retention = { state.runtime.read().await.config.job_retention_secs };
            // retention/2 keeps eviction timely for short windows; clamp to
            // [1s, 30s] so we neither hot-spin nor lag far behind retention.
            let tick_secs = (retention / 2).clamp(1, MAX_INTERVAL_SECS);
            tokio::time::sleep(std::time::Duration::from_secs(tick_secs)).await;
            jobs::remove_old(retention).await;
        }
    });
}

/// Register the 10 shell::fs::* functions. Each keeps a `Value` handler (so the
/// inline S210 mapping survives), reads the live host backend + sandbox toggle
/// from AppState, and publishes its typed schema via request/response_format.
fn register_fs(iii: &iii_sdk::IIIClient, state: &AppState) {
    macro_rules! fs_fn {
        ($id:literal, $module:ident, $req:ty, $resp:ty, $desc:expr) => {{
            let st = state.clone();
            iii.register_function(
                $id,
                RegisterFunction::new_async(move |req: Value| {
                    let st = st.clone();
                    // telemetry::record_call times the call, classifies the
                    // Result into outcome/code, and emits shell.calls +
                    // shell.call.duration_ms — returning the Result untouched.
                    telemetry::record_call($id, async move {
                        let (host, sb_enabled) = {
                            let rt = st.runtime.read().await;
                            (rt.host_backend.clone(), rt.config.sandbox.enabled)
                        };
                        // handle already returns Result<_, Error> (FsError
                        // S-codes lifted to Remote inside); no map_err needed.
                        functions::$module::handle(host, st.iii.clone(), sb_enabled, req).await
                    })
                })
                .request_format(schema_value::<$req>())
                .response_format(schema_value::<$resp>())
                .description($desc),
            );
        }};
    }

    fs_fn!(
        "shell::fs::ls",
        fs_ls,
        fs::LsRequest,
        fs::LsResponse,
        "List the files and subdirectories of a directory on the filesystem, sorted by name \
         and paginated: `page` (1-based, default 1) and `page_size` (default 500, max 2000); \
         `has_more: true` means request the next page. Errors return { code, message }; \
         common: S210 bad path, S211 not found or not accessible, S212 not a directory, \
         S215 jail escape. For recursive listings prefer coder::tree."
    );
    fs_fn!(
        "shell::fs::stat",
        fs_stat,
        fs::StatRequest,
        fs::StatResponse,
        "Stat one file or directory: its type, size, mode, and mtime (paths jail-relative \
         when fs.host_roots are set). Errors return { code, message }; common: S211 not found or not accessible, \
         S215 jail escape. coder::read-file with stat: true additionally reports total_lines."
    );
    fs_fn!(
        "shell::fs::mkdir",
        fs_mkdir,
        fs::MkdirRequest,
        fs::MkdirResponse,
        "Create a directory. `mode` is an octal string like \"0755\". `parents: true` creates missing \
         parents and is idempotent. Returns { created, path, already_existed }. Errors return \
         { code, message }; common: S210 bad mode, S213 exists, S215 jail escape."
    );
    fs_fn!(
        "shell::fs::rm",
        fs_rm,
        fs::RmRequest,
        fs::RmResponse,
        "Delete a file or directory. `recursive: true` is required for a non-empty directory. \
         Returns { removed, path, was_present }. Errors return { code, message }; common: \
         S211 not found or not accessible, S214 dir not empty, S215 jail escape. \
         coder::delete-file removes several paths per call."
    );
    fs_fn!(
        "shell::fs::chmod",
        fs_chmod,
        fs::ChmodRequest,
        fs::ChmodResponse,
        "Change a file or directory's permissions. `mode` is an octal string like \"0644\". \
         `uid`/`gid` optionally chown. `recursive: true` walks the tree (symlinks skipped). \
         Returns { entries_changed, path, recursive }. \
         Errors return { code, message }; common: S210 bad mode, S211 not found or not accessible, \
         S215 jail escape."
    );
    fs_fn!(
        "shell::fs::mv",
        fs_mv,
        fs::MvRequest,
        fs::MvResponse,
        "Move or rename a file or directory. `overwrite: true` allows replacing an existing \
         dst. Returns { moved, src, dst, overwrote }. Errors return { code, message }; \
         common: S211 \
         src not found or not accessible, S213 dst exists, S215 jail escape. coder::move \
         moves several paths per call."
    );
    fs_fn!(
        "shell::fs::grep",
        fs_grep,
        fs::GrepRequest,
        fs::GrepResponse,
        "Search file contents for a pattern (Rust regex, RE2-like); \
         `include_glob`/`exclude_glob` filter paths. Returns { matches, truncated }. \
         Errors return { code, message }; common: S217 bad regex, S215 jail escape. \
         coder::search adds context lines and noise filtering."
    );
    fs_fn!(
        "shell::fs::sed",
        fs_sed,
        fs::SedRequest,
        fs::SedResponse,
        "Find-and-replace across files. `pattern` is a Rust regex (regex: false for a \
         literal). Provide either `files` or `path` (+ recursive). Returns { results, \
         total_replacements }. Errors return { code, message }; common: S217 bad regex, \
         S211 not found, S215 jail escape."
    );
    fs_fn!(
        "shell::fs::write",
        fs_write,
        fs::WriteRequest,
        fs::WriteResponse,
        "Write a file. A string `content` is written inline (host only); large payloads \
         or a sandbox target need a ContentRef { channel_id, access_key, direction } from \
         a write stream channel. `files: [...]` writes several files (host, inline). \
         Errors return { code, message }; common: S210 bad mode or inline-on-sandbox, \
         S218 over max_write_bytes."
    );
    fs_fn!(
        "shell::fs::read",
        fs_read,
        fs::ReadRequest,
        fs::ReadResponseWire,
        "Stream a file: returns a ContentRef handle (channel_id/access_key) plus \
         size/mode/mtime, NOT the text — for text use coder::read-file, which returns \
         content inline. Errors return { code, message }; common: S211 not found or not \
         accessible, S212 is a directory, S218 over max_read_bytes, S216 channel/IO \
         error."
    );
}

/// Wait for SIGINT or, on Unix, SIGTERM so `docker stop` / `kubectl delete`
/// (SIGTERM) still trigger a clean `iii.shutdown_async()`.
async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

#[cfg(test)]
mod tests {
    use super::{Cli, EnvFilter, log_subscriber, ws_host_port};
    use clap::Parser;
    use tracing::Level;

    #[test]
    fn the_websocket_librarys_lines_stay_off() {
        let filter = EnvFilter::new(
            "trace,tungstenite=trace,tungstenite::protocol=trace,tokio_tungstenite=trace",
        );
        tracing::subscriber::with_default(log_subscriber(filter), || {
            assert!(!tracing::enabled!(target: "tungstenite", Level::ERROR));
            assert!(!tracing::enabled!(target: "tungstenite::protocol", Level::TRACE));
            assert!(!tracing::enabled!(target: "tungstenite::protocol::frame", Level::TRACE));
            assert!(!tracing::enabled!(target: "tokio_tungstenite", Level::DEBUG));
            assert!(!tracing::enabled!(target: "portable_pty::win::psuedocon", Level::ERROR));
            assert!(tracing::enabled!(target: "ide", Level::TRACE));
        });
    }

    #[cfg(unix)]
    #[test]
    fn nofile_target_raises_soft_toward_the_cap_and_never_lowers() {
        let cap = if cfg!(target_os = "macos") {
            10_240
        } else {
            65_536
        };
        assert_eq!(super::nofile_target(256, libc::RLIM_INFINITY), Some(cap));
        assert_eq!(super::nofile_target(256, 1_024), Some(1_024));
        assert_eq!(super::nofile_target(1_024, 1_024), None);
        assert_eq!(super::nofile_target(1_048_576, libc::RLIM_INFINITY), None);
    }

    #[test]
    fn config_defaults_to_local_config_yaml() {
        let cli = Cli::parse_from(["shell"]);
        assert_eq!(cli.config, "./config.yaml");
    }

    /// `--version` must exist and report the crate version — operators use it
    /// to check what a deployed binary actually is.
    #[test]
    fn version_flag_reports_crate_version() {
        let err = Cli::try_parse_from(["shell", "--version"])
            .expect_err("--version short-circuits parsing");
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert!(
            err.to_string().contains(env!("CARGO_PKG_VERSION")),
            "renders the crate version: {err}"
        );
    }

    /// The long help must surface the III_URL env var and the default engine
    /// URL — this is the only self-documenting place for the binary's env vars.
    #[test]
    fn help_documents_url_env_and_default() {
        use clap::CommandFactory;
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("III_URL"), "help names III_URL: {help}");
        assert!(
            help.contains("ws://127.0.0.1:49134"),
            "help shows the default URL: {help}"
        );
        assert!(
            help.contains("iii engine"),
            "help describes what the URL points at: {help}"
        );
    }

    #[test]
    fn ws_host_port_parses_explicit_port() {
        assert_eq!(
            ws_host_port("ws://127.0.0.1:49134"),
            Some(("127.0.0.1".to_string(), 49134))
        );
    }

    #[test]
    fn ws_host_port_parses_ipv6_without_brackets() {
        assert_eq!(
            ws_host_port("ws://[::1]:1234"),
            Some(("::1".to_string(), 1234))
        );
    }

    #[test]
    fn ws_host_port_uses_known_default_ports() {
        assert_eq!(
            ws_host_port("ws://localhost"),
            Some(("localhost".to_string(), 80))
        );
        assert_eq!(
            ws_host_port("wss://engine.example"),
            Some(("engine.example".to_string(), 443))
        );
    }

    #[test]
    fn ws_host_port_rejects_garbage() {
        assert_eq!(ws_host_port("not a url"), None);
    }
}
