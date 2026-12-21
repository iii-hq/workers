mod support;
use mcp_client::{
    config::fingerprint,
    functions::{ServerRequest, SessionRequest},
    server::State,
};
use serde_json::json;
use support::{
    FakeHost, WAIT,
    as_mock::{AsMock, open, sign_in},
    fast_timings, manager,
    mcp_mock::echo_mock,
    server,
};

#[tokio::test]
async fn selected_session_checks_the_live_configuration_and_approval() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mock = echo_mock().await;
    let issuer = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let config = open(&mock);
    let fp = fingerprint(&config["mcpServers"]["srv"]);
    host.set_manual(config.clone());
    let m = manager(&host, fast_timings());
    m.reload().await.unwrap();
    let request = json!({"_caller_worker_id":"test","manual_server":"srv","manual_fingerprint":fp});
    assert!(serde_json::from_value::<ServerRequest>(request.clone()).is_err());
    let selected: SessionRequest = serde_json::from_value(request).unwrap();
    assert!(selected.select(&m).await.is_err());
    m.approve("srv", Some(&fp)).await.unwrap();
    assert!(m.wait_for("srv", State::NeedsLogin, WAIT).await);
    assert_eq!(server(&m, "srv").await["manual"], true);
    assert_eq!(server(&m, "srv").await["auth"], "oauth");
    assert_eq!(selected.select(&m).await.unwrap().0, "srv");
    for value in [
        json!({"manual_server":"srv"}),
        json!({"manual_server":"srv","manual_fingerprint":"wrong"}),
        json!({"server":"srv","manual_server":"srv","manual_fingerprint":fp}),
    ] {
        let invalid: SessionRequest = serde_json::from_value(value).unwrap();
        assert!(invalid.select(&m).await.is_err());
    }
    sign_in(&m, &issuer).await;
    assert_eq!(server(&m, "srv").await["auth"], "oauth");
    m.shutdown().await;
    let m = manager(&host, fast_timings());
    m.reload().await.unwrap();
    assert!(m.wait_for("srv", State::Ready, WAIT).await);
    assert_eq!(server(&m, "srv").await["auth"], "oauth");
    m.sign_out("srv").await.unwrap();
    assert_eq!(server(&m, "srv").await["auth"], "oauth");
    let mut disabled = config;
    disabled["mcpServers"]["srv"]["disabled"] = json!(true);
    host.set_manual(disabled);
    assert!(selected.select(&m).await.is_err());
    m.reload().await.unwrap();
    assert!(selected.select(&m).await.is_err());
    m.shutdown().await;
}
