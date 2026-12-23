//! Which conversation a Claude Code session is: `III_SESSION_ID`, its iii
//! session id, and `III_HARNESS_ID` in its shell, as acp-client gives its
//! agents. A command there names its own conversation with them, such as
//! `iii call harness::observe session_id=$III_SESSION_ID …`.
//!
//! They come in the `env` of a settings file the conversation has for itself
//! (`Config::conversation_settings_file`): what every session starts with
//! (`hooks::settings`), and its ids. Checked on Claude Code 2.1.357:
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

use anyhow::Result;
use serde_json::json;

use crate::cli::config::NS;
use crate::cli::hooks;
use crate::cli::worker::Worker;

impl Worker {
    /// Writes the settings file the conversation `id` starts with.
    pub(crate) fn write_conversation_settings(&self, id: &str) -> Result<()> {
        // The boot makes them before anything can start Claude Code.
        let mut settings = self.settings.get().cloned().unwrap_or_else(|| json!({}));
        hooks::for_conversation(&mut settings, id, NS);
        if self.with(id, |s| s.delegated) == Some(true) {
            crate::cli::delegated::restrict(&mut settings);
        }
        hooks::write_settings(&self.config.conversation_settings_file(id), &settings)
    }

    /// Writes again, at the boot, the file of each conversation that starts
    /// on its own: its daemon may start it with no word from the worker (the
    /// person opens it in `claude agents`), and the proxy or the engine may
    /// have another address since.
    pub(crate) fn refresh_conversation_settings(&self) {
        let own: Vec<String> = self
            .world()
            .sessions
            .values()
            .filter(|s| s.launch.as_ref().is_some_and(|l| l.own_settings))
            .map(|s| s.session_id.clone())
            .collect();
        for id in own {
            if let Err(error) = self.write_conversation_settings(&id) {
                tracing::warn!(session = %id, error = format!("{error:#}"), "writing the conversation's Claude Code settings failed; its next start tries again");
            }
        }
    }

    /// For a deleted conversation whose session no daemon can start again:
    /// one still in a daemon's list keeps the file it starts with.
    pub(crate) fn drop_conversation_settings(&self, id: &str) {
        let _ = std::fs::remove_file(self.config.conversation_settings_file(id));
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use serde_json::{Value, json};

    use crate::cli::config::Config;
    use crate::cli::hooks;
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
  attach) stty raw -echo 2>/dev/null; printf '\033[2J\033[H\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> "$OUT/typed" ;;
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
        let job = root.join("claude-config/jobs/00000001/state.json");
        let mut state: Value = serde_json::from_str(&read(job.clone())).unwrap();
        state["worktreePath"] = json!("/w/tree");
        std::fs::write(&job, state.to_string()).unwrap();
        end(&w, &root, "s_ana");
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
            json!({ "III_URL": "ws://127.0.0.1:2", "III_SESSION_ID": "s_ana", "III_HARNESS_ID": "claude-code" })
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
