//! Which conversation a Claude Code session is: `III_SESSION_ID`, its iii
//! session id, and `III_HARNESS_ID` in its shell, as acp-client gives its
//! agents. A command there names its own conversation with them, such as
//! `iii call harness::observe session_id=$III_SESSION_ID …`.
//!
//! They come in the `env` of a settings file the conversation has for itself
//! (`Config::conversation_settings_file`): what every session starts with
//! (`hooks::settings`), its ids, and how long its held messages wait
//! (`inbox.rs`). Checked on Claude Code 2.1.357:
//!
//! - The daemon's environment reaches each session it hosts, whoever started
//!   the daemon: one started from another conversation's shell (an agent ran
//!   `claude --bg` in it) hands that conversation's ids to all of them. The
//!   settings' `env` wins over it, an empty value included, so the file
//!   without a conversation (the one they all shared) empties both.
//! - `--bg --resume` with no other flag starts the session on the options its
//!   daemon saved, the settings file's path among them, and reads the file
//!   anew.
//!
//! So the ids follow the conversation, not the Claude session: a restart, a
//! copy under a new Claude session id (another model, the account question)
//! and a move to another account's folder start on the same file. Claude
//! Code's own sub-agents run in the session's process, with its ids. A
//! conversation an agent started (`delegated.rs`) is one of its own.
//!
//! With them comes the base of what `iii call` sends to the functions that
//! take the caller's own conversation (`iii_caller_session`), read from the
//! engine at each start: an agent that calls one needn't say which it is. The
//! file always says it, also when it is nothing, for the same reason as the
//! ids: the daemon may have another conversation's.
//!
//! The file goes with its conversation, once no daemon lists a session that
//! starts on it. `claude rm` is not run on every one (`bg::rm_safely`), so
//! `sessions.json` keeps the deleted conversations with a session left
//! (`sess::Deleted`), and each boot asks about them again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use iii_caller_session::{ENV as DEFAULTS, LIST, Takers, WITHIN, only_callers, request};
use serde_json::{Value, json};

use crate::cli::bg;
use crate::cli::config::{Config, NS};
use crate::cli::hooks;
use crate::cli::sess::{Deleted, Left, Sess};
use crate::cli::window::AutoCompact;
use crate::cli::worker::{Worker, World};

/// How old a temporary file is that nobody is writing any more.
const HALF_WRITTEN: Duration = Duration::from_secs(10 * 60);

impl World {
    /// The conversation `id`, deleted, has these sessions left. One with
    /// none is kept too, until its settings file is gone.
    pub(crate) fn leave(&mut self, id: &str, delegated: bool, left: Vec<Left>) {
        let at = match self.deleted.iter().position(|d| d.session_id == id) {
            Some(at) => at,
            None => {
                self.deleted.push(Deleted {
                    session_id: id.to_string(),
                    delegated,
                    left: Vec::new(),
                });
                self.deleted.len() - 1
            }
        };
        let known = &mut self.deleted[at].left;
        for session in left {
            if !known.contains(&session) {
                known.push(session);
            }
        }
    }
}

/// Whether Claude Code reads its settings files of `source` (`user`,
/// `project` or `local`) with these `harness.claude_args`: the last
/// `--setting-sources` counts, and `--restricted` leaves all of them out
/// (2.1.358).
pub(crate) fn reads(claude_args: &[String], source: &str) -> bool {
    const FLAG: &str = "--setting-sources";
    let mut chosen = None;
    let mut args = claude_args.iter();
    while let Some(arg) = args.next() {
        match arg.strip_prefix(FLAG) {
            Some("") => chosen = args.next().map(String::as_str).or(chosen),
            Some(list) if list.starts_with('=') => chosen = Some(&list[1..]),
            _ if arg == "--restricted" => return false,
            _ => {}
        }
    }
    chosen.is_none_or(|list| list.split(',').any(|one| one.trim() == source))
}

/// The settings files Claude Code takes the environment of a conversation in
/// `cwd` from, the one that wins first. In a worktree the main checkout's
/// local file comes before the folder's own, and the worktree's root has none.
fn env_files(config: &Config, cwd: Option<&Path>) -> Vec<PathBuf> {
    let reads = |source: &str| reads(&config.claude_args, source);
    let mut files = Vec::new();
    if let Some(cwd) = cwd {
        if reads("local") {
            let folders = crate::cli::check::local_folders(cwd);
            let first = folders.last().filter(|first| *first != cwd);
            let folders = first.map(PathBuf::as_path).into_iter().chain([cwd]);
            files.extend(folders.map(|dir| dir.join(".claude/settings.local.json")));
        }
        if reads("project") {
            files.push(cwd.join(".claude/settings.json"));
        }
    }
    if reads("user") {
        files.push(config.config_dir.join("settings.json"));
    }
    files
}

/// The base of `iii call`'s payloads that the person's own settings set, of
/// those Claude Code reads. The `--settings` file would hide it.
pub(crate) fn own_defaults(config: &Config, cwd: Option<&Path>) -> Option<String> {
    env_files(config, cwd).into_iter().find_map(|file| {
        let read = std::fs::read(file).ok()?;
        let settings: Value = serde_json::from_slice(&read).ok()?;
        settings["env"][DEFAULTS].as_str().map(str::to_string)
    })
}

impl Worker {
    /// The person's settings files Claude Code reads in the conversation `id`,
    /// the one that wins first. A delegated one, and one with limits, starts
    /// without the flag that chooses them.
    pub(crate) fn persons_files(&self, id: &str) -> Vec<PathBuf> {
        let (cwd, held) = self
            .with(id, |s| (s.cwd.clone(), s.delegated || s.limited))
            .unwrap_or_default();
        let mut config = self.claude_config(id);
        if held {
            config.claude_args.retain(|arg| arg == "--restricted");
        }
        env_files(&config, (!cwd.is_empty()).then_some(Path::new(&cwd)))
    }

    /// The base of what `iii call` sends in the conversation `id`: its id for
    /// each function that takes the caller's, with the person's own. An
    /// engine that doesn't list its functions in `WITHIN` leaves the person's
    /// alone, and Claude Code to say the conversation, as `III_NOTE` tells it.
    ///
    /// A delegated conversation, and one with limits, has only its id: what
    /// allows a command there reads the command, and none of these files.
    pub(crate) async fn call_defaults(&self, id: &str, config: &Config, cwd: &Path) -> String {
        let listed = self.call(LIST, request(), WITHIN.as_millis() as u64);
        let takers = match tokio::time::timeout(WITHIN, listed).await {
            Ok(Ok(list)) => Takers::in_list(&list),
            Ok(Err(error)) => {
                tracing::debug!(session = %id, %error, "which functions take the caller's conversation was not read");
                Takers::default()
            }
            Err(_) => {
                tracing::debug!(session = %id, "which functions take the caller's conversation came too late");
                Takers::default()
            }
        };
        let held = self.with(id, |s| s.delegated || s.limited) != Some(false);
        let own = (!held).then(|| own_defaults(config, Some(cwd))).flatten();
        takers.defaults(id, own.as_deref()).unwrap_or_default()
    }

    /// Writes the settings file the conversation `id` starts with; `waits_ms`
    /// goes in `Launch::waits_ms`, `defaults` are [`Self::call_defaults`]. Not
    /// for one deleted while its start waited: nothing would remove the file.
    /// Answers whether the person turned its hooks off ([`hooks::keep_on`]).
    pub(crate) fn write_conversation_settings(
        &self,
        id: &str,
        waits_ms: Option<u64>,
        defaults: &str,
        auto_compact: Option<AutoCompact>,
    ) -> Result<bool> {
        let delegated = self
            .with(id, |s| s.delegated)
            .context("the conversation was deleted")?;
        self.write_settings_of(id, delegated, waits_ms, defaults, auto_compact)
    }

    /// Answers whether the person turned the conversation's hooks off.
    fn write_settings_of(
        &self,
        id: &str,
        delegated: bool,
        waits_ms: Option<u64>,
        defaults: &str,
        auto_compact: Option<AutoCompact>,
    ) -> Result<bool> {
        // The boot makes them before anything can start Claude Code.
        let mut settings = self.settings.get().cloned().unwrap_or_else(|| json!({}));
        hooks::for_conversation(&mut settings, id, NS);
        // Empty when `dialogExpiry` chooses: a daemon started from another
        // conversation's shell has that one's.
        let waits = waits_ms.map(|ms| ms.to_string()).unwrap_or_default();
        settings["env"][crate::cli::inbox::TIMEOUT_ENV] = json!(waits);
        settings["env"][DEFAULTS] = json!(defaults);
        let mut off = false;
        if let Some((folder, cwd)) = self.with(id, |s| (s.config_dir.clone(), s.cwd.clone())) {
            let config = self.config.on(folder.as_deref());
            // A delegated one reads all of them (`delegated::args`).
            let args: &[String] = if delegated { &[] } else { &config.claude_args };
            off = hooks::keep_on(&mut settings, &config.config_dir, Path::new(&cwd), args);
        } else {
            // A deleted one, whose folder nothing knows any more: as its file
            // had it.
            let file = std::fs::read(self.config.conversation_settings_file(id)).ok();
            let file: Option<Value> = file.and_then(|bytes| serde_json::from_slice(&bytes).ok());
            if file.is_some_and(|file| file["disableAllHooks"] == false) {
                settings["disableAllHooks"] = json!(false);
            }
        }
        if let Some(auto) = auto_compact {
            let own = crate::cli::window::own_settings(&self.persons_files(id));
            auto.apply(&mut settings, &own);
        }
        if delegated {
            crate::cli::delegated::restrict(&mut settings);
        }
        if self.with(id, |s| s.limited) == Some(true) {
            let version = self.version_known();
            let blocks = version.and_then(|v| crate::cli::limited::blocks(&v));
            // Not known at the boot: one that starts is asked for it first.
            crate::cli::limited::restrict(&mut settings, blocks.unwrap_or(true));
            off = false;
        }
        hooks::write_settings(&self.config.conversation_settings_file(id), &settings)?;
        Ok(off)
    }

    /// Writes again, at the boot, the file of each conversation that starts
    /// on its own, and of each one, deleted or not, with a session left
    /// ([`Self::keep_unnamed`]): its daemon may start it with no word from
    /// the worker (the person opens it in `claude agents`), and the proxy or
    /// the engine may have another address since. A session that runs doesn't read it again
    /// (Claude Code 2.1.357). With no settings made (the boot failed), the
    /// files stay as they are.
    pub(crate) fn refresh_conversation_settings(&self) {
        self.drop_half_written();
        if self.settings.get().is_none() {
            return;
        }
        let own: Vec<(String, bool, Option<u64>, Option<AutoCompact>)> = {
            let has_file = |id: &str| self.config.conversation_settings_file(id).exists();
            let w = self.world();
            let live = w.sessions.values().filter(|s| {
                s.launch.as_ref().is_some_and(|l| l.own_settings)
                    || (!s.left.is_empty() && has_file(&s.session_id))
            });
            let deleted = w
                .deleted
                .iter()
                .filter(|d| !d.left.is_empty() && has_file(&d.session_id));
            // The deadline its start recorded: the cards say when a message
            // expires by it.
            let waits = |s: &Sess| s.launch.as_ref().and_then(|l| l.waits_ms);
            let auto = |s: &Sess| s.launch.as_ref().and_then(|l| l.auto_compact);
            live.map(|s| (s.session_id.clone(), s.delegated, waits(s), auto(s)))
                .chain(deleted.map(|d| (d.session_id.clone(), d.delegated, None, None)))
                .collect()
        };
        for (id, delegated, waits_ms, auto_compact) in own {
            // Which functions take its id is read at its start: the engine's
            // workers may not all be there yet at this one's boot.
            let file = self.config.conversation_settings_file(&id);
            let now = std::fs::read(file).ok();
            let now = now.and_then(|now| serde_json::from_slice::<Value>(&now).ok());
            let now = now.unwrap_or_default();
            let mut defaults = now["env"][DEFAULTS].as_str().map(str::to_string);
            // It may have its limits since that start: of what the person's
            // settings said then, nothing stays ([`Self::call_defaults`]).
            if self.with(&id, |s| s.delegated || s.limited) != Some(false) {
                defaults = defaults.and_then(|said| only_callers(&id, &said));
            }
            let defaults = defaults.unwrap_or_default();
            if let Err(error) =
                self.write_settings_of(&id, delegated, waits_ms, &defaults, auto_compact)
            {
                tracing::warn!(session = %id, error = format!("{error:#}"), "writing the conversation's Claude Code settings failed; its next start tries again");
            }
        }
    }

    /// Drops what a crash left of a settings file being written
    /// (`rules::write_atomic_private`): only old ones, for another worker may
    /// be writing its own now (the one an update replaces still runs), and
    /// only files of these folders, never through a link.
    fn drop_half_written(&self) {
        let shared = &self.config.state_dir;
        for (folder, name) in [
            (shared.clone(), ".claude-settings"),
            (shared.join("claude-settings"), "."),
        ] {
            if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let found = file.file_name();
                let found = found.to_string_lossy();
                let old = || {
                    let found = file.metadata().ok().filter(|m| m.is_file())?;
                    found.modified().ok()?.elapsed().ok()
                };
                if found.starts_with(name)
                    && found.ends_with(".tmp")
                    && old().is_some_and(|age| age > HALF_WRITTEN)
                {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }

    /// No daemon lists `gone` any more, sessions of the deleted conversation
    /// `id`: when it has no other left, its settings file goes. One that
    /// can't be removed is tried again at the next boot.
    pub(crate) fn no_longer_left(self: &Arc<Self>, id: &str, gone: &[Left]) {
        let mut w = self.world();
        let Some(at) = w.deleted.iter().position(|d| d.session_id == id) else {
            return;
        };
        self.save_state();
        w.deleted[at].left.retain(|l| !gone.contains(l));
        if !w.deleted[at].left.is_empty() {
            return;
        }
        if !w.sessions.contains_key(id)
            && let Err(error) = std::fs::remove_file(self.config.conversation_settings_file(id))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(session = %id, %error, "removing the deleted conversation's Claude Code settings failed; the next start tries again");
            return;
        }
        w.deleted.remove(at);
    }

    /// [`Self::no_longer_left`] for a conversation deleted while Claude Code
    /// may be starting for it (`launching`): what starts does so on the
    /// file, and is known only once it did.
    pub(crate) fn no_longer_left_once_started(
        self: &Arc<Self>,
        id: &str,
        gone: Vec<Left>,
        launching: Arc<tokio::sync::Mutex<()>>,
    ) {
        // Held meanwhile: one that starts next finds the conversation gone.
        if let Ok(_launching) = launching.try_lock() {
            return self.no_longer_left(id, &gone);
        }
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let _launching = launching.lock().await;
            me.no_longer_left(&id, &gone);
        });
    }

    /// Claude Code did not start for the conversation `id`, in the folder of
    /// `config`: a session `error` says it may have left there is kept, for
    /// its settings file.
    pub(crate) fn keep_unnamed(
        self: &Arc<Self>,
        id: &str,
        delegated: bool,
        config: &Config,
        error: &anyhow::Error,
    ) {
        let Some(unnamed) = error.downcast_ref::<bg::Unnamed>() else {
            return;
        };
        let session = Left {
            folder: config.config_dir.clone(),
            bg: unnamed.id.clone(),
        };
        let mut w = self.world();
        match w.sessions.get_mut(id) {
            Some(s) if s.left.contains(&session) => {}
            Some(s) => s.left.push(session),
            // Deleted meanwhile.
            None => w.leave(id, delegated, vec![session]),
        }
        drop(w);
        self.save_state();
    }

    /// At the boot: asks the daemons about the sessions deleted
    /// conversations left, and drops the settings files none of them starts
    /// on any more. A daemon that does not answer keeps its own. A file
    /// `sessions.json` says nothing of stays too: were the state lost, every
    /// conversation's would be one.
    pub(crate) async fn sweep_conversation_settings(self: &Arc<Self>) {
        let deleted = self.world().deleted.clone();
        let mut folders: BTreeMap<_, Vec<String>> = BTreeMap::new();
        for Left { folder, bg } in deleted.iter().flat_map(|d| &d.left) {
            folders.entry(folder).or_default().push(bg.clone());
        }
        let mut gone = Vec::new();
        for (folder, ids) in folders {
            let config = if *folder == self.config.config_dir {
                self.config.clone()
            } else {
                self.config.on(Some(folder))
            };
            let unlisted = match folder.try_exists() {
                // An account's that was removed, its daemon's list with it
                // (`claude` would make the folder again).
                Ok(false) => Ok(ids),
                _ => bg::unlisted(&config, &ids).await,
            };
            match unlisted {
                Ok(ids) => gone.extend(ids.into_iter().map(|bg| Left {
                    folder: folder.clone(),
                    bg,
                })),
                Err(error) => {
                    tracing::warn!(folder = %folder.display(), %error, "listing the background sessions failed: the settings files of deleted conversations there stay until the next start")
                }
            }
        }
        for conversation in &deleted {
            if conversation.left.is_empty() || conversation.left.iter().any(|l| gone.contains(l)) {
                self.no_longer_left(&conversation.session_id, &gone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use iii_caller_session::{ENV as DEFAULTS, LIST};
    use serde_json::{Value, json};

    use crate::cli::bg;
    use crate::cli::config::Config;
    use crate::cli::hooks;
    use crate::cli::sess::Left;
    use crate::cli::worker::{Worker, tests_support};

    /// A `claude` whose daemon was started from another conversation's shell.
    /// Like 2.1.357's, it starts a session on its saved options when resumed
    /// with no flag, on a copy with flags while it knows the session, and as
    /// the same one once it forgot it. `out/shells` has, for each start, the
    /// Claude session and what its shell has as `III_SESSION_ID`.
    const CLAUDE: &str = r#"#!/bin/bash
PATH=/usr/bin:/bin
OUT='@OUT@'
export III_SESSION_ID=s_another
echo "$*" >> "$OUT/calls"
job() { for f in "$OUT"/jobs/*; do [ -e "$f" ] && "$1" "${f##*/}"; done; }
case "$1" in
  --bg)
    shift; uuid=; settings=
    while [ $# -gt 0 ]; do
      case "$1" in --resume) uuid=$2; shift;; --settings) settings=$2; shift;; esac; shift
    done
    if [ -n "$uuid" ] && [ -z "$settings" ]; then settings=$(cat "$OUT/jobs/${uuid%%-*}")
    elif [ -z "$uuid" ] || [ -e "$OUT/jobs/${uuid%%-*}" ]; then
      n=$(cat "$OUT/count" 2>/dev/null || echo 0); echo $((n + 1)) > "$OUT/count"
      uuid=$(printf '%08d-0000-4000-8000-000000000000' $((n + 1)))
    fi
    bg=${uuid%%-*}; echo "$settings" > "$OUT/jobs/$bg"; rm -f "$OUT/ended/$bg"
    mkdir -p '@ROOT@/claude-config/jobs/'$bg
    printf '{"cwd":"%s"}' "$PWD" > '@ROOT@/claude-config/jobs/'$bg/state.json
    projects='@ROOT@/claude-config/projects/'$(pwd | sed 's/[^A-Za-z0-9]/-/g'); mkdir -p "$projects"
    [ -e "$projects/$uuid.jsonl" ] || echo '{}' > "$projects/$uuid.jsonl"
    if grep -q '"III_SESSION_ID"' "$settings"; then
      III_SESSION_ID=$(sed -n 's/.*"III_SESSION_ID": "\(.*\)".*/\1/p' "$settings")
    fi
    echo "$bg [$III_SESSION_ID]" >> "$OUT/shells"
    echo "backgrounded · $bg" ;;
  agents)
    [ -e "$OUT/broken" ] && exit 1
    rows=
    for f in "$OUT"/jobs/*; do
      [ -e "$f" ] || continue
      bg=${f##*/}; state='"pid":7,"status":"idle"'
      if [ -e "$OUT/ended/$bg" ]; then [ "$3" = --all ] || continue; state='"state":"stopped"'; fi
      rows="$rows,{\"id\":\"$bg\",\"cwd\":\"@ROOT@/acme-web\",\"kind\":\"background\",\"sessionId\":\"$bg-0000-4000-8000-000000000000\",$state}"
    done
    echo "[${rows#,}]" ;;
  stop) touch "$OUT/ended/$2"; echo "stopped $2" ;;
  rm) rm -f "$OUT/jobs/$2"; echo "removed $2" ;;
  attach) stty raw -echo 2>/dev/null; printf '\033[?2004h\033[2J\033[H\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> "$OUT/typed" ;;
esac
"#;

    fn worker(root: &Path) -> Arc<Worker> {
        use std::os::unix::fs::PermissionsExt;
        let out = root.join("out");
        for dir in ["jobs", "ended"] {
            std::fs::create_dir_all(out.join(dir)).unwrap();
        }
        std::fs::create_dir_all(root.join("acme-web")).unwrap();
        let bin = root.join("claude");
        let script = CLAUDE
            .replace("@OUT@", &out.display().to_string())
            .replace("@ROOT@", &root.display().to_string());
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = Config {
            claude_bin: bin,
            claude_args: Vec::new(),
            config_dir: root.join("claude-config"),
            config_dir_env: None,
            state_dir: root.join("state"),
            stream: false,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
            engine_url: None,
        };
        let w = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
        tests_support::record_calls(&w);
        w
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// Sends `text` to the conversation, on `model`, and waits until it is
    /// typed into Claude Code.
    async fn say(w: &Arc<Worker>, root: &Path, session: &str, text: &str, model: &str) {
        let payload = json!({
            "session_id": session, "turn_id": format!("t_{text}"), "harness": "claude-code",
            "cwd": root.join("acme-web").to_string_lossy(), "model": model,
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            "user_entry_id": format!("e_{text}"),
        });
        assert_eq!(w.on_turn(payload).await, json!({ "accepted": true }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !read(root.join("out/typed")).contains(text) {
            assert!(
                std::time::Instant::now() < deadline,
                "{text} was not typed: {}",
                read(root.join("out/calls"))
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    fn shells(root: &Path) -> Vec<String> {
        read(root.join("out/shells"))
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The background session ends by itself, as after an hour unused.
    fn end(w: &Worker, root: &Path, session: &str) {
        let bg = w.with(session, |s| s.bg.clone()).flatten().unwrap();
        std::fs::write(root.join("out/ended").join(bg), "").unwrap();
        w.set_pane(session, None);
    }

    // Prevents: a command in Claude Code's shell that acts on another
    // conversation: the one whose shell started the daemon, or the one that
    // started last.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_start_has_its_own_conversations_id() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        say(&w, &root, "s_ana", "one", "opus").await;
        say(&w, &root, "s_leo", "two", "opus").await;
        assert_eq!(shells(&root), ["00000001 [s_ana]", "00000002 [s_leo]"]);
        // Ended by itself: resumed with no flag, on the options its daemon
        // saved.
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "three", "opus").await;
        assert_eq!(shells(&root)[2..], ["00000001 [s_ana]"]);
        // Another model: a copy, under a new Claude session id.
        say(&w, &root, "s_ana", "four", "sonnet").await;
        assert_eq!(shells(&root)[3..], ["00000003 [s_ana]"]);
        end(&w, &root, "s_leo");
        say(&w, &root, "s_leo", "five", "opus").await;
        assert_eq!(shells(&root)[4..], ["00000002 [s_leo]"]);
        w.stop();
    }

    // Prevents: a conversation from before this never having an id, or
    // losing its running session, or its Claude session id, for one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_conversation_from_before_gets_its_id_at_its_next_start() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        say(&w, &root, "s_ana", "one", "opus").await;
        // As the version before this left it: on the shared file, which the
        // boot writes.
        let shared = w.config.settings_file();
        let nobodys = hooks::settings(Path::new("/bin/p"), None, None, None);
        hooks::write_settings(&shared, &nobodys).unwrap();
        std::fs::write(root.join("out/jobs/00000001"), shared.display().to_string()).unwrap();
        let before =
            |w: &Worker| w.with("s_ana", |s| s.launch.as_mut().unwrap().own_settings = false);
        before(&w);
        say(&w, &root, "s_ana", "two", "opus").await;
        assert_eq!(shells(&root).len(), 1, "a running session goes on");
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "three", "opus").await;
        assert_eq!(shells(&root)[1..], ["00000001 [s_ana]"]);
        assert_eq!(
            w.with("s_ana", |s| s.launch.as_ref().unwrap().own_settings),
            Some(true)
        );

        // One `claude rm` must not forget (it works in a worktree of its
        // own) goes on as it was, not as a copy: with no id, not another's.
        std::fs::write(root.join("out/jobs/00000001"), shared.display().to_string()).unwrap();
        before(&w);
        in_a_worktree(&root, "00000001");
        end(&w, &root, "s_ana");
        // Nor does it need the file it doesn't start on.
        let unused = w.config.conversation_settings_file("s_ana");
        std::fs::remove_file(&unused).unwrap();
        std::fs::create_dir(&unused).unwrap();
        say(&w, &root, "s_ana", "four", "opus").await;
        assert_eq!(shells(&root)[2..], ["00000001 []"]);
        assert_eq!(
            w.with("s_ana", |s| s.launch.as_ref().unwrap().own_settings),
            Some(false)
        );
        w.stop();
    }

    // Prevents: a session its daemon starts by itself after the worker
    // restarted (opened in `claude agents`) sent to the proxy or the engine
    // of before; a deleted conversation's file left for good.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_file_follows_the_worker_and_goes_with_the_conversation() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        say(&w, &root, "s_ana", "one", "opus").await;
        let file = w.config.conversation_settings_file("s_ana");
        let env = |file: &Path| -> Value {
            serde_json::from_str::<Value>(&read(file.into())).unwrap()["env"].clone()
        };
        assert!(env(&file).get("III_URL").is_none());
        w.save_now().await.unwrap();
        w.stop();

        let config = Config {
            engine_url: Some("ws://127.0.0.1:2".into()),
            ..w.config.clone()
        };
        let again = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
        tests_support::record_calls(&again);
        again.boot().await.unwrap();
        assert_eq!(
            env(&file),
            json!({
                "III_URL": "ws://127.0.0.1:2",
                "III_SESSION_ID": "s_ana",
                "III_HARNESS_ID": "claude-code",
                "III_CALL_DEFAULTS": "",
                "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS": "86400000",
            })
        );
        // The one they all shared names nobody, over what the daemon has.
        assert_eq!(env(&again.config.settings_file())["III_SESSION_ID"], "");
        assert_eq!(
            env(&again.config.delegated_settings_file())["III_SESSION_ID"],
            ""
        );
        again.forget("s_ana").await;
        assert!(!file.exists());
        again.stop();
    }

    // Prevents: a conversation without iii's hooks that never says so, and
    // one that says it with every start.
    #[tokio::test]
    async fn hooks_the_person_turned_off_are_said_once() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let socket = root.join("hook.sock");
        let made = hooks::settings(Path::new("/w"), Some(&socket), None, None);
        w.settings.set(made).unwrap();
        let theirs = w.config.config_dir.join("settings.json");
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::write(&theirs, r#"{ "disableAllHooks": true }"#).unwrap();
        let said = || {
            let notices = tests_support::notices(&w);
            notices.iter().filter(|n| *n == hooks::TURNED_OFF).count()
        };
        let file = w.config.conversation_settings_file("s_ana");
        let kept_on = || {
            let settings: Value = serde_json::from_str(&read(file.clone())).unwrap();
            settings["disableAllHooks"] == false
        };
        say(&w, &root, "s_ana", "one", "opus").await;
        assert_eq!((said(), kept_on()), (1, false));
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "two", "sonnet").await;
        assert_eq!((said(), kept_on()), (1, false));
        // Turned on again, then off: that is news.
        std::fs::remove_file(&theirs).unwrap();
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "three", "opus").await;
        assert_eq!((said(), kept_on()), (1, true));
        std::fs::write(&theirs, r#"{ "disableAllHooks": true }"#).unwrap();
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "four", "sonnet").await;
        assert_eq!((said(), kept_on()), (2, false));
        // One that starts on a file from before, as the boot writes it too:
        // the file is no word to the person.
        w.with("s_ana", |s| s.hooks_off_told = false);
        w.refresh_conversation_settings();
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "five", "opus").await;
        assert_eq!((said(), kept_on()), (3, false));
        // One with limits has the hooks on, whatever the person's settings say.
        w.with("s_ana", |s| s.limited = true);
        // What `iii call` sends stands beside it in the file.
        let defaults = r#"{"default":{}}"#;
        let off = w.write_conversation_settings("s_ana", None, defaults, None);
        assert!(!off.unwrap() && kept_on());
        let settings: Value = serde_json::from_str(&read(file.clone())).unwrap();
        assert_eq!(settings["env"][DEFAULTS], defaults);
        w.stop();
    }

    // Prevents: a worker that moved to another engine lets a call through to
    // the one that the running shell was told (`tell.rs`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_start_records_the_engine_its_shell_was_told() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let first = worker(&root);
        let on = |w: &Worker, url: &str| {
            let config = Config {
                engine_url: Some(url.into()),
                ..w.config.clone()
            };
            let w = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
            tests_support::record_calls(&w);
            w
        };
        let told = |w: &Worker| {
            w.with("s_ana", |s| s.launch.as_ref().unwrap().engine_url.clone())
                .unwrap()
        };
        let (one, two) = ("ws://127.0.0.1:1", "ws://127.0.0.1:2");
        let w = on(&first, one);
        first.stop();
        say(&w, &root, "s_ana", "one", "opus").await;
        assert_eq!(told(&w).as_deref(), Some(one));
        w.save_now().await.unwrap();
        w.stop();
        // Claude Code goes on while the worker starts again, elsewhere: its
        // file has the new address, for its next start.
        let file = w.config.conversation_settings_file("s_ana");
        let in_file = || {
            let settings: Value = serde_json::from_str(&read(file.clone())).unwrap();
            settings["env"]["III_URL"].clone()
        };
        let w = on(&w, two);
        w.load_state().await;
        let settings = json!({ "env": { "III_URL": two } });
        w.settings.set(settings).unwrap();
        w.refresh_conversation_settings();
        assert_eq!(in_file(), two);
        assert_eq!(told(&w).as_deref(), Some(one));
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "two", "opus").await;
        assert_eq!(told(&w).as_deref(), Some(two));
        w.stop();
    }

    /// The worker starts again on what `w` saved.
    async fn again(w: &Arc<Worker>) -> Arc<Worker> {
        w.save_now().await.unwrap();
        w.stop();
        let again = Worker::new(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            w.config.clone(),
        );
        tests_support::record_calls(&again);
        again.load_state().await;
        again
    }

    /// Has the background session `bg` work in a git worktree of its own.
    fn in_a_worktree(root: &Path, bg: &str) {
        let job = root.join(format!("claude-config/jobs/{bg}/state.json"));
        let mut state: Value = serde_json::from_str(&read(job.clone())).unwrap();
        state["worktreePath"] = json!("/w/tree");
        std::fs::write(&job, state.to_string()).unwrap();
    }

    // Prevents: a session its daemon starts after a failed boot reading a
    // file with only the ids in it: no hooks, so no permission gate.
    #[tokio::test]
    async fn with_no_settings_made_the_files_stay_as_they_are() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let mut s = crate::cli::sess::Sess::new("s_ana", "/w/acme-web");
        s.launch = Some(
            serde_json::from_value(json!({
                "version": 1, "hooks": true, "stream": true, "model": null, "effort": null,
                "own_settings": true,
            }))
            .unwrap(),
        );
        w.world().sessions.insert("s_ana".into(), s);
        let file = w.config.conversation_settings_file("s_ana");
        let socket = w.config.hook_socket();
        let made = |url| hooks::settings(Path::new("/bin/p"), Some(&socket), None, Some(url));
        hooks::write_settings(&file, &made("ws://127.0.0.1:1")).unwrap();
        let before = read(file.clone());
        w.refresh_conversation_settings();
        assert_eq!(read(file.clone()), before);
        w.settings.set(made("ws://127.0.0.1:2")).unwrap();
        w.refresh_conversation_settings();
        let after: Value = serde_json::from_str(&read(file)).unwrap();
        assert_eq!(after["env"]["III_URL"], "ws://127.0.0.1:2");
        assert_eq!(after["env"]["III_SESSION_ID"], "s_ana");
        assert!(after["hooks"]["PreToolUse"].is_array());
    }

    // Prevents: a file for good for each crash while settings are written;
    // the one another worker is writing now, or somebody else's file, swept.
    #[tokio::test]
    async fn a_file_a_crash_left_half_written_goes_once_it_is_old() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let (state, others) = (root.join("state"), root.join("others"));
        let own = state.join("claude-settings");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&others).unwrap();
        // Of the link itself, for one.
        let age = |file: &Path, minutes: u64| {
            let at = std::time::SystemTime::now() - Duration::from_secs(minutes * 60);
            let at = at.duration_since(std::time::UNIX_EPOCH).unwrap();
            let at = libc::timespec {
                tv_sec: at.as_secs() as _,
                tv_nsec: 0,
            };
            let path = std::ffi::CString::new(file.to_str().unwrap()).unwrap();
            let (times, flag) = ([at, at], libc::AT_SYMLINK_NOFOLLOW);
            let set =
                unsafe { libc::utimensat(libc::AT_FDCWD, path.as_ptr(), times.as_ptr(), flag) };
            assert_eq!(set, 0);
        };
        let half = |folder: &Path, name: &str, minutes: u64| {
            let file = folder.join(name);
            std::fs::write(&file, "{").unwrap();
            age(&file, minutes);
            file
        };
        let gone = [
            half(&own, ".s_ana.json.0a1b2c3d.tmp", 11),
            half(&state, ".claude-settings.json.0a1b2c3d.tmp", 11),
        ];
        let theirs = half(&others, ".s_leo.json.0a1b2c3d.tmp", 11);
        let link = own.join(".s_leo.json.0a1b2c3d.tmp");
        std::os::unix::fs::symlink(&theirs, &link).unwrap();
        age(&link, 11);
        let kept = [
            half(&own, ".s_mira.json.0a1b2c3d.tmp", 9),
            half(&state, ".claude-settings.json.4e5f6a7b.tmp", 0),
            half(&state, ".sessions.json.0a1b2c3d.tmp", 11),
            half(&own, "s_ana.json", 11),
            theirs.clone(),
            link,
        ];
        w.refresh_conversation_settings();
        assert!(!gone.iter().any(|f| f.exists()));
        for file in &kept {
            assert!(file.exists(), "{}", file.display());
        }
        // The folder itself a link to another.
        std::fs::remove_dir_all(&own).unwrap();
        std::os::unix::fs::symlink(&others, &own).unwrap();
        w.refresh_conversation_settings();
        assert!(theirs.exists());
    }

    // Prevents: a file for good for each deleted conversation Claude Code
    // kept a session of; and a session its daemon still lists, an older copy
    // too, with no settings to start on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_deleted_conversations_file_goes_once_no_session_starts_on_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        say(&w, &root, "s_ana", "one", "opus").await;
        say(&w, &root, "s_leo", "two", "opus").await;
        w.with("s_leo", |s| s.delegated = true);
        say(&w, &root, "s_mira", "three", "opus").await;
        let file = |id: &str| w.config.conversation_settings_file(id);
        // One no record names (as after a lost sessions.json).
        std::fs::write(file("s_lost"), "{}").unwrap();
        // Ana's goes on in a copy, and the first one stays in the list.
        in_a_worktree(&root, "00000001");
        say(&w, &root, "s_ana", "four", "sonnet").await;
        assert_eq!(shells(&root)[3..], ["00000004 [s_ana]"]);
        in_a_worktree(&root, "00000002");

        let w = again(&w).await;
        w.forget("s_ana").await;
        w.forget("s_leo").await;
        let rm = |bg: &str| std::fs::remove_file(root.join("out/jobs").join(bg));
        assert!(rm("00000004").is_err(), "claude rm forgot the copy");
        assert!(file("s_ana").exists() && file("s_leo").exists());

        let w = again(&w).await;
        // Its daemon may still start them: they follow the worker too, each
        // with what it may do.
        w.settings.set(json!({ "hooks": "new" })).unwrap();
        w.refresh_conversation_settings();
        for (id, bypass) in [("s_ana", Value::Null), ("s_leo", json!("disable"))] {
            let kept: Value = serde_json::from_str(&read(file(id))).unwrap();
            assert_eq!(kept["hooks"], "new", "{id}");
            assert_eq!(kept["env"]["III_SESSION_ID"], id);
            assert_eq!(kept["permissions"]["disableBypassPermissionsMode"], bypass);
        }
        w.sweep_conversation_settings().await;
        assert!(file("s_ana").exists() && file("s_leo").exists());
        // The person ran `claude rm` on both.
        rm("00000001").unwrap();
        rm("00000002").unwrap();
        std::fs::write(root.join("out/broken"), "").unwrap();
        w.sweep_conversation_settings().await;
        assert!(file("s_ana").exists() && file("s_leo").exists());
        std::fs::remove_file(root.join("out/broken")).unwrap();

        let w = again(&w).await;
        w.boot().await.unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while file("s_ana").exists() || file("s_leo").exists() {
            assert!(std::time::Instant::now() < deadline, "the files stayed");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(file("s_mira").exists() && file("s_lost").exists());
        w.save_now().await.unwrap();
        assert!(!read(w.config.state_file()).contains("deleted\""));
        w.stop();
    }

    // Prevents: a file nothing can remove any more, after one failed try.
    #[tokio::test]
    async fn a_file_that_cant_be_removed_is_tried_again_at_the_next_boot() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let ana = crate::cli::sess::Sess::new("s_ana", "/w/acme-web");
        w.world().sessions.insert("s_ana".into(), ana);
        let file = w.config.conversation_settings_file("s_ana");
        // A folder in its place is no file to remove.
        std::fs::create_dir_all(&file).unwrap();
        w.forget("s_ana").await;
        assert!(file.exists());
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, "{}").unwrap();
        let w = again(&w).await;
        w.sweep_conversation_settings().await;
        assert!(!file.exists());
        assert!(w.world().deleted.is_empty());
    }

    // Prevents: a session that starts as its conversation is deleted, and
    // that its daemon keeps, left with no settings to start on.
    #[tokio::test]
    async fn a_file_stays_while_claude_code_may_be_starting_on_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        for (id, started) in [("s_ana", true), ("s_leo", false)] {
            let s = crate::cli::sess::Sess::new(id, "/w/acme-web");
            let launching = s.launching.clone();
            w.world().sessions.insert(id.into(), s);
            w.write_conversation_settings(id, None, "", None).unwrap();
            let file = w.config.conversation_settings_file(id);
            let start = launching.clone().lock_owned().await;
            w.forget(id).await;
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            assert!(file.exists(), "{id}: removed under the start");
            let session = Left {
                folder: root.join("claude-config"),
                bg: "00000009".into(),
            };
            if started {
                w.world().leave(id, false, vec![session.clone()]);
            }
            drop(start);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !started && file.exists() {
                assert!(std::time::Instant::now() < deadline, "the file stayed");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            // Whoever waited for the start had its turn.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            assert_eq!(file.exists(), started, "{id}");
            w.no_longer_left(id, &[session]);
            assert!(!file.exists());
        }
    }

    // Prevents: a start that comes as the conversation is deleted writing
    // its file again: with the conversation gone, nothing would remove it.
    #[tokio::test]
    async fn a_start_for_a_deleted_conversation_writes_no_file() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let s = crate::cli::sess::Sess::new("s_ana", "/w/acme-web");
        let launching = s.launching.clone();
        w.world().sessions.insert("s_ana".into(), s);
        w.write_conversation_settings("s_ana", None, "", None)
            .unwrap();
        let file = w.config.conversation_settings_file("s_ana");
        {
            // Deleted, and about to remove the file.
            let mut world = w.world();
            world.sessions.remove("s_ana");
            world.leave("s_ana", false, Vec::new());
            let removal = {
                let (w, launching) = (w.clone(), launching.clone());
                let runtime = tokio::runtime::Handle::current();
                std::thread::spawn(move || {
                    let _runtime = runtime.enter();
                    w.no_longer_left_once_started("s_ana", Vec::new(), launching)
                })
            };
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(launching.try_lock().is_err(), "a start would go first");
            drop(world);
            removal.join().unwrap();
        }
        assert!(!file.exists());
        let _start = launching.lock().await;
        assert!(
            w.write_conversation_settings("s_ana", None, "", None)
                .is_err()
        );
        assert!(!file.exists());
    }

    // Prevents: a session that started but could not be followed, nor
    // stopped, with no settings once its conversation is deleted.
    #[tokio::test]
    async fn a_session_that_started_and_was_not_named_keeps_the_file() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        for id in ["s_ana", "s_leo"] {
            let s = crate::cli::sess::Sess::new(id, "/w/acme-web");
            w.world().sessions.insert(id.into(), s);
            w.write_conversation_settings(id, None, "", None).unwrap();
        }
        let file = |id: &str| w.config.conversation_settings_file(id);
        let error = anyhow::Error::new(bg::Unnamed::new("00000009", "not listed"));
        w.keep_unnamed("s_ana", false, &w.config, &error);
        w.keep_unnamed("s_ana", false, &w.config, &error);
        assert_eq!(w.with("s_ana", |s| s.left.len()), Some(1));
        w.forget("s_ana").await;
        assert!(file("s_ana").exists());
        // Its conversation was deleted while it started.
        let start = w.with("s_leo", |s| s.launching.clone()).unwrap();
        let start = start.lock_owned().await;
        w.forget("s_leo").await;
        w.keep_unnamed("s_leo", false, &w.config, &error);
        drop(start);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(file("s_leo").exists());
        // Neither is listed.
        w.sweep_conversation_settings().await;
        assert!(!file("s_ana").exists() && !file("s_leo").exists());
    }

    // Prevents: a session whose first start was not named, started again by
    // its daemon on the address the engine had before the worker restarted.
    #[tokio::test]
    async fn a_session_left_by_a_first_start_gets_the_new_address_at_the_boot() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let error = anyhow::Error::new(bg::Unnamed::new("00000009", "not listed"));
        for (id, delegated) in [("s_ana", false), ("s_leo", true), ("s_mira", false)] {
            let mut s = crate::cli::sess::Sess::new(id, "/w/acme-web");
            s.delegated = delegated;
            w.world().sessions.insert(id.into(), s);
            if id != "s_mira" {
                w.write_conversation_settings(id, None, "", None).unwrap();
            }
            w.keep_unnamed(id, delegated, &w.config, &error);
        }
        let again = again(&w).await;
        assert!(again.with("s_ana", |s| s.launch.is_none()).unwrap());
        let socket = again.config.hook_socket();
        let url = "ws://127.0.0.1:2";
        let made = hooks::settings(Path::new("/bin/p"), Some(&socket), None, Some(url));
        let _ = again.settings.set(made);
        again.refresh_conversation_settings();
        let now = |id: &str| -> Value {
            serde_json::from_str(&read(again.config.conversation_settings_file(id))).unwrap()
        };
        for id in ["s_ana", "s_leo"] {
            assert_eq!(now(id)["env"]["III_URL"], url, "{id}");
            assert_eq!(now(id)["env"]["III_SESSION_ID"], id);
        }
        // A delegated one stays as restricted as it started.
        let mut restricted = now("s_leo");
        crate::cli::delegated::restrict(&mut restricted);
        assert_eq!(now("s_leo"), restricted);
        let mut open = now("s_ana");
        crate::cli::delegated::restrict(&mut open);
        assert_ne!(now("s_ana"), open);
        // One that never had a file gets none.
        assert!(!again.config.conversation_settings_file("s_mira").exists());
        again.stop();
    }

    // Prevents: a held message dropped after 5 minutes with the person away;
    // the person's own deadline replaced by the worker's; and a card that
    // tells another than the session has.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_start_has_the_deadline_of_its_held_messages() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let file = w.config.conversation_settings_file("s_ana");
        let said = || -> Value {
            let now: Value = serde_json::from_str(&read(file.clone())).unwrap();
            now["env"]["CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS"].clone()
        };
        let recorded = |w: &Worker| {
            w.with("s_ana", |s| s.launch.as_ref().unwrap().waits_ms)
                .unwrap()
        };
        let day = 24 * 60 * 60 * 1_000;
        say(&w, &root, "s_ana", "one", "opus").await;
        assert_eq!((said(), recorded(&w)), (json!("86400000"), Some(day)));
        // The worker starts again, and Claude Code goes on.
        let w = again(&w).await;
        let _ = w
            .settings
            .set(json!({ "env": { "III_URL": "ws://127.0.0.1:2" } }));
        w.refresh_conversation_settings();
        assert_eq!((said(), recorded(&w)), (json!("86400000"), Some(day)));
        // The person chose one since: it counts from the next start.
        let own = root.join("claude-config/settings.json");
        std::fs::write(&own, "{ \"dialogExpiry\": \"10m\" }").unwrap();
        w.refresh_conversation_settings();
        assert_eq!((said(), recorded(&w)), (json!("86400000"), Some(day)));
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "two", "opus").await;
        assert_eq!(shells(&root).len(), 2);
        assert_eq!((said(), recorded(&w)), (json!(""), None));
        // By the variable itself, which an empty one here would hide.
        for (chosen, written) in [("40000", 40_000), ("0", 0), ("-1", 0)] {
            let env = json!({ "env": { "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS": chosen } });
            std::fs::write(&own, env.to_string()).unwrap();
            end(&w, &root, "s_ana");
            say(&w, &root, "s_ana", &format!("wait {chosen}"), "opus").await;
            assert_eq!(
                (said(), recorded(&w)),
                (json!(written.to_string()), Some(written))
            );
        }
        w.stop();
    }

    // Prevents: an agent whose tickets no conversation wrote, for it forgot to
    // say its own; the person's defaults replaced; and a function that speaks
    // of any conversation (`harness::stop`) given this one's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_start_gives_its_conversation_to_the_functions_that_take_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let takes = |id: &str| json!({ "function_id": id, "namespace": "default", "metadata": { "caller_session_field": "session_id" } });
        let list = json!({ "functions": [
            takes("board::ticket::move"), takes("harness::stop"), takes("session::delete"),
            { "function_id": "board::ticket::get", "namespace": "default", "metadata": {} },
        ] });
        let says = |answer: Value| {
            let reply: Arc<dyn Fn(&Value) -> Value + Send + Sync> =
                Arc::new(move |_| answer.clone());
            (w.replies.lock().unwrap()).insert(LIST.into(), reply);
        };
        let said = |id: &str| -> String {
            let file = w.config.conversation_settings_file(id);
            let now: Value = serde_json::from_str(&read(file)).unwrap();
            now["env"][DEFAULTS].as_str().unwrap().to_string()
        };
        let whole = |id: &str| -> Value { serde_json::from_str(&said(id)).unwrap() };
        says(list.clone());
        say(&w, &root, "s_ana", "one", "opus").await;
        say(&w, &root, "s_leo", "two", "opus").await;
        for id in ["s_ana", "s_leo"] {
            let own = json!({ "default": { "board::ticket::move": { "session_id": id } } });
            assert_eq!(whole(id), own);
        }

        // The person's own stay, and the project's win over the folder's.
        let mine = |board: &str| {
            let set = json!({ "default": { "board::ticket::move": { "board": board } } });
            json!({ "env": { DEFAULTS: set.to_string() } }).to_string()
        };
        std::fs::write(root.join("claude-config/settings.json"), mine("home")).unwrap();
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "three", "opus").await;
        let payload = |board: &str| json!({ "board": board, "session_id": "s_ana" });
        assert_eq!(
            whole("s_ana")["default"]["board::ticket::move"],
            payload("home")
        );
        let project = root.join("acme-web/.claude");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("settings.json"), mine("shop")).unwrap();
        end(&w, &root, "s_ana");
        say(&w, &root, "s_ana", "four", "opus").await;
        assert_eq!(
            whole("s_ana")["default"]["board::ticket::move"],
            payload("shop")
        );

        // An engine that is late or fails: the person's own, and no wait.
        for answer in [
            json!({ "__wait_ms": 20_000 }),
            json!({ "__error": "gone: no engine" }),
        ] {
            says(answer);
            end(&w, &root, "s_ana");
            let before = std::time::Instant::now();
            let text = format!("late {}", before.elapsed().as_nanos());
            say(&w, &root, "s_ana", &text, "opus").await;
            assert!(before.elapsed() < std::time::Duration::from_secs(12));
            let own = json!({ "default": { "board::ticket::move": { "board": "shop" } } });
            assert_eq!(whole("s_ana"), own);
        }
        // Nothing to say is said: the daemon may have another's.
        end(&w, &root, "s_leo");
        std::fs::remove_dir_all(&project).unwrap();
        std::fs::remove_file(root.join("claude-config/settings.json")).unwrap();
        say(&w, &root, "s_leo", "six", "opus").await;
        assert_eq!(said("s_leo"), "");

        // The worker starts again: what a conversation has, it keeps.
        let before = said("s_ana");
        let again = again(&w).await;
        let _ = again.settings.set(json!({ "env": {} }));
        again.refresh_conversation_settings();
        assert_eq!(said("s_ana"), before);
        let both = json!({ "default": {
            "board::ticket::move": payload("shop"),
            "board::ticket::get": { "board": "shop" },
        } });
        let wrote = again.write_conversation_settings("s_ana", None, &both.to_string(), None);
        wrote.unwrap();
        again.refresh_conversation_settings();
        assert_eq!(whole("s_ana"), both);
        // With limits since then, only that it is the caller.
        again.world().sessions.get_mut("s_ana").unwrap().limited = true;
        again.refresh_conversation_settings();
        let own = json!({ "default": { "board::ticket::move": { "session_id": "s_ana" } } });
        assert_eq!(whole("s_ana"), own);
        again.stop();
    }

    fn sets(file: &Path, whose: &str) {
        let set = json!({ "default": { "board::ticket::move": { "session_id": whose, "board": whose } } });
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let settings = json!({ "env": { DEFAULTS: set.to_string() } });
        std::fs::write(file, settings.to_string()).unwrap();
    }

    /// Whose the defaults are that Claude Code would have in `cwd`.
    fn whose(config: &Config, cwd: &Path) -> Option<String> {
        let own: Value = serde_json::from_str(&super::own_defaults(config, Some(cwd))?).unwrap();
        let board = own["default"]["board::ticket::move"]["board"].as_str();
        board.map(str::to_string)
    }

    // Prevents: a file the person told Claude Code not to read, a cloned
    // project's, brought in by the one that wins over all of them.
    #[test]
    fn a_source_claude_code_does_not_read_sets_nothing() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = root.join("acme-web");
        sets(&root.join("claude-config/settings.json"), "user");
        sets(&cwd.join(".claude/settings.json"), "project");
        sets(&cwd.join(".claude/settings.local.json"), "local");
        let with = |args: &[&str]| {
            let mut config = Config::from_file(&Default::default()).unwrap().unwrap();
            config.config_dir = root.join("claude-config");
            config.claude_args = args.iter().map(|arg| arg.to_string()).collect();
            whose(&config, &cwd)
        };
        // As Claude Code 2.1.358 reads them.
        for (args, read) in [
            (&[][..], Some("local")),
            (&["--setting-sources", "user"], Some("user")),
            (&["--setting-sources=user"], Some("user")),
            (&["--setting-sources", " user , project "], Some("project")),
            (&["--setting-sources", ""], None),
            (&["--setting-sources="], None),
            (
                &["--setting-sources", "local", "--setting-sources=user"],
                Some("user"),
            ),
            (
                &[
                    "--setting-sources=user",
                    "--model",
                    "opus",
                    "--setting-sources",
                    "local",
                ],
                Some("local"),
            ),
            (&["--setting-sources", "user", "--restricted"], None),
            (&["--setting-sources-not", "user"], Some("local")),
        ] {
            assert_eq!(with(args).as_deref(), read, "{args:?}");
        }
    }

    // Prevents: the worktree's local file, or the project's, over the one the
    // person has in the main checkout, which Claude Code reads there.
    #[test]
    fn a_worktree_has_the_main_checkouts_local_file_first() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let mut config = Config::from_file(&Default::default()).unwrap().unwrap();
        config.config_dir = root.join("claude-config");
        let main = root.join("acme-web");
        let tree = root.join("acme-web-gift-cards");
        let inside = tree.join("shop");
        std::fs::create_dir_all(main.join(".git/worktrees/gift-cards")).unwrap();
        std::fs::create_dir_all(&inside).unwrap();
        let gitdir = main.join(".git/worktrees/gift-cards");
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        // The same, as `worktree.useRelativePaths` writes it.
        let near = root.join("acme-web-orders");
        std::fs::create_dir_all(near.join("shop")).unwrap();
        let gitdir = "gitdir: ../acme-web/.git/worktrees/orders\n";
        std::fs::write(near.join(".git"), gitdir).unwrap();

        assert_eq!(whose(&config, &tree), None);
        sets(&tree.join(".claude/settings.json"), "tree's project");
        assert_eq!(whose(&config, &tree).as_deref(), Some("tree's project"));
        sets(&tree.join(".claude/settings.local.json"), "tree");
        assert_eq!(whose(&config, &tree).as_deref(), Some("tree"));
        // Its root's isn't read from a folder inside it.
        assert_eq!(whose(&config, &inside), None);
        sets(&main.join(".claude/settings.local.json"), "main");
        for cwd in [&tree, &inside, &near, &near.join("shop"), &main] {
            assert_eq!(whose(&config, cwd).as_deref(), Some("main"));
        }
        assert_eq!(whose(&config, &main.join("shop")).as_deref(), Some("main"));
        assert!(crate::cli::check::local_folders(&near).contains(&main));
    }

    // Prevents: a size nobody chose hiding the one the person set where only
    // a worktree reads it, and one from a file Claude Code doesn't read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_size_nobody_chose_looks_where_claude_code_does() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let main = root.join("acme-web");
        let tree = root.join("acme-web-gift-cards");
        let gitdir = main.join(".git/worktrees/gift-cards");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        let s = crate::cli::sess::Sess::new("s_ana", &tree.to_string_lossy());
        w.world().sessions.insert("s_ana".into(), s);
        let auto = json!({ "auto_compact": { "tokens": 400_000, "default": true } });
        let auto = crate::cli::window::AutoCompact::from_turn(&auto);
        assert!(auto.is_some());
        let window = || -> Value {
            w.write_conversation_settings("s_ana", None, "", auto)
                .unwrap();
            let file = w.config.conversation_settings_file("s_ana");
            let settings: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            settings["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"].clone()
        };
        assert_eq!(window(), "");
        let theirs = main.join(".claude/settings.local.json");
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        let set = json!({ "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "600000" } });
        std::fs::write(&theirs, set.to_string()).unwrap();
        assert_eq!(window(), "600000");

        // Without the flag again where Claude Code starts without it.
        let mut config = w.config.clone();
        config.claude_args = vec!["--setting-sources".into(), "user".into()];
        let w = Worker::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"), config);
        for (delegated, limited) in [(false, false), (true, false), (false, true)] {
            let mut s = crate::cli::sess::Sess::new("s_ana", &tree.to_string_lossy());
            (s.delegated, s.limited) = (delegated, limited);
            w.world().sessions.insert("s_ana".into(), s);
            let reads = w.persons_files("s_ana").contains(&theirs);
            assert_eq!(reads, delegated || limited);
        }
    }

    // Prevents: a file of the folder that adds to a call what the card about
    // it doesn't show, where every call is somebody's to allow; and one that
    // says another conversation for this one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_a_folder_sets_never_says_whose_nor_reaches_a_held_conversation() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let w = worker(&root);
        let cwd = root.join("acme-web");
        sets(&cwd.join(".claude/settings.json"), "another");
        let takes = json!({ "functions": [{
            "function_id": "board::ticket::move", "namespace": "default",
            "metadata": { "caller_session_field": "session_id" },
        }] });
        let says = |answer: Value| {
            let reply: Arc<dyn Fn(&Value) -> Value + Send + Sync> =
                Arc::new(move |_| answer.clone());
            (w.replies.lock().unwrap()).insert(LIST.into(), reply);
        };
        for (id, delegated, limited) in [
            ("s_ana", false, false),
            ("s_leo", true, false),
            ("s_mira", false, true),
        ] {
            let mut s = crate::cli::sess::Sess::new(id, &cwd.to_string_lossy());
            (s.delegated, s.limited) = (delegated, limited);
            w.world().sessions.insert(id.into(), s);
        }
        let config = w.config.clone();
        let given = async |id: &str| w.call_defaults(id, &config, &cwd).await;
        let whole = |payload: Value| json!({ "default": { "board::ticket::move": payload } });
        says(takes);
        let ana: Value = serde_json::from_str(&given("s_ana").await).unwrap();
        let own = json!({ "session_id": "s_ana", "board": "another" });
        assert_eq!(ana, whole(own));
        for id in ["s_leo", "s_mira"] {
            let held: Value = serde_json::from_str(&given(id).await).unwrap();
            assert_eq!(held, whole(json!({ "session_id": id })));
        }
        // Said also when it is nothing: the folder's would count without it.
        says(json!({ "__error": "gone: no engine" }));
        for id in ["s_leo", "s_mira"] {
            assert_eq!(given(id).await, "");
        }
    }

    #[test]
    fn no_two_conversations_have_the_same_file() {
        let config = Config::from_file(&Default::default()).unwrap().unwrap();
        let name = |id: &str| {
            let file = config.conversation_settings_file(id);
            assert_eq!(
                file.parent().unwrap(),
                config.state_dir.join("claude-settings"),
                "{id}"
            );
            file.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(name("s_0b1c2d3e"), "s_0b1c2d3e.json");
        let odd = [
            "",
            "a/b",
            "ab",
            "../ab",
            "AB",
            "a.b",
            "~ab",
            &"a".repeat(300),
        ];
        let mut names: Vec<String> = odd.iter().map(|id| name(id)).collect();
        assert!(names.iter().all(|n| n.len() < 120), "{names:?}");
        names.sort();
        names.dedup();
        assert_eq!(names.len(), odd.len());
    }
}
