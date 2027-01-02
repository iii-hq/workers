//! Signing in, by the numbers of the specification: a stand-in provider, a vault in memory, and a browser.
mod support;

use std::time::Duration;

use oauth::error::codes;
use oauth::pages::Ending;
use oauth::sign_in::SignInState;
use oauth::store::secret_name;
use oauth::tokens::unix_now;
use oauth::worker::Begun;
use oauth2::{PkceCodeChallenge, PkceCodeVerifier};
use serde_json::json;
use support::{APP_SECRET, Browser, MARK, StandIn, World, answer, part, settings, tokens};
use url::Url;
use wiremock::ResponseTemplate;

/// Starts a sign-in for `mail` and opens it in a browser.
/// Where the browser finds the http worker.
const HERE: &str = "http://127.0.0.1:3111";

async fn at_the_provider(world: &World) -> (Begun, Browser, Url) {
    let begun = world.worker.start("mail", HERE).await.unwrap();
    let mut browser = Browser::default();
    let address = browser.open(&world.worker, &begun.url).unwrap();
    (begun, browser, address)
}

fn shows(page: &str, ending: Ending) -> bool {
    page.contains(&format!("<p>{}</p>", ending.texts().1))
}

fn stands(world: &World, begun: &Begun) -> SignInState {
    world.worker.standing(&begun.id).unwrap().state
}

#[tokio::test]
async fn a_person_signs_in_and_the_reader_gets_a_token() {
    let world = World::new().await;
    assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));
    let (begun, mut browser, address) = at_the_provider(&world).await;
    assert!(begun.url.starts_with("http://127.0.0.1:3111/oauth/start/"));
    assert_eq!(stands(&world, &begun), SignInState::Waiting);
    let state = part(&address, "state");
    let page = browser
        .come_back(
            &world.worker,
            &[("state", &state), ("code", "code-made-up")],
        )
        .await;
    assert!(shows(&page, Ending::Done), "{page}");
    assert_eq!(stands(&world, &begun), SignInState::Done);
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
    assert_eq!(world.changed(), ["mail"]);
    assert_eq!(world.provider.asked().len(), 1);
}

#[tokio::test]
async fn o9_another_browser_cannot_come_back() {
    let world = World::new().await;
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    let back = [("state", state.as_str()), ("code", "c")];
    assert!(browser.open(&world.worker, &begun.url).is_none(), "once");

    let page = Browser::default().come_back(&world.worker, &back).await;
    assert!(shows(&page, Ending::Unknown), "{page}");
    assert_eq!(world.provider.asked().len(), 0);
    assert_eq!(stands(&world, &begun), SignInState::Waiting);

    let page = browser.come_back(&world.worker, &back).await;
    assert!(shows(&page, Ending::Done), "{page}");
}

#[tokio::test]
async fn o10_the_code_goes_with_its_verifier_and_the_secret() {
    let world = World::new().await;
    let (_, mut browser, address) = at_the_provider(&world).await;
    assert_eq!(part(&address, "code_challenge_method"), "S256");
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    let asked = world.provider.asked();
    let verifier = PkceCodeVerifier::new(asked[0]["code_verifier"].clone());
    assert_eq!(
        PkceCodeChallenge::from_code_verifier_sha256(&verifier).as_str(),
        part(&address, "code_challenge")
    );
    assert_eq!(asked[0]["client_secret"], APP_SECRET);
    assert_eq!(asked[0]["grant_type"], "authorization_code");
}

#[tokio::test]
async fn o10_a_provider_without_s256_is_refused() {
    let provider =
        StandIn::described(json!({ "code_challenge_methods_supported": ["plain"] })).await;
    let world = World::with(provider).await;
    let error = world.worker.start("mail", HERE).await.err().unwrap();
    assert_eq!(error.code, codes::PROVIDER_REFUSED);
    assert!(error.message.contains("PKCE"), "{error}");
}

#[tokio::test]
async fn o12_the_return_address_is_the_providers_own_and_the_same_twice() {
    let world = World::new().await;
    let (_, mut browser, address) = at_the_provider(&world).await;
    let own = "http://127.0.0.1:3111/oauth/callback/google";
    assert_eq!(part(&address, "redirect_uri"), own);
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert_eq!(world.provider.asked()[0]["redirect_uri"], own);
}

#[tokio::test]
async fn o13_the_way_back_names_the_right_issuer() {
    let promise = json!({ "authorization_response_iss_parameter_supported": true });
    let world = World::with(StandIn::described(promise).await).await;
    let issuer = world.provider.uri();
    for (iss, ending) in [
        (None, Ending::Failed),
        (Some("https://evil.example"), Ending::Failed),
        (Some(issuer.as_str()), Ending::Done),
    ] {
        let (begun, mut browser, address) = at_the_provider(&world).await;
        let state = part(&address, "state");
        let mut query = vec![("state", state.as_str()), ("code", "c")];
        query.extend(iss.map(|iss| ("iss", iss)));
        let page = browser.come_back(&world.worker, &query).await;
        assert!(shows(&page, ending), "{iss:?}: {page}");
        if ending == Ending::Failed {
            assert_eq!(world.provider.asked().len(), 0, "{iss:?}");
            let standing = world.worker.standing(&begun.id).unwrap();
            assert_eq!(standing.trouble.unwrap().reason(), "wrong_issuer");
        }
    }
}

#[tokio::test]
async fn o13_a_description_of_another_issuer_is_refused() {
    let world =
        World::with(StandIn::described(json!({ "issuer": "https://evil.example" })).await).await;
    let error = world.worker.start("mail", HERE).await.err().unwrap();
    assert_eq!(error.code, codes::PROVIDER_REFUSED);
}

#[tokio::test]
async fn o14_o17_a_sign_in_that_fails_leaves_the_old_token() {
    let world = World::new().await;
    world.signed_in("old", Some("old-refresh"), 3_600);
    let before = world.stored();

    let declined = [("error", "access_denied")];
    let error = [("error", "server_error"), ("error_description", "made-up")];
    let both = [("error", "access_denied"), ("code", "c")];
    let nothing: [(&str, &str); 0] = [];
    for (query, state) in [
        (&declined[..], SignInState::Declined),
        (&error[..], SignInState::Failed),
        (&both[..], SignInState::Failed),
        (&nothing[..], SignInState::Failed),
    ] {
        let (begun, mut browser, address) = at_the_provider(&world).await;
        let own = part(&address, "state");
        let mut query = query.to_vec();
        query.push(("state", &own));
        let page = browser.come_back(&world.worker, &query).await;
        assert!(!page.contains(MARK), "O19: {page}");
        assert_eq!(stands(&world, &begun), state);
    }
    assert_eq!(world.provider.asked().len(), 0);

    // The provider refuses the code.
    world
        .provider
        .next(answer(400, json!({ "error": "invalid_grant" })));
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert_eq!(stands(&world, &begun), SignInState::Failed);

    assert_eq!(world.stored(), before);
    assert_eq!(world.mail().await.unwrap(), "old");
    assert!(world.changed().is_empty());
}

#[tokio::test]
async fn o15_the_code_is_traded_once_and_only_for_a_bearer_token() {
    let world = World::new().await;
    let (_, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    let back = [("state", state.as_str()), ("code", "c")];
    browser.come_back(&world.worker, &back).await;
    let page = browser.come_back(&world.worker, &back).await;
    assert!(shows(&page, Ending::Unknown), "{page}");
    assert_eq!(world.provider.asked().len(), 1);

    let mut mac = tokens("mac", None, 3_600);
    mac["token_type"] = json!("mac");
    world.provider.next(answer(200, mac));
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    let standing = world.worker.standing(&begun.id).unwrap();
    assert_eq!(standing.trouble.unwrap().reason(), "not_a_bearer_token");
    assert_eq!(world.mail().await.unwrap(), "access-made-up-1");
}

#[tokio::test]
async fn o16_fewer_rights_are_kept_and_named() {
    let world = World::new().await;
    let mut less = tokens("less", Some("r"), 3_600);
    less["scope"] = json!("mail");
    world.provider.next(answer(200, less));
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    let page = browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert!(shows(&page, Ending::DoneWithLess), "{page}");
    assert_eq!(world.worker.standing(&begun.id).unwrap().missing, ["files"]);
    assert_eq!(world.mail().await.unwrap(), "less");
}

#[tokio::test]
async fn o17_a_sign_in_cancelled_during_the_exchange_changes_nothing() {
    let world = World::new().await;
    world.signed_in("old", Some("old-refresh"), 3_600);
    let slow = answer(200, tokens("new", Some("r"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(500)));
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    let query = [("state", state.as_str()), ("code", "c")];
    let (page, ()) = tokio::join!(browser.come_back(&world.worker, &query), async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(stands(&world, &begun), SignInState::Finishing);
        let standing = world.worker.cancel(&begun.id).unwrap();
        assert_eq!(standing.state, SignInState::Cancelled);
    });
    assert!(shows(&page, Ending::Stopped), "{page}");
    assert_eq!(world.mail().await.unwrap(), "old");
    assert_eq!(stands(&world, &begun), SignInState::Cancelled);
}

#[tokio::test]
async fn a_removal_ends_a_sign_in_that_waits_to_be_saved() {
    let world = World::new().await;
    world.signed_in("old", Some("r0"), -5);
    let (begun, mut browser, address) = at_the_provider(&world).await;
    // A renewal has the token's turn, and the code is traded meanwhile.
    let slow = answer(200, tokens("renewed", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(800)));
    let state = part(&address, "state");
    let query = [("state", state.as_str()), ("code", "c")];
    let back = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        browser.come_back(&world.worker, &query).await
    };
    let removal = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(world.provider.asked().len(), 2, "the code is traded");
        world.worker.remove("mail").await.unwrap();
    };
    let (_, page, ()) = tokio::join!(world.mail(), back, removal);
    assert!(shows(&page, Ending::Stopped), "{page}");
    assert_eq!(stands(&world, &begun), SignInState::Cancelled);
    assert_eq!(world.stored(), None);
    assert_eq!(world.mail().await, Err(codes::NEEDS_SIGN_IN));
}

/// The code is traded while a renewal has the token's turn, which takes over two seconds.
async fn saved_late(world: &World, meanwhile: impl Future<Output = ()>) -> (SignInState, String) {
    world.signed_in("old", Some("r0"), -5);
    let (begun, mut browser, address) = at_the_provider(world).await;
    let slow = answer(200, tokens("renewed", Some("r1"), 3_600));
    world
        .provider
        .next(slow.set_delay(Duration::from_millis(2_500)));
    let state = part(&address, "state");
    let query = [("state", state.as_str()), ("code", "c")];
    let back = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        browser.come_back(&world.worker, &query).await
    };
    let _ = tokio::join!(world.mail(), back, async {
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert_eq!(world.provider.asked().len(), 2, "the code is traded");
        meanwhile.await;
    });
    let standing = world.worker.standing(&begun.id).unwrap();
    let reason = standing.trouble.map(|trouble| trouble.reason().to_owned());
    (standing.state, reason.unwrap_or_default())
}

#[tokio::test]
async fn a_token_ends_as_long_after_its_answer_as_the_provider_says() {
    let world = World::new().await;
    let before = unix_now();
    let (state, _) = saved_late(&world, async {}).await;
    assert_eq!(state, SignInState::Done);
    let ends = world.stored().unwrap()["held"]["expires_at"].as_i64();
    // The code was traded within the first second.
    let latest = before + 3_600 + 1;
    assert!(ends.unwrap() <= latest, "{ends:?} is after {latest}");
}

#[tokio::test]
async fn o27_settings_changed_while_a_sign_in_waits_to_be_saved_end_it() {
    let world = World::new().await;
    let mut changed = settings(&world.provider.uri());
    changed["providers"]["google"]["client_id"] = json!("another");
    let change = async { world.live.apply(&changed) };
    let (state, reason) = saved_late(&world, change).await;
    assert_eq!((state, &*reason), (SignInState::Failed, "settings_changed"));
    let stored = world.stored().unwrap().to_string();
    assert!(!stored.contains(&format!("access-{MARK}")), "it was kept");
}

#[tokio::test]
async fn o18_a_second_start_ends_the_first() {
    let world = World::new().await;
    let (first, mut browser, address) = at_the_provider(&world).await;
    let (second, _, _) = at_the_provider(&world).await;
    assert_eq!(stands(&world, &first), SignInState::Replaced);
    assert_eq!(stands(&world, &second), SignInState::Waiting);
    let state = part(&address, "state");
    let page = browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert!(shows(&page, Ending::Unknown), "{page}");
    assert_eq!(world.provider.asked().len(), 0);
}

#[tokio::test]
async fn o27_settings_changed_during_a_sign_in_end_it() {
    let world = World::new().await;
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let mut changed = settings(&world.provider.uri());
    changed["providers"]["google"]["client_id"] = json!("another");
    world.live.apply(&changed);
    let state = part(&address, "state");
    let page = browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert!(shows(&page, Ending::Failed), "{page}");
    assert_eq!(world.provider.asked().len(), 0, "the code went nowhere");
    let standing = world.worker.standing(&begun.id).unwrap();
    assert_eq!(standing.trouble.unwrap().reason(), "settings_changed");
}

#[tokio::test]
async fn o25_a_sign_in_that_cannot_be_saved_is_tried_again() {
    let world = World::new().await;
    world.vault.fail_swaps(2);
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert_eq!(stands(&world, &begun), SignInState::Done);
    assert!(world.vault.has(&secret_name("mail")).is_some());
}

#[tokio::test]
async fn o28_no_redirect_is_followed_with_a_code() {
    let world = World::new().await;
    let elsewhere = StandIn::start().await;
    world.provider.next(
        ResponseTemplate::new(307)
            .insert_header("location", format!("{}/token", elsewhere.uri()).as_str()),
    );
    let (begun, mut browser, address) = at_the_provider(&world).await;
    let state = part(&address, "state");
    browser
        .come_back(&world.worker, &[("state", &state), ("code", "c")])
        .await;
    assert_eq!(stands(&world, &begun), SignInState::Failed);
    assert_eq!(elsewhere.requests().await, 0);
}

#[tokio::test]
async fn what_needs_no_sign_in_or_does_not_exist_starts_none() {
    let world = World::new().await;
    for (token, code) in [
        ("net", codes::INVALID_REQUEST),
        ("nobody", codes::UNKNOWN_TOKEN),
    ] {
        let error = world.worker.start(token, HERE).await.err().unwrap();
        assert_eq!(error.code, code, "{token}");
    }
    world.vault.is_down(true);
    let error = world.worker.start("mail", HERE).await.err().unwrap();
    assert_eq!(error.code, codes::SECRETS_UNAVAILABLE, "O26");
}
