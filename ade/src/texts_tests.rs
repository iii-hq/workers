use std::sync::Mutex;

use super::*;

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
impl Writer for Writing {
    async fn draft(&self, payload: Value) -> Result<Value, Error> {
        self.seen.lock().unwrap().push(payload);
        self.answer.clone()
    }
}

fn kind(id: &str) -> &'static Kind {
    KINDS.iter().find(|kind| kind.id == id).unwrap()
}

fn input(value: Value) -> TextInput {
    serde_json::from_value(value).unwrap()
}

fn code(error: Error) -> (String, String) {
    match error {
        Error::Remote { code, message, .. } => (code, message),
        other => panic!("expected a coded error, got {other:?}"),
    }
}

#[test]
fn every_kind_has_a_function_of_its_own_and_stays_internal() {
    for kind in &KINDS {
        // The permission rules and `fp` know them by this name.
        assert_eq!(kind.function, format!("ade::texts::{}", kind.id));
        let metadata = kind.metadata();
        assert_eq!(metadata["internal"], true);
        // `writing` refuses a declaration with any other field.
        let described = metadata["writing_kind"].as_object().unwrap();
        let mut fields: Vec<_> = described.keys().collect();
        fields.sort();
        assert_eq!(fields, ["id", "instructions", "label", "max_input_chars"]);
        // Whose words are whose holds for all of them.
        let rules = described["instructions"].as_str().unwrap();
        assert!(rules.starts_with("The material is one JSON object. Only its field `my_words`"));
        assert!(rules.contains("`current_text`") && rules.contains("is not the person speaking"));
        assert!(rules.ends_with(kind.rules));
    }
}

/// `llm-router` tries these rules on fixed cases with a real model, every week.
#[test]
fn the_weekly_run_has_the_rules_of_today() {
    let now: Value = KINDS
        .iter()
        .map(|kind| {
            json!({
                "function_id": kind.function,
                "worker_name": "ade",
                "metadata": kind.metadata(),
            })
        })
        .collect();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../llm-router/tests/writing_prompts/kinds/ade.json"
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
    let writing = Writing::says(" Thanks, fixed. \n");
    // The engine adds who calls.
    let asked = input(json!({
        "text": "TALK",
        "scope": ["project:prj_1", "repo:o/n"],
        "previous": "Fixed",
        "change": "again",
        "_caller_worker_id": "w-1",
    }));
    let out = kind("comment").write(&writing, asked).await.unwrap();
    let expected = TextOutput {
        text: "Thanks, fixed.".into(),
        model: "small::one".into(),
    };
    assert_eq!(out, expected);
    let asked = input(json!({ "text": "TALK", "scope": [], "previous": " " }));
    kind("review").write(&writing, asked).await.unwrap();
    assert_eq!(
        *writing.seen.lock().unwrap(),
        [
            json!({
                "kind": "comment",
                "text": "TALK",
                "scope": ["project:prj_1", "repo:o/n"],
                "previous": "Fixed",
                "change": "again",
            }),
            json!({ "kind": "review", "text": "TALK" }),
        ]
    );
}

#[tokio::test]
async fn nothing_to_write_about_asks_no_model() {
    let writing = Writing::says("text");
    let asked = input(json!({ "text": " \n" }));
    let error = kind("issue").write(&writing, asked).await.unwrap_err();
    assert_eq!(code(error).0, "EMPTY_TEXT");
    assert!(writing.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_change_without_a_text_to_change_asks_no_model() {
    let writing = Writing::says("text");
    for asked in [
        json!({ "text": "TALK", "change": "again" }),
        json!({ "text": "TALK", "change": "shorter", "previous": " \n" }),
    ] {
        let error = kind("comment").write(&writing, input(asked)).await;
        assert_eq!(code(error.unwrap_err()).0, "NO_PREVIOUS");
    }
    assert!(writing.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failures_say_what_to_do_and_never_the_material() {
    for (theirs, ours) in [
        ("function_not_found", "NO_WRITER"),
        ("router/no_model", "NO_MODEL"),
        ("router/bad_answer", "NO_TEXT"),
        ("router/unknown_kind", "WRITER_FAILED"),
    ] {
        let writing = Writing::new(Err(fail(theirs, "SECRET TALK")));
        let asked = input(json!({ "text": "TALK" }));
        let (code, message) = code(kind("issue").write(&writing, asked).await.unwrap_err());
        assert_eq!(code, ours);
        assert!(!message.contains("SECRET"), "{message}");
    }
    for answer in [Ok(json!({ "text": " " })), Ok(json!({}))] {
        let writing = Writing::new(answer);
        let asked = input(json!({ "text": "TALK" }));
        let error = kind("issue").write(&writing, asked).await.unwrap_err();
        assert_eq!(code(error).0, "NO_TEXT");
    }
}
