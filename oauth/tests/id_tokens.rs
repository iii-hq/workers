//! ID tokens: who gets one, how long one counts, and that the access token goes its own way.
mod support;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oauth::error::codes;
use oauth::secret::Secret;
use oauth::store::{Held, Record, secret_name};
use oauth::tokens::unix_now;
use serde_json::{Value, json};
use support::{World, answer, tokens};

const TEAM: &str = "identity-oidc::team.example:8443";
const READER: &str = "identity-oidc";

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
        Ok(id_token) => Ok(id_token.token.expose().to_owned()),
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
    assert_eq!(got.token.expose(), own);
    let left = got.expires_at - unix_now();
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
