use super::*;
use crate::config::Settings;
use serde_json::json;

fn token(name: &str) -> Arc<Token> {
    let settings = Settings::parse(&json!({
        "providers": {
            "google": { "issuer": "https://accounts.google.com", "client_id": "app" }
        },
        "tokens": { name: { "provider": "google" } }
    }))
    .unwrap();
    settings.token(name).unwrap().clone()
}

fn begin(all: &SignIns, now: Instant, name: &str, state: &str) -> Started {
    let handshake = Handshake {
        token: token(name),
        endpoints: Endpoints {
            issuer: None,
            names_itself: false,
            authorize: None,
            token: Url::parse("https://as.example/token").unwrap(),
            revoke: None,
            no_pkce: false,
            secret_in_form: true,
        },
        redirect: RedirectUrl::new("http://127.0.0.1:3111/oauth/callback/google".into()).unwrap(),
        state: Secret::new(state),
        verifier: Secret::new("v"),
        bound: None,
    };
    all.begin(now, Url::parse("https://as.example/a").unwrap(), handshake)
}

fn state(all: &SignIns, now: Instant, id: &str) -> SignInState {
    all.standing(now, id).unwrap().state
}

#[test]
fn o9_the_way_back_works_only_in_the_browser_that_opened_the_link() {
    let (all, now) = (SignIns::default(), Instant::now());
    let started = begin(&all, now, "t", "s1");
    assert!(
        all.come_back(now, "google", "s1", |_| Some("guess".into()))
            .is_none(),
        "the link was never opened"
    );
    let opened = all.open(now, started.link.expose()).unwrap();
    assert!(all.open(now, started.link.expose()).is_none(), "once");
    assert!(all.come_back(now, "google", "s1", |_| None).is_none());
    assert!(
        all.come_back(now, "google", "s1", |_| Some("other".into()))
            .is_none()
    );
    let cookie =
        |name: &str| (name == opened.cookie_name).then(|| opened.cookie.expose().to_owned());
    assert!(all.come_back(now, "google", "s1", cookie).is_some());
}

#[test]
fn o11_the_state_works_once_and_for_ten_minutes() {
    let (all, now) = (SignIns::default(), Instant::now());
    let started = begin(&all, now, "t", "s1");
    let opened = all.open(now, started.link.expose()).unwrap();
    let cookie = |_: &str| Some(opened.cookie.expose().to_owned());
    assert!(all.come_back(now, "google", "s2", cookie).is_none());
    let last = now + LIFE - Duration::from_secs(1);
    assert!(all.come_back(last, "google", "s1", cookie).is_some());
    assert!(
        all.come_back(last, "google", "s1", cookie).is_none(),
        "once"
    );

    let late = begin(&all, now, "u", "s3");
    let opened = all.open(now, late.link.expose()).unwrap();
    let cookie = |_: &str| Some(opened.cookie.expose().to_owned());
    assert!(all.come_back(now + LIFE, "google", "s3", cookie).is_none());
    assert_eq!(state(&all, now + LIFE, &late.id), SignInState::Expired);
    assert!(all.standing(now + REMEMBERED, &late.id).is_none());
}

#[test]
fn o12_the_way_back_belongs_to_its_provider() {
    let (all, now) = (SignIns::default(), Instant::now());
    let started = begin(&all, now, "t", "s1");
    let opened = all.open(now, started.link.expose()).unwrap();
    let cookie = |_: &str| Some(opened.cookie.expose().to_owned());
    for other in ["other", "", "Google", "google/"] {
        assert!(all.come_back(now, other, "s1", cookie).is_none(), "{other}");
    }
    assert!(all.come_back(now, "google", "s1", cookie).is_some());
}

#[test]
fn o17_cancelling_wins_until_the_token_is_being_saved() {
    let (all, now) = (SignIns::default(), Instant::now());
    for (name, cancel_first) in [("t", true), ("u", false)] {
        let started = begin(&all, now, name, name);
        let opened = all.open(now, started.link.expose()).unwrap();
        let cookie = |_: &str| Some(opened.cookie.expose().to_owned());
        let (id, _) = all.come_back(now, "google", name, cookie).unwrap();
        if cancel_first {
            all.cancel(now, &id).unwrap();
            assert!(!all.commit(&id));
            all.finish(&id, SignInState::Done, vec![], None);
            assert_eq!(state(&all, now, &id), SignInState::Cancelled);
        } else {
            assert!(all.commit(&id));
            let standing = all.cancel(now, &id).unwrap();
            assert_eq!(standing.state, SignInState::Finishing);
            all.finish(&id, SignInState::Done, vec![], None);
            assert_eq!(state(&all, now, &id), SignInState::Done);
        }
    }
}

#[test]
fn o18_a_second_start_ends_the_first() {
    let (all, now) = (SignIns::default(), Instant::now());
    let first = begin(&all, now, "t", "s1");
    let other = begin(&all, now, "u", "s2");
    let second = begin(&all, now, "t", "s3");
    assert_eq!(state(&all, now, &first.id), SignInState::Replaced);
    assert!(all.open(now, first.link.expose()).is_none());
    assert_eq!(state(&all, now, &other.id), SignInState::Waiting);
    assert!(all.open(now, second.link.expose()).is_some());
}
