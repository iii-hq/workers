//! The worker: an iii Chat harness that drives the interactive Claude Code
//! CLI in its own background sessions, and mirrors it both ways.
//!
//! - A message sent from the Chat is pasted into the conversation's
//!   background session (`claude --bg`), where the real, interactive Claude
//!   Code runs (not the Agent SDK): claude.ai connectors such as Claude
//!   Design, slash commands, the same version and login as the terminal.
//! - Everything Claude Code writes to its session transcript
//!   (`~/.claude/projects/<cwd>/<session>.jsonl`) is copied into the Chat:
//!   assistant text, thinking, tool calls and their results; token by token
//!   through the stream proxy when it runs.
//! - A prompt typed into the same session (`claude attach <id>`) becomes a
//!   Chat message too: the worker sends it with `harness::send`, so the Chat
//!   shows the turn as working and its Stop button reaches the session.
//! - Claude Code's dialogs come to the Chat: AskUserQuestion and permission
//!   prompts become question cards (hooks), sub-agents become child
//!   conversations, the Chat's model and effort pickers restart the session
//!   with `--model` and `--effort`, attachments are saved and named in the
//!   prompt, and output that starts without a prompt opens a turn of its own.
//!
//! Contract: tech-specs/2026-12-chat-harnesses (sections 6 to 9).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Result;
use iii_sdk::{Capture, Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::accounts::{AccountSource, TmuxAccounts};
use crate::cli::config::{Config, NAME, NS, WORKER};
use crate::cli::hooks::{self, ProxyEnv};
use crate::cli::pane::Pane;
use crate::cli::sess::{SavedChild, SavedSession, SavedState, Sess};
use crate::cli::surface::{self, Capabilities, Description, SessionList, SessionRow};
use crate::cli::util::{now_ms, sleep_ms};

pub const POLL_MS: u64 = 250;

#[derive(Default)]
pub struct World {
    pub sessions: HashMap<String, Sess>,
    /// Claude Code agent id -> the sub-agent's Chat session id.
    pub by_agent: HashMap<String, String>,
}

pub struct Worker {
    pub iii: IIIClient,
    /// The tmux worker's Claude Code accounts (the provider's own source).
    pub accounts: Arc<dyn AccountSource>,
    pub config: Config,
    world: Mutex<World>,
    /// The attach client of each conversation's background session.
    panes: Mutex<HashMap<String, Arc<Pane>>>,
    pub hooks_on: AtomicBool,
    pub stream_on: AtomicBool,
    /// Resolved once the turns the harness still runs are picked up again.
    resumed: tokio::sync::watch::Sender<bool>,
    save_pending: AtomicBool,
    /// The last self-check of Claude Code: (its resolved binary, what is missing).
    check: Mutex<Option<(String, Option<String>)>>,
    checking: AtomicBool,
}

fn internal() -> Value {
    json!({ "internal": true })
}

impl Worker {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Runs `f` on the session `id`, if the worker follows it.
    pub fn with<R>(&self, id: &str, f: impl FnOnce(&mut Sess) -> R) -> Option<R> {
        self.world().sessions.get_mut(id).map(f)
    }

    pub fn pane(&self, id: &str) -> Option<Arc<Pane>> {
        self.panes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .filter(|p| p.alive())
            .cloned()
    }

    pub fn set_pane(&self, id: &str, pane: Option<Arc<Pane>>) {
        let mut panes = self.panes.lock().unwrap_or_else(|p| p.into_inner());
        let old = match pane {
            Some(p) => panes.insert(id.to_string(), p),
            None => panes.remove(id),
        };
        if let Some(old) = old {
            old.close();
        }
    }

    pub async fn wait_resumed(&self) {
        let mut rx = self.resumed.subscribe();
        let _ = rx.wait_for(|done| *done).await;
    }

    /// The transcript Claude Code writes for a conversation (or a sub-agent).
    pub fn jsonl_path(&self, id: &str) -> Option<PathBuf> {
        let (file, cwd, claude) = self.with(id, |s| {
            (s.file.clone(), s.cwd.clone(), s.claude_session_id.clone())
        })?;
        if let Some(file) = file {
            return file.exists().then_some(file);
        }
        transcript_file(&self.config.config_dir, &cwd, claude.as_deref()?)
    }

    // -----------------------------------------------------------------------
    // State on disk

    pub async fn load_state(&self) {
        let Ok(raw) = tokio::fs::read(self.config.state_file()).await else {
            return;
        };
        let Ok(saved) = serde_json::from_slice::<SavedState>(&raw) else {
            tracing::warn!("sessions.json unreadable; starting without the saved conversations");
            return;
        };
        let mut restored = 0;
        for saved in saved.sessions {
            let mut s = Sess::new(&saved.session_id, &saved.cwd);
            s.bg = saved.bg;
            s.claude_session_id = saved.claude_session_id;
            s.offset = saved.offset;
            s.started = saved.started;
            s.launch = saved.launch;
            s.last_ts = saved.last_ts;
            s.account = saved.account;
            for (call, function) in saved.calls {
                s.calls.insert(call, function);
            }
            let id = s.session_id.clone();
            {
                let mut w = self.world();
                w.sessions.insert(id.clone(), s);
            }
            // Whatever Claude Code wrote while the worker was away is not replayed.
            self.skip_to_end(&id).await;
            for child in saved.children {
                let Some(cid) = self.new_child(&id, &child.agent_id, &child.session_id) else {
                    continue;
                };
                self.with(&cid, |c| {
                    c.done = child.done;
                    c.title = child.title.clone();
                    c.ready = true;
                    c.seeded = true;
                    c.last_ts = child.last_ts.clone();
                });
                self.skip_to_end(&cid).await;
            }
            restored += 1;
        }
        tracing::info!(restored, "conversations restored");
    }

    /// Saves the state soon (several changes in a row make one write).
    pub fn save_state(self: &Arc<Self>) {
        if self.save_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            sleep_ms(500).await;
            me.save_pending.store(false, Ordering::SeqCst);
            let state = me.snapshot();
            let Ok(text) = serde_json::to_vec_pretty(&state) else {
                return;
            };
            let file = me.config.state_file();
            let tmp = file.with_extension("json.tmp");
            let written =
                hooks::write_private(&tmp, &text).and_then(|_| Ok(std::fs::rename(&tmp, &file)?));
            if let Err(error) = written {
                tracing::warn!(%error, "saving sessions.json failed");
            }
        });
    }

    fn snapshot(&self) -> SavedState {
        let w = self.world();
        let mut sessions = Vec::new();
        for s in w.sessions.values().filter(|s| s.parent.is_none()) {
            let children = s
                .children
                .iter()
                .filter_map(|(agent, cid)| {
                    w.sessions.get(cid).map(|c| SavedChild {
                        agent_id: agent.clone(),
                        session_id: cid.clone(),
                        title: c.title.clone(),
                        done: c.done,
                        last_ts: c.last_ts.clone(),
                    })
                })
                .collect();
            sessions.push(SavedSession {
                session_id: s.session_id.clone(),
                cwd: s.cwd.clone(),
                bg: s.bg.clone(),
                claude_session_id: s.claude_session_id.clone(),
                offset: s.offset,
                started: s.started,
                calls: s
                    .calls
                    .newest(500)
                    .into_iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                launch: s.launch.clone(),
                last_ts: s.last_ts.clone(),
                account: s.account.clone(),
                children,
            });
        }
        SavedState { sessions }
    }

    // -----------------------------------------------------------------------
    // The harness catalogue

    /// The catalogue entry. Answers at once: the self-check of Claude Code
    /// runs in the background, once per binary, and its last result is used.
    async fn describe(self: &Arc<Self>) -> Value {
        let detail: Option<String> = match std::fs::canonicalize(&self.config.claude_bin) {
            Err(_) => Some(format!(
                "Claude Code not found at {}",
                self.config.claude_bin.display()
            )),
            Ok(binary) => {
                let key = binary.to_string_lossy().into_owned();
                let known = self.check.lock().unwrap_or_else(|p| p.into_inner()).clone();
                match known {
                    Some((checked, missing)) if checked == key => missing,
                    other => {
                        self.spawn_check(key);
                        // The previous binary's result until this one is checked.
                        other.and_then(|(_, missing)| missing)
                    }
                }
            }
        };
        let state = if detail.is_none() { "ready" } else { "install" };
        // Accounts need the stream proxy, which signs the requests: until it
        // is up, what the configuration asks for.
        let accounts = if *self.resumed.borrow() {
            self.stream_on.load(Ordering::SeqCst)
        } else {
            self.config.stream
        };
        let description = Description {
            id: NS.into(),
            name: NAME.into(),
            worker: WORKER.into(),
            state: state.into(),
            detail,
            description: "The interactive Claude Code, in Claude Code's own background sessions. What you type in the terminal (claude attach) shows here, and the other way around.".into(),
            // The apps draw the Claude Code mark they carry (harness catalogue `mark`).
            mark: "claude-code".into(),
            capabilities: Capabilities {
                model: true,
                effort: true,
                attachments: true,
                stop: true,
                compact: self.config.compact,
                // A conversation runs on its Claude Code account (the turn's
                // `account`), signed in by the stream proxy.
                accounts,
                // `harness::retry` re-runs a failed turn (`retry: true`).
                retry: true,
            },
        };
        serde_json::to_value(description).unwrap_or_default()
    }

    /// Checks Claude Code (`key`: its resolved binary) in the background.
    pub fn spawn_check(self: &Arc<Self>, key: String) {
        if self.checking.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let missing = crate::cli::bg::check(&me.config)
                .await
                .err()
                .map(|e| e.to_string());
            match &missing {
                Some(problem) => {
                    tracing::warn!(binary = %key, %problem, "Claude Code self-check failed")
                }
                None => tracing::info!(binary = %key, "Claude Code self-check passed"),
            }
            *me.check.lock().unwrap_or_else(|p| p.into_inner()) = Some((key, missing));
            me.checking.store(false, Ordering::SeqCst);
        });
    }

    // -----------------------------------------------------------------------
    // Following everything

    fn spawn_loops(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(POLL_MS));
            loop {
                tick.tick().await;
                let (mains, children): (Vec<String>, Vec<String>) = {
                    let w = me.world();
                    let mains = w
                        .sessions
                        .values()
                        .filter(|s| s.parent.is_none())
                        .map(|s| s.session_id.clone())
                        .collect();
                    let children = w
                        .sessions
                        .values()
                        .filter(|s| s.parent.is_some() && s.ready && !s.done)
                        .map(|s| s.session_id.clone())
                        .collect();
                    (mains, children)
                };
                for id in mains.iter().chain(children.iter()) {
                    let me = me.clone();
                    let id = id.clone();
                    tokio::spawn(async move { me.poll_session(&id).await });
                }
                for id in mains {
                    let me = me.clone();
                    tokio::spawn(async move { me.scan_children(&id).await });
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tick.tick().await;
                me.liveness().await;
            }
        });
    }
}

/// `~/.claude/projects/<slug>/<uuid>.jsonl`; long or unusual folders are
/// named differently, so the file is looked for when the slug misses.
pub fn transcript_file(config_dir: &Path, cwd: &str, uuid: &str) -> Option<PathBuf> {
    let projects = config_dir.join("projects");
    let direct = projects.join(slug_for(cwd)).join(format!("{uuid}.jsonl"));
    if direct.exists() {
        return Some(direct);
    }
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(format!("{uuid}.jsonl")))
        .find(|p| p.exists())
}

pub fn slug_for(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Starts the harness on the worker's connection. Its functions are
/// registered at once, before anything awaits: the SDK connects in the
/// background and announces the worker once the registrations queued so far
/// are sent, and the harness rereads its catalogue on that announce, so
/// functions that came later could be left out of it until some other
/// change. Hooks, the stream proxy and the conversations it follows come up
/// in the background; the handlers wait for them.
pub fn start(iii: IIIClient, config: Config) -> Result<Arc<Worker>> {
    std::fs::create_dir_all(&config.state_dir)?;
    std::fs::create_dir_all(config.attach_dir())?;
    let (resumed, _) = tokio::sync::watch::channel(false);
    let worker = Arc::new(Worker {
        iii: iii.clone(),
        accounts: Arc::new(TmuxAccounts::new(iii)),
        config,
        world: Mutex::new(World::default()),
        panes: Mutex::new(HashMap::new()),
        hooks_on: AtomicBool::new(false),
        stream_on: AtomicBool::new(false),
        resumed,
        save_pending: AtomicBool::new(false),
        check: Mutex::new(None),
        checking: AtomicBool::new(false),
    });
    register(&worker);
    if let Ok(binary) = std::fs::canonicalize(&worker.config.claude_bin) {
        worker.spawn_check(binary.to_string_lossy().into_owned());
    }
    let w = worker.clone();
    tokio::spawn(async move {
        if let Err(error) = w.boot().await {
            tracing::error!(%error, "the Claude Code harness could not start its hooks and settings");
        }
        // Answer the Chat even so: a turn then fails with what is missing.
        w.resumed.send_replace(true);
    });
    Ok(worker)
}

impl Worker {
    async fn boot(self: &Arc<Self>) -> Result<()> {
        let config = self.config.clone();
        self.load_state().await;

        // Hooks: the dialogs as Chat cards.
        let on_hook: hooks::OnHook = {
            let w = self.clone();
            Arc::new(move |event, abort| {
                let w = w.clone();
                Box::pin(async move { w.on_hook(event, abort).await })
            })
        };
        match hooks::start_server(&config.hook_socket(), on_hook) {
            Ok(()) => {
                self.hooks_on.store(true, Ordering::SeqCst);
                tracing::info!(socket = %config.hook_socket().display(), "hooks on");
            }
            Err(error) => tracing::warn!(%error, "hooks off"),
        }

        // The stream proxy: replies token by token, and each conversation's
        // requests signed in to its Claude Code account.
        let mut proxy_env = None;
        if config.stream {
            let tap = crate::cli::stream::tap(self.clone());
            let signer: Arc<dyn crate::cli::proxy::Signer> = Arc::new(
                crate::cli::accounts::AccountSigner::new(self.clone(), self.accounts.clone()),
            );
            match crate::cli::proxy::start(
                std::net::IpAddr::from([127, 0, 0, 1]),
                config.proxy_port,
                &config.tls_dir(),
                tap,
                Some(signer),
            )
            .await
            {
                Ok(proxy) => {
                    tracing::info!(url = %proxy.url, "stream proxy on");
                    self.stream_on.store(true, Ordering::SeqCst);
                    proxy_env = Some(ProxyEnv {
                        url: proxy.url.clone(),
                        ca_crt: proxy.ca_crt.clone(),
                    });
                    // Lives as long as the worker.
                    std::mem::forget(proxy);
                }
                Err(error) => tracing::warn!(%error, "stream proxy off"),
            }
        }
        let exe = std::env::current_exe()?;
        let socket = self
            .hooks_on
            .load(Ordering::SeqCst)
            .then(|| config.hook_socket());
        hooks::write_settings(
            &config.settings_file(),
            &exe,
            socket.as_deref(),
            proxy_env.as_ref(),
        )?;

        self.resume_turns().await;
        self.resumed.send_replace(true);
        self.spawn_loops();
        tracing::info!(claude = %config.claude_bin.display(), "the Claude Code harness is ready");
        Ok(())
    }

    /// The worker stops: the background sessions keep running; only the
    /// attach clients go.
    pub fn stop(&self) {
        for (_, pane) in self.panes.lock().unwrap_or_else(|p| p.into_inner()).drain() {
            pane.close();
        }
    }
}

fn register(worker: &Arc<Worker>) {
    let iii = &worker.iii;

    let w = worker.clone();
    iii.register_function(
        surface::DESCRIBE_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move { Ok::<Value, Error>(w.describe().await) }
            }),
            surface::DESCRIBE_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::TURN_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_turn(payload).await)
                }
            }),
            surface::TURN_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::CANCEL_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_cancel(payload).await)
                }
            }),
            surface::CANCEL_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::ANSWER_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_answer(payload).await)
                }
            }),
            surface::ANSWER_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::MODELS_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    Ok::<Value, Error>(crate::cli::catalog::model_list(&w.config.config_dir))
                }
            }),
            surface::MODELS_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::COMMANDS_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    let env = crate::cli::config::clean_env(&w.config);
                    Ok::<Value, Error>(
                        crate::cli::catalog::command_list(
                            &w.config.config_dir,
                            &w.config.claude_bin,
                            &env,
                        )
                        .await,
                    )
                }
            }),
            surface::COMMANDS_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::ON_SESSION_DELETED_ID,
        typed(
            RegisterFunction::new_async(move |event: Value| {
                let w = w.clone();
                async move {
                    let id = event["output"]["session_id"]
                        .as_str()
                        .or_else(|| event["input"]["session_id"].as_str())
                        .or_else(|| event["session_id"].as_str())
                        .map(str::to_string);
                    if let Some(id) = id {
                        w.wait_resumed().await;
                        w.forget(&id).await;
                    }
                    Ok::<Value, Error>(Value::Null)
                }
            }),
            surface::ON_SESSION_DELETED_ID,
        )
        .metadata(internal()),
    );
    let handle = iii.observe(
        Source::function("session::on-deleted").capture([Capture::Input, Capture::Output]),
        surface::ON_SESSION_DELETED_ID,
    );
    tracing::info!(observer = %handle.id(), "observing session::on-deleted");
    std::mem::forget(handle);

    let w = worker.clone();
    iii.register_function(
        surface::SESSIONS_LIST_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.sessions_list())
                }
            }),
            surface::SESSIONS_LIST_ID,
        ),
    );
}

/// A function with its description and schemas from the harness's surface
/// catalogue ([`surface`]).
fn typed(function: RegisterFunction, id: &str) -> RegisterFunction {
    let spec = surface::register_spec(id);
    let schema = |root| serde_json::to_value(root).expect("a schema serializes");
    function
        .description(spec.description)
        .request_format(schema(&spec.request_schema))
        .response_format(schema(&spec.response_schema))
}

impl Worker {
    fn sessions_list(&self) -> Value {
        let w = self.world();
        let sessions = w
            .sessions
            .values()
            .filter(|s| s.parent.is_none())
            .map(|s| SessionRow {
                session_id: s.session_id.clone(),
                cwd: s.cwd.clone(),
                background_id: s.bg.clone(),
                claude_session_id: s.claude_session_id.clone(),
                running: self.pane(&s.session_id).is_some(),
                turn_id: s.turn_id(),
                attach: s.bg.as_ref().map(|bg| format!("claude attach {bg}")),
            })
            .collect();
        serde_json::to_value(SessionList { sessions }).unwrap_or_default()
    }

    pub fn now(&self) -> u64 {
        now_ms()
    }
}
