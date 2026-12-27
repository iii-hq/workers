//! Asks the harness for the earlier part of a conversation, rendered as text
//! for an agent that joins it, and words the hint for what it left out.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::host::Host;

pub const RENDER_FN: &str = "harness::handoff::render";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Omitted {
    pub count: u64,
    pub from_entry_id: String,
    pub to_entry_id: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Rendered {
    pub text: String,
    #[serde(default)]
    pub omitted: Option<Omitted>,
}

impl Rendered {
    /// Whether it holds any of the messages, and not only the note that they were left
    /// out for their size (`OPEN_TAG` in the harness's `handoff.rs`).
    pub fn has_messages(&self) -> bool {
        self.omitted.is_none() || self.text.contains("<earlier_conversation>")
    }
}

#[derive(Debug, PartialEq)]
pub enum Handoff {
    /// The earlier messages, as text.
    Context(Rendered),
    /// Nothing to hand over.
    Nothing,
    /// The render failed: the context is still owed.
    Failed(String),
}

/// What `harness::handoff::render` answered.
pub fn read_answer(answer: Result<Value, String>) -> Handoff {
    match answer {
        Ok(Value::Null) => Handoff::Nothing,
        // A harness older than the renderer. Only the outer code counts: the
        // harness quotes the errors of the functions it calls.
        Err(e) if e.starts_with("remote error (function_not_found)") => Handoff::Nothing,
        Ok(v) => match serde_json::from_value(v) {
            Ok(rendered) => Handoff::Context(rendered),
            Err(e) => Handoff::Failed(format!("unexpected answer: {e}")),
        },
        Err(e) => Handoff::Failed(e),
    }
}

/// Asks the harness for the messages of `session_id` before `before_entry_id`.
pub async fn render(
    host: &dyn Host,
    session_id: &str,
    before_entry_id: &str,
    limit: Duration,
) -> Handoff {
    let payload = json!({"session_id": session_id, "before_entry_id": before_entry_id});
    let call = host.call(RENDER_FN, payload, limit.as_millis() as u64);
    let answer = match timeout(limit, call).await {
        Ok(answer) => answer,
        Err(_) => Err("no answer in time".to_string()),
    };
    read_answer(answer)
}

/// The note's line that names the entries the rendered text left out.
pub fn range_hint(omitted: &Omitted) -> String {
    let Omitted {
        count,
        from_entry_id: from,
        to_entry_id: to,
    } = omitted;
    format!(
        "- The earlier part below leaves out {count} items, entries {from} to {to}. Read them whole with `iii call session::messages-range session_id=$III_SESSION_ID from_entry_id={from} to_entry_id={to} include_image_data=false` (it answers in pages: pass its `next_cursor` as `cursor`)."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FunctionDef, Handler, Registration};

    const OLDER: &str = "remote error (function_not_found): Function harness::handoff::render not found in namespace default.";

    #[test]
    fn a_text_answer_is_the_context() {
        let omitted = json!({"count": 3, "from_entry_id": "e_a", "to_entry_id": "e_b"});
        assert_eq!(
            read_answer(Ok(json!({"text": "T", "omitted": omitted}))),
            Handoff::Context(Rendered {
                text: "T".into(),
                omitted: Some(Omitted {
                    count: 3,
                    from_entry_id: "e_a".into(),
                    to_entry_id: "e_b".into()
                }),
            })
        );
        assert_eq!(
            read_answer(Ok(json!({"text": "T", "omitted": null}))),
            Handoff::Context(Rendered {
                text: "T".into(),
                omitted: None
            })
        );
    }

    #[test]
    fn nothing_before_and_an_older_harness_owe_nothing() {
        assert_eq!(read_answer(Ok(Value::Null)), Handoff::Nothing);
        assert_eq!(read_answer(Err(OLDER.into())), Handoff::Nothing);
    }

    #[test]
    fn any_other_answer_keeps_it_owed() {
        for answer in [
            Err("invocation timed out".to_string()),
            Err("remote error (invocation_failed): handler error: boom".to_string()),
            Err("remote error (invocation_failed): handler error: session::messages: remote error (function_not_found): Function session::messages not found in namespace default.".to_string()),
            Ok(json!({})),
        ] {
            assert!(matches!(read_answer(answer.clone()), Handoff::Failed(_)), "{answer:?}");
        }
    }

    #[test]
    fn the_hint_names_the_range() {
        let omitted = Omitted {
            count: 7,
            from_entry_id: "e_a".into(),
            to_entry_id: "e_b".into(),
        };
        assert_eq!(
            range_hint(&omitted),
            "- The earlier part below leaves out 7 items, entries e_a to e_b. Read them whole with `iii call session::messages-range session_id=$III_SESSION_ID from_entry_id=e_a to_entry_id=e_b include_image_data=false` (it answers in pages: pass its `next_cursor` as `cursor`)."
        );
    }

    struct Silent;

    #[async_trait::async_trait]
    impl Host for Silent {
        fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
            unreachable!("nothing registers")
        }
        async fn call(&self, _: &str, _: Value, _: u64) -> Result<Value, String> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn no_answer_in_time_keeps_it_owed() {
        let answer = render(&Silent, "s1", "e_t1_user", Duration::from_millis(50)).await;
        assert_eq!(answer, Handoff::Failed("no answer in time".into()));
    }
}
