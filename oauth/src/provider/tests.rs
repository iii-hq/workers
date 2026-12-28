use super::*;
use crate::config::Settings;
use serde_json::json;

const ISSUER: &str = "https://as.example/tenant";

fn described(extra: serde_json::Value) -> Result<Endpoints, Trouble> {
    let mut description = json!({
        "issuer": ISSUER,
        "authorization_endpoint": "https://as.example/authorize",
        "token_endpoint": "https://token.example/token",
    });
    for (key, value) in extra.as_object().unwrap() {
        description[key] = value.clone();
    }
    read_description(ISSUER, description.to_string().as_bytes())
}

#[test]
fn the_description_is_looked_for_in_both_places() {
    let places =
        |issuer: &str| description_places(&Url::parse(issuer).unwrap()).map(|url| url.to_string());
    assert_eq!(
        places("https://as.example/tenant/"),
        [
            "https://as.example/tenant/.well-known/openid-configuration",
            "https://as.example/.well-known/oauth-authorization-server/tenant",
        ]
    );
    assert_eq!(
        places("https://as.example"),
        [
            "https://as.example/.well-known/openid-configuration",
            "https://as.example/.well-known/oauth-authorization-server",
        ]
    );
}

#[test]
fn o10_a_provider_that_says_it_has_no_s256_is_known() {
    assert!(!described(json!({})).unwrap().no_pkce);
    let methods = |list: serde_json::Value| json!({ "code_challenge_methods_supported": list });
    assert!(
        !described(methods(json!(["plain", "S256"])))
            .unwrap()
            .no_pkce
    );
    assert!(described(methods(json!(["plain"]))).unwrap().no_pkce);
    assert!(described(methods(json!([]))).unwrap().no_pkce);
}

#[test]
fn o13_the_description_names_the_issuer_it_was_asked_for() {
    for other in [
        "https://as.example",
        "https://as.example/tenant/",
        "https://evil.example",
    ] {
        let trouble = described(json!({ "issuer": other })).err().unwrap();
        assert_eq!(trouble, Trouble::OtherIssuer, "{other}");
    }
}

#[test]
fn o13_iss_is_the_issuer_when_it_is_there_and_there_when_promised() {
    let silent = described(json!({})).unwrap();
    assert!(silent.came_from(None));
    assert!(silent.came_from(Some(ISSUER)));
    assert!(!silent.came_from(Some("https://evil.example")));
    let promised =
        described(json!({ "authorization_response_iss_parameter_supported": true })).unwrap();
    assert!(!promised.came_from(None));
    assert!(promised.came_from(Some(ISSUER)));
    let given = Endpoints {
        issuer: None,
        ..silent
    };
    assert!(given.came_from(None));
    assert!(!given.came_from(Some(ISSUER)));
}

#[test]
fn o28_a_description_cannot_lead_to_plain_http() {
    for field in [
        "authorization_endpoint",
        "token_endpoint",
        "revocation_endpoint",
    ] {
        let trouble = described(json!({ field: "http://as.example/x" }))
            .err()
            .unwrap();
        assert_eq!(trouble, Trouble::Unreadable, "{field}");
    }
}

#[test]
fn o10_the_address_to_sign_in_at_always_has_a_challenge() {
    let settings = Settings::parse(&json!({
        "providers": { "p": {
            "issuer": ISSUER,
            "client_id": "app",
            "client_secret": "secret://APP",
            "authorize_params": { "access_type": "offline" }
        } },
        "tokens": { "t": { "provider": "p", "scopes": ["a", "b"] } }
    }))
    .unwrap();
    let redirect = RedirectUrl::new("http://127.0.0.1:3111/oauth/callback/p".into()).unwrap();
    let endpoints = described(json!({})).unwrap();
    let handoff = hand_off(settings.token("t").unwrap(), &endpoints, &redirect, None).unwrap();
    let query: HashMap<String, String> = handoff.url.query_pairs().into_owned().collect();
    assert_eq!(query["code_challenge_method"], "S256");
    let challenge = PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(
        handoff.verifier.expose().to_owned(),
    ));
    assert_eq!(query["code_challenge"], challenge.as_str());
    assert!(handoff.state.is(&query["state"]));
    assert_eq!(
        query["redirect_uri"],
        "http://127.0.0.1:3111/oauth/callback/p"
    );
    assert_eq!(query["scope"], "a b");
    assert_eq!(query["access_type"], "offline");
    assert!(!handoff.url.as_str().contains(handoff.verifier.expose()));
}

#[test]
fn a_secret_in_the_header_is_encoded_first() {
    // Encoded for a form first (RFC 6749, 2.3.1), so a colon in the secret stays one.
    let text = basic("app", &Secret::new("a:b c"));
    assert_eq!(text, format!("Basic {}", BASE64.encode("app:a%3Ab+c")));
}
