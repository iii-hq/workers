use super::*;
use crate::config::Settings;
use crate::store::Held;

fn token() -> Arc<Token> {
    let settings = Settings::parse(&json!({
        "providers": { "p": { "issuer": "https://as.example", "client_id": "app" } },
        "tokens": { "t": { "provider": "p", "scopes": ["a", "b"], "readers": ["email"] } }
    }))
    .unwrap();
    settings.token("t").unwrap().clone()
}

fn held(refresh: bool, expires_at: i64) -> Held {
    Held {
        access_token: Secret::new("access-made-up"),
        refresh_token: refresh.then(|| Secret::new("refresh-made-up")),
        expires_at: Some(expires_at),
        rights: vec!["a".into()],
        worked_at: 50,
        id_token: None,
        first_id_token: None,
        gives_no_id_token: false,
    }
}

#[test]
fn a_row_says_how_a_token_stands_and_never_its_value() {
    let of = |trouble, held| row(&token(), Look { trouble, held }, 100);
    let works = of(None, Some(held(true, 90)));
    assert_eq!(works.state, TokenState::Works);
    assert_eq!((works.worked_at, works.expires_at), (Some(50), Some(90)));
    assert_eq!(works.missing, ["b"], "O16");
    let text = serde_json::to_string(&works).unwrap();
    assert!(!text.contains("made-up"), "{text}");

    let short = of(None, Some(held(false, 200)));
    assert_eq!(short.state, TokenState::Works);
    assert_eq!(short.reason.as_deref(), Some("cannot_be_renewed"));
    assert_eq!(
        of(None, Some(held(false, 90))).state,
        TokenState::NeedsSignIn
    );
    assert_eq!(
        of(Some(Trouble::NeedsSignIn), None).state,
        TokenState::NeedsSignIn
    );
    assert_eq!(
        of(Some(Trouble::Unreachable), Some(held(true, 90))).state,
        TokenState::Unreachable
    );
    let blocked = of(Some(Trouble::AppRefused), Some(held(true, 90)));
    assert_eq!(blocked.state, TokenState::Blocked);
    assert_eq!(blocked.reason.as_deref(), Some("app_refused"));
    assert_eq!(of(None, None).state, TokenState::NotChecked);
}

#[test]
fn a_wrong_request_is_not_quoted() {
    let error = read_request::<LoginRequest>(json!({ "login_id": 4711 }))
        .err()
        .unwrap();
    assert!(!error.message.contains("4711"), "{error}");
    let error = read_request::<TokenRequest>(Value::Null).err().unwrap();
    assert_eq!(error.message, "missing field `token`");
    assert!(read_request::<EmptyRequest>(json!(["x"])).is_err());
}

#[test]
fn o1_the_answer_is_what_email_and_tailscale_read() {
    let answer = TokenAnswer {
        kind: TokenKind::Oauth,
        access_token: Secret::new("a"),
        expires_at: Some(1_900_000_000),
    };
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        json!({ "type": "oauth", "access_token": "a", "expires_at": 1_900_000_000 })
    );
}

#[test]
fn every_function_but_the_event_has_a_schema() {
    assert_eq!(schema::<GetTokenRequest>()["required"], json!(["provider"]));
    assert!(schema::<Option<TokenAnswer>>().is_object());
    assert!(schema::<ListResponse>()["properties"]["tokens"].is_object());
}
