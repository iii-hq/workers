use std::sync::Mutex;

use async_trait::async_trait;

use super::*;
use crate::functions::scm::{CODE_EMPTY_MESSAGE, CODE_NO_MODEL};

struct Writing {
    answer: Result<Value, Error>,
    seen: Mutex<Vec<Value>>,
}

impl Writing {
    fn new(answer: Result<Value, Error>) -> Self {
        let seen = Mutex::new(Vec::new());
        Self { answer, seen }
    }

    fn says(text: &str) -> Self {
        Self::new(Ok(json!({ "text": text, "model": "small::one" })))
    }
}

#[async_trait]
impl Router for Writing {
    async fn complete(&self, _: Value) -> Result<Value, Error> {
        panic!("only router::draft writes these")
    }

    async fn draft(&self, payload: Value) -> Result<Value, Error> {
        self.seen.lock().unwrap().push(payload);
        self.answer.clone()
    }
}

fn kind(id: &str) -> &'static Kind {
    KINDS.iter().find(|kind| kind.id == id).unwrap()
}

fn request(text: &str) -> TextRequest {
    serde_json::from_value(json!({ "text": text, "_caller_worker_id": "w-1" })).unwrap()
}

fn code(error: Error) -> (String, String) {
    match error {
        Error::Remote { code, message, .. } => (code, message),
        other => panic!("expected a coded error, got {other:?}"),
    }
}

#[test]
fn every_kind_has_a_function_of_its_own_and_stays_internal() {
    let mut functions: Vec<_> = KINDS.iter().map(|kind| kind.function).collect();
    functions.dedup();
    assert_eq!(functions.len(), KINDS.len());
    for kind in &KINDS {
        // The permission rules and `fp` know them by this name.
        assert!(kind.function.starts_with("shell::scm::"));
        let metadata = kind.metadata();
        assert_eq!(metadata["internal"], true);
        // The router refuses a declaration with any other field.
        let mut fields: Vec<_> = metadata["writing_kind"]
            .as_object()
            .unwrap()
            .keys()
            .collect();
        fields.sort();
        assert_eq!(fields, ["id", "instructions", "label", "max_input_chars"]);
        assert!(!kind.rules.contains("Reply"));
    }
}

/// `llm-router` tries these rules on fixed cases with a real model, every week.
#[test]
fn the_weekly_run_has_the_rules_of_today() {
    let commit = (
        "shell::scm::commit-message",
        crate::functions::commit_draft::metadata(),
    );
    let now: Value = std::iter::once(commit)
        .chain(KINDS.iter().map(|kind| (kind.function, kind.metadata())))
        .map(|(id, metadata)| {
            json!({ "function_id": id, "worker_name": "ide", "metadata": metadata })
        })
        .collect();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../llm-router/tests/writing_prompts/kinds/ide.json"
    );
    if std::env::var("UPDATE_GOLDENS").is_ok_and(|value| value == "1") {
        let text = serde_json::to_string_pretty(&now).unwrap();
        std::fs::write(path, text + "\n").unwrap();
    }
    let kept = std::fs::read_to_string(path).unwrap_or_default();
    let kept: Value = serde_json::from_str(&kept).unwrap_or_default();
    assert!(
        kept == now,
        "{path} has other rules: run `UPDATE_GOLDENS=1 cargo test the_weekly_run`"
    );
}

#[tokio::test]
async fn the_material_its_place_and_the_change_are_passed_on() {
    let writing = Writing::says("fix login");
    let req = serde_json::from_value(json!({
        "text": "DIFF",
        "scope": ["project:prj_1", "repo:o/n"],
        "previous": "login",
        "change": "again",
    }))
    .unwrap();
    let out = kind("stash").write(&writing, req).await.unwrap();
    assert_eq!(
        out,
        TextResponse {
            text: "fix login".into(),
            model: "small::one".into()
        }
    );
    kind("branch")
        .write(&writing, request("DIFF"))
        .await
        .unwrap();
    assert_eq!(
        *writing.seen.lock().unwrap(),
        [
            json!({
                "kind": "stash",
                "text": "DIFF",
                "scope": ["project:prj_1", "repo:o/n"],
                "previous": "login",
                "change": "again",
            }),
            json!({ "kind": "branch", "text": "DIFF" }),
        ]
    );
}

#[tokio::test]
async fn a_change_without_a_previous_text_is_left_out() {
    // The router refuses such a call.
    let writing = Writing::says("fix login");
    let req = serde_json::from_value(json!({
        "text": "DIFF", "scope": [], "previous": " ", "change": "shorter",
    }))
    .unwrap();
    kind("stash").write(&writing, req).await.unwrap();
    assert_eq!(
        *writing.seen.lock().unwrap(),
        [json!({ "kind": "stash", "text": "DIFF" })]
    );
}

#[tokio::test]
async fn nothing_to_write_about_asks_no_model() {
    let writing = Writing::says("fix login");
    let error = kind("branch")
        .write(&writing, request(" \n"))
        .await
        .unwrap_err();
    assert_eq!(code(error).0, CODE_EMPTY_TEXT);
    assert!(writing.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failures_say_what_to_do_and_never_the_material() {
    for (theirs, ours) in [
        ("function_not_found", CODE_NO_WRITER),
        ("router/no_model", CODE_NO_MODEL),
        ("router/bad_answer", CODE_EMPTY_MESSAGE),
    ] {
        let writing = Writing::new(Err(fail(theirs, "SECRET DIFF")));
        let error = kind("branch")
            .write(&writing, request("DIFF"))
            .await
            .unwrap_err();
        let (code, message) = code(error);
        assert_eq!(code, ours);
        assert!(!message.contains("SECRET DIFF"), "{message}");
    }
    let writing = Writing::says("日本語");
    let error = kind("branch")
        .write(&writing, request("DIFF"))
        .await
        .unwrap_err();
    assert_eq!(code(error).0, CODE_EMPTY_MESSAGE);
}

#[test]
fn a_branch_name_is_one_git_takes() {
    for (said, name) in [
        ("fix/login-form", "fix/login-form"),
        ("`fix/ABC-12 Login.`\n\nBecause", "fix/ABC-12-Login"),
        ("\n -don't..stop//now- ", "dont.stop/now"),
        ("feat/ Käse", "feat/K-se"),
        ("release/1.2.lock", "release/1.2-lock"),
        ("foo..lock", "foo-lock"),
        ("HEAD", ""),
        ("日本語", ""),
    ] {
        assert_eq!(branch_name(said), name, "{said}");
    }
    let long = branch_name(&"word-".repeat(30));
    assert_eq!(long.len(), 64);
    // Cut right behind a separator.
    assert_eq!(branch_name(&format!("{}-b", "a".repeat(63))).len(), 63);
}

#[tokio::test]
async fn a_fence_around_the_text_goes() {
    let writing = Writing::says("```text\nfix/login\n```");
    let out = kind("branch").write(&writing, request("DIFF")).await;
    assert_eq!(out.unwrap().text, "fix/login");
}

#[test]
fn a_stash_message_is_one_line() {
    assert_eq!(
        one_line("\n\"Login form: errors.\"\nmore"),
        "Login form: errors"
    );
    assert_eq!(
        one_line("Login form, errors half done."),
        "Login form, errors half done"
    );
    // A pair around the whole goes, a quote that belongs to the text stays.
    for (said, kept) in [
        ("`Login form`.", "Login form"),
        (
            "Rework the retry loop in `fetchUser`",
            "Rework the retry loop in `fetchUser`",
        ),
        ("Rename 'foo' to 'bar'.", "Rename 'foo' to 'bar'"),
        ("`foo` and `bar`", "`foo` and `bar`"),
    ] {
        assert_eq!(one_line(said), kept);
    }
}
