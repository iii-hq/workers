use super::*;
use crate::hooks::ON_POST_CALL_FN;
use crate::side_chat::tests::Fake;

fn request() -> RunningRequest {
    RunningRequest {
        session_id: "s".into(),
        call_id: "c".into(),
        after: Some(3),
    }
}

async fn checked(deps: &Deps) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let pending = deps
                .background
                .world()
                .running
                .values()
                .any(|run| run.confirmed.get().is_none());
            if !pending {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

async fn begin(deps: &Deps) -> Option<Dispatch> {
    let row = start(
        deps,
        "s",
        "c",
        "shell::exec",
        Some("shop"),
        &json!({}),
        None,
    );
    checked(deps).await;
    row
}

async fn add(fake: &Fake, count: usize, args: Value) {
    fake.notices
        .send(json!({
            "type": "observeradded", "function_id": ON_POST_CALL_FN, "namespace": "default",
            "revision": 1000 + count,
            "observer": { "id": format!("o{count}"), "target":"shell::turns::on-post-call",
              "args":args, "filters":{"input.result.is_error":{"$eq":true}},
              "capture":["input","output","caller"], "on":"success" }
        }))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fake.deps.iii.observers(ON_POST_CALL_FN).len() != count {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_row_consults_the_current_observers_on_every_read() {
    let fake = fixture().await;
    let deps = &fake.deps;
    fake.data.lock().unwrap().shell = Some(vec![json!({"output": {
        "text": "progress", "next":8, "started_at_ms":1, "now_ms":9
    }})]);
    assert!(running(deps, request()).await.output.is_none());
    assert!(
        start(
            deps,
            "s",
            "c",
            "shell::exec",
            None,
            &json!({"target":{"kind":"sandbox"}}),
            None
        )
        .is_none()
    );
    // Flush the function registrations before adding the observers.
    deps.engine()
        .await
        .dispatch("test::ready", None, json!({}))
        .await
        .unwrap();
    add(&fake, 1, json!({"changes_result":false})).await;
    let call = begin(deps).await.unwrap();
    assert!(begin(deps).await.is_none());
    let wrong = RunningRequest {
        session_id: "other".into(),
        ..request()
    };
    assert!(running(deps, wrong).await.output.is_none());
    let lines = running(deps, request()).await.output.unwrap();
    assert_eq!(lines.text, "progress");
    assert_eq!(
        fake.calls_to(SHELL_RUNNING),
        [json!({
            "session_id":"s", "call_id":"c", "run":call.stamp().1, "after":3
        })]
    );
    add(
        &fake,
        2,
        json!({"functions":["shop/shell::*"], "sessions":["s"]}),
    )
    .await;
    assert!(running(deps, request()).await.output.is_none());
    assert_eq!(fake.calls_to(SHELL_RUNNING).len(), 1);
    drop(call);
    assert!(begin(deps).await.is_none());
}

async fn unanswered(fake: &Fake) -> Value {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(call) = fake.data.lock().unwrap().unanswered.take() {
                return call;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_change_during_a_read_counts_too() {
    let fake = fixture().await;
    fake.data
        .lock()
        .unwrap()
        .silent
        .insert(SHELL_RUNNING.into());
    let _call = begin(&fake.deps).await.unwrap();
    let deps = fake.deps.clone();
    let read = tokio::spawn(async move { running(&deps, request()).await });
    let asked = unanswered(&fake).await;
    assert_eq!(asked["function_id"], SHELL_RUNNING);
    assert_eq!(asked["namespace"], "shop");
    add(&fake, 1, json!({})).await;
    fake.notices
        .send(json!({
            "type":"invocationresult", "invocation_id":asked["invocation_id"],
            "function_id":SHELL_RUNNING, "result":{"output":{
                "text":"progress", "next":8, "started_at_ms":1, "now_ms":9
            }}
        }))
        .unwrap();
    assert!(read.await.unwrap().output.is_none());
}

#[tokio::test]
async fn stop_removes_the_row_even_when_the_dispatch_has_not_returned() {
    let fake = fixture().await;
    fake.data
        .lock()
        .unwrap()
        .silent
        .insert("shell::exec".into());
    let mut record = crate::side_chat::tests::main_record();
    record.session_id = "s".into();
    let call = crate::policy::PlannedCall {
        id: "c".into(),
        function_id: "shell::exec".into(),
        kind: crate::policy::CallKind::Call,
        namespace: None,
        arguments: json!({"command":"pwd", "__harness_call":"other","session_id":"other","call_id":"other","function_call_id":"other","__harness_run":"other","__harness_session":"other"}),
    };
    let policy = crate::policy::CompiledPolicy::from(record.options.functions.as_ref());
    let engine = fake.deps.engine().await;
    let dispatch = crate::turn_loop::invoke_unless_stopped(
        &fake.deps,
        &engine,
        &policy,
        &record,
        &call,
        &call.arguments,
    );
    let stop = async {
        let asked = unanswered(&fake).await;
        assert_eq!(asked["metadata"]["__harness_call"], "c");
        assert_eq!(asked["metadata"]["__harness_session"], "s");
        assert_eq!(asked["data"], json!({"command":"pwd","session_id":"s"}));
        assert_eq!(fake.deps.background.world().running.len(), 1);
        fake.deps.cancels.stop(&record.turn_id, 1, None);
    };
    let (result, ()) = tokio::join!(dispatch, stop);
    assert!(result.is_none());
    assert!(fake.deps.background.world().running.is_empty());
    assert!(running(&fake.deps, request()).await.output.is_none());
    assert!(fake.calls_to(SHELL_RUNNING).is_empty());
}

#[tokio::test]
async fn an_older_shell_and_a_dispatch_that_ended_both_wait() {
    let fake = fixture().await;
    let call = begin(&fake.deps).await.unwrap();
    assert!(running(&fake.deps, request()).await.output.is_none());
    drop(call);
    assert!(running(&fake.deps, request()).await.output.is_none());
    assert_eq!(fake.calls_to(SHELL_RUNNING).len(), 1);
}

async fn fixture() -> Fake {
    let fake = Fake::new().await;
    fake.data.lock().unwrap().forms_active = true;
    crate::private_form::at_start(&Arc::new(fake.deps.clone())).await;
    fake.deps
        .hooks
        .test_masking(crate::hooks::MaskingHooks::None);
    fake
}

fn invocation(name: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: RUNNING_ID.into(),
        invocation_id: "read".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

#[tokio::test]
async fn only_the_persons_direct_page_read_reaches_the_shell() {
    let fake = fixture().await;
    let _row = begin(&fake.deps).await.unwrap();
    for worker in [
        "mcp-server",
        "provider-claude-code",
        "workflow",
        "fp",
        "code-runner",
        "cron",
        "harness",
        "browser:one",
    ] {
        let mut ctx = invocation(worker);
        if worker == "browser:one" {
            ctx.metadata = Some(json!({"__harness_session":"s"}));
        }
        assert!(
            iii_sdk::scope(ctx, page(&fake.deps, request()))
                .await
                .output
                .is_none()
        );
    }
    let mut ctx = invocation("browser:one");
    ctx.observe_depth = 1;
    iii_sdk::scope(ctx, page(&fake.deps, request())).await;
    assert!(fake.calls_to(SHELL_RUNNING).is_empty());
    iii_sdk::scope(invocation("browser:one"), page(&fake.deps, request())).await;
    assert_eq!(fake.calls_to(SHELL_RUNNING).len(), 1);
}

#[tokio::test]
async fn private_values_and_secret_environment_keep_the_row_closed() {
    let fake = fixture().await;
    let deps = &fake.deps;
    assert!(
        start(
            deps,
            "s",
            "c",
            "shell::exec",
            None,
            &json!({"secret_env":{"KEY":"example"}}),
            None
        )
        .is_none()
    );
    let row = begin(deps).await.unwrap();
    crate::private_form::tests::stores_one(deps);
    assert!(running(deps, request()).await.output.is_none());
    drop(row);
    fake.data.lock().unwrap().private = Some(crate::private_form::tests::KEY);
    assert!(begin(deps).await.is_none());
    assert!(fake.calls_to(SHELL_RUNNING).is_empty());
}

mod masking;
