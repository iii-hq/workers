//! The agent's own name for its session (`session_info_update`), passed on
//! to the harness, which decides whether the conversation takes it.

use serde_json::{Value, json};

use crate::history::FRAMING;
use crate::host::Host;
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

/// Best effort: a harness from before the function keeps the title it has.
pub(crate) async fn pass_on(host: &dyn Host, session_id: &str, update: &Value) {
    let Some(title) = title(update) else {
        return;
    };
    let payload = json!({"session_id": session_id, "title": title});
    if let Err(error) = host.call(AGENT_NAMED_FN, payload, TIMEOUT_MS).await {
        tracing::debug!(%session_id, %error, "the harness did not take the agent's name for the session");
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
