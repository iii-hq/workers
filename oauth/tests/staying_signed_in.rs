//! Who gets a token and how it stays fresh, by the numbers of the specification.
mod support;

use std::time::Duration;

use futures_util::future::join_all;
use oauth::error::{Trouble, codes};
use oauth::secret::Secret;
use oauth::store::{Vault, secret_name};
use serde_json::json;
use support::{APP_SECRET, StandIn, World, answer, settings, tokens};
use wiremock::ResponseTemplate;

fn refused(error: &str) -> ResponseTemplate {
    answer(
        400,
        json!({ "error": error, "error_description": "made-up" }),
    )
}

async fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..200 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn o1_a_reader_gets_the_access_token_and_its_end_only() {
    let world = World::new().await;
    world.signed_in("access", Some("refresh"), 3_600);
    let access = world.worker.token_for("email", "mail").await.unwrap();
    let access = access.unwrap();
    assert_eq!(access.token.expose(), "access");
    assert!(access.expires_at.is_some());
    let nothing = world.worker.token_for("email", "nobody").await.unwrap();
    assert!(nothing.is_none(), "null for a token that doesn't exist");
}

#[tokio::test]
async fn o2_o3_who_is_not_on_the_list_is_refused() {
    let world = World::new().await;
    world.signed_in("access", None, 3_600);
    let error = world.worker.token_for("web", "mail").await.err().unwrap();
    assert_eq!(error.code, codes::TOKEN_FORBIDDEN);
    assert!(!error.message.contains("mail"), "{error}");

    let mut empty = settings(&world.provider.uri());
    empty["tokens"]["mail"]["readers"] = json!([]);
    world.live.apply(&empty);
    assert_eq!(world.mail().await, Err(codes::TOKEN_FORBIDDEN));
}

#[tokio::test]
async fn o20_a_token_that_ends_soon_is_renewed_first() {
    let world = World::new().await;
    world.signed_in("fine", Some("r0"), 180);
    assert_eq!(world.mail().await.unwrap(), "fine");
    assert_eq!(world.provider.asked().len(), 0);

    world.signed_in("old", Some("r0"), 100);
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
    let asked = world.provider.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["grant_type"], "refresh_token");
    assert_eq!(asked[0]["refresh_token"], "r0");
    assert_eq!(asked[0]["client_secret"], APP_SECRET);
    assert!(world.changed().is_empty(), "a renewal is nobody's news");
}

#[tokio::test]
async fn o21_many_ask_one_renewal() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(200)));
    let got = join_all((0..30).map(|_| world.mail())).await;
    assert!(
        got.iter().all(|token| token.as_deref() == Ok("new")),
        "{got:?}"
    );
    assert_eq!(world.provider.asked().len(), 1);

    // A failure is shared too.
    world.signed_in("old", Some("r0"), -5);
    let slow = ResponseTemplate::new(503).set_delay(Duration::from_millis(200));
    world.provider.next(slow);
    let got = join_all((0..30).map(|_| world.mail())).await;
    assert!(
        got.iter()
            .all(|token| *token == Err(codes::PROVIDER_UNREACHABLE))
    );
    assert_eq!(world.provider.asked().len(), 2);
}

#[tokio::test]
async fn o22_a_new_renewal_token_is_saved_when_the_caller_has_given_up() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(300)));
    let gave_up = tokio::time::timeout(Duration::from_millis(100), world.mail()).await;
    assert!(gave_up.is_err());
    eventually("the new renewal token is saved", || {
        world.stored().unwrap()["held"]["refresh_token"] == "r1"
    })
    .await;
    assert_eq!(world.mail().await.unwrap(), "new");
    assert_eq!(world.provider.asked().len(), 1);
}

#[tokio::test]
async fn o23_an_ended_sign_in_is_said_once() {
    let world = World::new().await;
    // Still good for a minute, and ended all the same.
    world.signed_in("old", Some("r0"), 60);
    world.provider.next(refused("invalid_grant"));
    for _ in 0..3 {
        assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));
    }
    assert_eq!(world.changed(), ["mail"]);
    assert_eq!(world.provider.asked().len(), 1);
    let stored = world.stored().unwrap();
    assert!(stored["held"].is_null(), "no token is left: {stored}");
}

#[tokio::test]
async fn o23_a_newer_token_wins_over_a_late_refusal() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let late = refused("invalid_grant").set_delay(Duration::from_millis(300));
    world.provider.next(late);
    let (got, ()) = tokio::join!(world.mail(), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        world.signed_in("newer", Some("r9"), 3_600);
    });
    assert_eq!(got.unwrap(), "newer");
    assert!(world.changed().is_empty());
}

#[tokio::test]
async fn o24_an_outage_keeps_the_sign_in() {
    let provider = StandIn::start().await;
    let world = World::patient(provider, Duration::from_millis(400)).await;
    let slow = answer(200, tokens("late", None, 3_600)).set_delay(Duration::from_secs(3));
    for outage in [ResponseTemplate::new(503), ResponseTemplate::new(429), slow] {
        world.signed_in("left", Some("r0"), 60);
        let before = world.stored();
        world.provider.next(outage.clone());
        assert_eq!(world.mail().await.unwrap(), "left");

        world.signed_in("over", Some("r0"), -5);
        world.provider.next(outage);
        assert_eq!(world.mail().await, Err(codes::PROVIDER_UNREACHABLE));
        assert_ne!(world.stored(), before);
        assert_eq!(world.stored().unwrap()["held"]["refresh_token"], "r0");
    }
    assert!(world.mail().await.unwrap().starts_with("access-made-up"));
    assert!(world.changed().is_empty());
}

#[tokio::test]
async fn o24_another_refusal_keeps_the_sign_in_and_says_nothing_of_the_answer() {
    let world = World::new().await;
    world.signed_in("over", Some("r0"), -5);
    world.provider.next(refused("invalid_client"));
    let error = world.worker.token_for("email", "mail").await.err().unwrap();
    assert_eq!(error.code, codes::PROVIDER_REFUSED);
    assert!(!error.message.contains("made-up"), "{error}");
    assert_eq!(world.stored().unwrap()["held"]["refresh_token"], "r0");
    let settings = world.live.get();
    let look = world.worker.tokens.look(settings.token("mail").unwrap());
    assert_eq!(look.await.trouble, Some(Trouble::AppRefused));
}

#[tokio::test]
async fn o25_nothing_is_handed_out_before_it_is_saved() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), 60);
    world.vault.fail_swaps(1);
    assert_eq!(
        world.mail().await.unwrap(),
        "access-made-up-1",
        "tried again"
    );

    world.signed_in("old", Some("r0"), 60);
    world.vault.fail_swaps(1_000);
    assert_eq!(world.mail().await, Err(codes::SECRETS_UNAVAILABLE));
    assert_eq!(world.mail().await, Err(codes::SECRETS_UNAVAILABLE));
    world.vault.fail_swaps(0);
    assert_eq!(world.mail().await.unwrap(), "access-made-up-2");
    assert_eq!(
        world.stored().unwrap()["held"]["refresh_token"],
        "refresh-made-up-2"
    );
    assert_eq!(world.provider.asked().len(), 2, "renewed once each");
}

#[tokio::test]
async fn o25_it_goes_on_trying_to_save_when_nobody_asks() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), 60);
    world.vault.fail_swaps(1_000);
    assert_eq!(world.mail().await, Err(codes::SECRETS_UNAVAILABLE));
    world.vault.fail_swaps(0);
    eventually("the renewal is saved", || {
        world.stored().unwrap()["held"]["refresh_token"] == "refresh-made-up-1"
    })
    .await;
}

#[tokio::test]
async fn o26_without_secrets_calls_fail_and_work_again_with_it() {
    let world = World::new().await;
    world.signed_in("access", Some("r0"), 3_600);
    world.vault.is_down(true);
    assert_eq!(world.mail().await, Err(codes::SECRETS_UNAVAILABLE));
    world.vault.is_down(false);
    assert_eq!(world.mail().await.unwrap(), "access");
}

#[tokio::test]
async fn o27_a_sign_in_belongs_to_its_addresses_and_client_id() {
    let world = World::new().await;
    let other = StandIn::start().await;
    world.signed_in("old", Some("r0"), -5);
    let own = settings(&world.provider.uri());
    let mut client = own.clone();
    client["providers"]["google"]["client_id"] = json!("another");
    let mut place = own.clone();
    place["providers"]["google"]["issuer"] = json!(other.uri());
    for changed in [client, place] {
        world.live.apply(&changed);
        assert_eq!(world.live.problem(), None);
        assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));
    }
    assert_eq!(other.requests().await, 0);
    assert_eq!(world.provider.requests().await, 0);
    // The settings as they were: it counts again.
    world.live.apply(&own);
    let settings = world.live.get();
    let look = world.worker.tokens.look(settings.token("mail").unwrap());
    assert_eq!(look.await.trouble, None);
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
}

#[tokio::test]
async fn o28_no_redirect_is_followed_with_a_renewal_token() {
    let world = World::new().await;
    let elsewhere = StandIn::start().await;
    world.signed_in("over", Some("r0"), -5);
    let place = format!("{}/token", elsewhere.uri());
    world
        .provider
        .next(ResponseTemplate::new(308).insert_header("location", place.as_str()));
    assert_eq!(world.mail().await, Err(codes::PROVIDER_REFUSED));
    assert_eq!(elsewhere.requests().await, 0);
    assert_eq!(world.stored().unwrap()["held"]["refresh_token"], "r0");
}

#[tokio::test]
async fn an_answer_that_never_ends_is_no_answer() {
    let world = World::new().await;
    world.signed_in("over", Some("r0"), -5);
    let mut endless = tokens("big", None, 3_600);
    endless["more"] = json!("x".repeat(1024 * 1024));
    world.provider.next(answer(200, endless));
    assert_eq!(world.mail().await, Err(codes::PROVIDER_UNREACHABLE));
}

#[tokio::test]
async fn o31_a_token_gone_from_the_settings_answers_nobody_and_keeps_its_secret() {
    let world = World::new().await;
    world.signed_in("access", Some("r0"), 3_600);
    let mut fewer = settings(&world.provider.uri());
    fewer["tokens"].as_object_mut().unwrap().remove("mail");
    world.live.apply(&fewer);
    let nothing = world.worker.token_for("email", "mail").await.unwrap();
    assert!(nothing.is_none());
    assert!(world.stored().is_some());

    assert!(world.worker.remove("mail").await.unwrap());
    assert!(world.stored().is_none());
    assert_eq!(world.provider.revoked()[0]["token"], "r0");
    let error = world.worker.remove("mail").await.err().unwrap();
    assert_eq!(error.code, codes::UNKNOWN_TOKEN);
}

#[tokio::test]
async fn removing_ends_the_token_at_its_provider_and_forgets_it() {
    let world = World::new().await;
    world.signed_in("access", Some("r0"), 3_600);
    assert!(world.worker.remove("mail").await.unwrap());
    let revoked = world.provider.revoked();
    assert_eq!(revoked.len(), 1);
    assert_eq!(revoked[0]["token"], "r0");
    assert_eq!(world.changed(), ["mail"]);
    assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));

    // Signed in at another address: its token is not sent to this one.
    world.signed_in("access", Some("r1"), 3_600);
    let mut changed = settings(&world.provider.uri());
    changed["providers"]["google"]["client_id"] = json!("another");
    world.live.apply(&changed);
    assert!(!world.worker.remove("mail").await.unwrap());
    assert!(world.stored().is_none());
    assert_eq!(world.provider.revoked().len(), 1);
}

#[tokio::test]
async fn o32_a_token_without_a_person_lives_in_memory() {
    let world = World::new().await;
    let net = async || {
        let access = world.worker.token_for("tailscale", "net").await?;
        Ok::<_, oauth::error::OauthError>(access.unwrap().token.expose().to_owned())
    };
    assert_eq!(
        world.provider.asked().len(),
        0,
        "not before it is asked for"
    );
    world.provider.next(answer(200, tokens("one", None, 3_600)));
    assert_eq!(net().await.unwrap(), "one");
    assert_eq!(net().await.unwrap(), "one");
    let asked = world.provider.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["grant_type"], "client_credentials");
    assert_eq!(asked[0]["scope"], "read");
    assert_eq!(world.vault.names(), ["APP"], "nothing is stored");

    // Other rights are another token.
    let mut wider = settings(&world.provider.uri());
    wider["tokens"]["net"]["scopes"] = json!(["read", "write"]);
    world.live.apply(&wider);
    world.provider.next(answer(200, tokens("two", None, 100)));
    assert_eq!(net().await.unwrap(), "two");
    // It ends within two minutes, so the next one who asks gets a new one; an outage meanwhile changes nothing.
    world.provider.next(ResponseTemplate::new(503));
    assert_eq!(net().await.unwrap(), "two");
    world
        .provider
        .next(answer(200, tokens("three", None, 3_600)));
    assert_eq!(net().await.unwrap(), "three");
}

#[tokio::test]
async fn the_app_secret_is_asked_for_and_missed_by_name() {
    let world = World::new().await;
    world.vault.delete("APP").await.unwrap();
    let error = world.worker.token_for("tailscale", "net").await;
    let error = error.err().unwrap();
    assert_eq!(error.code, codes::APP_SECRET_MISSING);
    assert!(error.message.contains("client_secret"), "{error}");
}

#[tokio::test]
async fn what_somebody_else_wrote_there_is_no_sign_in() {
    let world = World::new().await;
    for text in ["", "not json", "{\"version\":9}", "{\"version\":1}"] {
        world.vault.put(&secret_name("mail"), text);
        assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN), "{text}");
    }
    let swapped = world
        .vault
        .swap(&secret_name("mail"), None, &Secret::new("x"))
        .await;
    assert_eq!(swapped, Ok(false));
}

#[tokio::test]
async fn o24_a_slow_provider_costs_two_seconds_while_the_token_counts() {
    let world = World::new().await;
    world.signed_in("left", Some("r0"), 60);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world.provider.next(slow.set_delay(Duration::from_secs(4)));
    let start = std::time::Instant::now();
    assert_eq!(world.mail().await.unwrap(), "left");
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "`email` waits five seconds"
    );
    let settings = world.live.get();
    let look = world.worker.tokens.look(settings.token("mail").unwrap());
    let look = tokio::time::timeout(Duration::from_millis(500), look).await;
    assert!(look.is_ok(), "the list doesn't wait for the provider");
    // The renewal went on.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(world.mail().await.unwrap(), "new");
    assert_eq!(world.provider.asked().len(), 1);
}

#[tokio::test]
async fn nobody_gets_a_token_that_ends_while_they_wait() {
    // Good enough when the renewal begins, and not two seconds later.
    let world = World::new().await;
    world.signed_in("left", Some("r0"), 12);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world.provider.next(slow.set_delay(Duration::from_secs(3)));
    assert_eq!(world.mail().await.unwrap(), "new");

    // The new one is over before it is saved.
    world.signed_in("old", Some("r1"), -5);
    let brief = answer(200, tokens("brief", Some("r2"), 1));
    world.provider.next(brief);
    world.vault.fail_swaps(3);
    assert_eq!(world.mail().await, Err(codes::PROVIDER_UNREACHABLE));
    assert_eq!(world.stored().unwrap()["held"]["refresh_token"], "r2");
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
    assert_eq!(world.provider.asked()[2]["refresh_token"], "r2");
}

#[tokio::test]
async fn o27_no_token_is_handed_out_for_settings_that_changed_meanwhile() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(400)));
    let other = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut settings = support::settings(&world.provider.uri());
        settings["providers"]["google"]["client_id"] = json!("another app");
        world.live.apply(&settings);
    };
    let (mail, ()) = tokio::join!(world.mail(), other);
    assert_eq!(mail, Err(codes::NEEDS_SIGN_IN));
}

#[tokio::test]
async fn o22_nothing_is_renewed_while_the_worker_stops_and_what_runs_is_saved() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(400)));
    let stop = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        world.worker.tokens.farewell().await;
        assert_eq!(world.stored().unwrap()["held"]["refresh_token"], "r1");
    };
    let (mail, ()) = tokio::join!(world.mail(), stop);
    assert_eq!(mail.unwrap(), "new");
    world.signed_in("over", Some("r1"), -5);
    assert_eq!(world.mail().await, Err(codes::PROVIDER_UNREACHABLE));
    assert_eq!(world.provider.asked().len(), 1);
}

#[tokio::test]
async fn o23_the_person_has_to_do_something_at_the_provider() {
    let world = World::new().await;
    world.signed_in("over", Some("r0"), -5);
    world.provider.next(refused("interaction_required"));
    assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));
    assert_eq!(world.changed(), ["mail"]);
}

#[tokio::test]
async fn a_refused_app_is_told_from_an_answer_nobody_understands() {
    let world = World::new().await;
    let words = json!({ "message": "API token invalid" });
    world.provider.next(answer(401, words));
    let settings = world.live.get();
    let net = world.worker.token_for("tailscale", "net").await;
    assert_eq!(net.err().unwrap().code, codes::PROVIDER_REFUSED);
    let look = world.worker.tokens.look(settings.token("net").unwrap());
    assert_eq!(look.await.trouble, Some(Trouble::AppRefused));
}

#[tokio::test]
async fn o30_without_settings_that_hold_nobody_is_told_there_is_no_token() {
    let world = World::new().await;
    let live = std::sync::Arc::new(oauth::config::Live::default());
    let worker = oauth::worker::Worker::new(
        live.clone(),
        world.vault.clone(),
        oauth::provider::ProviderClient::new(Duration::from_secs(1)),
        std::sync::Arc::new(|_: &str| {}),
    );
    assert!(worker.token_for("email", "mail").await.unwrap().is_none());
    live.apply(&json!({ "providers": 1 }));
    let error = worker.token_for("email", "mail").await.err().unwrap();
    assert_eq!(error.code, codes::SETTINGS_INVALID);
}

#[tokio::test]
async fn o27_a_slow_renewal_for_the_old_settings_hands_nobody_else_its_token() {
    let world = World::new().await;
    world.signed_in("left", Some("r0"), 60);
    let slow = answer(200, tokens("new", Some("r1"), 3_600));
    world.provider.next(slow.set_delay(Duration::from_secs(4)));
    let later = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut settings = settings(&world.provider.uri());
        settings["providers"]["google"]["client_id"] = json!("another app");
        world.live.apply(&settings);
        world.mail().await
    };
    let (_, later) = tokio::join!(world.mail(), later);
    assert_eq!(later, Err(codes::NEEDS_SIGN_IN));
}
