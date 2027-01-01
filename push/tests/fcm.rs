//! `FcmClient` against fake FCM and OAuth servers (wiremock on loopback).

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use push::clock::ManualClock;
use push::error::{CREDENTIALS_INVALID, NOT_CONFIGURED, SETUP_INVALID};
use push::fcm::{FcmClient, FcmSettings, REFRESH_MARGIN_S, SCOPE};
use push::http::{TrustAnchors, google_client};
use push::secrets::{ResolveFuture, Resolver, SecretCache, SecretValue, StaticResolver};
use push::types::{FcmSendRequest, Outcome};
use serde_json::{Value, json};
use support::{CLIENT_EMAIL, FCM_ACCOUNT_REF, Jwt, PRIVATE_KEY_ID, service_account};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const T0: u64 = 1_765_630_000;
const SEND_PATH: &str = "/v1/projects/iii-push/messages:send";

struct Rig {
    server: MockServer,
    clock: Arc<ManualClock>,
    client: FcmClient,
}

async fn rig_with(project_id: Option<&str>, account: &str) -> Rig {
    let server = MockServer::start().await;
    let clock = ManualClock::at_s(T0);
    let client = FcmClient::new(
        FcmSettings {
            project_id: project_id.map(str::to_owned),
            service_account_ref: FCM_ACCOUNT_REF.into(),
            base_url: server.uri(),
            oauth_url: format!("{}/token", server.uri()),
        },
        google_client(Duration::from_secs(5), &TrustAnchors::default()).unwrap(),
        Arc::new(SecretCache::new(StaticResolver::new([(
            FCM_ACCOUNT_REF,
            account.to_owned(),
        )]))),
        clock.clone(),
    );
    Rig {
        server,
        clock,
        client,
    }
}

async fn fcm_rig() -> Rig {
    rig_with(Some("iii-push"), &service_account().json).await
}

fn fcm_request() -> FcmSendRequest {
    FcmSendRequest {
        message: json!({
            "data": {"v": "1", "k": "alert", "kid": "k1_testvector01", "n": "ZGVmZ2hpamtsbW5v", "c": "AA==",
                     "cid": "b7f96b57f1f9d2d39a9de559cbb46444"},
            "android": {"priority": "HIGH", "ttl": "3600s", "collapse_key": "b7f96b57f1f9d2d39a9de559cbb46444"}
        })
        .as_object()
        .unwrap()
        .clone(),
        token: "fcm-registration-token:APA91bExample".into(),
        validate_only: false,
        caller_worker_id: None,
    }
}

/// Hands out `tok-1`, `tok-2`, … for an hour each.
struct Tokens(Arc<AtomicUsize>);

impl Respond for Tokens {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        ResponseTemplate::new(200).set_body_json(json!({
            "access_token": format!("tok-{n}"), "expires_in": 3600, "token_type": "Bearer"
        }))
    }
}

async fn mount_tokens(server: &MockServer) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(Tokens(count.clone()))
        .mount(server)
        .await;
    count
}

fn fcm_error(status: u16, google: &str, code: Option<&str>, token_field: bool) -> ResponseTemplate {
    let mut details = vec![];
    if let Some(code) = code {
        details.push(json!({"@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": code}));
    }
    if token_field {
        details.push(json!({"@type": "type.googleapis.com/google.rpc.BadRequest",
            "fieldViolations": [{"field": "message.token", "description": "Invalid registration token"}]}));
    }
    ResponseTemplate::new(status).set_body_json(json!({
        "error": {"code": status, "message": "test", "status": google, "details": details}
    }))
}

fn form(request: &Request) -> Vec<(String, String)> {
    url::form_urlencoded::parse(&request.body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

async fn requests_to(server: &MockServer, wanted: &str) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == wanted)
        .collect()
}

#[tokio::test]
async fn sends_with_an_oauth_token_from_a_signed_assertion_and_caches_it() {
    let rig = fcm_rig().await;
    let tokens = mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"name": "projects/iii-push/messages/0:1"})),
        )
        .mount(&rig.server)
        .await;

    let first = rig.client.send(&fcm_request()).await.unwrap();
    let second = rig.client.send(&fcm_request()).await.unwrap();

    assert_eq!((first.outcome, first.status), (Outcome::Sent, 200));
    assert_eq!(
        first.name.as_deref(),
        Some("projects/iii-push/messages/0:1")
    );
    assert_eq!(second.outcome, Outcome::Sent);
    assert_eq!(tokens.load(Ordering::SeqCst), 1, "one token for both sends");
    assert_eq!(rig.client.token_age_s().await, Some(0));

    let grant = requests_to(&rig.server, "/token").await;
    let fields = form(&grant[0]);
    assert_eq!(
        fields[0],
        (
            "grant_type".into(),
            "urn:ietf:params:oauth:grant-type:jwt-bearer".into()
        )
    );
    assert_eq!(fields[1].0, "assertion");
    let assertion = Jwt::parse(&fields[1].1);
    assert_eq!(assertion.header["alg"], "RS256");
    assert_eq!(assertion.header["kid"], PRIVATE_KEY_ID);
    assert_eq!(
        assertion.claims,
        json!({"iss": CLIENT_EMAIL, "scope": SCOPE, "aud": format!("{}/token", rig.server.uri()),
               "iat": T0, "exp": T0 + 3600})
    );
    assert!(
        assertion.rs256_verifies(&service_account().public),
        "signed with the account's key"
    );

    let sends = requests_to(&rig.server, SEND_PATH).await;
    assert_eq!(sends.len(), 2);
    assert_eq!(
        sends[0].headers.get("authorization").unwrap(),
        "Bearer tok-1"
    );
    let body: Value = serde_json::from_slice(&sends[0].body).unwrap();
    let mut message = fcm_request().message;
    message.insert(
        "token".into(),
        json!("fcm-registration-token:APA91bExample"),
    );
    assert_eq!(
        body,
        json!({ "message": message }),
        "no validate_only unless asked"
    );
}

#[tokio::test]
async fn the_token_is_replaced_five_minutes_before_it_expires() {
    let rig = fcm_rig().await;
    let tokens = mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "n"})))
        .mount(&rig.server)
        .await;

    rig.client.send(&fcm_request()).await.unwrap();
    rig.clock.advance_s(3600 - REFRESH_MARGIN_S - 1);
    rig.client.send(&fcm_request()).await.unwrap();
    assert_eq!(tokens.load(Ordering::SeqCst), 1);
    rig.clock.advance_s(1);
    rig.client.send(&fcm_request()).await.unwrap();
    assert_eq!(tokens.load(Ordering::SeqCst), 2);

    let auth: Vec<String> = requests_to(&rig.server, SEND_PATH)
        .await
        .iter()
        .map(|r| {
            r.headers
                .get("authorization")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(auth, vec!["Bearer tok-1", "Bearer tok-1", "Bearer tok-2"]);
}

/// 401 for `tok-1`, 200 for anything else.
struct RejectFirstToken;

impl Respond for RejectFirstToken {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        if request.headers.get("authorization").unwrap() == "Bearer tok-1" {
            fcm_error(401, "UNAUTHENTICATED", None, false)
        } else {
            ResponseTemplate::new(200).set_body_json(json!({"name": "after-refresh"}))
        }
    }
}

#[tokio::test]
async fn a_401_gets_a_new_token_and_one_retry() {
    let rig = fcm_rig().await;
    let tokens = mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(RejectFirstToken)
        .mount(&rig.server)
        .await;

    let result = rig.client.send(&fcm_request()).await.unwrap();

    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(result.name.as_deref(), Some("after-refresh"));
    assert_eq!(tokens.load(Ordering::SeqCst), 2);
    assert_eq!(requests_to(&rig.server, SEND_PATH).await.len(), 2);
}

#[tokio::test]
async fn a_second_401_is_retry_and_a_third_party_auth_error_is_a_setup_error_at_once() {
    let rig = fcm_rig().await;
    mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(fcm_error(401, "UNAUTHENTICATED", None, false))
        .mount(&rig.server)
        .await;
    let result = rig.client.send(&fcm_request()).await.unwrap();
    assert_eq!((result.outcome, result.status), (Outcome::Retry, 401));
    assert_eq!(
        requests_to(&rig.server, SEND_PATH).await.len(),
        2,
        "exactly one retry"
    );

    let rig = fcm_rig().await;
    let tokens = mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(fcm_error(
            401,
            "UNAUTHENTICATED",
            Some("THIRD_PARTY_AUTH_ERROR"),
            false,
        ))
        .mount(&rig.server)
        .await;
    let error = rig.client.send(&fcm_request()).await.unwrap_err();
    assert_eq!(error.code, SETUP_INVALID);
    assert!(
        error.message.contains("THIRD_PARTY_AUTH_ERROR"),
        "{}",
        error.message
    );
    assert_eq!(tokens.load(Ordering::SeqCst), 1, "no new token for it");
    assert_eq!(requests_to(&rig.server, SEND_PATH).await.len(), 1);
}

#[tokio::test]
async fn fcm_errors_map_to_outcomes_with_retry_after() {
    let cases: Vec<(ResponseTemplate, Outcome, Option<&str>, Option<u64>)> = vec![
        (
            fcm_error(404, "NOT_FOUND", Some("UNREGISTERED"), false),
            Outcome::Unregistered,
            Some("UNREGISTERED"),
            None,
        ),
        (
            fcm_error(400, "INVALID_ARGUMENT", Some("INVALID_ARGUMENT"), true),
            Outcome::Unregistered,
            Some("INVALID_ARGUMENT"),
            None,
        ),
        (
            fcm_error(400, "INVALID_ARGUMENT", Some("INVALID_ARGUMENT"), false),
            Outcome::Rejected,
            Some("INVALID_ARGUMENT"),
            None,
        ),
        (
            fcm_error(429, "RESOURCE_EXHAUSTED", Some("QUOTA_EXCEEDED"), false)
                .insert_header("retry-after", "60"),
            Outcome::Retry,
            Some("QUOTA_EXCEEDED"),
            Some(60),
        ),
        (
            fcm_error(503, "UNAVAILABLE", Some("UNAVAILABLE"), false)
                .insert_header("retry-after", "10"),
            Outcome::Retry,
            Some("UNAVAILABLE"),
            Some(10),
        ),
        (
            fcm_error(500, "INTERNAL", Some("INTERNAL"), false),
            Outcome::Retry,
            Some("INTERNAL"),
            None,
        ),
    ];
    let rig = fcm_rig().await;
    for (reply, outcome, reason, retry_after_s) in cases {
        rig.server.reset().await;
        mount_tokens(&rig.server).await;
        Mock::given(method("POST"))
            .and(path(SEND_PATH))
            .respond_with(reply)
            .mount(&rig.server)
            .await;
        let result = rig.client.send(&fcm_request()).await.unwrap();
        assert_eq!(result.outcome, outcome, "{reason:?}");
        assert_eq!(result.reason.as_deref(), reason);
        assert_eq!(result.retry_after_s, retry_after_s, "{reason:?}");
    }
}

#[tokio::test]
async fn validate_only_reaches_fcm() {
    let rig = fcm_rig().await;
    mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"name": "projects/iii-push/messages/fake"})),
        )
        .mount(&rig.server)
        .await;
    let mut request = fcm_request();
    request.validate_only = true;

    rig.client.send(&request).await.unwrap();

    let body: Value =
        serde_json::from_slice(&requests_to(&rig.server, SEND_PATH).await[0].body).unwrap();
    assert_eq!(body["validate_only"], true);
}

#[tokio::test]
async fn the_project_defaults_to_the_service_accounts() {
    let rig = rig_with(None, &service_account().json).await;
    mount_tokens(&rig.server).await;
    Mock::given(method("POST"))
        .and(path("/v1/projects/iii-push-test/messages:send"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "n"})))
        .mount(&rig.server)
        .await;
    assert_eq!(
        rig.client.send(&fcm_request()).await.unwrap().outcome,
        Outcome::Sent
    );

    let mut account: Value = serde_json::from_str(&service_account().json).unwrap();
    account.as_object_mut().unwrap().remove("project_id");
    let rig = rig_with(None, &account.to_string()).await;
    let error = rig.client.send(&fcm_request()).await.unwrap_err();
    assert_eq!(error.code, NOT_CONFIGURED);
}

#[tokio::test]
async fn a_refused_service_account_is_an_error_naming_it() {
    let rig = fcm_rig().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant", "error_description": "Invalid JWT Signature."
        })))
        .mount(&rig.server)
        .await;

    let error = rig.client.send(&fcm_request()).await.unwrap_err();

    assert_eq!(error.code, CREDENTIALS_INVALID);
    assert!(error.message.contains("invalid_grant"), "{}", error.message);
    assert!(error.message.contains(CLIENT_EMAIL));
    assert!(!error.message.contains("PRIVATE KEY"));
    assert!(requests_to(&rig.server, SEND_PATH).await.is_empty());
}

#[tokio::test]
async fn an_unavailable_token_endpoint_is_retry() {
    let rig = fcm_rig().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(503).insert_header("retry-after", "7"))
        .mount(&rig.server)
        .await;

    let result = rig.client.send(&fcm_request()).await.unwrap();

    assert_eq!((result.outcome, result.status), (Outcome::Retry, 0));
    assert_eq!(result.reason.as_deref(), Some("OAuthUnavailable"));
    assert_eq!(result.retry_after_s, Some(7));
}

#[tokio::test]
async fn a_broken_service_account_is_an_error_without_its_key() {
    let mut account: Value = serde_json::from_str(&service_account().json).unwrap();
    account["private_key"] =
        json!("-----BEGIN PRIVATE KEY-----\nU0VDUkVU\n-----END PRIVATE KEY-----\n");
    let rig = rig_with(Some("iii-push"), &account.to_string()).await;

    let error = rig.client.send(&fcm_request()).await.unwrap_err();

    assert_eq!(error.code, CREDENTIALS_INVALID);
    assert!(error.message.contains(FCM_ACCOUNT_REF));
    assert!(!error.message.contains("U0VDUkVU"));
    assert!(rig.server.received_requests().await.unwrap().is_empty());
    let _ = &service_account().private_pem;
}

#[tokio::test]
async fn fcm_refusing_the_account_is_an_error_and_kills_no_token() {
    let rig = fcm_rig().await;
    for (reply, reason) in [
        (
            fcm_error(403, "PERMISSION_DENIED", Some("SENDER_ID_MISMATCH"), false),
            "SENDER_ID_MISMATCH",
        ),
        (
            fcm_error(403, "PERMISSION_DENIED", None, false),
            "PERMISSION_DENIED",
        ),
        (fcm_error(404, "NOT_FOUND", None, false), "NOT_FOUND"),
    ] {
        rig.server.reset().await;
        mount_tokens(&rig.server).await;
        Mock::given(method("POST"))
            .and(path(SEND_PATH))
            .respond_with(reply)
            .mount(&rig.server)
            .await;
        let error = rig.client.send(&fcm_request()).await.unwrap_err();
        assert_eq!(error.code, SETUP_INVALID, "{reason}");
        assert!(error.message.contains(reason), "{}", error.message);
        assert!(!error.message.contains("APA91b"), "no device token in it");
    }
}

/// A reference whose value the test can change.
struct Swappable(Arc<std::sync::Mutex<String>>);

impl Resolver for Swappable {
    fn resolve<'a>(&'a self, _: &'a str) -> ResolveFuture<'a> {
        let value = self.0.lock().unwrap().clone();
        Box::pin(async move { Ok(SecretValue::new(value)) })
    }
}

#[tokio::test]
async fn a_malformed_rotated_account_keeps_the_working_one_and_says_so() {
    let server = MockServer::start().await;
    let tokens = mount_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path(SEND_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "n"})))
        .mount(&server)
        .await;
    let value = Arc::new(std::sync::Mutex::new(service_account().json.clone()));
    let client = FcmClient::new(
        FcmSettings {
            project_id: Some("iii-push".into()),
            service_account_ref: FCM_ACCOUNT_REF.into(),
            base_url: server.uri(),
            oauth_url: format!("{}/token", server.uri()),
        },
        google_client(Duration::from_secs(5), &TrustAnchors::default()).unwrap(),
        Arc::new(SecretCache::with_ttl(
            Swappable(value.clone()),
            Duration::ZERO,
        )),
        ManualClock::at_s(T0),
    );
    client.send(&fcm_request()).await.unwrap();
    *value.lock().unwrap() =
        r#"{"type":"service_account","private_key":"U0VDUkVU","client_email":"x@y"}"#.into();

    let result = client.send(&fcm_request()).await.unwrap();

    assert_eq!(
        result.outcome,
        Outcome::Sent,
        "the previous account still serves"
    );
    assert_eq!(tokens.load(Ordering::SeqCst), 1, "and its access token");
    let error = client.key_error().await.expect("the bad value is reported");
    assert!(error.contains(FCM_ACCOUNT_REF), "{error}");
    assert!(!error.contains("U0VDUkVU"), "never the value: {error}");
    *value.lock().unwrap() = service_account().json.clone();
    client.send(&fcm_request()).await.unwrap();
    assert_eq!(client.key_error().await, None, "the good value clears it");
}
