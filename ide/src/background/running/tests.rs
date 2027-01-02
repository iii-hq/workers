use super::buffer::{KEEP_BYTES, TAIL_CHARS};
use super::*;
use crate::config::ShellConfig;
use crate::exec::{ExecOverrides, run_to_completion};

fn stamp(session: &str) -> Value {
    json!({"__harness_session":session, "__harness_call":"call", "__harness_run":"run"})
}

fn start(session: &str) -> Running {
    Running::start(&stamp(session), session.into(), Duration::from_secs(60))
        .unwrap()
        .unwrap()
}

fn request(session: &str) -> Request {
    Request {
        session_id: session.into(),
        call_id: "call".into(),
        run: "run".into(),
        after: None,
    }
}

#[test]
fn only_the_first_call_has_the_entry_until_it_ends() {
    let session = "first";
    for key in ["__harness_session", "__harness_call", "__harness_run"] {
        let mut metadata = stamp(session);
        metadata[key] = Value::Null;
        assert!(
            Running::start(&metadata, session.into(), Duration::from_secs(3))
                .unwrap()
                .is_none()
        );
    }
    let first = start(session);
    first.writer().write(b"one");
    let mut duplicate = stamp(session);
    duplicate["__harness_run"] = json!("another");
    assert!(Running::start(&duplicate, "other".into(), Duration::from_secs(3)).is_err());
    assert!(lines(request(session), "other").is_none());
    assert!(
        lines(
            Request {
                run: "another".into(),
                ..request(session)
            },
            session
        )
        .is_none()
    );
    assert!(
        lines(
            Request {
                call_id: "other".into(),
                ..request(session)
            },
            session
        )
        .is_none()
    );
    let _parallel = start("parallel");
    assert_eq!(lines(request("parallel"), "parallel").unwrap().text, "");
    assert_eq!(lines(request(session), session).unwrap().text, "one");
    drop(first);
    assert!(lines(request(session), session).is_none());
}

#[test]
fn stop_and_disconnect_release_the_buffer_even_with_open_pipes() {
    let session = "stop";
    let first = start(session);
    let mut pipe = first.writer();
    let _other = start("disconnect");
    stop(&[session.into()]);
    assert!(first.job.upgrade().is_none());
    assert!(lines(request(session), session).is_none());
    assert!(lines(request("disconnect"), "disconnect").is_some());
    let _next = start(session);
    drop(first);
    pipe.write(b"late");
    disconnected("disconnect");
    assert!(lines(request("disconnect"), "disconnect").is_none());
    assert_eq!(lines(request(session), session).unwrap().text, "");
}

#[test]
fn the_tail_is_plain_and_whole_and_an_unchanged_read_has_no_text() {
    let session = "tail";
    let running = start(session);
    let mut out = running.writer();
    let mut err = running.writer();
    out.write(b"\x1b[32mgreen\x1b[0m\0\x07\n\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x1b\\");
    out.write(&"🦊".as_bytes()[..2]);
    err.write(b"!");
    let read = lines(request(session), session).unwrap();
    assert_eq!(read.text, "green\nlink!");
    let unchanged = lines(
        Request {
            after: Some(read.next),
            ..request(session)
        },
        session,
    )
    .unwrap();
    assert_eq!(unchanged.text, "");
    assert_eq!(unchanged.next, read.next);
    out.write(&"🦊".as_bytes()[2..]);
    assert_eq!(
        lines(request(session), session).unwrap().text,
        "green\nlink!🦊"
    );
    out.write("🦊".repeat(KEEP_BYTES / 4 + 1).as_bytes());
    assert_eq!(
        lines(request(session), session).unwrap().text,
        "🦊".repeat(TAIL_CHARS)
    );
}

#[cfg(unix)]
fn invocation(session: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "shell::exec".into(),
        invocation_id: "invocation".into(),
        caller: Some(iii_sdk::Caller {
            worker_id: Some(session.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: Some(stamp(session)),
        traceparent: None,
        baggage: None,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_busy_row_never_blocks_a_second_command() {
    let session = "busy";
    let directory = tempfile::tempdir().unwrap();
    let cfg = ShellConfig {
        working_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let overrides = ExecOverrides::default();
    let args = [
        "sh".into(),
        "-c".into(),
        "printf first; while [ ! -e done ]; do sleep .02; done".into(),
    ];
    let first = iii_sdk::scope(
        invocation(session),
        run_to_completion(&args, &cfg, 5_000, &overrides),
    );
    let second = async {
        while !lines(request(session), session).is_some_and(|row| row.text == "first") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let result = iii_sdk::scope(
            invocation(session),
            run_to_completion(
                &["sh".into(), "-c".into(), "printf second".into()],
                &cfg,
                2_000,
                &overrides,
            ),
        )
        .await
        .unwrap();
        assert_eq!(result.stdout, "second");
        assert_eq!(lines(request(session), session).unwrap().text, "first");
        std::fs::write(directory.path().join("done"), "").unwrap();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap().stdout, "first");
    assert!(lines(request(session), session).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn host_pipes_feed_the_row_and_the_finished_result_stays_separate() {
    let session = "pipes";
    let directory = tempfile::tempdir().unwrap();
    let cfg = ShellConfig {
        max_output_bytes: 4,
        working_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let args = ["sh".into(), "-c".into(),
        "printf abcdef; printf err >&2; i=0; while [ ! -e done ] && [ $i -lt 200 ]; do sleep .02; i=$((i+1)); done".into()];
    let overrides = ExecOverrides::default();
    let call = iii_sdk::scope(
        invocation(session),
        run_to_completion(&args, &cfg, 5_000, &overrides),
    );
    tokio::pin!(call);
    loop {
        tokio::select! {
            result = &mut call => panic!("ended before output: {result:?}"),
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if let Some(row) = lines(request(session), session)
                    && row.text.contains("abcdef") && row.text.contains("err")
                {
                    break;
                }
            }
        }
    }
    std::fs::write(directory.path().join("done"), "").unwrap();
    let result = call.await.unwrap();
    assert_eq!(
        (result.stdout.as_str(), result.stderr.as_str()),
        ("abcd", "err")
    );
    assert!(result.stdout_truncated);
    assert!(!result.timed_out);
    assert!(lines(request(session), session).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn failed_spawn_and_timeout_leave_no_entry() {
    let session = "timeout";
    let cfg = ShellConfig::default();
    for program in ["__missing__command__", "sleep"] {
        let result = iii_sdk::scope(
            invocation(session),
            run_to_completion(
                &[program.into(), "3".into()],
                &cfg,
                100,
                &ExecOverrides::default(),
            ),
        )
        .await;
        if program == "sleep" {
            assert!(result.unwrap().timed_out);
        } else {
            assert!(result.is_err());
        }
        assert!(lines(request(session), session).is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_git_read_has_one_row_and_only_the_requested_command_writes_to_it() {
    let programs = crate::quiet_git::testing::Programs::new();
    let git = programs.add(
        "git",
        r#"case " $* " in
            *" --get-regexp "*) printf 'filter.test.clean\000'; phase=listing ;;
            *) printf status; phase=requested ;;
        esac
        : > "$phase"
        while [ ! -e "$phase.done" ]; do /bin/sleep 0.02; done"#,
    );
    let bin = std::path::Path::new(&git).parent().unwrap();
    let args = ["git", "--no-optional-locks", "status"].map(String::from);
    let cfg = ShellConfig::default();
    for session in ["git-read", "git-stop"] {
        let dir = tempfile::tempdir().unwrap();
        let overrides = ExecOverrides {
            cwd: Some(dir.path().into()),
            env: Some([("PATH".into(), bin.display().to_string())].into()),
            ..Default::default()
        };
        let call = iii_sdk::scope(
            invocation(session),
            run_to_completion(&args, &cfg, 5_000, &overrides),
        );
        tokio::pin!(call);
        for phase in ["listing", "requested"] {
            let ready = dir.path().join(phase);
            loop {
                tokio::select! {
                    result = &mut call => panic!("ended before {phase}: {result:?}"),
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                }
                if !ready.exists() {
                    continue;
                }
                let row = lines(request(session), session);
                if phase == "listing" {
                    assert_eq!(row.unwrap().next, 0);
                    if session == "git-stop" {
                        stop(&[session.into()]);
                    }
                } else if session == "git-stop" {
                    assert!(row.is_none());
                } else {
                    let text = row.unwrap().text;
                    if text.is_empty() {
                        continue;
                    }
                    assert_eq!(text, "status");
                }
                break;
            }
            std::fs::write(ready.with_extension("done"), "").unwrap();
        }
        assert_eq!(call.await.unwrap().stdout, "status");
        assert!(lines(request(session), session).is_none());
    }
}

#[test]
fn the_deadline_applies_even_while_the_guard_is_alive() {
    let session = "expired";
    let row = Running::start(&stamp(session), session.into(), Duration::ZERO)
        .unwrap()
        .unwrap();
    row.writer().write(b"too late");
    assert!(lines(request(session), session).is_none());
}

#[test]
fn offsets_include_pending_and_discarded_bytes() {
    let session = "offset";
    let row = start(session);
    let mut out = row.writer();
    let mut err = row.writer();
    let euro = "€".as_bytes();
    out.write(&euro[..2]);
    assert_eq!(lines(request(session), session).unwrap().next, 2);
    err.write(b"err ");
    out.write(&euro[2..]);
    let read = lines(request(session), session).unwrap();
    assert_eq!(read.text, "err €");
    assert_eq!(read.next, 7);
    out.write(&vec![b'x'; KEEP_BYTES + 3]);
    let (next, bytes) = row.job.upgrade().unwrap().snapshot(None);
    assert_eq!(next, KEEP_BYTES as u64 + 10);
    assert_eq!(bytes.len(), KEEP_BYTES);
    assert!(bytes.iter().all(|b| *b == b'x'));
}

#[tokio::test]
async fn the_chat_stop_handler_forgets_every_named_row() {
    let _parent = start("parent-stop");
    let _child = start("child-stop");
    crate::functions::kill::handle_session(crate::functions::types::KillSessionJobsRequest {
        session_ids: vec!["parent-stop".into(), "child-stop".into()],
    })
    .await;
    for id in ["parent-stop", "child-stop"] {
        assert!(lines(request(id), id).is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn even_a_stamped_request_with_secret_env_gets_no_buffer() {
    use crate::functions::types::ExecRequest;
    let id = "secret-env";
    for field in [
        Value::Null,
        json!({}),
        json!({"TOKEN":"secret://once.example"}),
        json!("invalid"),
    ] {
        let req: ExecRequest =
            serde_json::from_value(json!({"command":"pwd","secret_env":field})).unwrap();
        iii_sdk::scope(invocation(id), async {
            assert!(
                Running::current(Duration::from_secs(1), req.has_secret_env)
                    .unwrap()
                    .is_none()
            );
            assert!(lines(request(id), id).is_none());
        })
        .await;
    }
}
