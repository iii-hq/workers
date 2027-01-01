//! The agent's own name for its session (`session_info_update`), passed on
//! to the harness, which decides whether the conversation takes it.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use crate::history::FRAMING;
use crate::host::Host;
use crate::quoted::as_written;
use crate::turn::NOTE_HEAD;

pub(crate) const UPDATE: &str = "session_info_update";
const AGENT_NAMED_FN: &str = "harness::agent-named";
const TIMEOUT_MS: u64 = 5_000;

/// The title `update` gives. None when it has none (Codex also sends its own
/// metadata this way), or when the agent only cut it from the text iii put
/// before the person's words.
fn title(update: &Value) -> Option<&str> {
    let title = update.get("title")?.as_str()?.trim();
    let ours = [NOTE_HEAD, FRAMING]
        .iter()
        .any(|head| title.starts_with(head));
    (!title.is_empty() && !ours).then_some(title)
}

/// The names on their way to the harness, by conversation: a conversation's
/// go one after another, and nothing the agent does waits for them.
#[derive(Clone, Default)]
pub(crate) struct Names(Arc<Mutex<HashMap<String, VecDeque<String>>>>);

impl Names {
    /// Best effort: a harness from before the function keeps the title it has.
    pub(crate) fn pass_on(&self, host: &Arc<dyn Host>, session_id: &str, update: &Value) {
        let Some(title) = title(update) else {
            return;
        };
        let title = as_written("", title);
        {
            let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(waiting) = waiting.get_mut(session_id) {
                waiting.push_back(title.to_string());
                return;
            }
            waiting.insert(session_id.to_string(), VecDeque::from([title.to_string()]));
        }
        let (names, host, session_id) = (self.clone(), host.clone(), session_id.to_string());
        tokio::spawn(async move {
            while let Some(title) = names.next(&session_id) {
                let payload = json!({"session_id": session_id, "title": title});
                if let Err(error) = host.call(AGENT_NAMED_FN, payload, TIMEOUT_MS).await {
                    tracing::debug!(%session_id, %error, "the harness did not take the agent's name for the session");
                }
            }
        });
    }

    /// The conversation's next name; its entry goes with the last one.
    fn next(&self, session_id: &str) -> Option<String> {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let title = waiting.get_mut(session_id)?.pop_front();
        if title.is_none() {
            waiting.remove(session_id);
        }
        title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_of_the_agents_own_is_passed_on() {
        assert_eq!(
            title(&json!({"title": " Retry delays "})),
            Some("Retry delays")
        );
        for update in [
            json!({}),
            json!({"title": null}),
            json!({"title": "  "}),
            json!({"title": format!("{NOTE_HEAD} You can call iii…")}),
            json!({"title": format!("{FRAMING} <earlier_conversation>…")}),
        ] {
            assert_eq!(title(&update), None, "{update}");
        }
    }
}
