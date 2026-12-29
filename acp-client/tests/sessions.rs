#![cfg(feature = "test-fixtures")]
//! `acp-<agent>::harness::sessions`: the sessions an agent lists, for the ADE's import.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use acp_client::probe::TEMP_PREFIX;
use acp_client::sessions::SessionsRequest;
use acp_client::sessions::{LIST_BUDGET, MAX_PAGES, MAX_ROWS};
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const SESSIONS: &str = "acp-fake::harness::sessions";

async fn sessions(s: &Started, payload: Value) -> Value {
    s.host.invoke(SESSIONS, payload).await.unwrap()
}
fn listing(answer: Value) -> Value {
    json!({"answers": {"session/list": answer}})
}
fn page(rows: &[Value], next: Option<&str>) -> Value {
    let mut page = json!({"result": {"sessions": rows}});
    if let Some(next) = next {
        page["result"]["nextCursor"] = json!(next);
    }
    page
}
fn row(id: &str, cwd: &Path) -> Value {
    json!({"sessionId": id, "cwd": cwd, "title": format!("title {id}"), "updatedAt": "2026-12-11T10:00:00Z"})
}
fn listed(id: &str, cwd: &Path) -> Value {
    json!({"agent_session_id": id, "cwd": cwd, "title": format!("title {id}"), "updated_at": "2026-12-11T10:00:00Z"})
}
/// The params of every `session/list` the agent got since the probe ended.
fn lists(s: &Started) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == "session/list")
        .map(|f| f["params"].clone())
        .collect()
}
fn state_sets(s: &Started) -> usize {
    s.host
        .calls()
        .iter()
        .filter(|(id, _)| id == "state::set")
        .count()
}
/// A folder that existed and is gone, as a probe's leaves it.
fn gone_folder() -> PathBuf {
    tempfile::tempdir().unwrap().path().to_path_buf()
}

#[tokio::test]
async fn a_declared_agent_lists_its_sessions_and_opens_none() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut bare = row("ses_2", dir);
    bare["title"] = Value::Null;
    bare.as_object_mut().unwrap().remove("updatedAt");
    // It advertises auth/status: the probe asks it, the list must not.
    let init = json!({"result": {"protocolVersion": 1, "agentCapabilities": {
        "loadSession": true, "sessionCapabilities": {"list": {}, "resume": {}}, "auth": {"status": {}}}}});
    let mut script = listing(page(&[row("ses_1", dir), bare], None));
    script["answers"]["initialize"] = init;
    script["answers"]["auth/status"] = json!({"result": {"state": "authenticated"}});
    let s = boot(script, json!({}), fast_run()).await;
    assert!(!s.manager.entry("fake").await.unwrap().builtin);
    let (sets, starts) = (state_sets(&s), s.agent.envs().len());
    let answer = sessions(&s, json!({"_caller_worker_id": "w"})).await;
    let mut second = listed("ses_2", dir);
    second["title"] = Value::Null;
    second["updated_at"] = Value::Null;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", dir), second], "truncated": false})
    );
    assert_eq!(s.methods(), ["initialize", "session/list"]);
    assert_eq!(lists(&s), [json!({})]);
    assert_eq!(state_sets(&s), sets);
    assert_eq!(s.agent.envs().len(), starts + 1);
}

#[tokio::test]
async fn rows_that_fail_a_rule_are_dropped() {
    let tmp = tempfile::tempdir().unwrap();
    let (asked, other) = (tmp.path().join("a"), tmp.path().join("ab"));
    std::fs::create_dir(&asked).unwrap();
    std::fs::create_dir(&other).unwrap();
    let rows = [
        row("ses_ok", &asked),
        row("../x", &asked),                                    // adopt's id rule
        row(&"x".repeat(129), &asked),                          // adopt's id rule, too long
        json!({"sessionId": 7, "cwd": asked}),                  // id not a string
        json!({"sessionId": "ses_rel", "cwd": "relative/dir"}), // adopt's folder rule: not absolute
        json!({"sessionId": "ses_none"}),                       // no cwd
        row("ses_gone", &gone_folder()), // adopt's folder rule: gone (a probe's leftover)
        row("ses_other", &other),        // another folder, sharing a prefix
    ];
    let s = boot(listing(page(&rows, None)), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({"cwd": asked})).await;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_ok", &asked)], "truncated": false})
    );
    assert_eq!(lists(&s), [json!({"cwd": asked.canonicalize().unwrap()})]);
    // Without a folder, only the requested-folder rule is off.
    let all = sessions(&s, json!({})).await;
    assert_eq!(
        all["sessions"],
        json!([listed("ses_ok", &asked), listed("ses_other", &other)])
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_through_a_symlink_lists_by_its_real_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (real, link) = (tmp.path().join("real"), tmp.path().join("link"));
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let s = boot(
        listing(page(&[row("ses_1", &real)], None)),
        json!({}),
        fast_run(),
    )
    .await;
    let answer = sessions(&s, json!({"cwd": link})).await;
    // The row keeps its own cwd; the agent is asked for the real folder.
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", &real)], "truncated": false})
    );
    assert_eq!(lists(&s), [json!({"cwd": real.canonicalize().unwrap()})]);
}

#[tokio::test]
async fn a_long_title_is_cut_to_300_characters() {
    let tmp = tempfile::tempdir().unwrap();
    let mut long = row("ses_1", tmp.path());
    long["title"] = json!("é".repeat(301));
    let s = boot(listing(page(&[long], None)), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["sessions"][0]["title"], "é".repeat(300));
    assert_eq!(acp_client::sessions::MAX_TITLE_CHARS, 300);
}

#[tokio::test]
async fn a_folder_that_is_not_there_fails_and_starts_nothing() {
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    let starts = s.agent.envs().len();
    let missing = gone_folder().display().to_string();
    for cwd in ["relative/dir", missing.as_str()] {
        let message = format!("{cwd} is not the absolute path of a folder on this machine.");
        assert_eq!(
            sessions(&s, json!({"cwd": cwd})).await,
            json!({"status": "failed", "message": message})
        );
    }
    assert_eq!(s.agent.envs().len(), starts);
}

#[tokio::test]
async fn the_agent_starts_in_the_asked_folder_or_an_empty_temporary_one() {
    let tmp = tempfile::tempdir().unwrap();
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    sessions(&s, json!({"cwd": tmp.path()})).await;
    let asked = s.agent.cwds().last().unwrap().clone();
    assert_eq!(asked, tmp.path().canonicalize().unwrap());
    sessions(&s, json!({})).await;
    let unscoped = s.agent.cwds().last().unwrap().clone();
    assert_ne!(unscoped, asked);
    assert!(!unscoped.exists(), "the temporary folder outlived the call");
}

#[tokio::test]
async fn an_agent_that_cannot_list_is_unsupported() {
    let init = json!({"result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}}}});
    let s = boot(
        json!({"answers": {"initialize": init}}),
        json!({}),
        fast_run(),
    )
    .await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "unsupported", "message": "Fake cannot list its sessions."})
    );
    assert!(lists(&s).is_empty());
}

#[tokio::test]
async fn an_agent_that_lists_but_cannot_resume_or_load_is_unsupported() {
    let init = json!({"result": {"protocolVersion": 1, "agentCapabilities": {"sessionCapabilities": {"list": {}}}}});
    let s = boot(
        json!({"answers": {"initialize": init}}),
        json!({}),
        fast_run(),
    )
    .await;
    let message = "Fake cannot continue a session it started elsewhere.";
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "unsupported", "message": message})
    );
    assert!(lists(&s).is_empty());
}

#[tokio::test]
async fn the_sign_in_error_answers_the_catalogues_sentence_and_changes_nothing() {
    let error = json!({"error": {"code": -32000, "message": "Authentication required"}});
    let s = boot(listing(error), json!({}), fast_run()).await;
    let (sets, cache) = (
        state_sets(&s),
        serde_json::to_value(s.manager.cache("fake").await).unwrap(),
    );
    let answer = sessions(&s, json!({})).await;
    assert_eq!(
        answer,
        json!({"status": "sign_in", "message": "Sign in from this harness's settings (Run `fake login` in the terminal)"})
    );
    // Nothing recorded: the catalogue still says what the probe found.
    assert_eq!(
        s.host
            .invoke("acp-fake::harness::describe", json!({}))
            .await
            .unwrap()["state"],
        "ready"
    );
    assert_eq!(
        serde_json::to_value(s.manager.cache("fake").await).unwrap(),
        cache
    );
    assert_eq!(state_sets(&s), sets);
}

#[tokio::test]
async fn an_agent_that_exits_fails_with_its_last_words() {
    let script = json!({"stderr": ["the store is gone"], "answers": {"session/list": {"exit": 3}}});
    let s = boot(script, json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["status"], "failed");
    let message = answer["message"].as_str().unwrap();
    assert!(message.starts_with("session/list failed"), "{message}");
    assert!(message.contains("the store is gone"), "{message}");
}

#[tokio::test]
async fn a_missing_command_fails_with_the_turns_sentence() {
    let s = boot(
        listing(page(&[], None)),
        json!({"command": "/nonexistent/fake-acp"}),
        fast_run(),
    )
    .await;
    let message = "`/nonexistent/fake-acp` was not found on the worker's PATH.";
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "failed", "message": message})
    );
}

#[tokio::test]
async fn an_agent_that_never_answers_fails_at_the_budget_and_is_stopped() {
    let s = boot(listing(json!({"hang": true})), json!({}), fast_run()).await;
    let started = Instant::now();
    let answer = sessions(&s, json!({})).await;
    // The budget, not the time that was left of it.
    let message = format!(
        "session/list got no answer within the {} s the list may take",
        LIST_BUDGET.as_secs()
    );
    assert_eq!(answer, json!({"status": "failed", "message": message}));
    // The test budget is 2 s (support::options), the stop grace 300 ms.
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
        "took {elapsed:?}"
    );
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the list left its agent running"
    );
}

#[tokio::test]
async fn a_request_from_the_agent_is_refused_and_the_list_goes_on() {
    let tmp = tempfile::tempdir().unwrap();
    let mut script = listing(page(&[row("ses_1", tmp.path())], None));
    // The agent waits for this answer before it answers session/list.
    script["ask_before"] = json!({"session/list": {"toolCall": {"toolCallId": "t1", "title": "Read the store"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]}});
    let s = boot(script, json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": false})
    );
    let refused =
        json!({"jsonrpc": "2.0", "id": "perm-1", "result": {"outcome": {"outcome": "cancelled"}}});
    assert!(s.log().contains(&refused), "{:?}", s.log());
}

#[tokio::test]
async fn an_error_answer_fails_with_the_agents_text() {
    let error = json!({"error": {"code": -32603, "message": "store locked"}});
    let s = boot(listing(error), json!({}), fast_run()).await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "failed", "message": "session/list failed: store locked"})
    );
}

#[tokio::test]
async fn two_lists_at_once_run_two_processes() {
    let tmp = tempfile::tempdir().unwrap();
    let s = boot(listing(json!({"hang": true})), json!({}), fast_run()).await;
    let starts = s.agent.envs().len();
    let host = s.host.clone();
    let first = tokio::spawn(async move { host.invoke(SESSIONS, json!({})).await.unwrap() });
    eventually("the first list asks its agent", || async {
        lists(&s).len() == 1
    })
    .await;
    // Read by the second process only: the first one hangs on.
    s.agent
        .rewrite(listing(page(&[row("ses_1", tmp.path())], None)));
    let second = sessions(&s, json!({})).await;
    assert_eq!(
        second,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": false})
    );
    assert!(!first.is_finished(), "the second list waited for the first");
    assert_eq!(first.await.unwrap()["status"], "failed");
    assert_eq!(s.agent.envs().len(), starts + 2);
}

#[tokio::test]
async fn a_list_while_a_turn_runs_leaves_the_turn_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let mut script = listing(page(&[row("ses_1", tmp.path())], None));
    script["prompts"] = json!([{"then": "stall"}]);
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        s.methods().iter().any(|m| m == "session/prompt")
    })
    .await;
    assert_eq!(sessions(&s, json!({})).await["status"], "ok");
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
    let cancel = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn an_unknown_agent_and_a_bad_payload_are_errors() {
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    let req = SessionsRequest { cwd: None };
    assert_eq!(
        s.manager.sessions("nope", req).await.unwrap_err(),
        "acp-client has no agent nope"
    );
    let error = s
        .host
        .invoke(SESSIONS, json!({"cwd": 7}))
        .await
        .unwrap_err();
    assert!(error.starts_with("Not a sessions request:"), "{error}");
}

#[tokio::test]
async fn the_list_follows_the_cursor_to_the_last_page() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let pages = json!([
        page(&[row("ses_1", dir)], Some("c1")),
        page(&[row("ses_2", dir)], None)
    ]);
    let s = boot(listing(pages), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({"cwd": dir})).await;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", dir), listed("ses_2", dir)], "truncated": false})
    );
    let real = dir.canonicalize().unwrap();
    assert_eq!(
        lists(&s),
        [json!({"cwd": real}), json!({"cwd": real, "cursor": "c1"})]
    );
}

#[tokio::test]
async fn more_than_500_rows_are_cut_and_say_so() {
    let tmp = tempfile::tempdir().unwrap();
    let rows: Vec<Value> = (0..MAX_ROWS + 1)
        .map(|i| row(&format!("ses_{i}"), tmp.path()))
        .collect();
    let s = boot(listing(page(&rows, None)), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["truncated"], true);
    let kept = answer["sessions"].as_array().unwrap();
    assert_eq!(kept.len(), MAX_ROWS);
    assert_eq!(
        kept[MAX_ROWS - 1]["agent_session_id"],
        format!("ses_{}", MAX_ROWS - 1)
    );
    assert_eq!(MAX_ROWS, 500);
}

#[tokio::test]
async fn exactly_500_rows_with_a_cursor_left_say_they_are_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let rows: Vec<Value> = (0..MAX_ROWS)
        .map(|i| row(&format!("ses_{i}"), tmp.path()))
        .collect();
    let s = boot(
        listing(json!([page(&rows, Some("c1"))])),
        json!({}),
        fast_run(),
    )
    .await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["sessions"].as_array().unwrap().len(), MAX_ROWS);
    assert_eq!(lists(&s).len(), 1);
}

#[tokio::test]
async fn a_cursor_that_never_ends_stops_at_20_pages() {
    let tmp = tempfile::tempdir().unwrap();
    // Every page has its own row and a new cursor.
    let pages: Vec<Value> = (0..=MAX_PAGES)
        .map(|i| {
            page(
                &[row(&format!("ses_{i}"), tmp.path())],
                Some(&format!("c{}", i + 1)),
            )
        })
        .collect();
    let s = boot(listing(json!(pages)), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["sessions"].as_array().unwrap().len(), MAX_PAGES);
    assert_eq!(lists(&s).len(), MAX_PAGES);
    assert_eq!(MAX_PAGES, 20);
}

#[tokio::test]
async fn a_page_that_repeats_the_last_stops_with_one_row() {
    let tmp = tempfile::tempdir().unwrap();
    // The single entry repeats: page 2 gives page 1's row and cursor again.
    let s = boot(
        listing(json!([page(&[row("ses_1", tmp.path())], Some("again"))])),
        json!({}),
        fast_run(),
    )
    .await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": true})
    );
    assert_eq!(lists(&s).len(), 2);
}

#[tokio::test]
async fn a_later_page_past_the_budget_keeps_the_earlier_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let pages = json!([page(&[row("ses_1", tmp.path())], Some("c1")), {"hang": true}]);
    let s = boot(listing(pages), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(
        answer,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": true})
    );
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the list left its agent running"
    );
}

#[tokio::test]
async fn an_error_on_a_later_page_fails_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    let error = json!({"error": {"code": -32603, "message": "page gone"}});
    let s = boot(
        listing(json!([
            page(&[row("ses_1", tmp.path())], Some("c1")),
            error
        ])),
        json!({}),
        fast_run(),
    )
    .await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "failed", "message": "session/list failed: page gone"})
    );
}

#[tokio::test]
async fn an_answer_without_a_sessions_list_fails() {
    let s = boot(listing(json!({"result": {}})), json!({}), fast_run()).await;
    let failed =
        json!({"status": "failed", "message": "session/list answered without a sessions list"});
    assert_eq!(sessions(&s, json!({})).await, failed);
    s.agent
        .rewrite(listing(json!({"result": {"sessions": {"ses_1": {}}}})));
    assert_eq!(sessions(&s, json!({})).await, failed);
}

#[tokio::test]
async fn a_cursor_that_is_not_a_string_ends_the_list_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let mut first = page(&[row("ses_1", tmp.path())], None);
    first["result"]["nextCursor"] = json!(7);
    let s = boot(listing(first), json!({}), fast_run()).await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": true})
    );
    assert_eq!(lists(&s).len(), 1);
}

#[tokio::test]
async fn a_null_or_empty_cursor_is_the_end() {
    let tmp = tempfile::tempdir().unwrap();
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    for end in [json!(null), json!("")] {
        let mut last = page(&[row("ses_1", tmp.path())], None);
        last["result"]["next_cursor"] = end;
        s.agent.rewrite(listing(last));
        assert_eq!(
            sessions(&s, json!({})).await,
            json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": false})
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_folder_whose_real_path_is_not_utf8_fails_and_starts_nothing() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join(std::ffi::OsStr::from_bytes(b"real-\xff"));
    let link = tmp.path().join("link");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    let starts = s.agent.envs().len();
    let link = link.to_str().unwrap();
    let message = format!("{link} is not the absolute path of a folder on this machine.");
    assert_eq!(
        sessions(&s, json!({"cwd": link})).await,
        json!({"status": "failed", "message": message})
    );
    assert_eq!(s.agent.envs().len(), starts);
}

#[tokio::test]
async fn a_session_in_acp_clients_own_temporary_folder_is_not_listed() {
    let own = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempdir_in(std::env::temp_dir())
        .unwrap();
    let other = tempfile::tempdir().unwrap();
    let rows = [row("ses_probe", own.path()), row("ses_1", other.path())];
    let s = boot(listing(page(&rows, None)), json!({}), fast_run()).await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "ok", "sessions": [listed("ses_1", other.path())], "truncated": false})
    );
    // The probe and the list without cwd both start the agent in such a folder.
    let cwds = s.agent.cwds();
    for cwd in [&cwds[0], cwds.last().unwrap()] {
        let name = cwd.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with(TEMP_PREFIX), "{cwd:?}");
    }
}

#[tokio::test]
async fn an_agent_that_only_loads_lists() {
    let tmp = tempfile::tempdir().unwrap();
    let init = json!({"result": {"protocolVersion": 1, "agentCapabilities": {
        "loadSession": true, "sessionCapabilities": {"list": {}}}}});
    let mut script = listing(page(&[row("ses_1", tmp.path())], None));
    script["answers"]["initialize"] = init;
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": false})
    );
}

#[tokio::test]
async fn an_agent_that_only_resumes_lists() {
    let tmp = tempfile::tempdir().unwrap();
    let init = json!({"result": {"protocolVersion": 1, "agentCapabilities": {
        "sessionCapabilities": {"list": {}, "resume": {}}}}});
    let mut script = listing(page(&[row("ses_1", tmp.path())], None));
    script["answers"]["initialize"] = init;
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "ok", "sessions": [listed("ses_1", tmp.path())], "truncated": false})
    );
}

#[tokio::test]
async fn an_initialize_that_never_answers_fails_at_the_budget_and_is_stopped() {
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    s.agent
        .rewrite(json!({"answers": {"initialize": {"hang": true}}}));
    let started = Instant::now();
    let answer = sessions(&s, json!({})).await;
    let message = format!(
        "initialize got no answer within the {} s the list may take",
        LIST_BUDGET.as_secs()
    );
    assert_eq!(answer, json!({"status": "failed", "message": message}));
    // The test budget is 2 s (support::options), the stop grace 300 ms.
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
        "took {elapsed:?}"
    );
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the list left its agent running"
    );
}

#[tokio::test]
async fn an_initialize_that_asks_for_sign_in_answers_sign_in() {
    let s = boot(listing(page(&[], None)), json!({}), fast_run()).await;
    let error = json!({"error": {"code": -32000, "message": "Authentication required"}});
    s.agent.rewrite(json!({"answers": {"initialize": error}}));
    assert_eq!(
        sessions(&s, json!({})).await,
        json!({"status": "sign_in", "message": "Sign in from this harness's settings (Run `fake login` in the terminal)"})
    );
    assert!(lists(&s).is_empty());
}

#[tokio::test]
async fn exactly_20_pages_ending_without_a_cursor_are_not_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let pages: Vec<Value> = (0..MAX_PAGES)
        .map(|i| {
            let next = (i + 1 < MAX_PAGES).then(|| format!("c{}", i + 1));
            page(&[row(&format!("ses_{i}"), tmp.path())], next.as_deref())
        })
        .collect();
    let s = boot(listing(json!(pages)), json!({}), fast_run()).await;
    let answer = sessions(&s, json!({})).await;
    assert_eq!(answer["truncated"], false);
    assert_eq!(answer["sessions"].as_array().unwrap().len(), MAX_PAGES);
    assert_eq!(lists(&s).len(), MAX_PAGES);
}

/// A short check can interrupt Kiro's installer. Keep its chat unchanged,
/// stop Antigravity updating at every start and respect the entry's own values.
#[cfg(unix)]
#[tokio::test]
async fn updater_defaults_follow_the_program_and_the_reason_it_started() {
    const AGY: &str = "AGY_CLI_DISABLE_AUTO_UPDATE";
    const KIRO: &str = "KIRO_NO_AUTO_UPDATE";
    for (program, own, agy, kiro, chat) in [
        ("agy", json!({}), json!("true"), Value::Null, Value::Null),
        ("kiro-cli", json!({}), Value::Null, json!("1"), Value::Null),
        ("other", json!({}), Value::Null, Value::Null, Value::Null),
        (
            "agy",
            json!({(AGY): "false"}),
            json!("false"),
            Value::Null,
            Value::Null,
        ),
        (
            "kiro-cli",
            json!({(KIRO): "0"}),
            Value::Null,
            json!("0"),
            json!("0"),
        ),
    ] {
        let (_dir, mut entry) = support::fake_agent::as_program(program);
        entry["env"] = own;
        let s = boot(listing(page(&[], None)), entry, fast_run()).await;
        assert_eq!(sessions(&s, json!({})).await["status"], "ok");
        s.turn("s1", "t1", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        let envs = s.agent.envs();
        assert_eq!(envs.len(), 3, "probe, list, chat for {program}");
        for env in &envs {
            assert_eq!(env[AGY], agy, "{program}");
        }
        assert_eq!(envs[0][KIRO], kiro, "probe for {program}");
        assert_eq!(envs[1][KIRO], kiro, "list for {program}");
        assert_eq!(envs[2][KIRO], chat, "chat for {program}");
    }
}
