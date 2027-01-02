//! Okta's two issuer layouts, with a local HTTP server and the worker's real sign-in and renewal.
mod support;

use std::sync::Arc;
use std::time::Duration;

#[path = "support/okta.rs"]
mod okta;

use oauth::config::Settings;
use oauth::error::{Trouble, codes};
use oauth::provider::ProviderClient;
use oauth::sign_in::SignInState;
use oauth::store::secret_name;
use oauth::tokens::unix_now;
use oauth::worker::Worker;
use okta::{BASIC, CUSTOM, HERE, ORG, Okta, POST, PUBLIC};
use serde_json::{Value, json};
use support::{APP_SECRET, Browser, MemoryVault, answer, part};
use wiremock::ResponseTemplate;

#[test]
fn the_registered_method_and_the_secret_must_agree() {
    for (method, secret) in [(BASIC, None), (POST, None), (PUBLIC, Some("secret://APP"))] {
        let settings = json!({"providers": {"okta": {
            "issuer": "https://org.example", "client_id": "app",
            "token_endpoint_auth_method": method, "client_secret": secret
        }}});
        assert!(
            Settings::parse(&settings)
                .unwrap_err()
                .contains("token_endpoint_auth_method")
        );
    }
}

#[tokio::test]
async fn the_org_accepts_a_public_pkce_app_and_passes_the_id_token_with_or_without_groups() {
    for groups in [true, false] {
        let okta = Okta::new(ORG, PUBLIC).await;
        okta.sign_in(groups).await;
        // https://developer.okta.com/docs/guides/refresh-tokens/main/
        okta.expire();
        okta.refresh("r1", okta.grant("a2", None, None, groups))
            .await;
        assert_eq!(okta.world.mail().await.as_deref(), Ok("a2"));
        assert_eq!(okta.world.stored().unwrap()["held"]["refresh_token"], "r1");
    }
}

#[tokio::test]
async fn concurrent_readers_rotate_once_and_removal_revokes_the_latest_refresh_token() {
    for auth in [BASIC, POST] {
        let okta = Okta::new(CUSTOM, auth).await;
        let nonce = okta.sign_in(true).await;
        let w = &okta.world;
        let first = w.worker.id_token_for("email", "mail").await.unwrap().first;
        for (old, new, access, echo) in [
            ("r1", "r2", "a2", None),
            ("r2", "r3", "a3", Some(nonce.as_str())),
        ] {
            okta.expire();
            // https://developer.okta.com/docs/guides/refresh-tokens/main/
            okta.refresh(old, okta.grant(access, Some(new), echo, true))
                .await;
            let (a, b, id) =
                tokio::join!(w.mail(), w.mail(), w.worker.id_token_for("email", "mail"));
            assert_eq!(a.as_deref(), Ok(access));
            assert_eq!(b, a);
            assert_eq!(w.stored().unwrap()["held"]["refresh_token"], new);
            let id = id.unwrap();
            assert_eq!(id.first, first);
            let claims = id.newest.claims::<Value>().unwrap();
            assert_eq!(claims["jti"], format!("id-{access}"));
            assert_eq!(claims["nonce"].as_str(), echo);
        }
        assert_eq!(w.provider.requests().await, 4);
        // https://developer.okta.com/docs/guides/revoke-tokens/main/
        okta.expect("revoke", &[("token", "r3")], ResponseTemplate::new(200))
            .await;
        assert!(w.worker.remove("mail").await.unwrap());
        assert!(w.stored().is_none());
        assert_eq!(w.mail().await, Err(codes::NEEDS_SIGN_IN));
    }
}

#[tokio::test]
async fn a_failed_save_blocks_both_callers_and_retries_the_write_without_renewing_again() {
    let okta = Okta::new(CUSTOM, BASIC).await;
    okta.sign_in(true).await;
    okta.expire();
    let w = &okta.world;
    let before = w.stored();
    // https://developer.okta.com/docs/guides/refresh-tokens/main/
    okta.refresh("r1", okta.grant("a2", Some("r2"), None, true))
        .await;
    w.vault.fail_swaps(1000);
    let (a, b) = tokio::join!(w.mail(), w.mail());
    assert_eq!(a, Err(codes::SECRETS_UNAVAILABLE));
    assert_eq!(b, a);
    assert_eq!(w.stored(), before);
    assert_eq!(w.mail().await, Err(codes::SECRETS_UNAVAILABLE));
    w.vault.fail_swaps(0);
    assert_eq!(w.mail().await.as_deref(), Ok("a2"));
    assert_eq!(w.stored().unwrap()["held"]["refresh_token"], "r2");
    assert_eq!(w.provider.requests().await, 3);
}

#[tokio::test]
async fn after_a_crash_before_save_and_outside_grace_the_old_refresh_token_ends_the_sign_in_once() {
    let okta = Okta::new(CUSTOM, BASIC).await;
    okta.sign_in(true).await;
    okta.expire();
    let w = &okta.world;
    // https://developer.okta.com/docs/guides/refresh-tokens/main/
    okta.refresh("r1", okta.grant("a2", Some("r2"), None, true))
        .await;
    w.vault.fail_swaps(1000);
    assert_eq!(w.mail().await, Err(codes::SECRETS_UNAVAILABLE));

    // A fresh process sees only the durable snapshot. Isolate it from the first worker's retries.
    let vault = Arc::new(MemoryVault::default());
    let name = secret_name("mail");
    vault.put("APP", APP_SECRET);
    vault.put(&name, &w.vault.has(&name).unwrap());
    let restarted = Worker::new(
        w.live.clone(),
        vault.clone(),
        ProviderClient::new(Duration::from_secs(10)),
        Arc::new(|_| {}),
    );
    // Zero grace. Okta documents reuse detection but not the precise error body.
    // https://developer.okta.com/docs/guides/refresh-tokens/main/
    // https://www.rfc-editor.org/rfc/rfc6749.html#section-5.2
    okta.refresh("r1", answer(400, json!({"error":"invalid_grant"})))
        .await;
    for _ in 0..2 {
        let error = restarted.token_for("email", "mail").await.unwrap_err();
        assert_eq!(error.code, codes::NEEDS_SIGN_IN);
    }
    let saved: Value = serde_json::from_str(&vault.has(&name).unwrap()).unwrap();
    assert!(saved["held"].is_null());
    // Each worker fetched discovery. One code exchange and two refresh attempts.
    assert_eq!(w.provider.requests().await, 5);
}

#[tokio::test]
async fn correcting_the_apps_method_reuses_the_grant_and_the_cached_description() {
    let mut okta = Okta::new(CUSTOM, POST).await;
    okta.sign_in(true).await;
    okta.expire();
    let before = okta.world.stored();
    // The app now requires Basic. Model the OAuth error for the old method.
    // https://developer.okta.com/docs/api/openapi/okta-oauth/guides/client-auth
    // https://www.rfc-editor.org/rfc/rfc6749.html#section-5.2
    okta.refresh("r1", answer(401, json!({"error": "invalid_client"})))
        .await;
    assert_eq!(okta.world.mail().await, Err(codes::PROVIDER_REFUSED));
    let settings = okta.world.live.get();
    let look = okta
        .world
        .worker
        .tokens
        .look(settings.token("mail").unwrap())
        .await;
    assert_eq!(look.trouble, Some(Trouble::AppRefused));
    assert_eq!(okta.world.stored(), before);
    okta.auth = BASIC;
    okta.configure();
    // https://developer.okta.com/docs/guides/refresh-tokens/main/
    okta.refresh("r1", okta.grant("a2", Some("r2"), None, true))
        .await;
    assert_eq!(okta.world.mail().await.as_deref(), Ok("a2"));
    assert_eq!(okta.world.provider.requests().await, 4);
}

#[tokio::test]
async fn a_rate_limit_or_network_policy_refusal_keeps_the_grant_for_a_later_renewal() {
    let okta = Okta::new(CUSTOM, BASIC).await;
    okta.sign_in(true).await;
    okta.expire();
    let w = &okta.world;
    let before = w.stored();
    // https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/customas/tokencustomas
    // https://developer.okta.com/docs/reference/rl2-monitor/
    let limited = answer(
        429,
        json!({
            "errorCode": "E0000047",
            "errorSummary": "You exceeded the maximum number of requests. Try again in a while.",
            "errorLink": "E0000047", "errorId": "example", "errorCauses": []
        }),
    )
    .insert_header("X-Rate-Limit-Limit", "100")
    .insert_header("X-Rate-Limit-Remaining", "0")
    .insert_header("X-Rate-Limit-Reset", (unix_now() + 30).to_string().as_str());
    okta.refresh("r1", limited).await;
    assert_eq!(w.mail().await, Err(codes::PROVIDER_UNREACHABLE));
    assert_eq!(w.stored(), before);
    // https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/customas/tokencustomas
    let denied = answer(
        403,
        json!({
            "error": "access_denied",
            "error_description": "The request is made from outside the client's permitted network zones."
        }),
    );
    okta.refresh("r1", denied).await;
    assert_eq!(w.mail().await, Err(codes::PROVIDER_REFUSED));
    let settings = w.live.get();
    assert_eq!(
        w.worker
            .tokens
            .look(settings.token("mail").unwrap())
            .await
            .trouble,
        Some(Trouble::Refused)
    );
    assert_eq!(w.stored(), before);
    // https://developer.okta.com/docs/guides/refresh-tokens/main/
    okta.refresh("r1", okta.grant("a2", Some("r2"), None, true))
        .await;
    assert_eq!(w.mail().await.as_deref(), Ok("a2"));
}

#[tokio::test]
async fn declining_consent_never_exchanges_a_code_or_replaces_an_existing_sign_in() {
    let okta = Okta::new(CUSTOM, POST).await;
    okta.sign_in(true).await;
    let w = &okta.world;
    let before = w.stored();
    let begun = w.worker.start("mail", HERE).await.unwrap();
    let mut browser = Browser::default();
    let url = browser.open(&w.worker, &begun.url).unwrap();
    // https://developer.okta.com/docs/guides/request-user-consent/main/
    // https://www.rfc-editor.org/rfc/rfc6749.html#section-4.1.2.1
    browser
        .come_back_to(
            &w.worker,
            "okta",
            &[("state", &part(&url, "state")), ("error", "access_denied")],
        )
        .await;
    assert_eq!(
        w.worker.standing(&begun.id).unwrap().state,
        SignInState::Declined
    );
    assert_eq!(w.stored(), before);
    assert_eq!(w.provider.requests().await, 2);
}
