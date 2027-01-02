//! A name the person typed, which nothing replaces.

use anyhow::Result;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::engine::Call;

pub(super) async fn rename(engine: &impl Call, session_id: &str, title: &str) -> Result<Value> {
    let patch = json!({
        "session_id": session_id, "title": title, "set": { "title_manual": true },
    });
    let error = match engine.call("session::patch-meta", patch).await {
        Ok(renamed) => return Ok(renamed),
        Err(error) => error,
    };
    let missing = matches!(
        error.downcast_ref::<Error>(),
        Some(Error::Remote { code, .. }) if code == "function_not_found"
    );
    if !missing {
        return Err(error);
    }
    // A session-manager from before `patch-meta`: its write replaces the whole
    // metadata, so what is there goes back in.
    let stored = engine
        .call("session::get", json!({ "session_id": session_id }))
        .await?;
    let mut write = json!({
        "session_id": session_id, "title": title, "metadata": stored["meta"]["metadata"],
    });
    write["metadata"]["title_manual"] = json!(true);
    engine.call("session::set-meta", write).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use anyhow::Context;

    use super::*;

    /// Answers `session::patch-meta` with an error of this code, or as told.
    #[derive(Clone)]
    struct Manager {
        patch_fails: Option<&'static str>,
        calls: Arc<Mutex<Vec<(String, Value)>>>,
    }

    impl Call for Manager {
        fn call(
            &self,
            function_id: &str,
            payload: Value,
        ) -> impl Future<Output = Result<Value>> + Send {
            let (manager, function_id) = (self.clone(), function_id.to_owned());
            async move {
                let mut calls = manager.calls.lock().unwrap();
                calls.push((function_id.clone(), payload));
                match (function_id.as_str(), manager.patch_fails) {
                    ("session::patch-meta", Some(code)) => Err(Error::Remote {
                        code: code.into(),
                        message: "no".into(),
                        stacktrace: None,
                    })
                    .context("session::patch-meta failed"),
                    ("session::get", _) => {
                        Ok(json!({ "meta": { "metadata": { "surface": "tui" } } }))
                    }
                    _ => Ok(json!({})),
                }
            }
        }
    }

    async fn renamed(patch_fails: Option<&'static str>) -> (bool, Vec<(String, Value)>) {
        let manager = Manager {
            patch_fails,
            calls: Arc::default(),
        };
        let done = rename(&manager, "s1", "Pears").await.is_ok();
        let calls = manager.calls.lock().unwrap().clone();
        (done, calls)
    }

    #[tokio::test]
    async fn a_typed_name_is_marked_as_the_persons() {
        let (done, calls) = renamed(None).await;
        assert!(done);
        let patch =
            json!({ "session_id": "s1", "title": "Pears", "set": { "title_manual": true } });
        assert_eq!(calls, [("session::patch-meta".to_string(), patch)]);
    }

    #[tokio::test]
    async fn an_older_session_manager_keeps_the_rest_of_the_metadata() {
        let (done, calls) = renamed(Some("function_not_found")).await;
        assert!(done);
        let write = json!({ "session_id": "s1", "title": "Pears",
            "metadata": { "surface": "tui", "title_manual": true } });
        assert_eq!(calls[2], ("session::set-meta".to_string(), write));

        let (done, calls) = renamed(Some("session/not_found")).await;
        assert!(!done && calls.len() == 1);
    }
}
