//! Fast mode is picked, and Claude answers at normal speed: the conversation
//! says so, and why.
//!
//! Claude Code goes on without a word, and its transcript has only the speed of
//! each reply. The reason it tells when it is asked ([`models::fast_mode`]).

use std::sync::Arc;

use serde_json::Value;

use crate::cli::catalog;
use crate::cli::config::clean_env;
use crate::cli::models::{self, FastMode};
use crate::cli::sess::Sess;
use crate::cli::worker::Worker;

/// Said when Claude Code gives no reason this worker knows.
const SLOW: &str = "Fast mode is picked, but Claude answers at normal speed. Fast mode needs \
                    usage credits, a model that has it, and an organization that allows it; \
                    it also pauses after a rate limit.";

/// The line for what Claude Code said of fast mode.
fn line(said: Option<&FastMode>) -> String {
    let why = said.and_then(|said| match (said.state.as_str(), said.off.as_deref()) {
        ("cooldown", _) => Some("it pauses after a rate limit"),
        ("off", Some(off)) => Some(match off {
            "free" => "it needs a paid Claude plan",
            "preference" => "your organization turned it off",
            "extra_usage_disabled" => "it needs usage credits, which are off for this account",
            "network_error" => "Claude Code could not check whether you have it",
            "not_first_party" => "this API provider does not have it",
            "disabled_by_env" => "CLAUDE_CODE_DISABLE_FAST_MODE is set",
            "model_not_allowed" => "this model does not have it",
            _ => return None,
        }),
        _ => None,
    });
    match why {
        Some(why) => {
            format!("Fast mode is picked, but Claude answers at normal speed: {why}.")
        }
        None => SLOW.to_string(),
    }
}

/// Whether the reply with this `usage` is the first at normal speed since fast
/// mode was picked. A `fastMode` in the person's settings says nothing here: not
/// every model has it.
fn first_slow(s: &mut Sess, usage: &Value) -> bool {
    let picked = |l: &crate::cli::sess::Launch| l.options.picked.fast_mode == Some(true);
    if !s.launch.as_ref().is_some_and(picked) {
        s.slow_said = false;
        return false;
    }
    match usage["speed"].as_str() {
        Some("fast") => {
            s.slow_said = false;
            false
        }
        Some("standard") => !std::mem::replace(&mut s.slow_said, true),
        _ => false,
    }
}

impl Worker {
    /// Says once that Claude answers at normal speed though fast mode is
    /// picked. The reply does not wait for the reason.
    pub(crate) fn tell_slow(self: &Arc<Self>, id: &str, usage: &Value) {
        if self.with(id, |s| first_slow(s, usage)) != Some(true) {
            return;
        }
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let said = me.fast_mode_now(&id).await;
            tracing::info!(session = %id, ?said, "fast mode is picked, and Claude answers at normal speed");
            me.notice(&id, &line(said.as_ref())).await;
        });
    }

    /// What Claude Code says of fast mode on the conversation's account and
    /// model. Nothing where a run of its own would answer for another sign-in:
    /// for an account whose sign-in is not in its folder, and for a key a
    /// program of the person's hands out.
    async fn fast_mode_now(&self, id: &str) -> Option<FastMode> {
        let (elsewhere, model) = self.with(id, |s| {
            let pinned = s.account.as_ref().is_some_and(|a| a.pinned());
            let model = s.launch.as_ref().and_then(|l| l.model.clone());
            (pinned && s.config_dir.is_none(), model)
        })?;
        let config = self.claude_config(id);
        let helper = &catalog::settings(&config.config_dir)["apiKeyHelper"];
        if elsewhere || helper.as_str().is_some_and(|helper| !helper.is_empty()) {
            return None;
        }
        models::fast_mode(&config, &clean_env(&config), model.as_deref()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::worker::tests_support;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::Duration;

    /// A worker whose Claude Code says `said` of fast mode when it is asked.
    fn worker(root: &Path, said: &str) -> Arc<Worker> {
        let answer = format!(
            r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"models","response":{said}}}}}"#
        );
        let bin = root.join("claude");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{0}/asked'\nread -r line\necho '{answer}'\ncat > /dev/null\n",
            root.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut w = tests_support::worker(root);
        Arc::get_mut(&mut w)
            .expect("nothing else holds it yet")
            .config
            .claude_bin = bin;
        tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), Sess::new("s1", "/tmp"));
        w
    }

    fn picks(w: &Worker, options: Value) {
        let launch = json!({
            "version": 1, "hooks": false, "stream": false, "model": "claude-opus-5-5",
            "effort": null, "options": options,
        });
        w.with("s1", |s| s.launch = serde_json::from_value(launch).unwrap());
    }

    /// What the Chat hears after a reply at `speed`.
    async fn hears(w: &Arc<Worker>, speed: &str) -> Vec<String> {
        let before = tests_support::notices(w).len();
        let line = json!({ "type": "assistant", "message": {
            "id": "m1", "role": "assistant", "model": "claude-opus-5-5",
            "content": [{ "type": "text", "text": "Rye." }], "usage": { "speed": speed },
        } });
        let tells = w.with("s1", |s| {
            let said = s.slow_said;
            let tells = first_slow(s, &line["message"]["usage"]);
            s.slow_said = said;
            tells
        });
        w.on_assistant("s1", &line).await;
        for _ in 0..500 {
            if tells != Some(true) || tests_support::notices(w).len() > before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tests_support::notices(w)[before..].to_vec()
    }

    // Prevents: a person who picked fast mode, and pays for it, never told
    // that Claude Code runs without it, or left to guess why.
    #[tokio::test]
    async fn fast_mode_that_does_not_run_is_said_once_with_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let off = r#"{"fast_mode_state":"off","fast_mode_disabled_reason":"extra_usage_disabled"}"#;
        let w = worker(root, off);
        // Nobody asked for it.
        picks(&w, json!({}));
        assert!(hears(&w, "standard").await.is_empty());
        picks(&w, json!({ "own": { "fast_mode": true } }));
        assert!(hears(&w, "standard").await.is_empty());
        assert!(!root.join("asked").exists());

        picks(&w, json!({ "picked": { "fast_mode": true } }));
        let told = "Fast mode is picked, but Claude answers at normal speed: it needs usage \
                    credits, which are off for this account.";
        assert_eq!(hears(&w, "standard").await, [told]);
        assert!(hears(&w, "standard").await.is_empty());
        let asked = std::fs::read_to_string(root.join("asked")).unwrap();
        assert!(asked.contains(r#""fastMode":true"#), "{asked}");
        assert!(asked.contains(r#""model":"claude-opus-5-5""#), "{asked}");
        assert!(asked.contains(r#""disableAllHooks":true"#), "{asked}");
        // It ran, and stops again.
        assert!(hears(&w, "fast").await.is_empty());
        assert_eq!(hears(&w, "standard").await.len(), 1);
    }

    // Prevents: a reason that is not the person's, or none at all.
    #[test]
    fn what_claude_code_does_not_explain_gets_the_general_line() {
        let says = |state: &str, off: Option<&str>| {
            line(Some(&FastMode {
                state: state.into(),
                off: off.map(str::to_string),
            }))
        };
        assert_eq!(line(None), SLOW);
        for (state, off) in [
            ("on", None),
            ("off", None),
            ("off", Some("pending")),
            ("off", Some("sdk_opt_in_required")),
        ] {
            assert_eq!(says(state, off), SLOW, "{state} {off:?}");
        }
        assert!(says("cooldown", None).ends_with("it pauses after a rate limit."));
        assert!(says("off", Some("model_not_allowed")).ends_with("this model does not have it."));
    }
}
