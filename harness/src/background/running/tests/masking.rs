use super::*;
use crate::hooks::{MaskingHooks, runner::PostCallOutcome};
use crate::side_chat::consult::mask;
use crate::types::content::ContentBlock;

const TEXT: &str = "API_TOKEN=token-made-up-123";
const HOOK: &str = "shell::turns::on-post-call";

async fn read(deps: &Deps) -> Option<String> {
    iii_sdk::scope(invocation("browser:one"), page(deps, request()))
        .await
        .output
        .map(|lines| lines.text)
}

async fn notice(fake: &Fake, revision: u64, marked: Option<bool>) {
    let notice = match marked {
        Some(marked) => {
            json!({"type":"observeradded","function_id":ON_POST_CALL_FN,"namespace":"default","revision":revision,
            "observer":{"id":"mask","target":HOOK,"args": if marked {json!({"changes_result":false})} else {json!({})}}})
        }
        None => {
            json!({"type":"observerremoved","function_id":ON_POST_CALL_FN,"namespace":"default","revision":revision,"id":"mask"})
        }
    };
    fake.notices.send(notice).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fake.deps.iii.observers(ON_POST_CALL_FN).is_empty() == marked.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

async fn minute() {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
}

#[test]
fn startup_option_rejects_a_partial_list() {
    for text in ["foo", ",", "x::y,", "x::y,none", "a::*", "::x", "a::b c"] {
        assert!(text.parse::<MaskingHooks>().is_err(), "{text}");
    }
    assert!(matches!("".parse::<MaskingHooks>(), Ok(MaskingHooks::Off)));
    assert!(matches!(
        "none".parse::<MaskingHooks>(),
        Ok(MaskingHooks::None)
    ));
}

#[tokio::test]
async fn only_a_non_masking_command_shows_its_result_while_running() {
    for case in [
        "control",
        "consult",
        "away",
        "disconnect",
        "orderly",
        "named",
        "watch",
        "new",
        "removed",
        "empty",
        "present",
        "deny",
        "rewrite",
    ] {
        check(case).await;
    }
}

async fn check(case: &str) {
    let fake = fixture().await;
    let deps = &fake.deps;
    let engine = deps.engine().await.for_agent_call();
    let mut record = crate::side_chat::tests::main_record();
    record.session_id = "s".into();
    if case == "consult" {
        record.options.metadata = Some(json!({"side_chat_consults":true}));
    }
    let call = crate::policy::PlannedCall {
        id: "c".into(),
        function_id: "shell::exec".into(),
        kind: crate::policy::CallKind::Call,
        namespace: None,
        arguments: json!({"command":"pwd"}),
    };
    let policy = crate::policy::CompiledPolicy::from(record.options.functions.as_ref());
    {
        let mut data = fake.data.lock().unwrap();
        data.silent.insert("shell::exec".into());
        data.shell = Some(vec![
            json!({"output":{"text":TEXT,"next":27,"started_at_ms":1,"now_ms":9}}),
        ]);
        data.post_answer = match case {
            "deny" => json!({"decision":"deny"}),
            "control" => json!({"decision":"continue"}),
            _ => {
                json!({"decision":"continue","mutations":{"content":[{"type":"text","text":"removed by hook"}],"details":{"stdout":"removed by hook"}}})
            }
        };
    }
    match case {
        "control" | "watch" => deps.hooks.test_masking(MaskingHooks::default()),
        "named" => deps.hooks.test_masking(HOOK.parse().unwrap()),
        "empty" => deps.hooks.test_masking("".parse().unwrap()),
        _ => {}
    }
    match case {
        "control" => {
            notice(&fake, 1001, Some(true)).await;
            minute().await;
        }
        "deny" | "rewrite" => notice(&fake, 1001, Some(true)).await,
        "away" | "orderly" => {
            notice(&fake, 1001, Some(false)).await;
            notice(&fake, 1002, None).await;
            if case == "orderly" {
                minute().await;
            }
        }
        "disconnect" | "present" => notice(&fake, 1001, Some(false)).await,
        _ => {}
    }
    assert_eq!(read(deps).await, None, "{case} before dispatch");
    let dispatch = crate::turn_loop::invoke_unless_stopped(
        deps,
        &engine,
        &policy,
        &record,
        &call,
        &call.arguments,
    );
    let during = async {
        let asked = unanswered(&fake).await;
        assert_eq!(asked["function_id"], "shell::exec");
        match case {
            "disconnect" => notice(&fake, 1002, None).await,
            "removed" | "new" => notice(&fake, 1001, Some(false)).await,
            _ => {}
        }
        checked(deps).await;
        let visible = matches!(case, "control" | "deny" | "rewrite");
        for i in 0..3 {
            if i == 1 && case == "removed" {
                notice(&fake, 1002, None).await;
            }
            assert_eq!(
                read(deps).await.as_deref(),
                visible.then_some(TEXT),
                "{case}, read {i}"
            );
        }
        if !visible {
            assert!(fake.calls_to(SHELL_RUNNING).is_empty(), "{case}");
        }
        if matches!(
            case,
            "away" | "orderly" | "disconnect" | "removed" | "named" | "watch" | "empty"
        ) {
            notice(&fake, 1003, Some(false)).await;
        }
        fake.notices
            .send(
                json!({"type":"invocationresult","invocation_id":asked["invocation_id"],
            "function_id":"shell::exec","result":{"stdout":TEXT,"stderr":"","exit_code":0}}),
            )
            .unwrap();
    };
    let (raw, ()) = tokio::join!(dispatch, during);
    let raw = raw.unwrap();
    assert!(
        ContentBlock::join_text(&raw.content).contains(TEXT),
        "{case}"
    );
    assert!(read(deps).await.is_none());
    let namespace = resolve_namespace(&call.function_id, None);
    let PostCallOutcome::Result { result, .. } = deps
        .hooks
        .run_post_call(
            deps,
            &record,
            record.step,
            &call.id,
            &call.function_id,
            &namespace,
            &call.arguments,
            raw,
        )
        .await
    else {
        panic!("unexpected hold")
    };
    let post = ContentBlock::join_text(&result.content);
    if case != "consult" {
        assert_eq!(fake.calls_to(HOOK).len(), 1, "{case}");
    }
    match case {
        "control" | "consult" | "rewrite" => assert!(post.contains(TEXT), "{case}"),
        "deny" => assert!(result.is_error && !post.contains(TEXT)),
        _ => assert_eq!(post, "removed by hook", "{case}"),
    }
    let finished = mask::result(&record, result);
    let text = ContentBlock::join_text(&finished.content);
    if case == "consult" {
        assert!(text.contains(mask::MASK));
    }
    for value in [text, finished.details.to_string()] {
        assert_eq!(
            value.contains("token-made-up-123"),
            matches!(case, "control" | "rewrite"),
            "{case}"
        );
    }
    assert!(read(deps).await.is_none());
    if matches!(case, "deny" | "rewrite") {
        assert!(begin(deps).await.is_none(), "{case}");
    }
}

#[tokio::test]
async fn a_required_hook_that_left_and_returned_only_allows_new_rows() {
    let fake = fixture().await;
    let deps = &fake.deps;
    deps.hooks.test_masking(HOOK.parse().unwrap());
    notice(&fake, 1001, Some(true)).await;
    let row = begin(deps).await.unwrap();
    notice(&fake, 1002, None).await;
    assert!(read(deps).await.is_none());
    notice(&fake, 1003, Some(true)).await;
    assert!(read(deps).await.is_none());
    assert!(fake.calls_to(SHELL_RUNNING).is_empty());
    drop(row);
    assert!(begin(deps).await.is_some());
}

#[tokio::test]
async fn opting_out_after_a_restart_does_not_erase_a_masking_hook() {
    let fake = fixture().await;
    notice(&fake, 1001, Some(false)).await;
    notice(&fake, 1002, None).await;
    notice(&fake, 1003, Some(true)).await;
    assert!(begin(&fake.deps).await.is_none());
}

#[tokio::test]
async fn the_command_runs_while_the_row_waits_for_secrets() {
    for stored in [false, true] {
        let fake = fixture().await;
        let deps = &fake.deps;
        {
            let mut data = fake.data.lock().unwrap();
            data.silent.insert("shell::exec".into());
            data.silent.insert("secrets::form::scrub".into());
            data.shell = Some(vec![json!({"output":{
                "text":TEXT,"next":27,"started_at_ms":1,"now_ms":9
            }})]);
        }
        let mut record = crate::side_chat::tests::main_record();
        record.session_id = "s".into();
        let call = crate::policy::PlannedCall {
            id: "c".into(),
            function_id: "shell::exec".into(),
            kind: crate::policy::CallKind::Call,
            namespace: None,
            arguments: json!({"command":"pwd"}),
        };
        let policy = crate::policy::CompiledPolicy::from(record.options.functions.as_ref());
        let engine = deps.engine().await.for_agent_call();
        let dispatch = crate::turn_loop::invoke_unless_stopped(
            deps,
            &engine,
            &policy,
            &record,
            &call,
            &call.arguments,
        );
        let during = async {
            let asked = unanswered(&fake).await;
            assert_eq!(asked["function_id"], "shell::exec");
            assert_eq!(asked["metadata"]["__harness_call"], "c");
            let probe = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Some(probe) = fake.data.lock().unwrap().pending_scrub.take() {
                        break probe;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(probe["data"]["value"].is_null());
            assert!(
                fake.deps
                    .background
                    .world()
                    .running
                    .values()
                    .all(|run| run.confirmed.get().is_none())
            );
            for _ in 0..3 {
                assert!(read(deps).await.is_none());
            }
            assert!(fake.calls_to(SHELL_RUNNING).is_empty());
            fake.data
                .lock()
                .unwrap()
                .silent
                .remove("secrets::form::scrub");
            fake.notices
                .send(
                    json!({"type":"invocationresult","invocation_id":probe["invocation_id"],
                "function_id":"secrets::form::scrub","result":{"any":stored,"value":null,"cut":0}}),
                )
                .unwrap();
            checked(deps).await;
            for _ in 0..2 {
                assert_eq!(read(deps).await.as_deref(), (!stored).then_some(TEXT));
            }
            if stored {
                assert!(fake.calls_to(SHELL_RUNNING).is_empty());
            }
            fake.notices
                .send(
                    json!({"type":"invocationresult","invocation_id":asked["invocation_id"],
                "function_id":"shell::exec","result":{"stdout":"finished","exit_code":0}}),
                )
                .unwrap();
        };
        let (result, ()) = tokio::join!(dispatch, during);
        assert!(!result.unwrap().is_error);
        assert!(read(deps).await.is_none());
    }
}
