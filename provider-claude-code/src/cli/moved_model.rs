//! Claude Code moves to another model by itself: the conversation's model
//! follows, and a line says why.
//!
//! It does so when a model's safeguards refuse a message and it asks the next
//! one, and when the organization doesn't allow the model it was started with.
//! Its transcript says both (seen on 2.1.358). The picker shows the
//! conversation's stored `model`, so without this it names a model that no
//! longer answers.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::catalog::model_id;
use crate::cli::in_use::PATCH_META_FN;
use crate::cli::models;
use crate::cli::sess::Want;
use crate::cli::worker::Worker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// The model's safeguards refused a message.
    Refused {
        /// Claude Code asked the other model for this message only.
        once: bool,
    },
    /// The organization's settings don't allow the model.
    Restricted,
}

/// A model Claude Code moved to by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    from: String,
    to: String,
    why: Why,
}

/// The models of a move that holds for the session: it runs on `to` until
/// Claude Code starts again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Went {
    pub from: String,
    pub to: String,
}

/// The model of a catalog key: `claude-code::claude-opus-5-6`, or a plain id.
fn model_of(key: &str) -> Option<String> {
    model_id(key.rsplit("::").next().unwrap_or(key))
}

/// What a `system` line of the transcript says of a move, if it is one.
pub fn read(entry: &Value) -> Option<Moved> {
    let (from, to, why) = match entry["subtype"].as_str()? {
        "model_refusal_fallback" => {
            let once = entry["scope"] == "local";
            let (from, to) = (&entry["originalModel"], &entry["fallbackModel"]);
            (from, to, Why::Refused { once })
        }
        "informational" => {
            let told = entry.get("modelRestriction")?;
            let (from, to) = (&told["requestedModel"], &told["effectiveModel"]);
            (from, to, Why::Restricted)
        }
        _ => return None,
    };
    let (from, to) = (model_id(from.as_str()?)?, model_id(to.as_str()?)?);
    (from != to).then_some(Moved { from, to, why })
}

impl Moved {
    /// What the Chat says, with the models by their names.
    fn line(&self, name: impl Fn(&str) -> String) -> String {
        let (from, to) = (name(&self.from), name(&self.to));
        match self.why {
            Why::Refused { once: true } => {
                format!("{from}'s safeguards refused this message, so {to} answers it.")
            }
            Why::Refused { once: false } => format!(
                "{from}'s safeguards refused this message, so Claude Code goes on with {to}. \
                 The conversation now uses {to}."
            ),
            Why::Restricted => {
                format!("Your organization doesn't allow {from}, so Claude Code uses {to}.")
            }
        }
    }

    /// The conversation's `model` after the move, if it still names the old one.
    fn follow(&self, stored: &str) -> Option<String> {
        let provider = &stored[..stored.rfind("::").map_or(0, |at| at + 2)];
        let same = model_of(stored).as_deref() == Some(self.from.as_str());
        same.then(|| format!("{provider}{}", self.to))
    }
}

impl Worker {
    /// The conversation's stored `model`, as its picker shows it.
    async fn picked_model(&self, id: &str) -> Option<String> {
        let stored = self
            .call("session::get", json!({ "session_id": id }), 10_000)
            .await;
        match stored {
            Ok(stored) => stored["meta"]["metadata"]["model"]
                .as_str()
                .map(str::to_string),
            Err(error) => {
                tracing::debug!(%error, session = %id, "reading the conversation's model failed");
                None
            }
        }
    }

    /// `want` on the model Claude Code moved to, where it names the one from
    /// before: a message that was sent, or queued, before the move. Once the
    /// person picks that one again the conversation names it, and it stays.
    pub(crate) async fn want_after_move(&self, id: &str, want: &Want) -> Want {
        let mut want = want.clone();
        let went = self.with(id, |s| {
            let launched = s.launch.as_ref().and_then(|l| l.model.clone());
            Some((s.went.clone()?, launched))
        });
        let (Some((went, launched)), Some(model)) = (went.flatten(), want.model.clone()) else {
            return want;
        };
        let before =
            model_id(&model).as_ref() == Some(&went.from) || Some(&model) == launched.as_ref();
        if before
            && model != went.to
            && self.picked_model(id).await.as_deref().and_then(model_of) == Some(went.to.clone())
        {
            want.model = Some(went.to);
        }
        want
    }

    /// Says a move in the Chat, and has the conversation's model follow it. A
    /// model the person picked meanwhile stays.
    pub(crate) async fn model_moved(self: &Arc<Self>, id: &str, moved: &Moved) {
        let once = moved.why == (Why::Refused { once: true });
        if !once {
            let went = Went {
                from: moved.from.clone(),
                to: moved.to.clone(),
            };
            self.with(id, |s| s.went = Some(went));
            self.save_state();
        }
        let model = self.picked_model(id).await;
        let next = model.as_deref().and_then(|model| moved.follow(model));
        // Claude Code says a restriction at every start with that model.
        if moved.why == Why::Restricted && model.is_some() && next.is_none() {
            return;
        }
        let config = self.claude_config(id);
        let line = moved.line(|model| models::name(&config, model));
        self.notice(id, &line).await;
        let Some(next) = next.filter(|_| !once) else {
            return;
        };
        let patch = json!({ "session_id": id, "set": { "model": next }, "touch": false });
        if let Err(error) = self.call(PATCH_META_FN, patch, 10_000).await {
            tracing::warn!(%error, session = %id, "the conversation's model could not follow Claude Code's");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support::{calls, notices, record_calls, reply, worker};

    fn refused(scope: &str) -> Value {
        json!({
            "type": "system", "subtype": "model_refusal_fallback", "level": "warning",
            "trigger": "refusal", "direction": "retry", "scope": scope,
            "originalModel": "claude-opus-5-6", "fallbackModel": "claude-opus-4-8",
        })
    }

    fn restricted() -> Value {
        json!({
            "type": "system", "subtype": "informational", "level": "warning",
            "content": "Model \"claude-fable-5-2\" is restricted by your organization's settings.",
            "modelRestriction": {
                "requestedModel": "claude-fable-5-2", "effectiveModel": "claude-opus-5-6", "at": "start",
            },
        })
    }

    /// The notices and the model written after Claude Code's `lines`, in a
    /// conversation whose stored model is `stored`.
    async fn after(stored: &str, lines: &[Value]) -> (Vec<String>, Vec<Value>) {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        let model = std::sync::Arc::new(std::sync::Mutex::new(stored.to_string()));
        let read = model.clone();
        reply(
            &w,
            "session::get",
            move |_| json!({ "meta": { "metadata": { "model": *read.lock().unwrap() } } }),
        );
        reply(&w, PATCH_META_FN, move |patch| {
            *model.lock().unwrap() = patch["set"]["model"].as_str().unwrap().to_string();
            json!({})
        });
        w.world()
            .sessions
            .insert("s1".into(), Sess::new("s1", "/tmp"));
        for line in lines {
            w.on_system("s1", line).await;
        }
        let written = calls(&w)
            .into_iter()
            .filter(|(function, _)| function == PATCH_META_FN)
            .map(|(_, patch)| patch["set"]["model"].clone())
            .collect();
        (notices(&w), written)
    }

    // Prevents: the picker naming one model while another one answers.
    #[tokio::test]
    async fn the_conversation_follows_the_model_claude_code_moved_to() {
        let (said, model) = after("claude-code::claude-opus-5-6", &[refused("session")]).await;
        assert_eq!(model, ["claude-code::claude-opus-4-8"]);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("Opus 5.6's safeguards"), "{said:?}");
        assert!(said[0].contains("goes on with"), "{said:?}");

        // The name in the picker can be the short one, with its context size.
        let (_, model) = after("opus[1m]", &[refused("session")]).await;
        assert_eq!(model, ["claude-opus-4-8"]);
    }

    // Prevents: a line about the organization at every start.
    #[tokio::test]
    async fn a_restricted_model_is_said_once() {
        let lines = [restricted(), restricted()];
        let (said, model) = after("claude-code::claude-fable-5-2", &lines).await;
        assert_eq!(model, ["claude-code::claude-opus-5-6"]);
        assert_eq!(
            said,
            ["Your organization doesn't allow Fable 5.2, so Claude Code uses Opus 5.6."]
        );
    }

    // Prevents: the person's own pick undone by a move from another model.
    #[tokio::test]
    async fn only_the_model_it_moved_from_is_replaced() {
        let (said, model) = after("claude-code::claude-sonnet-5-6", &[refused("session")]).await;
        assert_eq!((said.len(), model.len()), (1, 0));
        let (said, model) = after("claude-code::claude-opus-5-6", &[refused("local")]).await;
        assert_eq!((said.len(), model.len()), (1, 0));
        let other = json!({ "type": "system", "subtype": "informational", "content": "Hm." });
        let (said, model) = after("claude-code::claude-opus-5-6", &[other]).await;
        assert_eq!((said.len(), model.len()), (0, 0));
    }
}
