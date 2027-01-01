//! The permission mode a person picked in the chat (Manual or Auto), for the
//! Claude Code that runs it.
//!
//! - The harness names it in the turn, `skip_permissions.mode`, only where
//!   somebody picked it in this very chat. Full is the skip flag (`skip.rs`).
//! - Claude Code starts with it as `--permission-mode`. A stricter
//!   `defaultMode` of a settings file takes precedence.
//! - It is never beside a mode or the skip flag in `harness.claude_args`, nor
//!   in an agent's sub-agent (`delegated.rs`), a conversation with limits
//!   (`limited.rs`) or one that was handed over (`handed_over.rs`), which reads
//!   the mode at each question.
//! - The session remembers what it started with
//!   ([`crate::cli::sess::Launch::mode`]); another pick restarts it as another
//!   skip setting does, at a turn that finds it idle. A turn that names no
//!   mode restarts nothing, and a start for it keeps the one the last start
//!   had.
//! - Where the harness could not tell the mode (`source: "unresolved"`), a
//!   start with none to keep asks ([`ChatMode::Unsure`]), and the next turn
//!   that can tell sets it right.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cli::check::freedom;

const FLAG: &str = "--permission-mode";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMode {
    Manual,
    Auto,
    /// The harness could not tell it: Claude Code asks, as on Manual.
    Unsure,
}

impl ChatMode {
    /// The mode a turn names; None where nobody picked one, on Full, and
    /// from an older harness.
    pub fn from_turn(payload: &Value) -> Option<Self> {
        let setting = &payload["skip_permissions"];
        match setting["mode"].as_str() {
            _ if setting["on"] == true => None,
            Some("manual") => Some(Self::Manual),
            Some("auto") => Some(Self::Auto),
            _ if setting["source"] == "unresolved" => Some(Self::Unsure),
            _ => None,
        }
    }

    /// The mode a start takes for a turn that `named` one, `before` being the
    /// last start's. `told`: the harness says who decided, so none named means
    /// that nobody picked one.
    pub fn for_start(named: Option<Self>, told: bool, before: Option<Self>) -> Option<Self> {
        match named {
            Some(Self::Manual | Self::Auto) => named,
            None if told && before == Some(Self::Unsure) => None,
            _ => before.or(named),
        }
    }

    /// Whether a Claude Code started in `before` goes on for a turn that
    /// wants `mode` ([`Self::for_start`]). One that is `running` isn't
    /// restarted only because the mode could not be told.
    pub fn fits(mode: Option<Self>, before: Option<Self>, running: bool) -> bool {
        match mode {
            None => before != Some(Self::Unsure),
            Some(Self::Unsure) if running => true,
            _ => mode == before,
        }
    }

    /// The flags that start Claude Code in it, `own` being the `defaultMode`
    /// of the settings files it reads.
    pub fn flags(self, own: Option<&str>) -> [String; 2] {
        let picked = match self {
            Self::Manual | Self::Unsure => "default",
            Self::Auto => "auto",
        };
        let mode = match own.filter(|own| freedom(own) < freedom(picked)) {
            Some(own @ ("dontAsk" | "plan" | "acceptEdits")) => own,
            // `manual`, or a mode Claude Code would not take.
            Some(_) => "default",
            None => picked,
        };
        [FLAG.into(), mode.into()]
    }
}

/// Whether `harness.claude_args` say the mode already.
pub fn in_args(claude_args: &[String]) -> bool {
    crate::cli::skip::in_args(claude_args)
        || claude_args.iter().any(|arg| {
            arg.strip_prefix(FLAG)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::cli::skip::tests::{UUID, eventually, fake_worker, file, lines, turn, work};

    /// [`turn`] of a chat on `mode`, as the harness tells it.
    pub(crate) fn picked(turn_id: &str, cwd: &Path, mode: &str) -> Value {
        let mut payload = turn(turn_id, cwd, turn_id, None);
        payload["skip_permissions"] = match mode {
            "full" => json!({ "on": true, "source": "chat" }),
            mode => json!({ "on": false, "source": "chat", "mode": mode }),
        };
        payload
    }

    pub(crate) fn transcript(root: &Path, cwd: &Path) {
        let file = root
            .join("claude-config/projects")
            .join(crate::cli::worker::slug_for(&cwd.to_string_lossy()))
            .join(format!("{UUID}.jsonl"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}\n").unwrap();
    }

    // Prevents: a mode read out of a turn that skips the prompts, or of one
    // that doesn't name any (an older harness, nobody picked one).
    #[test]
    fn a_turn_names_the_mode_picked_in_its_chat() {
        let of = |setting: Value| ChatMode::from_turn(&json!({ "skip_permissions": setting }));
        let mode = |mode: &str| json!({ "on": false, "source": "chat", "mode": mode });
        assert_eq!(of(mode("manual")), Some(ChatMode::Manual));
        assert_eq!(of(mode("auto")), Some(ChatMode::Auto));
        for other in [
            mode("full"),
            json!({ "on": true, "source": "chat", "mode": "auto" }),
            json!({ "on": false, "source": "project" }),
            json!("manual"),
            Value::Null,
        ] {
            assert_eq!(of(other.clone()), None, "{other}");
        }
        assert_eq!(ChatMode::from_turn(&json!({})), None);
        let unresolved = json!({ "on": false, "source": "unresolved" });
        assert_eq!(of(unresolved), Some(ChatMode::Unsure));
    }

    // Prevents: a mode the harness could not tell winning over the one the
    // last start had, a chat that asks for good after one such turn, and a
    // restart for it while Claude Code runs.
    #[test]
    fn a_mode_nobody_could_tell_lasts_until_one_can() {
        use ChatMode::{Auto, Manual, Unsure};
        for (named, told, before, start) in [
            (Some(Unsure), true, None, Some(Unsure)),
            (Some(Unsure), true, Some(Auto), Some(Auto)),
            (Some(Unsure), true, Some(Unsure), Some(Unsure)),
            (Some(Manual), true, Some(Unsure), Some(Manual)),
            (None, true, Some(Unsure), None),
            (None, true, Some(Manual), Some(Manual)),
            (None, false, Some(Unsure), Some(Unsure)),
            (None, false, None, None),
        ] {
            assert_eq!(ChatMode::for_start(named, told, before), start);
        }
        for (mode, before, running, fits) in [
            (Some(Unsure), None, true, true),
            (Some(Unsure), None, false, false),
            (None, Some(Unsure), true, false),
            (None, Some(Manual), true, true),
            (Some(Manual), Some(Unsure), true, false),
            (Some(Manual), Some(Manual), false, true),
        ] {
            assert_eq!(ChatMode::fits(mode, before, running), fits);
        }
    }

    // Prevents: Auto overriding a stricter settings file, Manual overriding `plan`, a freer
    // settings file winning over Manual, and a mode Claude Code would refuse.
    #[test]
    fn a_stricter_mode_of_the_settings_stays() {
        for (own, manual, auto) in [
            (None, "default", "auto"),
            (Some("default"), "default", "default"),
            (Some("manual"), "default", "default"),
            (Some("plan"), "plan", "plan"),
            (Some("dontAsk"), "dontAsk", "dontAsk"),
            (Some("acceptEdits"), "default", "acceptEdits"),
            (Some("auto"), "default", "auto"),
            (Some("bypassPermissions"), "default", "auto"),
            (Some("sometimes"), "default", "default"),
        ] {
            assert_eq!(ChatMode::Manual.flags(own), [FLAG, manual], "{own:?}");
            assert_eq!(ChatMode::Auto.flags(own), [FLAG, auto], "{own:?}");
        }
    }

    // Prevents: the mode picked in the chat never reaching Claude Code, a
    // restart while it works or at every turn, two restarts for one change,
    // a mode beside the skip flag, and a start for something else that falls
    // back to Claude Code's own auto mode in a chat on Manual.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn claude_code_runs_in_the_mode_picked_in_its_chat() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let out = root.join("out");
        let (starts, typed) = (out.join("starts"), out.join("typed"));
        let settings = w.config.conversation_settings_file("c1");
        let settings = format!("--settings {}", settings.display());
        let run = async |turn: Value| {
            let id = turn["turn_id"].as_str().unwrap().to_string();
            w.on_turn(turn).await;
            eventually(&id, || file(&typed).contains(&id)).await;
            transcript(&root, &cwd);
            lines(&starts)
        };
        let resumed = |flags: &str| format!("--bg --resume {UUID} {settings} {flags}");

        let first = format!("--bg {settings} --permission-mode default");
        assert_eq!(run(picked("t1", &cwd, "manual")).await, [first]);
        assert_eq!(run(picked("t2", &cwd, "manual")).await.len(), 1);
        std::fs::write(out.join("status"), "busy").unwrap();
        assert_eq!(run(picked("t3", &cwd, "auto")).await.len(), 1);
        std::fs::write(out.join("status"), "idle").unwrap();
        let now = run(picked("t4", &cwd, "auto")).await;
        assert_eq!(now[1..], [resumed("--permission-mode auto")]);

        // Turns that name no mode: an older harness, a gate that failed.
        assert_eq!(run(turn("t5", &cwd, "t5", None)).await.len(), 2);
        assert_eq!(run(turn("t6", &cwd, "t6", Some(false))).await.len(), 2);

        let now = run(picked("t7", &cwd, "manual")).await;
        assert_eq!(now[2..], [resumed("--permission-mode default")]);
        let mut effort = turn("t8", &cwd, "t8", Some(false));
        effort["thinking_level"] = json!("high");
        let now = run(effort).await;
        let kept = resumed("--effort high --permission-mode default");
        assert_eq!(&now[3..], std::slice::from_ref(&kept));

        let now = run(picked("t9", &cwd, "full")).await;
        let skips = resumed("--effort high --dangerously-skip-permissions");
        assert_eq!(now[4..], [skips]);

        // The gate doesn't answer right after Full: it asks, and only the
        // next turn that can tell puts it back in its own mode.
        let unsure = |id: &str| {
            let mut payload = turn(id, &cwd, id, None);
            payload["skip_permissions"] = json!({ "on": false, "source": "unresolved" });
            payload
        };
        assert_eq!(&run(unsure("t10")).await[5..], std::slice::from_ref(&kept));
        assert_eq!(run(unsure("t11")).await.len(), 6);
        assert_eq!(run(turn("t12", &cwd, "t12", None)).await.len(), 6);
        let now = run(turn("t13", &cwd, "t13", Some(false))).await;
        let own = resumed("--effort high --permission-mode auto");
        assert_eq!(now[6..], [own]);
        assert_eq!(run(unsure("t14")).await.len(), 7);
        let now = run(picked("t15", &cwd, "manual")).await;
        assert_eq!(now[7..], [kept]);
        w.stop();
    }

    // Prevents: a chat on Manual whose first turn finds no gate starting in
    // Claude Code's own auto mode.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_first_turn_whose_mode_nobody_could_tell_asks() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let cwd = work(&root);
        let w = fake_worker(&root, &[]);
        let mut payload = turn("t1", &cwd, "first", None);
        payload["skip_permissions"] = json!({ "on": false, "source": "unresolved" });
        w.on_turn(payload).await;
        eventually("t1", || file(&root.join("out/typed")).contains("first")).await;
        let settings = w.config.conversation_settings_file("c1");
        let start = format!(
            "--bg --settings {} --permission-mode default",
            settings.display()
        );
        assert_eq!(lines(&root.join("out/starts")), [start]);
        assert_eq!(w.mode_of("c1"), "default");
        w.stop();
    }

    // Prevents: a second `--permission-mode` beside the person's own, a mode
    // given to an agent's sub-agent, and a restart for a mode that wouldn't
    // change anything there.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_persons_own_arguments_and_a_sub_agent_keep_their_mode() {
        let cases: [(&[&str], Option<&str>, &str); 3] = [
            (
                &["--permission-mode", "plan"],
                None,
                " --permission-mode plan",
            ),
            (&["--permission-mode=plan"], None, " --permission-mode=plan"),
            (&[], Some("s_parent"), ""),
        ];
        for (args, parent, flags) in cases {
            let root = tempfile::tempdir().unwrap();
            let root = root.path().canonicalize().unwrap();
            let cwd = work(&root);
            let w = fake_worker(&root, args);
            let out = root.join("out");
            let settings = w.config.conversation_settings_file("c1");
            for (turn_id, mode) in [("t1", "manual"), ("t2", "auto")] {
                let mut payload = picked(turn_id, &cwd, mode);
                if let Some(parent) = parent {
                    payload["parent_session_id"] = json!(parent);
                }
                w.on_turn(payload).await;
                eventually(turn_id, || file(&out.join("typed")).contains(turn_id)).await;
                transcript(&root, &cwd);
            }
            let start = format!("--bg --settings {}{flags}", settings.display());
            assert_eq!(lines(&out.join("starts")), [start], "{args:?}");
            w.stop();
        }
    }
}
