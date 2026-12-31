use std::sync::Mutex;

use async_trait::async_trait;

use super::*;
use crate::functions::scm::{MessageChange, commit_message};

/// Both ways to a model, and which were taken.
struct Stub {
    draft: Result<Value, Error>,
    seen: Mutex<Vec<(&'static str, Value)>>,
}

impl Stub {
    fn new(draft: Result<Value, Error>) -> Self {
        Self {
            draft,
            seen: Mutex::new(Vec::new()),
        }
    }

    fn writing(text: &str) -> Self {
        Self::new(Ok(json!({ "text": text, "model": "small::one" })))
    }

    fn failing(code: &str) -> Self {
        Self::new(Err(fail(code, "SECRET DIFF")))
    }

    fn calls(&self) -> Vec<&'static str> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }
}

#[async_trait]
impl Router for Stub {
    async fn complete(&self, payload: Value) -> Result<Value, Error> {
        self.seen.lock().unwrap().push(("complete", payload));
        Ok(json!({ "message": { "content": [{ "type": "text", "text": "feat: chat" }] } }))
    }

    async fn draft(&self, payload: Value) -> Result<Value, Error> {
        self.seen.lock().unwrap().push(("draft", payload));
        self.draft.clone()
    }
}

fn request() -> CommitMessageRequest {
    CommitMessageRequest {
        changes: "DIFF".into(),
        recent_subjects: Some(vec!["feat: x".into()]),
        scope: None,
        fallback_model: Some("chat::model".into()),
        previous: None,
        change: None,
    }
}

fn config(model: Option<&str>, instructions: &str) -> CommitMessagesConfig {
    CommitMessagesConfig {
        model: model.map(str::to_string),
        instructions: instructions.into(),
        ..Default::default()
    }
}

async fn ask(
    cfg: &CommitMessagesConfig,
    stub: &Stub,
    req: CommitMessageRequest,
) -> Result<CommitMessageResponse, (String, String)> {
    commit_message(cfg, stub, req, 1)
        .await
        .map_err(|error| match error {
            Error::Remote { code, message, .. } => (code, message),
            other => panic!("expected a coded error, got {other:?}"),
        })
}

#[test]
fn the_function_brings_the_kind_and_stays_internal() {
    let metadata = metadata();
    assert_eq!(metadata["internal"], true);
    let kind = &metadata["writing_kind"];
    assert_eq!(kind["id"], "commit");
    assert_eq!(kind["label"], "Commit message");
    assert_eq!(kind["max_input_chars"], 60_000);
    let rules = kind["instructions"].as_str().unwrap();
    assert!(rules.starts_with("First line: an imperative summary of at most 72 characters."));
    // The router says itself how to answer.
    assert!(!rules.contains("Reply"));
}

#[tokio::test]
async fn without_a_model_of_its_own_the_routers_small_model_writes() {
    let stub = Stub::writing("feat: a\n\nbody");
    let cfg = config(Some("  "), " Use Conventional Commits ");
    let out = ask(&cfg, &stub, request()).await.unwrap();
    assert_eq!(out.message, "feat: a\n\nbody");
    assert_eq!(out.model, "small::one");
    assert_eq!(
        *stub.seen.lock().unwrap(),
        [(
            "draft",
            json!({
                "kind": "commit",
                "text": "Recent commit subjects in this repository:\n- feat: x\n\nThe change to describe:\nDIFF",
                "instructions": "Use Conventional Commits",
            })
        )]
    );
}

#[tokio::test]
async fn a_model_set_by_the_person_writes_alone() {
    let stub = Stub::writing("feat: a");
    let out = ask(&config(Some("own::model"), ""), &stub, request())
        .await
        .unwrap();
    assert_eq!(out.model, "own::model");
    assert_eq!(stub.calls(), ["complete"]);
}

#[tokio::test]
async fn without_the_routers_draft_the_chats_model_writes() {
    let stub = Stub::failing("function_not_found");
    let out = ask(&config(None, ""), &stub, request()).await.unwrap();
    assert_eq!(out.message, "feat: chat");
    assert_eq!(out.model, "chat::model");
    assert_eq!(stub.calls(), ["draft", "complete"]);
}

#[tokio::test]
async fn a_previous_message_and_its_change_are_passed_on() {
    for (change, wire) in [
        (MessageChange::Shorter, "shorter"),
        (MessageChange::Again, "again"),
    ] {
        let stub = Stub::writing("fix: b");
        let mut req = request();
        req.previous = Some("fix: a".into());
        req.change = Some(change);
        ask(&config(None, ""), &stub, req).await.unwrap();
        let seen = stub.seen.lock().unwrap();
        assert_eq!(seen[0].1["previous"], "fix: a");
        assert_eq!(seen[0].1["change"], wire);
        assert!(seen[0].1.get("instructions").is_none());
    }
}

#[tokio::test]
async fn where_it_belongs_is_passed_on() {
    let stub = Stub::writing("fix: b");
    let mut req = request();
    req.scope = Some(vec!["project:prj_1".into(), "repo:o/n".into()]);
    ask(&config(None, ""), &stub, req).await.unwrap();
    let mut req = request();
    req.scope = Some(vec![]);
    ask(&config(None, ""), &stub, req).await.unwrap();
    let seen = stub.seen.lock().unwrap();
    assert_eq!(seen[0].1["scope"], json!(["project:prj_1", "repo:o/n"]));
    assert!(seen[1].1.get("scope").is_none());
}

#[tokio::test]
async fn a_change_without_a_previous_message_is_left_out() {
    // The router refuses such a call.
    let stub = Stub::writing("fix: b");
    let mut req = request();
    req.change = Some(MessageChange::Again);
    ask(&config(None, ""), &stub, req).await.unwrap();
    assert!(stub.seen.lock().unwrap()[0].1.get("change").is_none());
}

#[tokio::test]
async fn failures_have_our_codes_and_never_the_diff() {
    for (theirs, ours) in [
        ("router/no_model", CODE_NO_MODEL),
        ("router/bad_answer", CODE_EMPTY_MESSAGE),
        ("router/unknown_kind", CODE_ROUTER_FAILED),
    ] {
        let stub = Stub::failing(theirs);
        let (code, message) = ask(&config(None, ""), &stub, request()).await.unwrap_err();
        assert_eq!(code, ours);
        assert!(!message.contains("SECRET DIFF"), "{message}");
        // A limit that is used up must not move the cost to the chat's model.
        assert_eq!(stub.calls(), ["draft"]);
    }
    let stub = Stub::new(Err(Error::Timeout));
    let (code, message) = ask(&config(None, ""), &stub, request()).await.unwrap_err();
    assert_eq!(code, CODE_ROUTER_FAILED);
    assert!(message.contains("took too long"), "{message}");
}

#[tokio::test]
async fn an_answer_without_text_is_an_empty_message() {
    for answer in [json!({}), json!({ "text": " \n", "model": "small::one" })] {
        let stub = Stub::new(Ok(answer));
        let (code, _) = ask(&config(None, ""), &stub, request()).await.unwrap_err();
        assert_eq!(code, CODE_EMPTY_MESSAGE);
    }
}
