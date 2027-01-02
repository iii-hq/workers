//! ID tokens: who gets one, how long one counts, the key a sign-in ties one to, and that the access token goes its own
//! way.
mod support;

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oauth::bound::Bound;
use oauth::error::codes;
use oauth::secret::Secret;
use oauth::sign_in::SignInState;
use oauth::store::{Held, Record, secret_name};
use oauth::tokens::unix_now;
use serde_json::{Value, json};
use support::{Browser, World, answer, part, tokens};

const TEAM: &str = "identity-oidc::team.example:8443";
const READER: &str = "identity-oidc";
const KEY: &str = "MCowBQYDK2VwAyEAmade-up-public-key";
const HERE: &str = "http://127.0.0.1:3111";

/// One that ends in so many seconds. `who` tells them apart.
fn id_token(who: &str, ends_in: i64) -> String {
    let claims = json!({ "sub": who, "exp": unix_now() + ends_in }).to_string();
    format!("e30.{}.c2ln", URL_SAFE_NO_PAD.encode(claims))
}

/// A token answer with an ID token.
fn with_id(access: &str, id_token: &str) -> Value {
    let mut answer = tokens(access, Some("next-refresh"), 3_600);
    answer["id_token"] = json!(id_token);
    answer
}

async fn world() -> World {
    let world = World::new().await;
    let mut settings = support::settings(&world.provider.uri());
    settings["providers"]["team"] =
        json!({ "issuer": world.provider.uri(), "client_id": "team-app" });
    settings["tokens"][TEAM] =
        json!({ "provider": "team", "scopes": ["openid"], "readers": [READER] });
    world.live.apply(&settings);
    assert_eq!(world.live.problem(), None);
    world
}

/// A sign-in for the team whose access token lasts an hour.
fn signed_in(world: &World, refresh: Option<&str>, id_token: Option<&str>) {
    let settings = world.live.get();
    let token = settings.token(TEAM).unwrap();
    let mut given = json!({
        "access_token": "access",
        "expires_at": unix_now() + 3_600,
        "rights": ["openid"],
        "worked_at": unix_now(),
    });
    if let Some(refresh) = refresh {
        given["refresh_token"] = json!(refresh);
    }
    if let Some(id_token) = id_token {
        let claims = id_token.split('.').nth(1).unwrap();
        let claims = URL_SAFE_NO_PAD.decode(claims).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        given["id_token"] = json!({ "token": id_token, "expires_at": claims["exp"] });
    }
    let held: Held = serde_json::from_value(given).unwrap();
    let text = Record::new(token, held).text();
    world.vault.put(&secret_name(TEAM), text.expose());
}

/// The ID token its reader gets, or the code it is refused with.
async fn get(world: &World) -> Result<String, &'static str> {
    match world.worker.id_token_for(READER, TEAM).await {
        Ok(own) => Ok(own.newest.token.expose().to_owned()),
        Err(error) => Err(error.code),
    }
}

async fn access(world: &World) -> Result<Option<Secret>, &'static str> {
    let access = world.worker.token_for(READER, TEAM).await;
    access
        .map(|access| access.map(|access| access.token))
        .map_err(|error| error.code)
}

#[tokio::test]
async fn one_that_counts_is_handed_out_with_its_own_end() {
    let world = world().await;
    let own = id_token("ana", 900);
    signed_in(&world, Some("refresh"), Some(&own));
    let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
    assert_eq!(got.newest.token.expose(), own);
    assert_eq!(got.first, None, "no key, no first one");
    let left = got.newest.expires_at - unix_now();
    assert!((880..=900).contains(&left), "{left}");
    assert!(world.provider.asked().is_empty(), "nothing to renew");
}

#[tokio::test]
async fn one_that_ends_is_renewed_though_the_access_token_still_counts() {
    let world = world().await;
    signed_in(&world, Some("refresh"), Some(&id_token("old", 60)));
    let new = id_token("new", 3_600);
    world.provider.next(answer(200, with_id("access-2", &new)));
    assert_eq!(get(&world).await, Ok(new.clone()));
    assert_eq!(get(&world).await, Ok(new));
    assert_eq!(world.provider.asked().len(), 1);
    assert_eq!(world.provider.asked()[0]["refresh_token"], "refresh");
    // What came with it is saved too: the old renewal token may be used up.
    assert!(access(&world).await.unwrap().unwrap().is("access-2"));
}

#[tokio::test]
async fn without_a_new_one_the_old_one_counts_to_its_end_and_no_longer() {
    let world = world().await;
    let old = id_token("old", 60);
    signed_in(&world, Some("refresh"), Some(&old));
    // The stand-in's own answers have no ID token.
    assert_eq!(get(&world).await, Ok(old.clone()));
    assert_eq!(get(&world).await, Ok(old));
    assert_eq!(world.provider.asked().len(), 1, "asked for it once");

    let world = self::world().await;
    signed_in(&world, Some("refresh"), Some(&id_token("old", -1)));
    for _ in 0..3 {
        assert_eq!(get(&world).await, Err(codes::NEEDS_SIGN_IN));
    }
    assert_eq!(world.provider.asked().len(), 1);
    // The sign-in goes on for the access token, and nobody is told that it ended.
    assert!(access(&world).await.unwrap().is_some());
    assert!(world.changed().is_empty());
}

#[tokio::test]
async fn without_a_renewal_token_it_ends_alone() {
    let world = world().await;
    signed_in(&world, None, Some(&id_token("old", -1)));
    assert_eq!(get(&world).await, Err(codes::NEEDS_SIGN_IN));
    assert!(access(&world).await.unwrap().unwrap().is("access"));
}

#[tokio::test]
async fn an_unreachable_provider_ends_nothing() {
    let world = world().await;
    let old = id_token("old", 60);
    signed_in(&world, Some("refresh"), Some(&old));
    world.provider.next(answer(503, json!({})));
    assert_eq!(get(&world).await, Ok(old));
    signed_in(&world, Some("refresh"), Some(&id_token("old", -1)));
    world.provider.next(answer(503, json!({})));
    assert_eq!(get(&world).await, Err(codes::PROVIDER_UNREACHABLE));
    let new = id_token("new", 3_600);
    world.provider.next(answer(200, with_id("access-2", &new)));
    assert_eq!(get(&world).await, Ok(new));
}

#[tokio::test]
async fn a_slow_provider_costs_two_seconds_while_it_counts() {
    let world = world().await;
    let old = id_token("old", 60);
    signed_in(&world, Some("r0"), Some(&old));
    let new = id_token("new", 3_600);
    let slow = answer(200, with_id("access-2", &new));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(3_500)));
    let started = Instant::now();
    assert_eq!(get(&world).await.unwrap(), old);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(3),
        "{took:?}"
    );
    // The renewal goes on, and the next one who asks waits for the same.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(get(&world).await.unwrap(), new);
    assert_eq!(world.provider.asked().len(), 1);

    // One that ends while they wait is handed to nobody.
    signed_in(&world, Some("r1"), Some(&id_token("over", 5)));
    let newest = id_token("newest", 3_600);
    let slow = answer(200, with_id("access-3", &newest));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(2_500)));
    assert_eq!(get(&world).await.unwrap(), newest);
}

#[tokio::test]
async fn a_person_the_provider_throws_out_is_out() {
    let world = world().await;
    signed_in(&world, Some("refresh"), Some(&id_token("old", 60)));
    let gone = json!({ "error": "invalid_grant" });
    world.provider.next(answer(400, gone));
    assert_eq!(get(&world).await, Err(codes::NEEDS_SIGN_IN));
    assert_eq!(access(&world).await.err(), Some(codes::NEEDS_SIGN_IN));
    assert_eq!(world.changed(), [TEAM]);
}

#[tokio::test]
async fn only_its_readers_and_only_with_openid() {
    let world = world().await;
    signed_in(&world, Some("refresh"), Some(&id_token("ana", 900)));
    world.signed_in("access", Some("refresh"), 3_600);
    for (reader, name, code) in [
        ("email", TEAM, codes::TOKEN_FORBIDDEN),
        (READER, "mail", codes::TOKEN_FORBIDDEN),
        ("email", "mail", codes::INVALID_REQUEST),
        ("tailscale", "net", codes::INVALID_REQUEST),
        (READER, "unknown", codes::UNKNOWN_TOKEN),
    ] {
        let refused = world.worker.id_token_for(reader, name).await;
        assert_eq!(refused.unwrap_err().code, code, "{reader} {name}");
        let refused = world.worker.start_bound(reader, name, KEY, HERE).await;
        assert_eq!(refused.err().unwrap().code, code, "{reader} {name}");
    }
}

#[tokio::test]
async fn one_nobody_asked_for_is_not_kept() {
    let world = world().await;
    world.signed_in("old", Some("refresh"), 60);
    let sent = id_token("ana", 3_600);
    world.provider.next(answer(200, with_id("access-2", &sent)));
    assert_eq!(world.mail().await.unwrap(), "access-2");
    assert!(world.stored().unwrap()["held"].get("id_token").is_none());
}

/// Signs in with `key`. The provider's ID token carries what `claims` makes of the `nonce` it was sent. The page at the
/// end, and that token.
async fn sign_in(world: &World, key: &str, claims: impl Fn(&str) -> Value) -> (String, String) {
    let begun = world.worker.start_bound(READER, TEAM, key, HERE).await;
    let mut browser = Browser::default();
    let address = browser.open(&world.worker, &begun.unwrap().url).unwrap();
    let mut all = json!({
        "iss": world.provider.uri(), "aud": "team-app", "sub": "ana",
        "exp": unix_now() + 3_600,
    });
    let more = claims(&part(&address, "nonce"));
    all.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let sent = format!("e30.{}.c2ln", URL_SAFE_NO_PAD.encode(all.to_string()));
    let given = with_id("access-1", &sent);
    world.provider.next(answer(200, given));
    let query = [("state", part(&address, "state")), ("code", "c".into())];
    let query = query
        .each_ref()
        .map(|(name, value)| (*name, value.as_str()));
    let page = browser.come_back_to(&world.worker, "team", &query).await;
    (page, sent)
}

#[tokio::test]
async fn the_first_one_carries_the_key_and_stays_as_long_as_the_sign_in() {
    let world = world().await;
    // With a minute left it is renewed at the next call.
    let short = |nonce: &str| json!({ "nonce": nonce, "exp": unix_now() + 60 });
    let (page, first) = sign_in(&world, KEY, short).await;
    assert!(page.contains("Signed in"), "{page}");
    assert_eq!(world.changed(), [TEAM]);

    // A renewal without a nonce, and then one without an ID token.
    let new = id_token("ana", 100);
    world.provider.next(answer(200, with_id("access-2", &new)));
    for _ in 0..2 {
        let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
        assert_eq!(got.newest.token.expose(), new);
        assert_eq!(got.first.unwrap().expose(), first);
    }

    // Another key: the old tie is gone.
    let bound = |nonce: &str| json!({ "nonce": nonce });
    let (_, second) = sign_in(&world, &format!("{KEY}2"), bound).await;
    let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
    assert_eq!(got.first.unwrap().expose(), second);
    assert_eq!(got.newest.token.expose(), second);
}

#[tokio::test]
async fn the_first_one_stays_after_its_own_end() {
    let world = world().await;
    let ends_now = |nonce: &str| json!({ "nonce": nonce, "exp": unix_now() + 2 });
    let (_, first) = sign_in(&world, KEY, ends_now).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let new = id_token("ana", 3_600);
    world.provider.next(answer(200, with_id("access-2", &new)));
    let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
    assert_eq!(got.first.unwrap().expose(), first);
    assert_eq!(got.newest.token.expose(), new);
}

#[tokio::test]
async fn one_with_another_nonce_or_none_changes_nothing() {
    let world = world().await;
    let (_, first) = sign_in(&world, KEY, |nonce| json!({ "nonce": nonce })).await;
    let of_another_key = Bound::new(READER, &format!("{KEY}2")).unwrap().nonce;
    let stored = world.vault.has(&secret_name(TEAM));
    for claims in [
        json!({ "nonce": "another" }),
        json!({}),
        json!({ "nonce": KEY }),
        json!({ "nonce": of_another_key }),
    ] {
        let (page, _) = sign_in(&world, KEY, |_| claims.clone()).await;
        assert!(page.contains("The sign-in did not work"), "{claims}");
        let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
        assert_eq!(got.first.unwrap().expose(), first, "{claims}");
        assert_eq!(
            world.vault.has(&secret_name(TEAM)),
            stored,
            "nothing is kept"
        );
    }
    let foreign = |nonce: &str| json!({ "nonce": nonce, "aud": "another-app" });
    let (page, _) = sign_in(&world, KEY, foreign).await;
    assert!(page.contains("The sign-in did not work"));
}

#[tokio::test]
async fn a_sign_in_the_person_starts_has_no_key() {
    let world = world().await;
    sign_in(&world, KEY, |nonce| json!({ "nonce": nonce })).await;
    let begun = world.worker.start(TEAM, HERE).await.unwrap();
    let mut browser = Browser::default();
    let address = browser.open(&world.worker, &begun.url).unwrap();
    assert!(!address.query().unwrap().contains("nonce="));
    let sent = id_token("ana", 3_600);
    world.provider.next(answer(200, with_id("access-2", &sent)));
    let state = part(&address, "state");
    let query = [("state", state.as_str()), ("code", "c")];
    browser.come_back_to(&world.worker, "team", &query).await;
    let got = world.worker.id_token_for(READER, TEAM).await.unwrap();
    assert_eq!(
        (got.newest.token.expose(), got.first),
        (sent.as_str(), None)
    );
}

#[tokio::test]
async fn a_worker_gives_a_key_as_text() {
    let world = world().await;
    let refused = world.worker.start_bound(READER, TEAM, "short", HERE).await;
    assert_eq!(refused.err().unwrap().code, codes::INVALID_REQUEST);
}

#[tokio::test]
async fn only_the_worker_that_started_it_learns_how_it_stands() {
    let world = world().await;
    let begin = async || world.worker.start_bound(READER, TEAM, KEY, HERE).await;
    let first = begin().await.unwrap().id;
    let state = |reader: &str, id: &str| {
        let standing = world.worker.standing_for(reader, id);
        standing.map(|standing| standing.state)
    };
    assert_eq!(state(READER, &first), Ok(SignInState::Waiting));
    let other = state("email", &first).unwrap_err();
    assert_eq!(other.code, codes::UNKNOWN_SIGN_IN);
    // One at a time.
    let second = begin().await.unwrap().id;
    assert_eq!(state(READER, &first), Ok(SignInState::Replaced));
    assert_eq!(state(READER, &second), Ok(SignInState::Waiting));
    // The person's own is no worker's.
    let persons = world.worker.start("mail", HERE).await.unwrap().id;
    let none = state(READER, &persons).unwrap_err();
    assert_eq!(none.code, codes::UNKNOWN_SIGN_IN);
    assert_eq!(state(READER, &second), Ok(SignInState::Waiting));
}
