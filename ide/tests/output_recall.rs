//! Host execution + retained output recovery regression coverage.
#![cfg(unix)]
use base64::{Engine, engine::general_purpose::STANDARD};
use ide::config::ShellConfig;
use ide::exec::output::{self, OutputRetentionConfig, RecallRequest};
use ide::functions::{exec, types::ExecRequest};
use iii_sdk::{IIIClient, InvocationCtx};
use serde_json::{Value, json};
use std::sync::Arc;

fn context(session: &str) -> InvocationCtx {
    InvocationCtx {
        function_id: "shell::exec".into(),
        invocation_id: "test".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: Some(json!({"__harness_session": session})),
        traceparent: None,
        baggage: None,
    }
}
fn config(dir: &tempfile::TempDir) -> ShellConfig {
    ShellConfig {
        max_output_bytes: 4,
        output_retention: OutputRetentionConfig {
            enabled: true,
            data_dir: dir.path().join("output").to_string_lossy().into_owned(),
            max_stream_bytes: 4096,
            ..Default::default()
        },
        ..Default::default()
    }
}
async fn execute(
    cfg: &ShellConfig,
    session: &str,
    script: &str,
) -> ide::functions::types::ExecResponse {
    let req: ExecRequest =
        serde_json::from_value(json!({"command":"sh","args":["-c",script],"retain_output":true}))
            .unwrap();
    iii_sdk::scope(
        Some(context(session)),
        exec::handle(Arc::new(cfg.clone()), IIIClient::new("ws://unused:0"), req),
    )
    .await
    .unwrap()
}
async fn recall(
    cfg: &ShellConfig,
    session: &str,
    request: Value,
) -> Result<output::RecallResponse, ide::exec::ExecError> {
    let req: RecallRequest = serde_json::from_value(request).unwrap();
    iii_sdk::scope(
        Some(context(session)),
        output::recall(&cfg.output_retention, req),
    )
    .await
}
#[tokio::test]
async fn one_execution_recovers_both_streams_after_preview_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let counter = dir.path().join("count");
    let script = format!(
        "printf x >> '{}'; printf 'first\\nmiddle\\nlast\\n'; printf 'error-detail' >&2; exit 7",
        counter.display()
    );
    let response = execute(&cfg, "session-a", &script).await;
    assert_eq!(response.exit_code, Some(7));
    assert!(response.stdout_truncated && response.stderr_truncated);
    assert_eq!(response.stdout, "firs");
    assert_eq!(response.stderr, "erro");
    let reference = response.output_ref.unwrap();
    assert!(!reference.stdout.incomplete);
    let mut offset = 0;
    let mut recovered = String::new();
    loop {
        let page = recall(
            &cfg,
            "session-a",
            json!({"id":reference.id,"stream":"stdout","offset_bytes":offset,"max_bytes":4}),
        )
        .await
        .unwrap();
        assert_eq!(page.encoding, "utf8");
        recovered.push_str(&page.content);
        if page.eof {
            break;
        }
        assert!(page.next_offset_bytes > offset);
        offset = page.next_offset_bytes;
    }
    assert_eq!(recovered, "first\nmiddle\nlast\n");
    assert_eq!(
        recall(
            &cfg,
            "session-a",
            json!({"id":reference.id,"stream":"stderr"})
        )
        .await
        .unwrap()
        .content,
        "error-detail"
    );
    assert_eq!(std::fs::read_to_string(counter).unwrap(), "x");
}
#[tokio::test]
async fn cjk_pages_preserve_boundaries_and_binary_pages_preserve_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let id = execute(&cfg, "s", "printf '中🙂文abc'; printf '\\377\\000X' >&2")
        .await
        .output_ref
        .unwrap()
        .id;
    let a = recall(&cfg, "s", json!({"id":id,"stream":"stdout","max_bytes":4}))
        .await
        .unwrap();
    assert_eq!(a.content, "中");
    assert_eq!(a.next_offset_bytes, 3);
    let b = recall(
        &cfg,
        "s",
        json!({"id":id,"stream":"stdout","max_bytes":4,"offset_bytes":3}),
    )
    .await
    .unwrap();
    assert_eq!(b.content, "🙂");
    assert_eq!(b.next_offset_bytes, 7);
    assert_eq!(
        recall(
            &cfg,
            "s",
            json!({"id":id,"stream":"stdout","offset_bytes":1})
        )
        .await
        .unwrap_err()
        .code,
        "S210"
    );
    let binary = recall(&cfg, "s", json!({"id":id,"stream":"stderr"}))
        .await
        .unwrap();
    assert_eq!(binary.encoding, "base64");
    assert_eq!(STANDARD.decode(binary.content).unwrap(), vec![255, 0, b'X']);
}
#[tokio::test]
async fn end_of_saved_bytes_does_not_claim_full_original_output() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.output_retention.max_stream_bytes = 7;
    let r = execute(&cfg, "s", "printf 1234567890")
        .await
        .output_ref
        .unwrap();
    assert_eq!(r.stdout.bytes_seen, 10);
    assert_eq!(r.stdout.bytes_stored, 7);
    assert!(r.stdout.incomplete);
    let p = recall(&cfg, "s", json!({"id":r.id,"stream":"stdout"}))
        .await
        .unwrap();
    assert_eq!(p.content, "1234567");
    assert!(p.eof && p.incomplete);
    let e = recall(&cfg, "s", json!({"id":r.id,"stream":"stderr"}))
        .await
        .unwrap();
    assert!(e.eof && !e.incomplete);
    assert_eq!(e.content, "");
}
#[tokio::test]
async fn ownership_comes_from_metadata_never_model_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let id = execute(&cfg, "owner", "printf private")
        .await
        .output_ref
        .unwrap()
        .id;
    assert_eq!(
        recall(
            &cfg,
            "other",
            json!({"id":id,"stream":"stdout","session_id":"owner"})
        )
        .await
        .unwrap_err()
        .code,
        "S223"
    );
    let req =
        serde_json::from_value(json!({"id":id,"stream":"stdout","session_id":"owner"})).unwrap();
    assert_eq!(
        output::recall(&cfg.output_retention, req)
            .await
            .unwrap_err()
            .code,
        "S210"
    );
    assert_eq!(
        recall(
            &cfg,
            "owner",
            json!({"id":"../../elsewhere","stream":"stdout"})
        )
        .await
        .unwrap_err()
        .code,
        "S223"
    );
}
#[tokio::test]
async fn opt_out_preserves_the_original_seven_field_response() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 16384;
    cfg.output_retention.preview_bytes = 8;
    let req = serde_json::from_value(
        json!({"command":"sh","args":["-c","awk 'BEGIN {for(i=0;i<100;i++)printf \"a\"}'"]}),
    )
    .unwrap();
    let response = exec::handle(Arc::new(cfg), IIIClient::new("ws://unused:0"), req)
        .await
        .unwrap();
    let wire = serde_json::to_value(response).unwrap();
    assert_eq!(wire.as_object().unwrap().len(), 7);
    assert_eq!(wire["stdout"].as_str().unwrap().len(), 100);
    assert_eq!(wire["stdout_truncated"], false);
    assert!(!dir.path().join("output").exists());
}
#[tokio::test]
async fn disabled_retention_or_missing_identity_rejects_before_execution() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let marker = dir.path().join("not-run");
    let request = json!({"command":"sh","args":["-c",format!("touch '{}'",marker.display())],"retain_output":true});
    cfg.output_retention.enabled = false;
    assert!(
        iii_sdk::scope(
            Some(context("s")),
            exec::handle(
                Arc::new(cfg.clone()),
                IIIClient::new("ws://unused:0"),
                serde_json::from_value(request.clone()).unwrap()
            )
        )
        .await
        .is_err()
    );
    cfg.output_retention.enabled = true;
    assert!(
        exec::handle(
            Arc::new(cfg.clone()),
            IIIClient::new("ws://unused:0"),
            serde_json::from_value(request.clone()).unwrap()
        )
        .await
        .is_err()
    );
    for preview in [0, 8193] {
        cfg.output_retention.preview_bytes = preview;
        assert!(
            iii_sdk::scope(
                Some(context("s")),
                exec::handle(
                    Arc::new(cfg.clone()),
                    IIIClient::new("ws://unused:0"),
                    serde_json::from_value(request.clone()).unwrap()
                )
            )
            .await
            .is_err()
        );
    }
    assert!(!marker.exists());
}
#[tokio::test]
async fn persistence_failure_reports_that_execution_already_finished() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.output_retention.max_total_bytes = 1024;
    let r = execute(
        &cfg,
        "s",
        "i=0; while [ $i -lt 2000 ]; do printf x; i=$((i+1)); done",
    )
    .await;
    assert_eq!(r.exit_code, Some(0));
    assert!(r.output_ref.is_none());
    assert!(r.output_retention_error.unwrap().contains("budget"));
}
#[tokio::test]
async fn retention_survives_reopening_and_expiry_is_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let r = execute(&cfg, "s", "printf durable")
        .await
        .output_ref
        .unwrap();
    let reopened = config(&dir);
    assert_eq!(
        recall(&reopened, "s", json!({"id":r.id,"stream":"stdout"}))
            .await
            .unwrap()
            .content,
        "durable"
    );
    let path = dir.path().join("output").join(format!("{}.json", r.id));
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["reference"]["expires_at"] = json!(0);
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert_eq!(
        recall(&cfg, "s", json!({"id":r.id,"stream":"stdout"}))
            .await
            .unwrap_err()
            .code,
        "S224"
    );
    assert!(!path.exists());
}
#[tokio::test]
async fn capacity_evicts_without_exceeding_encoded_disk_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let a = execute(
        &cfg,
        "s",
        "i=0; while [ $i -lt 600 ]; do printf a; i=$((i+1)); done",
    )
    .await
    .output_ref
    .unwrap();
    cfg.output_retention.max_total_bytes = 1024;
    let b = execute(
        &cfg,
        "s",
        "i=0; while [ $i -lt 300 ]; do printf x; i=$((i+1)); done",
    )
    .await
    .output_ref
    .unwrap();
    // Save returns before deletion; a subsequent recall performs committed
    // cleanup. Keep the original physical-budget assertion after maintenance.
    recall(&cfg, "s", json!({"id":b.id,"stream":"stdout"}))
        .await
        .unwrap();
    let total: u64 = std::fs::read_dir(dir.path().join("output"))
        .unwrap()
        .map(|p| p.unwrap().metadata().unwrap().len())
        .sum();
    assert!(total <= 1024);
    assert_eq!(
        recall(&cfg, "s", json!({"id":a.id,"stream":"stdout"}))
            .await
            .unwrap_err()
            .code,
        "S223"
    );
    assert_eq!(
        recall(&cfg, "s", json!({"id":b.id,"stream":"stdout"}))
            .await
            .unwrap()
            .bytes_seen,
        300
    );
}
#[tokio::test]
async fn recall_rejects_record_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let id = execute(&cfg, "s", "printf private")
        .await
        .output_ref
        .unwrap()
        .id;
    let path = dir.path().join("output").join(format!("{id}.json"));
    let moved = dir.path().join("outside.json");
    std::fs::rename(&path, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &path).unwrap();
    assert!(
        recall(&cfg, "s", json!({"id":id,"stream":"stdout"}))
            .await
            .is_err()
    );
    // Directory permissions are also checked before the next execution.
    use std::os::unix::fs::PermissionsExt;
    let output_dir = dir.path().join("output");
    for mode in [0o755, 0o600] {
        std::fs::set_permissions(&output_dir, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(output::prepare(&cfg.output_retention).await.is_err());
    }
    std::fs::set_permissions(&output_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
}
#[tokio::test]
async fn concurrent_commits_keep_both_session_ownership_and_total_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.output_retention.max_total_bytes = 1024;
    let (a, b) = tokio::join!(
        execute(&cfg, "a", "printf aaa"),
        execute(&cfg, "b", "printf bbb")
    );
    for (s, r) in [("a", a), ("b", b)] {
        let id = r.output_ref.unwrap().id;
        let p = recall(&cfg, s, json!({"id":id,"stream":"stdout"}))
            .await
            .expect("both records fit; each owner must be able to recall its output");
        assert_eq!(p.content, s.repeat(3));
        assert_eq!(
            recall(&cfg, "other", json!({"id":id,"stream":"stdout"}))
                .await
                .unwrap_err()
                .code,
            "S223"
        );
    }
    let total: u64 = std::fs::read_dir(dir.path().join("output"))
        .unwrap()
        .map(|p| p.unwrap().metadata().unwrap().len())
        .sum();
    assert!(total <= 1024);
}
#[tokio::test]
async fn page_limits_offsets_and_small_outputs_have_explicit_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let r = execute(&cfg, "s", "printf abc").await;
    assert!(!r.stdout_truncated);
    let id = r.output_ref.unwrap().id;
    for request in [
        json!({"id":id,"stream":"stdout","max_bytes":0}),
        json!({"id":id,"stream":"stdout","max_bytes":65537}),
        json!({"id":id,"stream":"stdout","offset_bytes":4}),
    ] {
        assert_eq!(recall(&cfg, "s", request).await.unwrap_err().code, "S210");
    }
    let end = recall(
        &cfg,
        "s",
        json!({"id":id,"stream":"stdout","offset_bytes":3}),
    )
    .await
    .unwrap();
    assert!(end.eof && end.content.is_empty());
    let schema = serde_json::to_value(schemars::schema_for!(RecallRequest)).unwrap();
    assert!(schema["properties"].get("session_id").is_none());
}
#[tokio::test]
async fn retained_timeout_keeps_raw_partial_output_without_reexecuting() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.default_timeout_ms = 100;
    let r = execute(&cfg, "s", "printf before; sleep 2").await;
    assert!(r.timed_out);
    assert!(r.stderr.contains("timeout"));
    let p = recall(
        &cfg,
        "s",
        json!({"id":r.output_ref.unwrap().id,"stream":"stdout"}),
    )
    .await
    .unwrap();
    assert_eq!(p.content, "before");
    assert!(!p.incomplete);
}
#[tokio::test]
async fn draining_continues_after_both_preview_and_capture_caps() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 1024 * 1024;
    cfg.output_retention.max_stream_bytes = 131072;
    // Both streams exceed the 8 KiB preview; JSON escaping of NUL is worst
    // case for the harness's serialized (content, details) byte calculation.
    let r = execute(
        &cfg,
        "s",
        "head -c 131072 /dev/zero; head -c 131072 /dev/zero >&2",
    )
    .await;
    assert_eq!(r.exit_code, Some(0));
    assert_eq!(r.stdout.len(), 8192);
    assert_eq!(r.stderr.len(), 8192);
    assert!(r.stdout_truncated && r.stderr_truncated);
    let wire = serde_json::to_value(&r).unwrap();
    let id = r.output_ref.as_ref().unwrap().id.clone();
    // Mirrors normalized_result + cap_result in the pinned harness baseline.
    // This is a serialization contract test, not a live engine E2E test.
    let content = vec![json!({"type":"text","text":serde_json::to_string(&wire).unwrap()})];
    let envelope = serde_json::to_vec(&(&content, &wire)).unwrap();
    assert!(envelope.len() < 262144);
    assert!(content[0]["text"].as_str().unwrap().contains(&id));
    let p = recall(
        &cfg,
        "s",
        json!({"id":id,"stream":"stdout","offset_bytes":8192,"max_bytes":4096}),
    )
    .await
    .unwrap();
    assert_eq!(p.content.len(), 4096);
    assert!(!p.incomplete);
    cfg.output_retention.max_stream_bytes = 7;
    let capped = execute(
        &cfg,
        "s",
        "head -c 131072 /dev/zero; head -c 131072 /dev/zero >&2",
    )
    .await
    .output_ref
    .unwrap();
    for stream in [&capped.stdout, &capped.stderr] {
        assert_eq!(stream.bytes_seen, 131072);
        assert_eq!(stream.bytes_stored, 7);
        assert!(stream.incomplete);
    }
    cfg.output_retention.preview_bytes = 16;
    let small = execute(&cfg, "s", "printf 12345678901234567890").await;
    assert_eq!(small.stdout.len(), 16);
}

#[tokio::test]
async fn truncated_preview_reports_a_recall_note_without_touching_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 32 * 1024;
    let r = execute(
        &cfg,
        "s",
        "yes a | head -c 32768; yes b | head -c 32768 >&2",
    )
    .await;
    // The preview stays raw bytes: no hint text is spliced into either stream.
    assert_eq!(r.stdout.len(), 8192);
    assert!(r.stdout.bytes().all(|b| b == b'a' || b == b'\n'));
    assert_eq!(r.stderr.len(), 8192);
    assert!(r.stdout_truncated && r.stderr_truncated);
    let id = r.output_ref.as_ref().unwrap().id.clone();
    let note = r.output_note.as_deref().unwrap();
    assert!(note.contains(&id), "note names the retained id: {note}");
    assert!(note.contains("shell::recall"));
    assert!(note.contains("do not re-run"));
    // The whole retained response still fits the default harness result cap.
    let wire = serde_json::to_value(&r).unwrap();
    let content = vec![json!({"type":"text","text":serde_json::to_string(&wire).unwrap()})];
    assert!(serde_json::to_vec(&(&content, &wire)).unwrap().len() < 262_144);
    // Untruncated retained output carries no note (compatibility of the field).
    cfg.output_retention.preview_bytes = 64;
    let small = execute(&cfg, "s", "printf short").await;
    assert!(small.output_ref.is_some());
    assert!(small.output_note.is_none());
}

#[tokio::test]
async fn cjk_preview_cut_stays_on_char_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 7;
    let r = execute(&cfg, "s", "printf '\u{20bb7}\u{20bb7}\u{20bb7}\u{20bb7}'").await;
    assert!(r.stdout_truncated);
    assert_eq!(r.stdout, "\u{20bb7}");
    assert!(
        !r.stdout.contains('\u{fffd}'),
        "no replacement glyph at the cut"
    );
    assert_eq!(r.output_ref.as_ref().unwrap().stdout.bytes_stored, 16);
}

#[tokio::test]
async fn default_page_adapts_to_serialized_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 8192;
    cfg.output_retention.max_stream_bytes = 200_000;
    // Ordinary text: the default request returns a full 32 KiB page.
    let text = execute(&cfg, "s", "yes x | head -c 100000").await;
    let id = text.output_ref.as_ref().unwrap().id.clone();
    let page = recall(&cfg, "s", json!({"id":id,"stream":"stdout"}))
        .await
        .unwrap();
    assert_eq!(page.content.len(), 32 * 1024);
    assert_eq!(page.encoding, "utf8");
    assert_eq!(page.next_offset_bytes, 32 * 1024);
    // NUL-heavy text: escaping would blow the cap, so the span is returned as
    // base64 (or a shorter UTF-8 page) and the caller keeps paging.
    let nul = execute(&cfg, "s", "head -c 100000 /dev/zero").await;
    let id = nul.output_ref.as_ref().unwrap().id.clone();
    let page = recall(&cfg, "s", json!({"id":id,"stream":"stdout"}))
        .await
        .unwrap();
    assert!(page.next_offset_bytes > 0);
    assert!(page.next_offset_bytes <= 32 * 1024);
    let wire = serde_json::to_value(&page).unwrap();
    let content = vec![json!({"type":"text","text":serde_json::to_string(&wire).unwrap()})];
    let envelope = serde_json::to_vec(&(&content, &wire)).unwrap();
    assert!(
        envelope.len() < 262_144,
        "a default page must fit the harness result cap, got {}",
        envelope.len()
    );
}

#[tokio::test]
async fn escape_heavy_utf8_base64_pages_round_trip_at_character_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.max_output_bytes = 1024 * 1024;
    cfg.output_retention.max_stream_bytes = 100_000;
    // Both default and maximum-sized pages would split this four-byte
    // character if base64 fallback used requested_end instead of aligned end.
    for (nul_bytes, max_bytes) in [(32767, None), (65535, Some(65536))] {
        let script = format!("head -c {nul_bytes} /dev/zero; printf '🙂tail'");
        let response = execute(&cfg, "s", &script).await;
        let reference = response.output_ref.unwrap();
        assert!(!reference.stdout.incomplete);
        let mut expected = vec![0; nul_bytes];
        expected.extend_from_slice("🙂tail".as_bytes());
        let expected_text = std::str::from_utf8(&expected).unwrap();
        let mut recovered = Vec::new();
        let mut offset = 0;
        let mut pages = 0;
        loop {
            let mut req = json!({"id":reference.id,"stream":"stdout","offset_bytes":offset});
            if let Some(max_bytes) = max_bytes {
                req["max_bytes"] = json!(max_bytes);
            }
            let page = recall(&cfg, "s", req).await.unwrap();
            let decoded = match page.encoding {
                "utf8" => page.content.as_bytes().to_vec(),
                "base64" => STANDARD.decode(&page.content).unwrap(),
                encoding => panic!("unexpected encoding: {encoding}"),
            };
            if pages == 0 {
                assert_eq!(page.encoding, "base64");
                assert_eq!(page.next_offset_bytes, nul_bytes);
            }
            assert_eq!(page.offset_bytes, offset);
            assert_eq!(page.next_offset_bytes, offset + decoded.len());
            assert!(expected_text.is_char_boundary(page.next_offset_bytes));
            let wire = serde_json::to_value(&page).unwrap();
            let content = vec![json!({"type":"text","text":serde_json::to_string(&wire).unwrap()})];
            assert!(serde_json::to_vec(&(&content, &wire)).unwrap().len() < 262_144);
            recovered.extend_from_slice(&decoded);
            pages += 1;
            assert!(pages <= 4, "paging must make progress");
            if page.eof {
                break;
            }
            assert!(page.next_offset_bytes > offset);
            offset = page.next_offset_bytes;
        }
        assert_eq!(pages, 2);
        assert_eq!(recovered, expected);
    }
}

#[tokio::test]
async fn opt_out_preserves_truncated_multibyte_preview_behavior() {
    let cfg = ShellConfig {
        max_output_bytes: 7,
        ..Default::default()
    };
    let req: ExecRequest = serde_json::from_value(json!({
        "command":"sh", "args":["-c","printf '𠮷𠮷'"]
    }))
    .unwrap();
    let response = exec::handle(Arc::new(cfg), IIIClient::new("ws://unused:0"), req)
        .await
        .unwrap();
    // Match the original implementation, including its replacement glyph.
    let original = String::from_utf8_lossy(&"𠮷𠮷".as_bytes()[..7]);
    assert_eq!(response.stdout, original);
    assert!(response.stdout_truncated);
    assert!(response.output_ref.is_none());
    assert!(response.output_note.is_none());
    assert_eq!(
        serde_json::to_value(response)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        7
    );
}

#[tokio::test]
async fn truncated_capture_note_does_not_claim_full_output_was_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    cfg.output_retention.max_stream_bytes = 7;
    let response = execute(&cfg, "s", "printf 1234567890").await;
    let reference = response.output_ref.as_ref().unwrap();
    assert!(reference.stdout.incomplete);
    assert_eq!(reference.stdout.bytes_stored, 7);
    assert_eq!(reference.stdout.bytes_seen, 10);
    let note = response.output_note.as_deref().unwrap();
    assert!(note.contains("Captured stdout/stderr"));
    assert!(note.contains("incomplete"));
    assert!(!note.contains("Full stdout/stderr"));
    assert!(note.contains(&reference.id));
    assert!(note.contains("shell::recall"));
    assert!(note.contains("do not re-run"));
}

#[tokio::test]
async fn cleanup_uses_stored_deadlines_across_ttl_changes() {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let valid = execute(&cfg, "s", "printf valid").await.output_ref.unwrap();
    let path = dir.path().join("output").join(format!("{}.json", valid.id));
    // The record's mtime is old, but its published deadline is still valid.
    std::fs::File::open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(100)))
        .unwrap();
    cfg.output_retention.retention_secs = 600;
    execute(&cfg, "s", "printf trigger")
        .await
        .output_ref
        .unwrap();
    assert_eq!(
        recall(&cfg, "s", json!({"id":valid.id,"stream":"stdout"}))
            .await
            .unwrap()
            .content,
        "valid"
    );
    // Increasing the live TTL must not keep an already expired record.
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["reference"]["expires_at"] = json!(0);
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    cfg.output_retention.retention_secs = u64::MAX;
    execute(&cfg, "s", "printf cleanup")
        .await
        .output_ref
        .unwrap();
    assert!(!path.exists());
}

#[tokio::test]
async fn capacity_eviction_keeps_subsecond_order_before_uuid_order() {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let script = "i=0; while [ $i -lt 300 ]; do printf x; i=$((i+1)); done";
    let a = execute(&cfg, "s", script).await.output_ref.unwrap();
    let b = execute(&cfg, "s", script).await.output_ref.unwrap();
    // Force the lexically larger UUID to be OLDER, within the same second.
    let (older, newer) = if a.id > b.id {
        (a.id, b.id)
    } else {
        (b.id, a.id)
    };
    let path = |id: &str| dir.path().join("output").join(format!("{id}.json"));
    for (id, nanos) in [(&older, 100_000_000), (&newer, 900_000_000)] {
        std::fs::File::open(path(id))
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::new(100, nanos)),
            )
            .unwrap();
    }
    let size = std::fs::metadata(path(&newer)).unwrap().len();
    // Final deadlines reserve at most 10 extra decimal digits before writing.
    cfg.output_retention.max_total_bytes = 2 * size + 10;
    execute(&cfg, "s", script).await.output_ref.unwrap();
    assert!(!path(&older).exists());
    assert!(path(&newer).exists());
}

#[tokio::test]
async fn maximum_streams_and_escaped_owner_remain_readable_after_config_reduction() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let limit = 64 * 1024 * 1024;
    cfg.output_retention.max_stream_bytes = limit;
    output::prepare(&cfg.output_retention).await.unwrap();
    let stream = || output::CapturedStream {
        bytes: vec![b'x'; limit],
        bytes_seen: limit as u64,
        read_failed: false,
    };
    let owner = "\u{0001}".repeat(4096);
    let reference = output::persist(
        &cfg.output_retention,
        &owner,
        output::CapturedOutput {
            stdout: stream(),
            stderr: stream(),
        },
    )
    .await
    .unwrap();
    let size = std::fs::metadata(
        dir.path()
            .join("output")
            .join(format!("{}.json", reference.id)),
    )
    .unwrap()
    .len();
    let old_limit = (limit as u64 * 2).div_ceil(3) * 4 + 16384;
    assert!(size > old_limit);
    cfg.output_retention.max_stream_bytes = 1;
    for stream in ["stdout", "stderr"] {
        let page = recall(
            &cfg,
            &owner,
            json!({
                "id":reference.id, "stream":stream, "offset_bytes":limit - 4, "max_bytes":4
            }),
        )
        .await
        .unwrap();
        assert_eq!(page.content, "xxxx");
        assert!(page.eof && !page.incomplete);
    }
}

#[test]
fn invalid_retention_configuration_names_each_field() {
    let base = OutputRetentionConfig {
        enabled: true,
        ..Default::default()
    };
    let cases = [
        (
            "data_dir",
            OutputRetentionConfig {
                data_dir: " ".into(),
                ..base.clone()
            },
        ),
        (
            "preview_bytes",
            OutputRetentionConfig {
                preview_bytes: 0,
                ..base.clone()
            },
        ),
        (
            "preview_bytes",
            OutputRetentionConfig {
                preview_bytes: 8193,
                ..base.clone()
            },
        ),
        (
            "max_stream_bytes",
            OutputRetentionConfig {
                max_stream_bytes: 0,
                ..base.clone()
            },
        ),
        (
            "max_stream_bytes",
            OutputRetentionConfig {
                max_stream_bytes: 64 * 1024 * 1024 + 1,
                ..base.clone()
            },
        ),
        (
            "max_total_bytes",
            OutputRetentionConfig {
                max_total_bytes: 1023,
                ..base.clone()
            },
        ),
        (
            "retention_secs",
            OutputRetentionConfig {
                retention_secs: 0,
                ..base
            },
        ),
    ];
    for (field, cfg) in cases {
        let error = cfg.validate().unwrap_err();
        assert_eq!(error.code, "S210");
        assert!(
            error.message.contains(&format!("output_retention.{field}")),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn host_file_apis_cannot_read_search_or_move_retained_records() {
    use ide::code::{
        functions::{list_folder, search, tree},
        path::PathResolver,
    };
    use ide::configuration::build_runtime;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ShellConfig::seed_default();
    cfg.output_retention = config(&dir).output_retention;
    let iii = IIIClient::new("ws://unused:0");
    let runtime = build_runtime(&cfg, &iii).unwrap();
    let code_cfg = Arc::new(cfg.code_resolver_config());
    let resolver = Arc::new(PathResolver::new(&code_cfg).unwrap());
    let reference = execute(&cfg, "owner", "printf secret")
        .await
        .output_ref
        .unwrap();
    let path = dir
        .path()
        .join("output")
        .join(format!("{}.json", reference.id));
    std::os::unix::fs::symlink(dir.path().join("output"), dir.path().join("alias")).unwrap();
    for candidate in [
        path.clone(),
        dir.path()
            .join("alias")
            .join(format!("{}.json", reference.id)),
    ] {
        let input = candidate.display().to_string();
        let error = runtime
            .host_backend
            .read(serde_json::from_value(json!({"path":input})).unwrap())
            .await
            .unwrap_err();
        assert_eq!(error.code, "S211");
        assert!(resolver.resolve(&input).is_err());
        assert!(resolver.deny_only(&input).is_err());
    }
    // A parent search must skip the store, while still finding an ordinary file.
    std::fs::write(dir.path().join("ordinary.txt"), "stdout_base64").unwrap();
    let parent = dir.path().display().to_string();
    let grep = runtime
        .host_backend
        .grep(serde_json::from_value(json!({"path":parent,"pattern":"stdout_base64"})).unwrap())
        .await
        .unwrap();
    assert_eq!(grep.matches.len(), 1);
    let found = search::handle(
        resolver.clone(),
        code_cfg.clone(),
        serde_json::from_value(json!({
            "path":parent,"query":"stdout_base64","use_default_excludes":false
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(found.content_matches.len(), 1);
    let paths = search::handle(
        resolver.clone(),
        code_cfg.clone(),
        serde_json::from_value(json!({
            "path":parent,"query":"","search_content":false,"use_default_excludes":false
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(
        !serde_json::to_string(&paths)
            .unwrap()
            .contains(&reference.id)
    );
    let listing = list_folder::handle(
        resolver.clone(),
        code_cfg.clone(),
        serde_json::from_value(json!({"path":parent})).unwrap(),
    )
    .await
    .unwrap();
    let listing = serde_json::to_value(listing).unwrap();
    assert!(!listing.to_string().contains("alias"));
    assert!(!listing.to_string().contains("output"));
    let snapshot = tree::handle(
        resolver.clone(),
        code_cfg.clone(),
        serde_json::from_value(json!({"path":parent,"use_default_excludes":false})).unwrap(),
    )
    .await
    .unwrap();
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains(&reference.id)
    );
    assert!(
        runtime
            .host_backend
            .rm(serde_json::from_value(json!({"path":parent,"recursive":true})).unwrap())
            .await
            .is_err()
    );
    assert!(
        runtime
            .host_backend
            .chmod(
                serde_json::from_value(json!({"path":parent,"mode":"0755","recursive":true}))
                    .unwrap()
            )
            .await
            .is_err()
    );
    assert!(
        runtime
            .host_backend
            .mv(serde_json::from_value(
                json!({"src":parent,"dst":dir.path().with_extension("moved")})
            )
            .unwrap())
            .await
            .is_err()
    );
    assert!(resolver.require_writable_scope(None, &parent).is_err());
    assert_eq!(
        recall(&cfg, "owner", json!({"id":reference.id,"stream":"stdout"}))
            .await
            .unwrap()
            .content,
        "secret"
    );
    // Disabling or changing the store in the same worker cannot expose old data.
    cfg.output_retention.enabled = false;
    cfg.output_retention.data_dir = dir.path().join("new-store").display().to_string();
    let reloaded = build_runtime(&cfg, &iii).unwrap();
    assert!(
        reloaded
            .host_backend
            .read(serde_json::from_value(json!({"path":path})).unwrap())
            .await
            .is_err()
    );
    assert!(resolver.resolve(&path.display().to_string()).is_err());
}

#[tokio::test]
async fn configured_default_store_is_protected_before_first_write() {
    use ide::code::path::PathResolver;
    let mut cfg = ShellConfig::seed_default();
    cfg.output_retention.enabled = true;
    let runtime =
        ide::configuration::build_runtime(&cfg, &IIIClient::new("ws://unused:0")).unwrap();
    let store = iii_worker_paths::resolve_path(&cfg.output_retention.data_dir);
    let resolver = PathResolver::new(&cfg.code_resolver_config()).unwrap();
    assert!(resolver.resolve(&store.display().to_string()).is_err());
    // A scope/grant cannot widen internal directory access.
    let dir = tempfile::tempdir().unwrap();
    let existing_parent = store.ancestors().find(|path| path.is_dir()).unwrap();
    let request = json!({
        "path":store,
        "fs_scope":{"root":dir.path(),"grants":[existing_parent],"boundary":"workspace"}
    });
    assert_eq!(
        runtime
            .host_backend
            .stat(serde_json::from_value(request).unwrap())
            .await
            .unwrap_err()
            .code,
        "S211"
    );
}

#[tokio::test]
async fn disabled_existing_custom_store_is_protected_on_runtime_construction() {
    use ide::code::path::PathResolver;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ShellConfig::seed_default();
    cfg.output_retention.enabled = false;
    cfg.output_retention.data_dir = dir.path().join("leftover").display().to_string();
    std::fs::create_dir(&cfg.output_retention.data_dir).unwrap();
    let record = std::path::Path::new(&cfg.output_retention.data_dir).join("leftover.json");
    std::fs::write(&record, "prior private output").unwrap();
    let runtime =
        ide::configuration::build_runtime(&cfg, &IIIClient::new("ws://unused:0")).unwrap();
    let resolver = PathResolver::new(&cfg.code_resolver_config()).unwrap();
    assert!(resolver.resolve(&record.display().to_string()).is_err());
    assert_eq!(
        runtime
            .host_backend
            .read(serde_json::from_value(json!({"path":record})).unwrap())
            .await
            .unwrap_err()
            .code,
        "S211"
    );
}

#[tokio::test]
async fn malformed_record_does_not_block_new_output_or_valid_recall() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir);
    let valid = execute(&cfg, "s", "printf valid").await.output_ref.unwrap();
    let broken = dir
        .path()
        .join("output")
        .join(format!("out_{}.json", uuid::Uuid::new_v4()));
    for malformed in ["{", "{}", r#"{"reference":{"expires_at":"invalid"}}"#] {
        std::fs::write(&broken, malformed).unwrap();
        let response = execute(&cfg, "s", "printf next; exit 7").await;
        assert_eq!(response.exit_code, Some(7));
        assert_eq!(response.stdout, "next");
        assert!(response.output_retention_error.is_none());
        let next = response.output_ref.unwrap();
        assert!(!broken.exists());
        assert_eq!(
            recall(&cfg, "s", json!({"id":next.id,"stream":"stdout"}))
                .await
                .unwrap()
                .content,
            "next"
        );
        assert_eq!(
            recall(&cfg, "s", json!({"id":valid.id,"stream":"stdout"}))
                .await
                .unwrap()
                .content,
            "valid"
        );
    }
}

#[tokio::test]
async fn unreadable_record_with_valid_deadline_cannot_displace_readable_records() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(&dir);
    let script = "i=0; while [ $i -lt 400 ]; do printf x; i=$((i+1)); done";
    let old = execute(&cfg, "s", script).await.output_ref.unwrap();
    let old_path = dir.path().join("output").join(format!("{}.json", old.id));
    std::fs::File::open(&old_path)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(100)),
        )
        .unwrap();
    let size = std::fs::metadata(&old_path).unwrap().len();
    cfg.output_retention.max_total_bytes = 2 * size + 32;
    let bad = dir
        .path()
        .join("output")
        .join(format!("out_{}.json", uuid::Uuid::new_v4()));
    // Enough padding to force eviction if this unreadable record is counted.
    for invalid in [
        json!({"reference":{"expires_at":u64::MAX},"padding":"x".repeat(size as usize)}),
        {
            let mut v: Value = serde_json::from_slice(&std::fs::read(&old_path).unwrap()).unwrap();
            v["reference"]["id"] = json!(bad.file_stem().unwrap().to_str().unwrap());
            v["stdout_base64"] = json!("!".repeat(size as usize));
            v
        },
    ] {
        std::fs::write(&bad, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let next = execute(&cfg, "s", script).await.output_ref.unwrap();
        assert!(!bad.exists());
        assert_eq!(
            recall(&cfg, "s", json!({"id":old.id,"stream":"stdout"}))
                .await
                .unwrap()
                .content,
            "x".repeat(400)
        );
        assert_eq!(
            recall(&cfg, "s", json!({"id":next.id,"stream":"stdout"}))
                .await
                .unwrap()
                .content,
            "x".repeat(400)
        );
        std::fs::remove_file(dir.path().join("output").join(format!("{}.json", next.id))).unwrap();
    }
}

#[tokio::test]
async fn invalid_store_is_rejected_without_reserving_the_workspace() {
    use ide::code::path::PathResolver;
    use ide::configuration::{build_code_cells, build_runtime};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::set_permissions(&workspace, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ordinary = workspace.join("ordinary.txt");
    std::fs::write(&ordinary, "ordinary").unwrap();
    let mut cfg = ShellConfig::seed_default();
    cfg.output_retention = config(&dir).output_retention;
    cfg.output_retention.data_dir = workspace.display().to_string();
    let iii = IIIClient::new("ws://unused:0");
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&workspace, &alias).unwrap();
    for invalid in [&workspace, &ordinary, &alias] {
        cfg.output_retention.data_dir = invalid.display().to_string();
        let error = build_runtime(&cfg, &iii)
            .err()
            .expect("invalid store must fail configuration");
        assert!(error.contains("data_dir"));
        assert!(build_code_cells(&cfg).is_err());
        assert!(
            output::prepare(&cfg.output_retention)
                .await
                .unwrap_err()
                .message
                .contains("data_dir")
        );
    }
    // Correcting config must leave the rejected workspace usable, while the
    // new not-yet-created store is protected before its first execution.
    cfg.output_retention.data_dir = dir.path().join("private").display().to_string();
    let runtime = build_runtime(&cfg, &iii).unwrap();
    let resolver = PathResolver::new(&cfg.code_resolver_config()).unwrap();
    let response = runtime
        .host_backend
        .stat(serde_json::from_value(json!({"path":ordinary})).unwrap())
        .await
        .unwrap();
    assert!(
        serde_json::to_string(&response)
            .unwrap()
            .contains("ordinary")
    );
    assert!(resolver.resolve(&ordinary.display().to_string()).is_ok());
    assert!(resolver.resolve(&cfg.output_retention.data_dir).is_err());
    // A valid store must remain protected when later disabled.
    cfg.output_retention.enabled = false;
    build_runtime(&cfg, &iii).unwrap();
    assert!(resolver.resolve(&cfg.output_retention.data_dir).is_err());
}
