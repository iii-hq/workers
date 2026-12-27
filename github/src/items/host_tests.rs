//! Which host a place belongs to: gh's own, one that is listed, one by the name
//! it gives itself, or none. Against `tests/fixtures/demo-gh.py`.
//! `tests/places.rs` has what `GH_HOST` changes.

use std::collections::BTreeSet;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::again_tests::FAR;
use super::ask::Ask;
use super::choices::choices;
use super::format::ProblemCode;
use super::list::ListResponse;
use super::me::{Host, forget, me};
use super::read::read;
use super::sources::sources;
use super::tests::{TWO_MINUTES, later, listed, spent};
use crate::reads::demo::{Day, asked};
use crate::reads::gh::Repo;

const NEAR: &str = "github.com";
const STRANGER: &str = "stranger.example";

fn at(host: &str) -> String {
    format!("{host}/acme/shop")
}

fn pulls(places: &[String]) -> Value {
    json!({ "kind": "pull_request", "places": places, "limit": 1 })
}

fn said<T>(refused: Result<T, Error>) -> (String, String) {
    match refused {
        Err(Error::Remote { code, message, .. }) => (code, message),
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("it answered"),
    }
}

fn hosts(list: &ListResponse) -> BTreeSet<&str> {
    list.items.iter().map(|item| item.host.as_str()).collect()
}

fn lines(list: &ListResponse) -> Vec<(ProblemCode, Option<&str>)> {
    let all = list.problems.iter();
    all.map(|p| (p.code, p.place.as_deref())).collect()
}

/// Nobody knows any more who gh is, as after a restart, and gh's own host is
/// silent.
async fn near_is_silent(day: &Day) {
    forget(&me(&day.cfg, None).await.unwrap());
    std::fs::write(format!("{}.{NEAR}", day.cfg.token), "down").unwrap();
}

/// gh's only login is on the server of a company, which nobody listed. A page
/// that stayed open asks for its places before anybody asked who gh is.
#[tokio::test]
async fn the_first_list_after_the_start_knows_its_own_host() {
    let day = Day::new().await;
    day.change(|state| state["own"] = json!(FAR));
    let got = listed(&day, pulls(&[at(FAR)])).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    assert_eq!(hosts(&got), BTreeSet::from([FAR]));
    let labels = json!({ "kind": "issue", "field": "label", "places": [at(FAR)] });
    let got = choices(&day.cfg, &asked(labels)).await.unwrap();
    assert!(!got.choices.is_empty() && got.problems.is_empty());
}

/// One that is on no connected host is a line, and nobody is asked about it.
/// With no other there is nothing to ask.
#[tokio::test]
async fn a_place_on_no_host_takes_no_other_with_it() {
    let day = Day::new().await;
    let alone = listed(&day, pulls(&[at(NEAR)])).await.unwrap();
    let before = spent(&day);
    let got = listed(&day, pulls(&[at(STRANGER), at(NEAR)]))
        .await
        .unwrap();
    assert_eq!(got.items[0].id, alone.items[0].id);
    let stranger = at(STRANGER);
    let line = (ProblemCode::Invalid, Some(stranger.as_str()));
    assert_eq!(lines(&got), [line]);
    assert!(got.problems[0].message.contains("allowed_hosts"));
    assert_eq!(spent(&day), before, "it is the same question to GitHub");

    let labels = |places: &[String]| json!({ "kind": "issue", "field": "label", "places": places });
    let both = asked(labels(&[at(STRANGER), at(NEAR)]));
    let got = choices(&day.cfg, &both).await.unwrap();
    assert!(!got.choices.is_empty());
    assert_eq!(got.problems[0].place.as_ref(), Some(&stranger));

    let before = spent(&day);
    let list = said(listed(&day, pulls(&[at(STRANGER)])).await);
    let names = said(choices(&day.cfg, &asked(labels(&[at(STRANGER)]))).await);
    for (code, message) in [list, names] {
        assert_eq!(code, "invalid");
        assert!(message.contains("allowed_hosts"), "{message}");
        assert!(!message.contains(STRANGER), "{message}");
    }
    assert_eq!(spent(&day), before);
}

/// Who gh is can't be asked just now. That is a problem of its host, and no
/// wrong question.
#[tokio::test]
async fn a_page_waits_for_a_host_that_is_silent() {
    let mut day = Day::new().await;
    let near = pulls(&[at(NEAR)]);
    let first = listed(&day, near.clone()).await.unwrap();
    near_is_silent(&day).await;
    let mut second = near.clone();
    second["cursor"] = json!(first.next);
    let got = listed(&day, second.clone()).await.unwrap();
    assert!(got.items.is_empty() && first.next.is_some());
    assert_eq!(got.next, first.next, "the same page again");
    assert_eq!(lines(&got), [(ProblemCode::Unavailable, None)]);
    // Neither is one that may be there, by a name that nobody can confirm.
    let company = at("ghe.acme.test");
    let got = listed(&day, pulls(std::slice::from_ref(&company))).await;
    let maybe = (ProblemCode::Unavailable, Some(company.as_str()));
    assert_eq!(lines(&got.unwrap()), [maybe]);

    std::fs::remove_file(format!("{}.{NEAR}", day.cfg.token)).unwrap();
    later(TWO_MINUTES).await;
    let got = listed(&day, second).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    assert_ne!(got.items[0].id, first.items[0].id);

    // A list over two hosts goes on with the other, and has the rest of both
    // once this one is back.
    day.cfg.allowed_hosts = vec![FAR.into()];
    let both = pulls(&[at(NEAR), at(FAR)]);
    let whole = {
        let mut all = both.clone();
        all["limit"] = json!(100);
        listed(&day, all).await.unwrap().items.len()
    };
    near_is_silent(&day).await;
    let mut seen = BTreeSet::new();
    let mut next = None;
    for page in 0..=whole {
        let mut request = both.clone();
        request["cursor"] = json!(next);
        let got = listed(&day, request).await.unwrap();
        if page < 2 {
            assert_eq!(hosts(&got), BTreeSet::from([FAR]));
            assert_eq!(lines(&got), [(ProblemCode::Unavailable, None)]);
            assert_eq!(got.total, None);
        }
        for item in got.items {
            assert!(seen.insert(item.id), "twice");
        }
        if page == 1 {
            std::fs::remove_file(format!("{}.{NEAR}", day.cfg.token)).unwrap();
            later(TWO_MINUTES).await;
        }
        next = got.next;
        if next.is_none() {
            break;
        }
    }
    assert_eq!((seen.len(), next), (whole, None));
}

/// A host can be listed by another name than it gives itself, and its rows and
/// its source have that one.
#[tokio::test]
async fn a_host_is_known_by_the_name_it_gives_itself() {
    const ALIAS: &str = "ghe-alias.example.com";
    const NAME: &str = "ghe-real.example.com";
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec![ALIAS.into()];
    day.change(|state| state["aliases"] = json!({ ALIAS: NAME }));
    // Before anybody asked it, while it is silent: it may be there.
    std::fs::write(format!("{}.{ALIAS}", day.cfg.token), "down").unwrap();
    let place = at(NAME);
    let request = pulls(&[place.clone(), at(NEAR)]);
    let got = listed(&day, request.clone()).await.unwrap();
    assert_eq!(hosts(&got), BTreeSet::from([NEAR]));
    let its = (ProblemCode::Unavailable, Some(place.as_str()));
    assert_eq!(lines(&got), [its]);
    let source = format!("github:{ALIAS}");
    assert_eq!(got.problems[0].source.as_ref(), Some(&source));

    std::fs::remove_file(format!("{}.{ALIAS}", day.cfg.token)).unwrap();
    later(TWO_MINUTES).await;
    let mut second = request;
    second["cursor"] = json!(got.next);
    second["limit"] = json!(100);
    let got = listed(&day, second).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    assert_eq!(hosts(&got), BTreeSet::from([NEAR, NAME]));

    let all = sources(&day.cfg).await.unwrap().sources;
    assert_eq!((all[1].id.as_str(), all[1].host.as_str()), (&*source, NAME));
    for name in [NAME, ALIAS] {
        let got = listed(&day, pulls(&[at(name)])).await.unwrap();
        assert_eq!(hosts(&got), BTreeSet::from([NAME]), "{name}");
        // And so is what a row is opened by.
        let id = json!({ "id": format!("pull_request:{name}/acme/shop#482") });
        let got = read(&day.cfg, &asked(id)).await.unwrap();
        assert_eq!(got.item.host, NAME);
    }
}

/// gh signed in to another host since its own one was chosen. What was meant
/// for the first is not told to the second.
#[tokio::test]
async fn what_was_meant_for_one_host_is_not_told_to_the_next() {
    let day = Day::new().await;
    let ask = |name: Option<&str>| Ask {
        rest: Vec::new(),
        request: asked(json!({ "kind": "pull_request" })),
        host: Host {
            told: None,
            name: name.map(str::to_string),
        },
        repos: vec![Repo {
            host: None,
            owner: "acme".into(),
            name: "docs".into(),
        }],
        searches: Vec::new(),
        places: Vec::new(),
    };
    me(&day.cfg, None).await.unwrap();
    let before = spent(&day);
    let (code, _) = said(ask(Some(FAR)).read(&day.cfg).await);
    assert_eq!(code, "account_changed");
    assert_eq!(spent(&day), before, "GitHub was not asked");
    assert!(ask(Some(NEAR)).read(&day.cfg).await.is_ok());
}
