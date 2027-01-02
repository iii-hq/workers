mod support;
use mcp_client::{
    config::fingerprint,
    functions::{OAUTH_CALLBACK, handle_callback},
    managed::{Code, Expect, Invoke, Policy, Put},
    server::{Manager, ManagerOptions, State},
};
use serde_json::json;
use support::{
    FakeHost, WAIT,
    as_mock::{AsMock, frame},
    fast_timings,
    mcp_mock::echo_mock,
};

const OWNER: Option<&str> = Some("accounts");
const READER: Option<&str> = Some("reader");
const NAME: &str = "books-one";

async fn login(manager: &Manager, host: &FakeHost, issuer: &AsMock) {
    let start = manager.login_start(NAME).await.unwrap();
    let url = issuer.authorize_redirect(&start.authorize_url);
    let ctx = iii_sdk::InvocationCtx {
        function_id: OAUTH_CALLBACK.into(),
        invocation_id: "callback".into(),
        caller: None,
        activation: Some(iii_sdk::protocol::Activation {
            observer_id: "route".into(),
            activation_id: None,
        }),
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    iii_sdk::scope(ctx, handle_callback(manager, host, frame(&url))).await;
    assert!(manager.wait_for(NAME, State::Ready, WAIT).await);
}

#[tokio::test]
async fn a_read_follows_one_sign_in_across_restart_but_never_another_sign_in() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mock = echo_mock().await;
    mock.tools(json!([
        {"name":"echo","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}},
        {"name":"write","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":false}},
        {"name":"unknown","inputSchema":{"type":"object"}},
        {"name":"internal","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true},"_meta":{"ui":{"visibility":["app"]}}}
    ]))
    .await;
    let issuer = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_http_port(Some(4321));
    let boot = || {
        let policy = Policy::parse(&json!({"accounts":{"books-":mock.url()}}).to_string())
            .unwrap()
            .with_readers(r#"["reader"]"#)
            .unwrap();
        let manager = Manager::new_with_policy(
            policy,
            host.clone(),
            ManagerOptions {
                public_url: None,
                stdio_enabled: false,
                timings: fast_timings(),
                worker_cwd: std::env::current_dir().unwrap(),
            },
        );
        manager.set_callback_observer("route");
        manager
    };
    let m = boot();
    let entry = json!({"type":"http","url":mock.url(),"auth":{"type":"oauth"}});
    let fingerprint = fingerprint(&entry);
    m.managed_put(
        OWNER,
        Put {
            server: NAME.into(),
            entry,
            fingerprint: fingerprint.clone(),
        },
    )
    .await
    .unwrap();
    m.approve(NAME, Some(&fingerprint)).await.unwrap();
    assert!(m.wait_for(NAME, State::NeedsLogin, WAIT).await);
    assert!(
        m.managed_binding(READER, NAME)
            .await
            .unwrap()
            .generation
            .is_none()
    );
    assert_eq!(
        m.managed_binding(Some("other"), NAME).await.err(),
        Some(Code::NotOwner)
    );
    login(&m, &host, &issuer).await;
    let binding = m.managed_binding(OWNER, NAME).await.unwrap();
    assert!(binding.signed_in);
    let first = binding.generation.unwrap();
    assert_eq!(first.len(), 32);
    let request = |name: &str| Invoke {
        server: NAME.into(),
        tool: name.into(),
        arguments: Default::default(),
        expect: Expect {
            fingerprint: fingerprint.clone(),
            generation: first.clone(),
            identity: (),
        },
    };
    assert_eq!(
        m.managed_invoke(OWNER, request("echo")).await.err(),
        Some(Code::NotOwner)
    );
    for tool in ["unknown", "write", "absent", "internal"] {
        assert_eq!(
            m.managed_invoke(READER, request(tool)).await.err(),
            Some(Code::ToolRefused)
        );
    }
    let mut changed = request("echo");
    changed.expect.fingerprint = "0".repeat(64);
    assert_eq!(
        m.managed_invoke(READER, changed).await.err(),
        Some(Code::BindingMismatch)
    );
    assert!(mock.requests("tools/call").await.is_empty());
    // Once the peer has received the request, reconciliation is independent
    // of its response. Hold the reply past the call timeout for this check.
    mock.delay("tools/call", std::time::Duration::from_secs(10))
        .await;
    {
        let slow = m.managed_invoke(READER, request("echo"));
        tokio::pin!(slow);
        tokio::select! {
            _ = &mut slow => panic!("the delayed call finished before reconciliation"),
            () = async {
                support::eventually("tool request", || async { !mock.requests("tools/call").await.is_empty() }).await;
                m.reload().await.unwrap();
            } => {}
        }
    }
    mock.delay("tools/call", std::time::Duration::ZERO).await;
    // A read that asks for a person is refused, and opens no form.
    let asked = support::mcp_mock::input_required(support::mcp_mock::approval_form(), "s");
    mock.on_next_call("echo", asked).await;
    assert_eq!(
        m.managed_invoke(READER, request("echo")).await.err(),
        Some(Code::ToolRefused)
    );
    assert!(m.forms().forms.is_empty());
    let ok = m.managed_invoke(READER, request("echo")).await.unwrap();
    assert_eq!(ok.result["content"][0]["text"], "hi");
    mock.wait_for_get_stream().await;
    issuer.expire_access_token().await;
    let prior = issuer.token_requests().await.len();
    m.managed_invoke(READER, request("echo")).await.unwrap();
    assert!(issuer.token_requests().await.len() > prior);
    assert_eq!(
        m.managed_binding(OWNER, NAME)
            .await
            .unwrap()
            .generation
            .as_ref(),
        Some(&first)
    );
    m.shutdown().await;
    let m = boot();
    m.reload().await.unwrap();
    assert!(m.wait_for(NAME, State::Ready, WAIT).await);
    m.managed_invoke(READER, request("echo")).await.unwrap();
    let sent = mock.requests("tools/call").await.len();
    m.sign_out(NAME).await.unwrap();
    assert!(!m.managed_binding(OWNER, NAME).await.unwrap().signed_in);
    assert_eq!(
        m.managed_invoke(READER, request("echo")).await.err(),
        Some(Code::BindingMismatch)
    );
    login(&m, &host, &issuer).await;
    assert_ne!(
        m.managed_binding(READER, NAME)
            .await
            .unwrap()
            .generation
            .unwrap(),
        first
    );
    assert_eq!(
        m.managed_invoke(READER, request("echo")).await.err(),
        Some(Code::BindingMismatch)
    );
    assert_eq!(mock.requests("tools/call").await.len(), sent);
    m.shutdown().await;
}

#[tokio::test]
async fn a_managed_accounts_forms_are_its_managers_alone() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mock = echo_mock().await;
    mock.stateless().await;
    mock.needs_approval("echo").await;
    let issuer = AsMock::start(&mock).await;
    let host = FakeHost::new();
    host.set_http_port(Some(4321));
    let policy = Policy::parse(&json!({"accounts":{"books-":mock.url()}}).to_string()).unwrap();
    let m = Manager::new_with_policy(
        policy,
        host.clone(),
        ManagerOptions {
            public_url: None,
            stdio_enabled: false,
            timings: fast_timings(),
            worker_cwd: std::env::current_dir().unwrap(),
        },
    );
    m.set_callback_observer("route");
    // A function that answers for the console's servers is not sent these.
    let first = json!([{"function_id": "policy::mail"}]);
    host.set_manual(json!({ "answer_first": first }));
    host.set_function("policy::mail", Some(json!({"action": "decline"})));
    let entry = json!({"type":"http","url":mock.url(),"auth":{"type":"oauth"}});
    let fingerprint = fingerprint(&entry);
    let put = Put {
        server: NAME.into(),
        entry,
        fingerprint: fingerprint.clone(),
    };
    m.managed_put(OWNER, put).await.unwrap();
    m.approve(NAME, Some(&fingerprint)).await.unwrap();
    assert!(m.wait_for(NAME, State::NeedsLogin, WAIT).await);
    login(&m, &host, &issuer).await;
    let first = m.answer_first();
    m.approve_answer_first(&first.fingerprint).await.unwrap();
    let id = format!("mcp::{NAME}::echo");
    let waits = host.call(&id, json!({"text": "x"})).await.unwrap_err();
    assert!(
        waits.contains("with the worker that manages this account"),
        "{waits}"
    );
    assert!(host.asked().is_empty());

    let form = m.forms().forms[0].id.clone();
    let by = |worker: &str| iii_sdk::InvocationCtx {
        function_id: "mcp-client::forms::answer".into(),
        invocation_id: "answer".into(),
        caller: Some(iii_sdk::protocol::Caller {
            worker_id: Some("w".into()),
            worker_name: Some(worker.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    let decline = || serde_json::from_value(json!({"id": form, "action": "decline"})).unwrap();
    for stranger in ["ade", "reader"] {
        let seen = iii_sdk::scope(by(stranger), m.forms_for_caller()).await;
        assert!(seen.forms.is_empty(), "{stranger}");
        let refused = iii_sdk::scope(by(stranger), m.answer_form(decline())).await;
        assert!(refused.unwrap_err().contains("unavailable to this caller"));
    }
    assert_eq!(mock.requests("tools/call").await.len(), 1);
    let seen = iii_sdk::scope(by("accounts"), m.forms_for_caller()).await;
    assert_eq!(seen.forms.len(), 1);
    let answered = iii_sdk::scope(by("accounts"), m.answer_form(decline())).await;
    assert!(answered.unwrap().message.unwrap().contains("declined"));
    m.shutdown().await;
}
