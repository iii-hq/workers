use super::*;
use std::sync::Mutex;

fn cfg(model: Option<&str>, thinking: CommitThinking, instructions: &str) -> CommitMessagesConfig {
    CommitMessagesConfig {
        model: model.map(str::to_string),
        thinking,
        instructions: instructions.to_string(),
    }
}

fn level(word: &str) -> CommitThinking {
    CommitThinking::try_from(word.to_string()).unwrap()
}

fn code(err: &Error) -> &str {
    match err {
        Error::Remote { code, .. } => code,
        other => panic!("expected a coded error, got {other:?}"),
    }
}

fn message_of(err: &Error) -> &str {
    match err {
        Error::Remote { message, .. } => message,
        other => panic!("expected a coded error, got {other:?}"),
    }
}

// ── model resolution ──────────────────────────────────────────────

#[test]
fn configured_model_wins_over_fallback_and_is_trimmed() {
    let c = cfg(Some("  openai::gpt-5  "), level("low"), "");
    assert_eq!(
        resolve_model(&c, Some("anthropic::sonnet")).unwrap(),
        "openai::gpt-5"
    );
}

#[test]
fn fallback_is_used_when_config_is_unset_or_blank() {
    for model in [None, Some(""), Some("   ")] {
        let c = cfg(model, level("low"), "");
        assert_eq!(
            resolve_model(&c, Some(" anthropic::sonnet ")).unwrap(),
            "anthropic::sonnet"
        );
    }
}

#[test]
fn no_model_anywhere_is_a_coded_error() {
    let c = cfg(None, level("low"), "");
    for fallback in [None, Some(""), Some("  ")] {
        let err = resolve_model(&c, fallback).unwrap_err();
        assert_eq!(code(&err), CODE_NO_MODEL);
        assert!(message_of(&err).contains("no model for commit messages"));
        assert!(message_of(&err).contains("commit_messages.model"));
    }
}

#[test]
fn config_response_trims_model_and_maps_blank_to_null() {
    let r = commit_message_config(&cfg(
        Some(" a::b "),
        level("high"),
        "Use Conventional Commits",
    ));
    assert_eq!(
        r,
        CommitMessageConfigResponse {
            model: Some("a::b".into()),
            thinking: level("high"),
            instructions: "Use Conventional Commits".into(),
        }
    );
    assert_eq!(
        commit_message_config(&cfg(Some("  "), level("low"), "")).model,
        None
    );
    let wire =
        serde_json::to_value(commit_message_config(&CommitMessagesConfig::default())).unwrap();
    assert_eq!(
        wire,
        json!({ "model": null, "thinking": "low", "instructions": "" })
    );
}

// ── provider split ────────────────────────────────────────────────

#[test]
fn split_model_takes_the_first_double_colon() {
    assert_eq!(
        split_model("anthropic::claude-sonnet-4"),
        (Some("anthropic"), "claude-sonnet-4")
    );
    assert_eq!(
        split_model("openrouter::meta::llama:free"),
        (Some("openrouter"), "meta::llama:free")
    );
    assert_eq!(split_model("gpt-5"), (None, "gpt-5"));
    assert_eq!(split_model("ns:model"), (None, "ns:model"));
    assert_eq!(split_model("::model"), (None, "::model"));
    assert_eq!(split_model("provider::"), (None, "provider::"));
}

// ── changes cap ───────────────────────────────────────────────────

#[test]
fn short_changes_pass_through() {
    let exact = "x".repeat(MAX_CHANGES_CHARS);
    assert_eq!(cap_changes(&exact), exact);
    assert_eq!(cap_changes("diff"), "diff");
}

#[test]
fn long_changes_are_cut_on_a_char_boundary_and_marked() {
    // 3-byte chars: a byte-indexed cut at 60_000 would land mid-character.
    let long = "€".repeat(MAX_CHANGES_CHARS + 5);
    let capped = cap_changes(&long);
    assert_eq!(
        capped,
        format!("{}\n[diff truncated]", "€".repeat(MAX_CHANGES_CHARS))
    );

    let ends_in_newline = format!("{}\nrest", "a".repeat(MAX_CHANGES_CHARS - 1));
    assert_eq!(
        cap_changes(&ends_in_newline),
        format!("{}\n[diff truncated]", "a".repeat(MAX_CHANGES_CHARS - 1))
    );
}

// ── prompt ────────────────────────────────────────────────────────

#[test]
fn system_prompt_is_verbatim_and_appends_instructions() {
    let base = system_prompt("");
    assert!(base.starts_with("You write git commit messages for the change the user shows you.\n"));
    assert!(
        base.ends_with("Match the style of the repository's recent subjects when they are given.")
    );
    assert_eq!(system_prompt("  \n "), base);

    let with = system_prompt("Use Conventional Commits");
    assert_eq!(
        with,
        format!(
            "{base}\n\nThe repository's own instructions win over the rules above:\nUse Conventional Commits"
        )
    );
}

#[test]
fn user_text_lists_subjects_then_the_change() {
    assert_eq!(user_text(&[], "DIFF"), "The change to describe:\nDIFF");
    assert_eq!(
        user_text(&["feat: a".into(), " fix: b ".into(), "  ".into()], "DIFF"),
        "Recent commit subjects in this repository:\n- feat: a\n- fix: b\n\nThe change to describe:\nDIFF"
    );
}

#[test]
fn payload_splits_provider_and_sends_thinking_level() {
    let p = build_payload("anthropic::sonnet", &level("medium"), "SYS", "USER", 1234);
    assert_eq!(
        p,
        json!({
            "model": "sonnet",
            "provider": "anthropic",
            "system_prompt": "SYS",
            "messages": [{
                "role": "user",
                "content": [{ "type": "text", "text": "USER" }],
                "timestamp": 1234,
            }],
            "max_output_tokens": 1024,
            "thinking_level": "medium",
            "provider_options": { "anthropic": { "reasoning_effort": "medium" } },
        })
    );
    // `warp` is a level nobody knows: only its provider is told.
    let p = build_payload("a::b", &level("warp"), "SYS", "USER", 1);
    assert_eq!(p["provider_options"]["a"]["reasoning_effort"], "warp");
    assert!(p.get("thinking_level").is_none());
}

#[test]
fn payload_omits_provider_for_bare_ids_and_thinking_for_default() {
    let p = build_payload("gpt-5", &level("default"), "SYS", "USER", 1);
    assert_eq!(p["model"], "gpt-5");
    assert!(p.get("provider").is_none());
    assert!(p.get("thinking_level").is_none());
}

// ── response text ─────────────────────────────────────────────────

#[test]
fn extract_text_joins_text_blocks_and_skips_the_rest() {
    let answer = json!({ "message": { "content": [
        { "type": "thinking", "thinking": "hmm" },
        { "type": "text", "text": "feat: a" },
        { "type": "tool_call", "name": "x" },
        { "type": "text", "text": "\n\nbody" },
    ]}});
    assert_eq!(extract_text(&answer), "feat: a\n\nbody");
    assert_eq!(extract_text(&json!({})), "");
    assert_eq!(
        extract_text(&json!({ "message": { "content": "nope" } })),
        ""
    );
}

#[test]
fn clean_message_strips_fences() {
    assert_eq!(clean_message("  feat: a\n\nbody \n"), "feat: a\n\nbody");
    assert_eq!(clean_message("```\nfeat: a\n```"), "feat: a");
    assert_eq!(
        clean_message("```text\nfeat: a\n\nbody\n```\n"),
        "feat: a\n\nbody"
    );
    assert_eq!(clean_message("```git-commit\nfeat: a\n```"), "feat: a");
    // A first line with spaces is the message, not a tag.
    assert_eq!(
        clean_message("```fix: a thing\n\nbody\n```"),
        "fix: a thing\n\nbody"
    );
    assert_eq!(clean_message("```feat: a```"), "feat: a");
    // Two fences, or a fence that is not the whole text, stay.
    assert_eq!(clean_message("```a``` and ```b```"), "```a``` and ```b```");
    assert_eq!(
        clean_message("feat: a\n\n```\ncode\n```"),
        "feat: a\n\n```\ncode\n```"
    );
}

#[test]
fn clean_message_strips_one_pair_of_wrapping_quotes() {
    assert_eq!(clean_message("\"feat: a\""), "feat: a");
    assert_eq!(clean_message("'feat: a'"), "feat: a");
    assert_eq!(clean_message("\u{201c}feat: a\u{201d}"), "feat: a");
    assert_eq!(clean_message("```\n\"feat: a\"\n```"), "feat: a");
    // Interior quotes mean these were never one wrapper.
    assert_eq!(
        clean_message("\"fix a\" and \"fix b\""),
        "\"fix a\" and \"fix b\""
    );
    assert_eq!(clean_message("fix: \"a\""), "fix: \"a\"");
    assert_eq!(clean_message("\""), "\"");
}

// ── handler ───────────────────────────────────────────────────────

struct StubRouter {
    answer: Result<Value, Error>,
    seen: Mutex<Vec<Value>>,
}

impl StubRouter {
    fn new(answer: Result<Value, Error>) -> Self {
        Self {
            answer,
            seen: Mutex::new(Vec::new()),
        }
    }
    fn saying(text: &str) -> Self {
        Self::new(Ok(
            json!({ "message": { "content": [{ "type": "text", "text": text }], "stop_reason": "end" } }),
        ))
    }
}

#[async_trait]
impl Router for StubRouter {
    async fn complete(&self, payload: Value) -> Result<Value, Error> {
        self.seen.lock().unwrap().push(payload);
        self.answer.clone()
    }

    // There is no `router::draft` in these tests; see `commit_draft_tests.rs`.
    async fn draft(&self, _payload: Value) -> Result<Value, Error> {
        Err(fail("function_not_found", "no such function"))
    }
}

fn request(
    changes: &str,
    subjects: Option<Vec<&str>>,
    fallback: Option<&str>,
) -> CommitMessageRequest {
    CommitMessageRequest {
        changes: changes.to_string(),
        recent_subjects: subjects.map(|s| s.into_iter().map(String::from).collect()),
        scope: None,
        fallback_model: fallback.map(String::from),
        previous: None,
        change: None,
    }
}

#[tokio::test]
async fn generates_a_message_with_the_configured_model_and_prompt() {
    let router = StubRouter::saying("```\nfix: handle empty diff\n```");
    let c = cfg(
        Some("anthropic::sonnet"),
        level("high"),
        "Use Conventional Commits",
    );
    let out = commit_message(
        &c,
        &router,
        request("DIFF", Some(vec!["feat: x"]), Some("other::model")),
        99,
    )
    .await
    .unwrap();
    assert_eq!(
        out,
        CommitMessageResponse {
            message: "fix: handle empty diff".into(),
            model: "anthropic::sonnet".into()
        }
    );

    let seen = router.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["provider"], "anthropic");
    assert_eq!(seen[0]["model"], "sonnet");
    assert_eq!(seen[0]["thinking_level"], "high");
    assert_eq!(seen[0]["max_output_tokens"], 1024);
    assert_eq!(seen[0]["messages"][0]["timestamp"], 99);
    assert!(
        seen[0]["system_prompt"]
            .as_str()
            .unwrap()
            .ends_with("Use Conventional Commits")
    );
    assert_eq!(
        seen[0]["messages"][0]["content"][0]["text"],
        "Recent commit subjects in this repository:\n- feat: x\n\nThe change to describe:\nDIFF"
    );
}

#[tokio::test]
async fn the_chosen_model_changes_a_previous_message() {
    let c = cfg(Some("a::b"), level("low"), "");
    for (change, wish) in [
        (Some(MessageChange::Shorter), "clearly shorter"),
        (Some(MessageChange::Again), "another version"),
        (None, "follow your rules"),
    ] {
        let router = StubRouter::saying("fix: b");
        let mut req = request("DIFF", None, None);
        req.previous = Some("fix: a long one".into());
        req.change = change;
        commit_message(&c, &router, req, 1).await.unwrap();
        let seen = router.seen.lock().unwrap();
        let text = seen[0]["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(text.starts_with("The change to describe:\nDIFF\n\n"));
        assert!(text.contains(wish), "{text}");
        assert!(text.ends_with(":\nfix: a long one"), "{text}");
    }
}

#[tokio::test]
async fn a_change_without_a_previous_message_writes_a_new_one() {
    let router = StubRouter::saying("fix: b");
    let mut req = request("DIFF", None, None);
    req.previous = Some(" \n".into());
    req.change = Some(MessageChange::Shorter);
    let c = cfg(Some("a::b"), level("low"), "");
    commit_message(&c, &router, req, 1).await.unwrap();
    assert_eq!(
        router.seen.lock().unwrap()[0]["messages"][0]["content"][0]["text"],
        "The change to describe:\nDIFF"
    );
}

#[tokio::test]
async fn falls_back_to_the_callers_model_and_reports_it() {
    let router = StubRouter::saying("feat: a");
    let out = commit_message(
        &CommitMessagesConfig::default(),
        &router,
        request("DIFF", None, Some("gpt-5")),
        1,
    )
    .await
    .unwrap();
    assert_eq!(out.model, "gpt-5");
    let seen = router.seen.lock().unwrap();
    assert_eq!(seen[0]["model"], "gpt-5");
    assert!(seen[0].get("provider").is_none());
    assert_eq!(seen[0]["thinking_level"], "low");
}

#[tokio::test]
async fn rejects_blank_changes_before_calling_the_router() {
    let router = StubRouter::saying("feat: a");
    let c = cfg(Some("a::b"), level("low"), "");
    let err = commit_message(&c, &router, request(" \n\t", None, None), 1)
        .await
        .unwrap_err();
    assert_eq!(code(&err), CODE_EMPTY_CHANGES);
    assert!(router.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_level_nobody_could_be_told_never_reaches_the_router() {
    let router = StubRouter::saying("feat: a");
    let c = cfg(Some("gpt-6-sol"), level("max"), "");
    let err = commit_message(&c, &router, request("DIFF", None, None), 1)
        .await
        .unwrap_err();
    assert_eq!(code(&err), CODE_LEVEL_NEEDS_PROVIDER);
    assert!(router.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn no_model_never_reaches_the_router() {
    let router = StubRouter::saying("feat: a");
    let err = commit_message(
        &CommitMessagesConfig::default(),
        &router,
        request("DIFF", None, None),
        1,
    )
    .await
    .unwrap_err();
    assert_eq!(code(&err), CODE_NO_MODEL);
    assert!(router.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn router_failures_name_router_complete_and_its_message() {
    let c = cfg(Some("a::b"), level("low"), "");

    let rejected = StubRouter::new(Err(Error::Remote {
        code: "R100".into(),
        message: "provider a is not configured".into(),
        stacktrace: None,
    }));
    let err = commit_message(&c, &rejected, request("DIFF", None, None), 1)
        .await
        .unwrap_err();
    assert_eq!(code(&err), CODE_ROUTER_FAILED);
    assert!(message_of(&err).contains("router::complete"));
    assert!(message_of(&err).contains("provider a is not configured"));

    let timed_out = StubRouter::new(Err(Error::Timeout));
    let err = commit_message(&c, &timed_out, request("DIFF", None, None), 1)
        .await
        .unwrap_err();
    assert_eq!(code(&err), CODE_ROUTER_FAILED);
    assert!(message_of(&err).contains("timed out"));

    let errored_turn = StubRouter::new(Ok(json!({ "message": {
        "content": [], "stop_reason": "error", "error_message": "rate limited",
    }})));
    let err = commit_message(&c, &errored_turn, request("DIFF", None, None), 1)
        .await
        .unwrap_err();
    assert_eq!(code(&err), CODE_ROUTER_FAILED);
    assert!(message_of(&err).contains("rate limited"));
}

#[tokio::test]
async fn empty_model_text_is_an_error() {
    let c = cfg(Some("a::b"), level("low"), "");
    for text in ["", "  \n", "``` ```", "\"\""] {
        let router = StubRouter::saying(text);
        let err = commit_message(&c, &router, request("DIFF", None, None), 1)
            .await
            .unwrap_err();
        assert_eq!(code(&err), CODE_EMPTY_MESSAGE, "text {text:?}");
    }
}

#[test]
fn request_tolerates_null_optionals_and_the_engine_injected_caller_id() {
    let req: CommitMessageRequest = serde_json::from_value(json!({
        "changes": "DIFF",
        "recent_subjects": null,
        "fallback_model": null,
        "previous": null,
        "change": null,
        "_caller_worker_id": "w-1",
    }))
    .unwrap();
    assert_eq!(req.changes, "DIFF");
    assert!(req.previous.is_none() && req.change.is_none());
    assert!(req.recent_subjects.is_none() && req.fallback_model.is_none());
    serde_json::from_value::<CommitMessageRequest>(json!({})).expect_err("changes is required");
    serde_json::from_value::<CommitMessageConfigRequest>(json!({ "_caller_worker_id": "w-1" }))
        .unwrap();
}
