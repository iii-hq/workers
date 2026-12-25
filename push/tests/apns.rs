//! `ApnsClient` against fake APNs servers: HTTP/2 over TLS with a test
//! certificate, one per environment.

mod support;

use std::sync::Arc;
use std::time::Duration;

use hyper::Version;
use push::apns::{ApnsClient, ApnsSettings, JWT_REFRESH_S};
use push::clock::{Clock, ManualClock};
use push::error::{CREDENTIALS_INVALID, CREDENTIALS_UNAVAILABLE, SETUP_INVALID};
use push::http::{TrustAnchors, apns_client};
use push::secrets::{ResolveFuture, Resolver, SecretCache, SecretValue, StaticResolver};
use push::types::{ApnsEnvironment, ApnsPriority, ApnsPushType, ApnsSendRequest, Outcome};
use serde_json::{Value, json};
use support::{APNS_KEY_REF, FakeApns, KEY_ID, Reply, TEAM_ID, apns_key, new_apns_key};

const T0: u64 = 1_765_630_000;

struct Rig {
    production: FakeApns,
    sandbox: FakeApns,
    clock: Arc<ManualClock>,
    client: ApnsClient,
}

async fn rig_with_key(pem: &str) -> Rig {
    let production = FakeApns::start().await;
    let sandbox = FakeApns::start().await;
    let clock = ManualClock::at_s(T0);
    let anchors = TrustAnchors(vec![production.ca.clone(), sandbox.ca.clone()]);
    let secrets = Arc::new(SecretCache::new(StaticResolver::new([(
        APNS_KEY_REF,
        pem.to_owned(),
    )])));
    let client = ApnsClient::new(
        ApnsSettings {
            team_id: TEAM_ID.into(),
            key_id: KEY_ID.into(),
            key_ref: APNS_KEY_REF.into(),
            production: production.url.clone(),
            sandbox: sandbox.url.clone(),
        },
        apns_client(Duration::from_secs(5), &anchors).unwrap(),
        secrets,
        clock.clone(),
    );
    Rig {
        production,
        sandbox,
        clock,
        client,
    }
}

async fn rig() -> Rig {
    rig_with_key(&apns_key().pem).await
}

fn token() -> String {
    "0f".repeat(32)
}

fn apns_request(environment: ApnsEnvironment) -> ApnsSendRequest {
    ApnsSendRequest {
        token: token(),
        topic: "dev.iii".into(),
        environment,
        push_type: ApnsPushType::Alert,
        priority: ApnsPriority::High,
        collapse_id: Some("b7f96b57f1f9d2d39a9de559cbb46444".into()),
        expiration_s: Some(T0 + 3_600),
        payload: json!({
            "aps": {"alert": {"title": "iii", "body": "Something needs you"}, "mutable-content": 1,
                    "sound": "default", "thread-id": "b7f96b57f1f9d2d39a9de559cbb46444",
                    "interruption-level": "time-sensitive"},
            "e": {"v": 1, "kid": "k1_testvector01", "n": "ZGVmZ2hpamtsbW5v", "c": "AA=="}
        })
        .as_object()
        .unwrap()
        .clone(),
        caller_worker_id: None,
    }
}

#[tokio::test]
async fn sends_over_http2_with_apples_headers_and_a_signed_provider_token() {
    let rig = rig().await;
    rig.sandbox
        .respond(|_| Reply::ok("4B5E7D6A-0000-0000-0000-000000000001"));
    let request = apns_request(ApnsEnvironment::Sandbox);

    let result = rig.client.send(&request).await.unwrap();

    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(result.status, 200);
    assert_eq!(
        result.apns_id.as_deref(),
        Some("4B5E7D6A-0000-0000-0000-000000000001")
    );
    assert!(
        rig.production.seen().is_empty(),
        "sandbox tokens go to the sandbox host"
    );
    let seen = rig.sandbox.seen();
    assert_eq!(seen.len(), 1);
    let sent = &seen[0];
    assert_eq!(sent.version, Version::HTTP_2);
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.path, format!("/3/device/{}", token()));
    assert_eq!(sent.header("apns-topic"), Some("dev.iii"));
    assert_eq!(sent.header("apns-push-type"), Some("alert"));
    assert_eq!(sent.header("apns-priority"), Some("10"));
    assert_eq!(
        sent.header("apns-collapse-id"),
        Some("b7f96b57f1f9d2d39a9de559cbb46444")
    );
    let expiration = (T0 + 3_600).to_string();
    assert_eq!(sent.header("apns-expiration"), Some(expiration.as_str()));
    assert_eq!(sent.header("content-type"), Some("application/json"));
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body, Value::Object(request.payload.clone()));

    let jwt = sent.jwt();
    assert_eq!(jwt.header, json!({"alg": "ES256", "kid": KEY_ID}));
    assert_eq!(jwt.claims, json!({"iss": TEAM_ID, "iat": T0}));
    assert!(
        jwt.es256_verifies(&apns_key().public),
        "signed with the .p8 key"
    );

    let result = rig
        .client
        .send(&apns_request(ApnsEnvironment::Production))
        .await
        .unwrap();
    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(
        rig.production.seen().len(),
        1,
        "production tokens go to the production host"
    );
}

#[tokio::test]
async fn optional_headers_are_left_out() {
    let rig = rig().await;
    let mut request = apns_request(ApnsEnvironment::Sandbox);
    request.collapse_id = None;
    request.expiration_s = None;
    request.push_type = ApnsPushType::Background;
    request.priority = ApnsPriority::Normal;
    request.payload = json!({"aps": {"content-available": 1}})
        .as_object()
        .unwrap()
        .clone();

    rig.client.send(&request).await.unwrap();

    let sent = &rig.sandbox.seen()[0];
    assert_eq!(sent.header("apns-collapse-id"), None);
    assert_eq!(sent.header("apns-expiration"), None);
    assert_eq!(sent.header("apns-push-type"), Some("background"));
    assert_eq!(sent.header("apns-priority"), Some("5"));
}

#[tokio::test]
async fn one_provider_token_and_one_connection_serve_until_50_minutes() {
    let rig = rig().await;
    let request = apns_request(ApnsEnvironment::Sandbox);

    rig.client.send(&request).await.unwrap();
    rig.clock.advance_s(JWT_REFRESH_S - 1);
    rig.client.send(&request).await.unwrap();
    assert_eq!(rig.client.jwt_age_s().await, Some(JWT_REFRESH_S - 1));
    rig.clock.advance_s(1);
    rig.client.send(&request).await.unwrap();

    let seen = rig.sandbox.seen();
    let iats: Vec<u64> = seen
        .iter()
        .map(|s| s.jwt().claims["iat"].as_u64().unwrap())
        .collect();
    assert_eq!(iats, vec![T0, T0, T0 + JWT_REFRESH_S]);
    assert_eq!(
        seen[0].header("authorization"),
        seen[1].header("authorization")
    );
    assert_eq!(rig.client.jwt_age_s().await, Some(0));
    assert_eq!(
        rig.sandbox.connections(),
        1,
        "one multiplexed HTTP/2 connection"
    );
}

#[tokio::test]
async fn expired_provider_token_gets_a_new_token_and_one_retry() {
    let rig = rig().await;
    let request = apns_request(ApnsEnvironment::Sandbox);
    rig.client.send(&request).await.unwrap(); // token issued at T0
    rig.clock.advance_s(10); // still within 50 minutes: the T0 token is reused
    // APNs considers every token issued before T0 + 5 expired.
    rig.sandbox.respond(|seen| {
        if seen.jwt().claims["iat"].as_u64().unwrap() < T0 + 5 {
            Reply::error(403, "ExpiredProviderToken")
        } else {
            Reply::ok("after-refresh")
        }
    });

    let result = rig.client.send(&request).await.unwrap();

    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(result.apns_id.as_deref(), Some("after-refresh"));
    let iats: Vec<u64> = rig
        .sandbox
        .seen()
        .iter()
        .map(|s| s.jwt().claims["iat"].as_u64().unwrap())
        .collect();
    assert_eq!(iats, vec![T0, T0, T0 + 10]);
}

#[tokio::test]
async fn expired_again_after_the_retry_is_retry() {
    let rig = rig().await;
    rig.sandbox
        .respond(|_| Reply::error(403, "ExpiredProviderToken"));

    let result = rig
        .client
        .send(&apns_request(ApnsEnvironment::Sandbox))
        .await
        .unwrap();

    assert_eq!(result.outcome, Outcome::Retry);
    assert_eq!(result.status, 403);
    assert_eq!(result.reason.as_deref(), Some("ExpiredProviderToken"));
    assert_eq!(rig.sandbox.seen().len(), 2, "exactly one retry");
}

#[tokio::test]
async fn apns_errors_map_to_outcomes_with_retry_after() {
    let rig = rig().await;
    let cases: Vec<(Reply, Outcome, Option<u64>)> = vec![
        (
            Reply::error(410, "Unregistered"),
            Outcome::Unregistered,
            None,
        ),
        (
            Reply::error(410, "ExpiredToken"),
            Outcome::Unregistered,
            None,
        ),
        (Reply::error(400, "BadDeviceToken"), Outcome::Rejected, None),
        (
            Reply::error(400, "DeviceTokenNotForTopic"),
            Outcome::Rejected,
            None,
        ),
        (Reply::error(400, "BadTopic"), Outcome::Rejected, None),
        (
            Reply::error(413, "PayloadTooLarge"),
            Outcome::Rejected,
            None,
        ),
        (
            Reply::error(429, "TooManyRequests").with_header("retry-after", "30"),
            Outcome::Retry,
            Some(30),
        ),
        (
            Reply::error(503, "ServiceUnavailable").with_header("retry-after", "5"),
            Outcome::Retry,
            Some(5),
        ),
        (
            Reply::error(500, "InternalServerError"),
            Outcome::Retry,
            None,
        ),
    ];
    for (reply, outcome, retry_after_s) in cases {
        let (status, reason) = (
            reply.status,
            serde_json::from_str::<Value>(&reply.body).unwrap()["reason"].clone(),
        );
        let reply = std::sync::Mutex::new(Some(reply));
        rig.sandbox
            .respond(move |_| reply.lock().unwrap().take().expect("one request per case"));
        let result = rig
            .client
            .send(&apns_request(ApnsEnvironment::Sandbox))
            .await
            .unwrap();
        assert_eq!(result.outcome, outcome, "{status} {reason}");
        assert_eq!(result.status, status);
        assert_eq!(result.reason.as_deref(), reason.as_str());
        assert_eq!(result.retry_after_s, retry_after_s, "{status} {reason}");
    }
}

#[tokio::test]
async fn refused_here_never_reaches_apns() {
    let rig = rig().await;
    let mut request = apns_request(ApnsEnvironment::Sandbox);
    request.payload = json!({"p": "x".repeat(4_096)}).as_object().unwrap().clone();

    let result = rig.client.send(&request).await.unwrap();

    assert_eq!((result.outcome, result.status), (Outcome::Rejected, 0));
    assert_eq!(result.reason.as_deref(), Some("PayloadTooLarge"));
    assert!(rig.sandbox.seen().is_empty());
}

#[tokio::test]
async fn an_unreachable_host_is_retry_with_status_zero() {
    let rig = rig().await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let client = ApnsClient::new(
        ApnsSettings {
            sandbox: format!("https://{address}"),
            ..rig.client.settings().clone()
        },
        apns_client(Duration::from_secs(2), &TrustAnchors::default()).unwrap(),
        Arc::new(SecretCache::new(StaticResolver::new([(
            APNS_KEY_REF,
            apns_key().pem.clone(),
        )]))),
        rig.clock.clone(),
    );

    let result = client
        .send(&apns_request(ApnsEnvironment::Sandbox))
        .await
        .unwrap();

    assert_eq!((result.outcome, result.status), (Outcome::Retry, 0));
    assert_eq!(result.reason.as_deref(), Some("ConnectionFailed"));
}

#[tokio::test]
async fn credential_problems_are_errors_not_outcomes() {
    let rig =
        rig_with_key("-----BEGIN PRIVATE KEY-----\nbm90IGEga2V5\n-----END PRIVATE KEY-----\n")
            .await;
    let error = rig
        .client
        .send(&apns_request(ApnsEnvironment::Sandbox))
        .await
        .unwrap_err();
    assert_eq!(error.code, CREDENTIALS_INVALID);
    assert!(error.message.contains(APNS_KEY_REF));
    assert!(
        !error.message.contains("bm90IGEga2V5"),
        "the key is not quoted"
    );
    assert!(rig.sandbox.seen().is_empty());

    let client = ApnsClient::new(
        rig.client.settings().clone(),
        apns_client(Duration::from_secs(2), &TrustAnchors::default()).unwrap(),
        Arc::new(SecretCache::new(StaticResolver::new([]))),
        rig.clock.clone(),
    );
    let error = client
        .send(&apns_request(ApnsEnvironment::Sandbox))
        .await
        .unwrap_err();
    assert_eq!(error.code, CREDENTIALS_UNAVAILABLE);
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
async fn a_rotated_key_gets_a_new_signer_at_the_next_send() {
    let rig = rig().await;
    let value = Arc::new(std::sync::Mutex::new(apns_key().pem.clone()));
    let client = ApnsClient::new(
        rig.client.settings().clone(),
        apns_client(
            Duration::from_secs(5),
            &TrustAnchors(vec![rig.sandbox.ca.clone()]),
        )
        .unwrap(),
        // TTL zero: every send reads the reference again.
        Arc::new(SecretCache::with_ttl(
            Swappable(value.clone()),
            Duration::ZERO,
        )),
        rig.clock.clone(),
    );
    let request = apns_request(ApnsEnvironment::Sandbox);
    client.send(&request).await.unwrap();
    client.send(&request).await.unwrap();
    let rotated = new_apns_key();
    *value.lock().unwrap() = rotated.pem.clone();
    client.send(&request).await.unwrap();

    let seen = rig.sandbox.seen();
    assert_eq!(
        seen[0].header("authorization"),
        seen[1].header("authorization"),
        "same key, same token"
    );
    assert!(seen[1].jwt().es256_verifies(&apns_key().public));
    assert!(
        seen[2].jwt().es256_verifies(&rotated.public),
        "signed with the new key"
    );
    assert!(!seen[2].jwt().es256_verifies(&apns_key().public));
    assert_eq!(rig.clock.now_s(), T0);
}

#[tokio::test]
async fn apns_refusing_the_setup_is_an_error_not_an_outcome() {
    let rig = rig().await;
    for (status, reason) in [
        (403, "InvalidProviderToken"),
        (403, "MissingProviderToken"),
        (403, "UnrelatedKeyIdInToken"),
        (403, "BadCertificate"),
        (403, "BadCertificateEnvironment"),
        (403, "Forbidden"),
        (400, "TopicDisallowed"),
    ] {
        let before = rig.sandbox.seen().len();
        rig.sandbox.respond(move |_| Reply::error(status, reason));
        let error = rig
            .client
            .send(&apns_request(ApnsEnvironment::Sandbox))
            .await
            .unwrap_err();
        assert_eq!(error.code, SETUP_INVALID, "{status} {reason}");
        assert!(error.message.contains(reason), "{}", error.message);
        assert!(!error.message.contains(&token()), "no device token in it");
        assert_eq!(rig.sandbox.seen().len(), before + 1, "no refresh, no retry");
    }
}

#[tokio::test]
async fn a_malformed_rotated_key_keeps_the_working_signer_and_says_so() {
    let rig = rig().await;
    let value = Arc::new(std::sync::Mutex::new(apns_key().pem.clone()));
    let client = ApnsClient::new(
        rig.client.settings().clone(),
        apns_client(
            Duration::from_secs(5),
            &TrustAnchors(vec![rig.sandbox.ca.clone()]),
        )
        .unwrap(),
        Arc::new(SecretCache::with_ttl(
            Swappable(value.clone()),
            Duration::ZERO,
        )),
        rig.clock.clone(),
    );
    let request = apns_request(ApnsEnvironment::Sandbox);
    client.send(&request).await.unwrap();
    assert_eq!(client.key_error().await, None);

    *value.lock().unwrap() =
        "-----BEGIN PRIVATE KEY-----\nbm90IGEga2V5\n-----END PRIVATE KEY-----\n".into();
    let result = client.send(&request).await.unwrap();
    assert_eq!(
        result.outcome,
        Outcome::Sent,
        "the previous key still signs"
    );
    let seen = rig.sandbox.seen();
    assert_eq!(
        seen[0].header("authorization"),
        seen[1].header("authorization")
    );
    let error = client.key_error().await.expect("the bad value is reported");
    assert!(error.contains(APNS_KEY_REF), "{error}");
    assert!(!error.contains("bm90IGEga2V5"), "never the value: {error}");

    let rotated = new_apns_key();
    *value.lock().unwrap() = rotated.pem.clone();
    client.send(&request).await.unwrap();
    assert!(rig.sandbox.seen()[2].jwt().es256_verifies(&rotated.public));
    assert_eq!(client.key_error().await, None, "a good key clears it");
}

#[tokio::test]
async fn a_goaway_or_a_dropped_connection_means_a_new_connection_next_time() {
    let rig = rig().await;
    let request = apns_request(ApnsEnvironment::Sandbox);
    rig.client.send(&request).await.unwrap();
    assert_eq!(rig.sandbox.connections(), 1);

    rig.sandbox.goaway();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let result = rig.client.send(&request).await.unwrap();
    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(
        rig.sandbox.connections(),
        2,
        "a new connection after GOAWAY"
    );

    rig.sandbox.drop_connections();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let result = rig.client.send(&request).await.unwrap();
    assert_eq!(result.outcome, Outcome::Sent);
    assert_eq!(
        rig.sandbox.connections(),
        3,
        "a new connection after a drop"
    );
    let seen = rig.sandbox.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[0].header("authorization"),
        seen[2].header("authorization"),
        "same token throughout"
    );
}
