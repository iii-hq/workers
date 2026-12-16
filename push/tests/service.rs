//! `Push`, the worker's state, against the fake APNs and fake FCM servers:
//! reloads that keep tokens, which outcomes announce a dead token, and the
//! mock record across mode switches.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use push::clock::ManualClock;
use push::config::PushConfig;
use push::error::SETUP_INVALID;
use push::events::{RecordingSink, token_sha256};
use push::http::TrustAnchors;
use push::secrets::{SecretCache, StaticResolver};
use push::service::Push;
use push::types::{
    ApnsEnvironment, ApnsPriority, ApnsPushType, ApnsSendRequest, FcmSendRequest, MockSentRequest,
    Mode, Outcome, Provider,
};
use serde_json::{Value, json};
use support::{
    APNS_KEY_REF, FCM_ACCOUNT_REF, FakeApns, KEY_ID, Reply, TEAM_ID, apns_key, service_account,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const T0: u64 = 1_765_630_000;
const SEND_PATH: &str = "/v1/projects/iii-push/messages:send";

struct Rig {
    sandbox: FakeApns,
    _production: FakeApns,
    google: MockServer,
    tokens: Arc<AtomicUsize>,
    events: Arc<RecordingSink>,
    push: Push,
}

/// Hands out `tok-1`, `tok-2`, … for an hour each.
struct Tokens(Arc<AtomicUsize>);

impl Respond for Tokens {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        ResponseTemplate::new(200)
            .set_body_json(json!({"access_token": format!("tok-{n}"), "expires_in": 3600}))
    }
}

fn config(rig: (&FakeApns, &FakeApns, &MockServer), timeout_ms: u64, key_id: &str) -> Value {
    let (production, sandbox, google) = rig;
    json!({
        "mode": "live",
        "request_timeout_ms": timeout_ms,
        "apns": {"team_id": TEAM_ID, "key_id": key_id, "key": APNS_KEY_REF,
                 "base_url_production": production.url, "base_url_sandbox": sandbox.url},
        "fcm": {"project_id": "iii-push", "service_account": FCM_ACCOUNT_REF,
                "base_url": google.uri(), "oauth_url": format!("{}/token", google.uri())}
    })
}

impl Rig {
    async fn start() -> Self {
        let production = FakeApns::start().await;
        let sandbox = FakeApns::start().await;
        let google = MockServer::start().await;
        let tokens = Arc::new(AtomicUsize::new(0));
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(Tokens(tokens.clone()))
            .mount(&google)
            .await;
        let events = Arc::new(RecordingSink::default());
        let secrets = SecretCache::new(StaticResolver::new([
            (APNS_KEY_REF, apns_key().pem.clone()),
            (FCM_ACCOUNT_REF, service_account().json.clone()),
        ]));
        let push = Push::new(
            PushConfig::from_json(&config((&production, &sandbox, &google), 5_000, KEY_ID))
                .unwrap(),
            Arc::new(secrets),
            events.clone(),
            ManualClock::at_s(T0),
            TrustAnchors(vec![production.ca.clone(), sandbox.ca.clone()]),
        )
        .unwrap();
        Self {
            sandbox,
            _production: production,
            google,
            tokens,
            events,
            push,
        }
    }

    fn config(&self, timeout_ms: u64, key_id: &str) -> PushConfig {
        PushConfig::from_json(&config(
            (&self._production, &self.sandbox, &self.google),
            timeout_ms,
            key_id,
        ))
        .unwrap()
    }

    async fn reply_fcm(&self, response: ResponseTemplate) {
        self.google.reset().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(Tokens(self.tokens.clone()))
            .mount(&self.google)
            .await;
        Mock::given(method("POST"))
            .and(path(SEND_PATH))
            .respond_with(response)
            .mount(&self.google)
            .await;
    }
}

fn apns(token: &str) -> ApnsSendRequest {
    ApnsSendRequest {
        token: token.into(),
        topic: "dev.iii".into(),
        environment: ApnsEnvironment::Sandbox,
        push_type: ApnsPushType::Alert,
        priority: ApnsPriority::High,
        collapse_id: None,
        expiration_s: None,
        payload: json!({"aps": {"alert": "x"}}).as_object().unwrap().clone(),
        caller_worker_id: None,
    }
}

fn fcm(token: &str) -> FcmSendRequest {
    FcmSendRequest {
        message: json!({"data": {"k": "v"}}).as_object().unwrap().clone(),
        token: token.into(),
        validate_only: false,
        caller_worker_id: None,
    }
}

fn fcm_error(status: u16, google: &str, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {"code": status, "message": "x",
        "status": google, "details": [{"@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                                       "errorCode": code}]}}))
}

#[tokio::test]
async fn a_new_timeout_keeps_both_tokens_and_a_new_key_id_does_not() {
    let rig = Rig::start().await;
    rig.reply_fcm(ResponseTemplate::new(200).set_body_json(json!({"name": "n"})))
        .await;
    let token = "ab".repeat(32);
    rig.push.apns_send(&apns(&token)).await.unwrap();
    rig.push.fcm_send(&fcm("fcm-token")).await.unwrap();

    rig.push.apply(rig.config(7_000, KEY_ID)).unwrap();
    rig.push.apns_send(&apns(&token)).await.unwrap();
    rig.push.fcm_send(&fcm("fcm-token")).await.unwrap();

    let seen = rig.sandbox.seen();
    assert_eq!(
        seen[0].header("authorization"),
        seen[1].header("authorization"),
        "the provider token survives a new timeout"
    );
    assert_eq!(
        rig.tokens.load(Ordering::SeqCst),
        1,
        "so does the access token"
    );
    assert_eq!(rig.sandbox.connections(), 2, "through a new HTTP client");
    let status = rig.push.status().await;
    assert_eq!(status.apns.jwt_age_s, Some(0));
    assert_eq!(status.fcm.token_age_s, Some(0));

    rig.push.apply(rig.config(7_000, "KEY7654321")).unwrap();
    rig.push.apns_send(&apns(&token)).await.unwrap();
    let jwt = rig.sandbox.seen()[2].jwt();
    assert_eq!(jwt.header["kid"], "KEY7654321", "a new key id signs anew");
}

#[tokio::test]
async fn only_a_token_the_provider_calls_gone_is_announced() {
    let rig = Rig::start().await;
    let gone = "0a".repeat(32);
    let other = "0b".repeat(32);

    rig.sandbox.respond(|_| Reply::error(410, "Unregistered"));
    let result = rig.push.apns_send(&apns(&gone)).await.unwrap();
    assert_eq!(result.outcome, Outcome::Unregistered);

    for reason in ["BadDeviceToken", "DeviceTokenNotForTopic"] {
        rig.sandbox.respond(move |_| Reply::error(400, reason));
        let result = rig.push.apns_send(&apns(&other)).await.unwrap();
        assert_eq!(result.outcome, Outcome::Rejected, "{reason}");
        assert_eq!(result.reason.as_deref(), Some(reason));
    }
    let refused = rig.push.apns_send(&apns("not-hex")).await.unwrap();
    assert_eq!(
        (refused.outcome, refused.status),
        (Outcome::Rejected, 0),
        "a malformed token is the caller's mistake"
    );

    rig.reply_fcm(fcm_error(404, "NOT_FOUND", "UNREGISTERED"))
        .await;
    let result = rig.push.fcm_send(&fcm("fcm-gone")).await.unwrap();
    assert_eq!(result.outcome, Outcome::Unregistered);

    rig.reply_fcm(fcm_error(403, "PERMISSION_DENIED", "SENDER_ID_MISMATCH"))
        .await;
    let error = rig.push.fcm_send(&fcm("fcm-other")).await.unwrap_err();
    assert_eq!(error.code, SETUP_INVALID);
    assert!(
        error.message.contains("SENDER_ID_MISMATCH"),
        "{}",
        error.message
    );
    rig.reply_fcm(fcm_error(401, "UNAUTHENTICATED", "THIRD_PARTY_AUTH_ERROR"))
        .await;
    let error = rig.push.fcm_send(&fcm("fcm-other")).await.unwrap_err();
    assert_eq!(error.code, SETUP_INVALID);

    rig.sandbox
        .respond(|_| Reply::error(403, "InvalidProviderToken"));
    let error = rig.push.apns_send(&apns(&other)).await.unwrap_err();
    assert_eq!(error.code, SETUP_INVALID);

    let events = rig.events.events();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (events[0].provider, events[0].token_sha256.as_str()),
        (Provider::Apns, token_sha256(&gone).as_str())
    );
    assert_eq!(events[0].reason, "Unregistered");
    assert_eq!(
        (events[1].provider, events[1].token_sha256.as_str()),
        (Provider::Fcm, token_sha256("fcm-gone").as_str())
    );
}

#[tokio::test]
async fn a_mode_switch_empties_the_mock_record_and_script() {
    let rig = Rig::start().await;
    let mut mock = rig.config(5_000, KEY_ID);
    mock.mode = Mode::Mock;
    rig.push.apply(mock.clone()).unwrap();
    rig.push.apns_send(&apns(&"cd".repeat(32))).await.unwrap();
    rig.push.mock().script(
        &serde_json::from_value(json!({
            "provider": "apns", "outcomes": [{"outcome": "retry"}]
        }))
        .unwrap(),
    );
    assert_eq!(
        rig.push.mock().sent(&MockSentRequest::default()).sent.len(),
        1
    );
    assert!(rig.sandbox.seen().is_empty(), "mock sends nothing");

    rig.push.apply(rig.config(5_000, KEY_ID)).unwrap();
    rig.push.apply(mock).unwrap();
    assert!(
        rig.push
            .mock()
            .sent(&MockSentRequest::default())
            .sent
            .is_empty()
    );
    let result = rig.push.apns_send(&apns(&"cd".repeat(32))).await.unwrap();
    assert_eq!(result.outcome, Outcome::Sent, "the script went too");
}
