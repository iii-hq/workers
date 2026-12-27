//! Who gets in and who doesn't, against a stand-in for a provider.
mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use identity::admit::{Active, admit, bearer};
use identity::api::{AdmitRequest, CreatePeopleRequest, SetPersonRequest};
use identity::config::IdentityConfig;
use identity::error::codes;
use identity::functions::{Ctx, parse_request};
use identity::manager::ManagerToken;
use identity::people::People;
use identity::provider::Provider;
use serde_json::{Value, json};
use support::{FakeEngine, FakeProvider, b64, now, sign, sign_with_public_key, with};
use tempfile::TempDir;

const MANAGER: &str = "a-manager-token-for-the-tests-0123456789";

struct Case {
    provider: FakeProvider,
    ctx: Ctx,
    root: TempDir,
}

impl Case {
    async fn new(changes: Value) -> Self {
        let provider = FakeProvider::start().await;
        let root = tempfile::tempdir().unwrap();
        let ctx = Ctx::new(
            Ok(config(&provider, &root, changes)),
            ManagerToken::new(Some(MANAGER.into()), None),
            Arc::new(FakeEngine::default()),
            root.path(),
        )
        .unwrap();
        begin(&ctx, Some(MANAGER)).unwrap();
        Self {
            provider,
            ctx,
            root,
        }
    }

    fn apply(&self, changes: Value) {
        self.ctx
            .apply(Ok(config(&self.provider, &self.root, changes)));
    }

    /// The person's id and groups, or the code of the refusal.
    async fn admit(&self, token: &str) -> Result<Value, &'static str> {
        let request = AdmitRequest {
            headers: with(token),
            connection_id: None,
        };
        match self.ctx.admit(request).await {
            Ok(answer) => {
                let answer = serde_json::to_value(answer).unwrap();
                assert_eq!(answer["allow_function_registration"], json!(false));
                Ok(answer["context"].clone())
            }
            Err(error) => {
                for part in token.split('.').filter(|part| part.len() > 8) {
                    assert!(!error.message.contains(part), "quotes the token: {error}");
                }
                Err(error.code)
            }
        }
    }

    fn turn(&self, id: &str, on: bool, token: Option<&str>) -> Result<bool, &'static str> {
        let request = SetPersonRequest {
            id: id.to_owned(),
            on,
            manager_token: token.map(str::to_owned),
        };
        self.ctx
            .set_person(&request)
            .map(|person| person.on)
            .map_err(|error| error.code)
    }
}

fn begin(ctx: &Ctx, token: Option<&str>) -> Result<(), &'static str> {
    let manager_token = token.map(str::to_owned);
    ctx.create_people(&CreatePeopleRequest { manager_token })
        .map(drop)
        .map_err(|error| error.code)
}

fn config(provider: &FakeProvider, root: &TempDir, changes: Value) -> IdentityConfig {
    let mut settings = provider.settings(json!({ "data_dir": root.path() }));
    settings
        .as_object_mut()
        .unwrap()
        .extend(changes.as_object().unwrap().clone());
    IdentityConfig::from_json(&settings).unwrap()
}

fn active(provider: &FakeProvider, root: &TempDir) -> Active {
    let people = People::new(root.path());
    people.create().unwrap();
    Active {
        rules: config(provider, root, json!({})).rules(),
        people: Arc::new(people),
        unread: false,
        untouched: false,
    }
}

fn id(context: &Value) -> String {
    context["user_id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_person_of_an_allowed_group_gets_in_and_keeps_their_id() {
    let case = Case::new(json!({})).await;
    let ada = case.admit(&case.provider.token(json!({}))).await.unwrap();
    assert!(id(&ada).starts_with("per_"));
    assert_eq!(ada["groups"], json!(["ops", "staff"]));
    // Another name and address: still the same person.
    let renamed = json!({"name": "Ada L.", "email": "new@example.com"});
    let again = case.admit(&case.provider.token(renamed)).await.unwrap();
    assert_eq!(id(&again), id(&ada));
    // The same name with another subject: somebody else.
    let other = case.provider.token(json!({"sub": "ada-2"}));
    assert_ne!(id(&case.admit(&other).await.unwrap()), id(&ada));
    // What some providers add or write as text.
    let odd = json!({"typ": "ID", "token_use": "id", "azp": support::CLIENT, "email_verified": "true", "updated_at": "2026-12-01T10:00:00Z"});
    let odd = case.admit(&case.provider.token(odd)).await.unwrap();
    assert_eq!(id(&odd), id(&ada));
    // One group may come as a word.
    let one = case.provider.token(json!({"groups": "ops"}));
    assert_eq!(case.admit(&one).await.unwrap()["groups"], json!(["ops"]));
    assert_eq!(case.provider.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_token_that_is_not_for_this_listener_is_refused() {
    let case = Case::new(json!({})).await;
    let provider = &case.provider;
    let good = provider.claims(json!({}));
    let header = json!({"alg":"EdDSA","kid":"k1","typ":"JWT"});
    let mut forged: Vec<String> = provider
        .token(json!({}))
        .split('.')
        .map(str::to_owned)
        .collect();
    forged[1] = b64(provider.claims(json!({"sub": "root"})).to_string());
    let unsigned = format!(
        "{}.{}.",
        b64(json!({"alg":"none","typ":"JWT"}).to_string()),
        b64(good.to_string())
    );
    let cases = [
        (
            "another issuer",
            provider.token(json!({"iss": "https://evil.example"})),
        ),
        ("another client", provider.token(json!({"aud": "console"}))),
        (
            "two audiences",
            provider.token(json!({"aud": [support::CLIENT, "console"]})),
        ),
        ("no audience", provider.token(json!({"aud": null}))),
        (
            "made for another client",
            provider.token(json!({"azp": "console"})),
        ),
        ("no subject", provider.token(json!({"sub": null}))),
        ("empty subject", provider.token(json!({"sub": ""}))),
        (
            "a logout token",
            provider.token(
                json!({"events": {"http://schemas.openid.net/event/backchannel-logout": {}}}),
            ),
        ),
        (
            "an access token",
            sign(
                json!({"alg":"EdDSA","kid":"k1","typ":"at+jwt"}),
                good.clone(),
                1,
            ),
        ),
        (
            "signed by somebody else",
            sign(header.clone(), good.clone(), 9),
        ),
        (
            "a key nobody lists",
            sign(
                json!({"alg":"EdDSA","kid":"k9","typ":"JWT"}),
                good.clone(),
                9,
            ),
        ),
        (
            "an access token that says so inside",
            provider.token(json!({"typ": "Bearer"})),
        ),
        (
            "an access token with scopes",
            provider.token(json!({"scp": "orders.read"})),
        ),
        (
            "an access token with a scope",
            provider.token(json!({"scope": "openid"})),
        ),
        (
            "an agent that acts for the person",
            provider.token(json!({"act": {"sub": "agent-7"}})),
        ),
        (
            "an access token by its use",
            provider.token(json!({"token_use": "access"})),
        ),
        ("a public key used as a secret", sign_with_public_key(good)),
        ("changed after signing", forged.join(".")),
        ("not signed", unsigned),
        ("no token", "nonsense".to_owned()),
        (
            "far too long",
            provider.token(json!({"picture": "a".repeat(20_000)})),
        ),
    ];
    for (what, token) in cases {
        assert_eq!(
            case.admit(&token).await,
            Err(codes::TOKEN_REFUSED),
            "{what}"
        );
    }
    assert!(
        case.ctx.status().await.people == Some(0),
        "a refused token leaves nobody behind"
    );
}

#[tokio::test]
async fn only_a_recent_token_signs_in() {
    let case = Case::new(json!({})).await;
    let at = |iat: u64, exp: u64| case.provider.token(json!({"iat": iat, "exp": exp}));
    let now = now();
    for (iat, exp) in [
        (now - 300, now - 1),
        (now - 700, now + 3000),
        (now + 600, now + 900),
    ] {
        assert_eq!(case.admit(&at(iat, exp)).await, Err(codes::TOKEN_TOO_OLD));
    }
    case.admit(&at(now - 500, now + 3000)).await.unwrap();
    // A clock that is a little ahead is no reason.
    case.admit(&at(now + 20, now + 900)).await.unwrap();
    case.apply(json!({"max_token_age_s": 3600}));
    case.admit(&at(now - 700, now + 3000)).await.unwrap();
}

#[tokio::test]
async fn unknown_groups_are_not_no_groups() {
    let case = Case::new(json!({})).await;
    let too_many = json!({"groups": null, "_claim_names": {"groups": "src1"}, "_claim_sources": {"src1": {"endpoint": "https://graph.example"}}});
    let refused = [
        json!({"groups": ["guests"]}),
        json!({"groups": []}),
        json!({"groups": ["OPS"]}),
        json!({"groups": null}),
        json!({"groups": {"ops": true}}),
        json!({"groups": ["ops", 7]}),
        json!({"hasgroups": true}),
        too_many.clone(),
    ];
    for changes in refused {
        let token = case.provider.token(changes.clone());
        assert_eq!(
            case.admit(&token).await,
            Err(codes::NOT_ADMITTED),
            "{changes}"
        );
    }
    // With everyone let in, a listener's middleware still must not read "in
    // no group" where the provider said "too many to list".
    case.apply(json!({"allowed_groups": [], "everyone": true}));
    let token = case.provider.token(too_many);
    assert_eq!(case.admit(&token).await, Err(codes::NOT_ADMITTED));
    let none = case.provider.token(json!({"groups": null}));
    assert_eq!(case.admit(&none).await.unwrap().get("groups"), None);
}

#[tokio::test]
async fn a_person_turned_off_stays_out() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    let ada = id(&case.admit(&token).await.unwrap());
    for wrong in [
        None,
        Some(""),
        Some("a-guess-of-the-right-length-0123456789ab"),
    ] {
        assert_eq!(case.turn(&ada, false, wrong), Err(codes::FORBIDDEN));
    }
    assert_eq!(case.turn(&ada, false, Some(MANAGER)), Ok(false));
    assert_eq!(case.admit(&token).await, Err(codes::NOT_ADMITTED));
    // New settings read the same list.
    case.apply(json!({"allowed_groups": [], "everyone": true}));
    assert_eq!(case.admit(&token).await, Err(codes::NOT_ADMITTED));
    assert_eq!(case.turn(&ada, true, Some(MANAGER)), Ok(true));
    assert_eq!(id(&case.admit(&token).await.unwrap()), ada);
}

#[tokio::test]
async fn without_the_list_nobody_gets_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    let ada = id(&case.admit(&token).await.unwrap());
    case.turn(&ada, false, Some(MANAGER)).unwrap();
    // Neither a lost list nor another folder in the settings lets Ada back in.
    std::fs::remove_file(case.root.path().join("people.json")).unwrap();
    assert_eq!(case.admit(&token).await, Err(codes::PEOPLE_UNAVAILABLE));
    case.apply(json!({"data_dir": case.root.path().join("elsewhere")}));
    assert_eq!(case.admit(&token).await, Err(codes::PEOPLE_UNAVAILABLE));
    let status = case.ctx.status().await;
    assert!(!status.ready);
    assert!(status.problem.unwrap().contains("no list of people"));
    assert_eq!(status.people, None);
    for wrong in [None, Some("a-guess-of-the-right-length-0123456789ab")] {
        assert_eq!(begin(&case.ctx, wrong), Err(codes::FORBIDDEN));
    }
    begin(&case.ctx, Some(MANAGER)).unwrap();
    assert!(case.ctx.status().await.ready);
    case.admit(&token).await.unwrap();
}

#[tokio::test]
async fn settings_that_are_not_finished_let_nobody_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    case.admit(&token).await.unwrap();
    for changes in [
        json!({"issuer": null}),
        json!({"client_id": " "}),
        json!({"allowed_groups": []}),
    ] {
        case.apply(changes.clone());
        assert_eq!(case.admit(&token).await, Err(codes::NOT_READY), "{changes}");
        assert!(!case.ctx.status().await.ready);
    }
    case.ctx.apply(Err("the settings cannot be read".into()));
    assert_eq!(case.admit(&token).await, Err(codes::NOT_READY));
    case.apply(json!({}));
    case.admit(&token).await.unwrap();
    assert!(case.ctx.status().await.ready);
}

#[tokio::test]
async fn the_provider_changes_its_keys() {
    let provider = FakeProvider::start().await;
    let root = tempfile::tempdir().unwrap();
    let active = active(&provider, &root);
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let old = provider.token(json!({}));
    admit(&active, &fetcher, bearer(&with(&old))).await.unwrap();
    // The provider signs with a new key and drops the old one.
    *provider.keys.lock().unwrap() = vec![("k2".into(), 2)];
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let new = sign(header, provider.claims(json!({})), 2);
    admit(&active, &fetcher, bearer(&with(&new))).await.unwrap();
    let refused = admit(&active, &fetcher, bearer(&with(&old)))
        .await
        .unwrap_err();
    assert_eq!(refused.code, codes::TOKEN_REFUSED);
    // Or puts another key behind the same id.
    *provider.keys.lock().unwrap() = vec![("k2".into(), 3)];
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let new = sign(header, provider.claims(json!({})), 3);
    admit(&active, &fetcher, bearer(&with(&new))).await.unwrap();
}

#[tokio::test]
async fn made_up_keys_do_not_have_the_provider_asked_every_time() {
    let case = Case::new(json!({})).await;
    let provider = &case.provider;
    provider.keys.lock().unwrap().push(("k2".into(), 2));
    let signed = |kid: &str, seed| {
        sign(
            json!({"alg":"EdDSA","kid":kid,"typ":"JWT"}),
            provider.claims(json!({})),
            seed,
        )
    };
    case.admit(&signed("k2", 2)).await.unwrap();
    for _ in 0..5 {
        assert_eq!(
            case.admit(&signed("k9", 9)).await,
            Err(codes::TOKEN_REFUSED)
        );
    }
    assert_eq!(provider.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_made_up_token_holds_up_nobody_else() {
    let provider = FakeProvider::start().await;
    let root = tempfile::tempdir().unwrap();
    let active = active(&provider, &root);
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let good = bearer(&with(&provider.token(json!({}))));
    admit(&active, &fetcher, good.clone()).await.unwrap();
    // From now on the provider takes its time, and somebody makes it asked.
    provider.slow.store(1_000, Ordering::SeqCst);
    let header = json!({"alg":"EdDSA","kid":"k9","typ":"JWT"});
    let made_up = bearer(&with(&sign(header, provider.claims(json!({})), 9)));
    let started = std::time::Instant::now();
    let (refused, others) = tokio::join!(admit(&active, &fetcher, made_up), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        for _ in 0..5 {
            admit(&active, &fetcher, good.clone()).await.unwrap();
        }
        started.elapsed()
    });
    assert_eq!(refused.unwrap_err().code, codes::TOKEN_REFUSED);
    assert!(others < Duration::from_millis(1_900), "waited {others:?}");
}

#[tokio::test]
async fn keys_come_only_over_https() {
    let case = Case::new(json!({})).await;
    *case.provider.certs.lock().unwrap() = "http://keys.example/certs".into();
    let token = case.provider.token(json!({}));
    assert_eq!(case.admit(&token).await, Err(codes::PROVIDER_UNAVAILABLE));
}

#[tokio::test]
async fn without_the_provider_nobody_new_gets_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    case.provider.away.store(true, Ordering::SeqCst);
    assert_eq!(case.admit(&token).await, Err(codes::PROVIDER_UNAVAILABLE));

    // A description that names another issuer is somebody else's.
    let case = Case::new(json!({})).await;
    *case.provider.says.lock().unwrap() = "https://evil.example".into();
    let token = case.provider.token(json!({}));
    assert_eq!(case.admit(&token).await, Err(codes::PROVIDER_UNAVAILABLE));
}

#[tokio::test]
async fn only_a_bearer_header_signs_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    let ask = |headers: Value| {
        let request = parse_request::<AdmitRequest>(json!({
            "headers": headers, "query_params": {"token": [token.clone()]}, "ip_address": "127.0.0.1",
        }))
        .unwrap();
        case.ctx.admit(request)
    };
    for headers in [
        json!({}),
        json!({"authorization": token}),
        json!({"authorization": "Bearer "}),
        json!({"authorization": format!("Basic {token}")}),
        json!({"cookie": format!("token={token}")}),
        json!({"x-forwarded-user": "ada", "tailscale-user-login": "ada@example.com"}),
        json!({"authorization": format!("Bearer {token}"), "Authorization": "Bearer other"}),
    ] {
        assert_eq!(
            ask(headers.clone()).await.unwrap_err().code,
            codes::TOKEN_MISSING,
            "{headers}"
        );
    }
    ask(json!({"Authorization": format!("bearer {token}")}))
        .await
        .unwrap();
}

#[test]
fn a_request_that_does_not_fit_is_refused_without_quoting_it() {
    for payload in [
        json!({"headers": "Bearer eyJhbGciOi"}),
        json!({"headers": {"authorization": 12345678}}),
        json!("eyJhbGciOi"),
        Value::Null,
    ] {
        let error = parse_request::<AdmitRequest>(payload).err().unwrap();
        assert_eq!(error.code, codes::INVALID_REQUEST);
        assert!(!error.message.contains("eyJ") && !error.message.contains("1234"));
    }
}
