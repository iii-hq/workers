//! Whose token it is: `identity-oidc::verify` with a made-up provider.
mod support;

use std::sync::atomic::Ordering;
use std::time::Duration;

use identity_oidc::config::{OidcConfig, Rules};
use identity_oidc::error::codes;
use identity_oidc::functions::{Account, Ctx, VerifyRequest, parse_request, verify};
use identity_oidc::provider::Provider;
use identity_oidc::ties::Ties;
use identity_oidc::{member, proof};
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use support::{
    FakeProvider, SERVER, b64, machine, now, shown, shown_by, sign, sign_with_public_key,
};
use tempfile::TempDir;

struct Case {
    provider: FakeProvider,
    ctx: Ctx,
    _data: TempDir,
}

fn config(provider: &FakeProvider, changes: Value) -> OidcConfig {
    OidcConfig::from_json(&provider.settings(changes)).unwrap()
}

fn rules(provider: &FakeProvider, changes: Value) -> Rules {
    config(provider, changes).rules().unwrap()
}

impl Case {
    async fn new(changes: Value) -> Self {
        let provider = FakeProvider::start().await;
        let data = tempfile::tempdir().unwrap();
        let ties = data.path().join("ties.json");
        let ctx = Ctx::new(Ok(config(&provider, changes)), ties).unwrap();
        Self {
            provider,
            ctx,
            _data: data,
        }
    }

    fn apply(&self, changes: Value) {
        self.ctx.apply(Ok(config(&self.provider, changes)));
    }

    async fn show(&self, text: &str, server: &str) -> Result<Account, &'static str> {
        let request = VerifyRequest {
            token: text.to_owned(),
            audience: server.to_owned(),
        };
        self.ctx.verify(request).await.map_err(|error| {
            assert!(!error.message.contains("eyJ"), "{error}");
            error.code
        })
    }

    /// The account behind an ID token, or the code of the refusal: right after
    /// the sign-in, and as the newest one after a renewal, which is the same.
    async fn verify(&self, token: &str) -> Result<Account, &'static str> {
        let at_once = self.show(&shown(token, token, SERVER), SERVER).await;
        let first = self.provider.token(json!({}));
        let renewed = self.show(&shown(&first, token, SERVER), SERVER).await;
        let who = |got: &Result<Account, &'static str>| match got {
            Ok(account) => Ok(account.subject.clone()),
            Err(code) => Err(*code),
        };
        // Another person's token is refused next to Ada's first one.
        if who(&at_once).is_ok_and(|subject| subject != "ada-1") {
            assert_eq!(who(&renewed), Err(codes::NOT_A_MEMBER));
        } else {
            assert_eq!(who(&at_once), who(&renewed));
        }
        at_once
    }
}

#[tokio::test]
async fn a_person_of_an_allowed_group_comes_in_with_their_account() {
    let case = Case::new(json!({"admin_groups": ["staff"]})).await;
    let (issued, ends) = (now(), now() + 300);
    let token = case.provider.token(json!({
        "iat": issued, "exp": ends, "preferred_username": "ada@example.com",
        "picture": "https://login.example.com/ada.png",
    }));
    let ada = case.verify(&token).await.unwrap();
    assert_eq!(ada.subject, "ada-1");
    assert_eq!(ada.handle, "ada");
    assert_eq!(ada.display_name.as_deref(), Some("Ada"));
    assert_eq!(
        ada.avatar_url.as_deref(),
        Some("https://login.example.com/ada.png")
    );
    assert!(ada.admin);
    let at: chrono::DateTime<chrono::Utc> = ada.expires_at.parse().unwrap();
    assert_eq!(at.timestamp() as u64, ends);

    // What some providers add or write as text.
    let odd = json!({"typ": "ID", "token_use": "id", "azp": support::CLIENT, "email_verified": "true", "updated_at": "2026-12-01T10:00:00Z"});
    case.verify(&case.provider.token(odd)).await.unwrap();
    // One group may come as a word, and this one makes nobody an admin.
    let one = case.provider.token(json!({"groups": "ops"}));
    assert!(!case.verify(&one).await.unwrap().admin);
    // Being an admin lets nobody in.
    let staff = case.provider.token(json!({"groups": ["staff"]}));
    assert_eq!(case.verify(&staff).await, Err(codes::NOT_A_MEMBER));
    assert_eq!(case.provider.asked.load(Ordering::SeqCst), 1);
}

/// Server B tells a member to sign in with the client of team A. The member
/// joins B, and B shows everything it got to A.
#[tokio::test]
async fn one_server_cannot_be_a_member_at_another() {
    const B: &str = "team-b.example.com";
    let a = Case::new(json!({})).await;
    let first = a.provider.token(json!({}));
    let renewed = a.provider.token(json!({"nonce": null, "iat": now() + 1}));
    let refused = async |text: &str| {
        assert_eq!(a.show(text, SERVER).await, Err(codes::NOT_A_MEMBER));
    };
    // Before the member ever was at A, and once A remembers their machine.
    for _ in ["new", "known"] {
        for newest in [&first, &renewed] {
            // As B got it, and the ID token alone.
            let at_b = shown(&first, newest, B);
            proof::read(&at_b, B, chrono::Utc::now()).unwrap();
            refused(&at_b).await;
            refused(newest).await;
            // With a proof for A that B signs, by a key of its own.
            refused(&shown_by(&support::key(66), &first, newest, SERVER)).await;
        }
        // The member's own machine gets in at A, at once and after a renewal.
        for newest in [&first, &renewed] {
            a.show(&shown(&first, newest, SERVER), SERVER)
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn a_renewed_token_alone_is_no_sign_in() {
    let case = Case::new(json!({})).await;
    let renewed = case.provider.token(json!({"nonce": null}));
    let alone = shown(&renewed, &renewed, SERVER);
    assert_eq!(case.show(&alone, SERVER).await, Err(codes::NOT_A_MEMBER));
    let first = case.provider.token(json!({}));
    let both = shown(&first, &renewed, SERVER);
    case.show(&both, SERVER).await.unwrap();
    // Nor once the machine is known: only a key that is gone makes up for it.
    assert_eq!(case.show(&alone, SERVER).await, Err(codes::NOT_A_MEMBER));
}

#[tokio::test]
async fn a_renewal_is_of_the_same_person() {
    let case = Case::new(json!({})).await;
    let long_ago = json!({"iat": now() - 90_000, "exp": now() - 86_000});
    let first = case.provider.token(long_ago);
    let newest = |mut claims: Value| {
        let claims_of = claims.as_object_mut().unwrap();
        claims_of.entry("nonce").or_insert(Value::Null);
        shown(&first, &case.provider.token(claims), SERVER)
    };
    // The first one ended long ago, which is all right for that one only.
    let ada = case.show(&newest(json!({})), SERVER).await.unwrap();
    let renamed = newest(json!({"name": "Ada L."}));
    let again = case.show(&renamed, SERVER).await.unwrap();
    assert_eq!((ada.subject, ada.machine), (again.subject, again.machine));
    let alone = shown(&first, &first, SERVER);
    assert_eq!(case.show(&alone, SERVER).await, Err(codes::NOT_A_MEMBER));
    for claims in [
        json!({"sub": "bo-1"}),
        json!({"nonce": "of-another-sign-in"}),
        json!({"groups": ["guests"]}),
        json!({"iat": now() - 4000, "exp": now() + 9000}),
    ] {
        let got = case.show(&newest(claims.clone()), SERVER).await;
        assert_eq!(got, Err(codes::NOT_A_MEMBER), "{claims}");
    }
}

/// The first ID token is checked like the newest, but for its end.
#[tokio::test]
async fn both_tokens_are_the_providers_for_this_client() {
    let case = Case::new(json!({})).await;
    let provider = &case.provider;
    let newest = provider.token(json!({"nonce": null}));
    let with = |first: &str| shown(first, &newest, SERVER);
    let good = provider.token(json!({}));
    case.show(&with(&good), SERVER).await.unwrap();
    let header = json!({"alg":"EdDSA","kid":"k1","typ":"JWT"});
    let two = json!({"aud": [support::CLIENT, "console"]});
    for (what, first) in [
        ("another client", provider.token(json!({"aud": "console"}))),
        ("two clients", provider.token(two)),
        (
            "another issuer",
            provider.token(json!({"iss": "https://evil.example"})),
        ),
        ("another person", provider.token(json!({"sub": "bo-1"}))),
        (
            "an access token",
            provider.token(json!({"scope": "openid"})),
        ),
        (
            "not signed by it",
            sign(header, provider.claims(json!({})), 9),
        ),
    ] {
        let got = case.show(&with(&first), SERVER).await;
        assert_eq!(got, Err(codes::NOT_A_MEMBER), "{what}");
    }
}

/// The provider signs with a new key and drops the old one, which signed the
/// first ID token.
#[tokio::test]
async fn a_checked_tie_outlives_the_providers_key() {
    let provider = FakeProvider::start().await;
    let rules = rules(&provider, json!({}));
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let data = tempfile::tempdir().unwrap();
    let file = data.path().join("ties.json");
    let first = provider.token(json!({}));
    let renewed = |mut claims: Value| {
        claims["nonce"] = Value::Null;
        let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
        sign(header, provider.claims(claims), 2)
    };
    let come = async |ties: &Ties, text: &str| {
        let got = verify(&rules, &fetcher, ties, text, SERVER).await;
        got.map(|account| account.subject)
            .map_err(|error| error.code)
    };
    let ada = Ok("ada-1".to_owned());
    let known = Ties::new(file.clone());
    assert_eq!(come(&known, &shown(&first, &first, SERVER)).await, ada);
    *provider.keys.lock().unwrap() = vec![("k2".into(), 2)];

    // Where the tie was checked, also after a restart, and nowhere else.
    let text = shown(&first, &renewed(json!({})), SERVER);
    assert_eq!(come(&known, &text).await, ada);
    let restarted = Ties::new(file);
    assert_eq!(come(&restarted, &text).await, ada);
    let elsewhere = Ties::new(data.path().join("other.json"));
    let refused = Err(codes::NOT_A_MEMBER);
    assert_eq!(come(&elsewhere, &text).await, refused);
    // It is Ada's on this machine, and stands in for the nonce only.
    for claims in [
        json!({"sub": "bo-1"}),
        json!({"groups": ["guests"]}),
        json!({"iat": now() - 4000, "exp": now() + 900}),
        json!({"aud": "console"}),
    ] {
        let text = shown(&first, &renewed(claims.clone()), SERVER);
        assert_eq!(come(&restarted, &text).await, refused, "{claims}");
    }
    let other = shown_by(&support::key(66), &first, &renewed(json!({})), SERVER);
    assert_eq!(come(&restarted, &other).await, refused);
}

#[tokio::test]
async fn a_long_token_ends_when_it_gets_too_old_here() {
    let case = Case::new(json!({"max_token_age_s": 300})).await;
    let issued = now() - 100;
    let long = json!({"iat": issued, "exp": now() + 80_000});
    let ends = case.verify(&case.provider.token(long)).await.unwrap();
    let ends: chrono::DateTime<chrono::Utc> = ends.expires_at.parse().unwrap();
    assert_eq!(ends.timestamp() as u64, issued + 300);
}

#[tokio::test]
async fn a_token_that_is_not_for_this_server_is_refused() {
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
            case.verify(&token).await,
            Err(codes::NOT_A_MEMBER),
            "{what}"
        );
    }
    // A key nobody lists: the provider was asked for this very token.
    let case = Case::new(json!({})).await;
    let header = json!({"alg":"EdDSA","kid":"k9","typ":"JWT"});
    let token = sign(header, case.provider.claims(json!({})), 9);
    let once = case.show(&shown(&token, &token, SERVER), SERVER).await;
    assert_eq!(once, Err(codes::NOT_A_MEMBER));
    assert_eq!(case.provider.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn only_a_recent_token_signs_in() {
    let case = Case::new(json!({})).await;
    let at = |iat: u64, exp: u64| case.provider.token(json!({"iat": iat, "exp": exp}));
    let now = now();
    for (iat, exp) in [
        (now - 300, now - 1),
        (now - 3700, now + 3000),
        (now + 600, now + 900),
    ] {
        assert_eq!(case.verify(&at(iat, exp)).await, Err(codes::NOT_A_MEMBER));
    }
    case.verify(&at(now - 3500, now + 3000)).await.unwrap();
    // A clock that is a little ahead is no reason.
    case.verify(&at(now + 20, now + 900)).await.unwrap();
    case.apply(json!({"max_token_age_s": 7200}));
    case.verify(&at(now - 3700, now + 3000)).await.unwrap();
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
            case.verify(&token).await,
            Err(codes::NOT_A_MEMBER),
            "{changes}"
        );
    }
    // With everyone let in too: whether they are an admin can't be told either.
    case.apply(json!({"allowed_groups": [], "everyone": true}));
    assert_eq!(
        case.verify(&case.provider.token(too_many)).await,
        Err(codes::NOT_A_MEMBER)
    );
    let none = case.provider.token(json!({"groups": null}));
    assert!(!case.verify(&none).await.unwrap().admin);
}

#[tokio::test]
async fn settings_that_are_not_finished_let_nobody_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    case.verify(&token).await.unwrap();
    for changes in [
        json!({"issuer": null}),
        json!({"client_id": " "}),
        json!({"allowed_groups": []}),
    ] {
        case.apply(changes.clone());
        assert_eq!(
            case.verify(&token).await,
            Err(codes::NOT_READY),
            "{changes}"
        );
    }
    case.ctx.apply(Err("the settings cannot be read".into()));
    assert!(case.ctx.unread());
    assert_eq!(case.verify(&token).await, Err(codes::NOT_READY));
    case.apply(json!({}));
    case.verify(&token).await.unwrap();
    assert!(!case.ctx.unread());
}

#[tokio::test]
async fn the_provider_changes_its_keys() {
    let provider = FakeProvider::start().await;
    let rules = rules(&provider, json!({}));
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let data = tempfile::tempdir().unwrap();
    let ties = Ties::new(data.path().join("ties.json"));
    let old = provider.token(json!({}));
    verify(&rules, &fetcher, &ties, &shown(&old, &old, SERVER), SERVER)
        .await
        .unwrap();
    // The provider signs with a new key and drops the old one.
    *provider.keys.lock().unwrap() = vec![("k2".into(), 2)];
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let new = sign(header, provider.claims(json!({})), 2);
    verify(&rules, &fetcher, &ties, &shown(&new, &new, SERVER), SERVER)
        .await
        .unwrap();
    let refused = verify(&rules, &fetcher, &ties, &shown(&old, &old, SERVER), SERVER)
        .await
        .unwrap_err();
    assert_eq!(refused.code, codes::NOT_A_MEMBER);
    // Or puts another key behind the same id.
    *provider.keys.lock().unwrap() = vec![("k2".into(), 3)];
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let new = sign(header, provider.claims(json!({})), 3);
    verify(&rules, &fetcher, &ties, &shown(&new, &new, SERVER), SERVER)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_made_up_token_holds_up_nobody_else() {
    let provider = FakeProvider::start().await;
    let rules = rules(&provider, json!({}));
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let data = tempfile::tempdir().unwrap();
    let ties = Ties::new(data.path().join("ties.json"));
    let good = provider.token(json!({}));
    verify(
        &rules,
        &fetcher,
        &ties,
        &shown(&good, &good, SERVER),
        SERVER,
    )
    .await
    .unwrap();
    // From now on the provider takes its time, and somebody makes it asked.
    provider.slow.store(1_000, Ordering::SeqCst);
    let header = json!({"alg":"EdDSA","kid":"k9","typ":"JWT"});
    let made_up = sign(header, provider.claims(json!({})), 9);
    let started = std::time::Instant::now();
    let made_up = shown(&made_up, &made_up, SERVER);
    let (refused, others) =
        tokio::join!(verify(&rules, &fetcher, &ties, &made_up, SERVER), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            for _ in 0..5 {
                verify(
                    &rules,
                    &fetcher,
                    &ties,
                    &shown(&good, &good, SERVER),
                    SERVER,
                )
                .await
                .unwrap();
            }
            started.elapsed()
        });
    assert_eq!(refused.unwrap_err().code, codes::NOT_A_MEMBER);
    assert!(others < Duration::from_millis(1_900), "waited {others:?}");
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
    case.verify(&signed("k2", 2)).await.unwrap();
    // It could be the provider's next one, so this is no answer for good.
    for _ in 0..5 {
        assert_eq!(
            case.verify(&signed("k9", 9)).await,
            Err(codes::PROVIDER_UNAVAILABLE)
        );
    }
    assert_eq!(provider.asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn while_the_provider_is_away_a_new_key_is_not_a_no() {
    let provider = FakeProvider::start().await;
    let rules = rules(&provider, json!({}));
    let fetcher = Provider::with_pause(Duration::ZERO).unwrap();
    let data = tempfile::tempdir().unwrap();
    let ties = Ties::new(data.path().join("ties.json"));
    let check = async |token: &str| {
        let shown = shown(token, token, SERVER);
        let answer = verify(&rules, &fetcher, &ties, &shown, SERVER).await;
        answer.map(|_| ()).map_err(|error| error.code)
    };
    check(&provider.token(json!({}))).await.unwrap();
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let new = sign(header, provider.claims(json!({})), 2);
    provider.away.store(true, Ordering::SeqCst);
    assert_eq!(check(&new).await, Err(codes::PROVIDER_UNAVAILABLE));
    // It answers again, and this is not one of its keys. Then it is.
    provider.away.store(false, Ordering::SeqCst);
    assert_eq!(check(&new).await, Err(codes::NOT_A_MEMBER));
    provider.keys.lock().unwrap().push(("k2".into(), 2));
    assert_eq!(check(&new).await, Ok(()));
    // A signature that isn't that key's stays a no.
    let header = json!({"alg":"EdDSA","kid":"k2","typ":"JWT"});
    let forged = sign(header, provider.claims(json!({})), 9);
    provider.away.store(true, Ordering::SeqCst);
    assert_eq!(check(&forged).await, Err(codes::NOT_A_MEMBER));
}

#[tokio::test]
async fn keys_come_only_over_https() {
    let case = Case::new(json!({})).await;
    *case.provider.certs.lock().unwrap() = "http://keys.example/certs".into();
    let token = case.provider.token(json!({}));
    assert_eq!(case.verify(&token).await, Err(codes::PROVIDER_UNAVAILABLE));
}

/// The issuer may be on this computer, because the owner wrote it down. An
/// address the provider names may not.
#[tokio::test]
async fn keys_on_another_host_come_only_from_a_public_one() {
    let case = Case::new(json!({})).await;
    let elsewhere = case.provider.issuer.replace("127.0.0.1", "localhost");
    *case.provider.certs.lock().unwrap() = format!("{elsewhere}/certs");
    let token = case.provider.token(json!({}));
    assert_eq!(case.verify(&token).await, Err(codes::PROVIDER_UNAVAILABLE));
}

#[tokio::test]
async fn without_the_provider_nobody_new_gets_in() {
    let case = Case::new(json!({})).await;
    let token = case.provider.token(json!({}));
    case.provider.away.store(true, Ordering::SeqCst);
    assert_eq!(case.verify(&token).await, Err(codes::PROVIDER_UNAVAILABLE));

    // A description that names another issuer is somebody else's.
    let case = Case::new(json!({})).await;
    *case.provider.says.lock().unwrap() = "https://evil.example".into();
    let token = case.provider.token(json!({}));
    assert_eq!(case.verify(&token).await, Err(codes::PROVIDER_UNAVAILABLE));
}

#[test]
fn a_request_that_does_not_fit_is_refused_without_quoting_it() {
    for payload in [
        json!({"token": {"eyJhbGciOi": 1}, "audience": "a.example"}),
        json!({"token": 12345678, "audience": "a.example"}),
        json!("eyJhbGciOi"),
        Value::Null,
    ] {
        let error = parse_request::<VerifyRequest>(payload).err().unwrap();
        assert_eq!(error.code, codes::INVALID_REQUEST);
        assert!(!error.message.contains("eyJ") && !error.message.contains("1234"));
    }
}

#[test]
fn what_this_machine_shows_comes_from_its_key_and_oauth() {
    let now = chrono::Utc::now();
    let (key, nonce) = machine();
    let token = |nonce: Value| {
        let claims = b64(json!({ "nonce": nonce }).to_string());
        format!("e30.{claims}.c2ln")
    };
    let (first, newest) = (token(json!(nonce)), token(Value::Null));
    let ends = now.timestamp() + 90;
    let tokens =
        |first: Value| json!({"id_token": newest, "expires_at": ends, "first_id_token": first});
    let got = member::show(&key, tokens(json!(first)), SERVER, now).unwrap();
    let read = proof::read(&got.token, SERVER, now).unwrap();
    assert_eq!((read.first, read.newest), (&*first, &*newest));
    // Not longer than the ID token.
    assert_eq!(read.ends.timestamp(), ends);

    let refused = |tokens: Value| {
        let error = member::show(&key, tokens, SERVER, now).err().unwrap();
        assert!(!error.message.contains("e30"), "{error}");
        error.code
    };
    // The person signed in without this machine's key, or with another one.
    let another = token(json!("another"));
    for first in [Value::Null, json!(another), json!("nonsense")] {
        assert_eq!(refused(tokens(first)), codes::SIGN_IN_REQUIRED);
    }
    for odd in [json!({"id_token": "e30.a.b"}), Value::Null] {
        assert_eq!(refused(odd), codes::OAUTH_UNAVAILABLE);
    }
}

#[test]
fn only_oauth_itself_says_that_somebody_is_signed_out() {
    let said = |code: &str| {
        let error = Error::Remote {
            code: code.to_owned(),
            message: "about eyJ.a.b".to_owned(),
            stacktrace: None,
        };
        let error = member::from_oauth(&error, SERVER);
        assert!(!error.message.contains("eyJ"), "{error}");
        error
    };
    let sign_in = said("NEEDS_SIGN_IN");
    assert_eq!(sign_in.code, codes::SIGN_IN_REQUIRED);
    let command = "identity-oidc::sign_in server=team.example.com";
    assert!(sign_in.message.contains(command), "{sign_in}");
    for code in ["function_not_found", "PROVIDER_UNREACHABLE", "NOT_ALLOWED"] {
        assert_eq!(said(code).code, codes::OAUTH_UNAVAILABLE);
    }
    for code in ["UNKNOWN_TOKEN", "TOKEN_FORBIDDEN"] {
        let settings = said(code);
        assert_eq!(settings.code, codes::NOT_READY);
        let name = "identity-oidc::team.example.com";
        assert!(settings.message.contains(name), "{settings}");
    }
    let silent = member::from_oauth(&Error::Timeout, SERVER);
    assert_eq!(silent.code, codes::OAUTH_UNAVAILABLE);
}
