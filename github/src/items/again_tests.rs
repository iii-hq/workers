//! A list that is asked for again, by several windows, under another name, or
//! while a host is silent. Against `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::format::ProblemCode;
use super::me::me;
use super::parts::turn;
use super::tests::{TWO_MINUTES, labels, later, listed, spent};
use crate::reads::demo::Day;

const MINUTE: Duration = Duration::from_secs(60);

fn shop() -> Value {
    json!({ "kind": "pull_request", "places": ["acme/shop"] })
}

/// Checks that run are read each time the list is, and once for everybody.
#[tokio::test]
async fn checks_that_run_are_read_once_for_all_windows() {
    let day = Day::new().await;
    let ask = || listed(&day, shop());
    ask().await.unwrap();
    // Two minutes after the last checks of #482 started.
    day.change(|state| state["now"] = json!("2026-12-18T16:50:00Z"));
    later(TWO_MINUTES).await;
    let (requests, points) = spent(&day);
    let five = || async {
        let (a, b, c, d, e) = tokio::join!(ask(), ask(), ask(), ask(), ask());
        for got in [a, b, c, d, e] {
            let got = got.unwrap();
            assert_eq!(got.items[0].label, "#482");
            assert!(got.items[0].checks.as_ref().unwrap().running > 0);
        }
    };
    five().await;
    assert_eq!(spent(&day), (requests + 2, points + 2), "page and checks");
    later(MINUTE).await;
    five().await;
    assert_eq!(spent(&day), (requests + 2, points + 2));
    later(MINUTE).await;
    five().await;
    assert_eq!(spent(&day), (requests + 4, points + 4));
    // Somebody wants to know now.
    later(Duration::from_secs(5)).await;
    let mut now = shop();
    now["fresh"] = json!(true);
    listed(&day, now).await.unwrap();
    assert_eq!(spent(&day), (requests + 6, points + 6));
}

/// GitHub finds `acme/old-shop` by its name, and its search does not.
#[tokio::test]
async fn a_repository_that_was_renamed_has_its_rows() {
    let day = Day::new().await;
    let rows = labels(&listed(&day, shop()).await.unwrap()).join(" ");
    day.change(|state| state["renamed"] = json!({ "old-shop": "shop" }));
    let before = spent(&day).0;
    let old = json!({ "kind": "pull_request", "places": ["acme/Old-Shop", "acme/docs"] });
    let got = listed(&day, old.clone()).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    let found = labels(&got);
    assert!(rows.split(' ').all(|label| found.contains(&label)));
    assert!(found.contains(&"#58"), "the other one is there too");
    assert_eq!(got.items[0].scope, "acme/shop");
    // By the old name, by the new one, and what the row of #58 has.
    assert_eq!(spent(&day).0, before + 3);
    later(TWO_MINUTES).await;
    assert!(!listed(&day, old).await.unwrap().items.is_empty());
    assert_eq!(spent(&day).0, before + 4, "the name is known by now");
}

#[tokio::test]
async fn a_name_is_one_question_in_any_letter_case() {
    let day = Day::new().await;
    listed(&day, shop()).await.unwrap();
    let before = spent(&day);
    let mut other = shop();
    other["places"] = json!(["ACME/Shop", "acme/SHOP"]);
    let got = listed(&day, other).await.unwrap();
    assert_eq!(got.items.len(), 6);
    assert_eq!(spent(&day), before);
}

/// They took another login on GitHub. The token is still the same.
#[tokio::test]
async fn another_name_of_the_login_blocks_nothing() {
    let day = Day::new().await;
    listed(&day, shop()).await.unwrap();
    day.change(|state| state["login"] = json!("leo"));
    later(TWO_MINUTES).await;
    let got = listed(&day, shop()).await.unwrap();
    assert!(got.problems.is_empty() && got.late.is_none());
    assert_eq!(got.items[0].account.as_deref(), Some("leo"));
}

/// Its search gives a thousand, and it found more.
#[tokio::test]
async fn a_list_that_github_ends_says_so() {
    let day = Day::new().await;
    assert!(listed(&day, shop()).await.unwrap().problems.is_empty());
    day.change(|state| state["found"] = json!(1203));
    later(TWO_MINUTES).await;
    let got = listed(&day, shop()).await.unwrap();
    assert_eq!((got.items.len(), got.total), (6, Some(1203)));
    assert_eq!(got.problems[0].code, ProblemCode::Unsupported);
    assert!(got.problems[0].message.contains("first 1000"));
}

/// Two lists, and the login took another name: the one that was not read since
/// has the old one, and is theirs all the same.
#[tokio::test]
async fn a_list_from_before_the_new_name_still_counts() {
    let day = Day::new().await;
    listed(&day, shop()).await.unwrap();
    later(MINUTE).await;
    let issues = json!({ "kind": "issue", "places": ["acme/shop"] });
    listed(&day, issues.clone()).await.unwrap();
    day.change(|state| state["login"] = json!("leo"));
    later(MINUTE).await;
    listed(&day, shop()).await.unwrap();
    let before = spent(&day);
    let got = listed(&day, issues).await.unwrap();
    assert!(got.late.is_none() && !got.items.is_empty());
    assert_eq!(spent(&day), before);
}

/// Something was told, and GitHub's one word for the checks is still the same.
#[tokio::test]
async fn whoever_is_told_gets_new_checks() {
    let day = Day::new().await;
    let checks = || async {
        let got = listed(&day, shop()).await.unwrap();
        let checks = got.items[0].checks.clone().unwrap();
        (checks.passed, checks.failed, checks.running)
    };
    checks().await;
    day.change(|state| state["now"] = json!("2026-12-18T16:50:00Z"));
    later(TWO_MINUTES).await;
    assert_eq!(checks().await, (3, 0, 2));
    // One of the two that run is done.
    day.change(|state| state["now"] = json!("2026-12-18T16:51:00Z"));
    later(Duration::from_secs(30)).await;
    assert_eq!(checks().await, (3, 0, 2), "nobody was told");
    super::forget();
    assert_eq!(checks().await, (4, 0, 1));
}

/// Two failed and nothing runs. One of them is run again.
#[tokio::test]
async fn a_check_that_failed_is_not_old_news_for_an_hour() {
    let day = Day::new().await;
    listed(&day, shop()).await.unwrap();
    day.change(|state| {
        let checks = state["items"][0]["checks"].as_array_mut().unwrap();
        checks[0]["conclusion"] = json!("FAILURE");
    });
    super::forget();
    later(TWO_MINUTES).await;
    let checks = || async {
        let got = listed(&day, shop()).await.unwrap();
        let checks = got.items[0].checks.clone().unwrap();
        (checks.failed, checks.running)
    };
    assert_eq!(checks().await, (2, 0));
    day.change(|state| {
        let check = &mut state["items"][0]["checks"][0];
        check["startedAt"] = json!("2026-12-18T17:25:00Z");
        check["seconds"] = json!(1_000_000);
    });
    later(MINUTE * 10).await;
    assert_eq!(checks().await, (1, 1), "on github.com, and nobody was told");
    // Through this worker it is known at once.
    day.change(|state| {
        let check = &mut state["items"][0]["checks"][4];
        check["startedAt"] = json!("2026-12-18T17:25:00Z");
        check["seconds"] = json!(1_000_000);
    });
    super::forget();
    assert_eq!(checks().await, (0, 2));
}

/// Every account has a turn of its own, and nobody waits for one when there is
/// nothing to read.
#[tokio::test]
async fn no_list_waits_for_another_account() {
    let day = Day::new().await;
    let soon = |list| tokio::time::timeout(MINUTE, list);
    let other = turn("another account");
    let _other = other.lock().await;
    let got = soon(listed(&day, shop())).await;
    assert!(got.expect("it waits for another account").is_ok());
    let own = turn(&me(&day.cfg, None).await.unwrap().key);
    let _own = own.lock().await;
    let again = soon(listed(&day, shop())).await;
    assert!(again.expect("it waits for nothing").is_ok());
}

/// The computer's clock is hours ahead, and a tenth of the points is left: a
/// list that was not read waits five minutes, and then goes on.
#[tokio::test]
async fn with_a_clock_that_is_ahead_the_last_tenth_waits_too() {
    let day = Day::new().await;
    listed(&day, shop()).await.unwrap();
    day.change(|state| {
        state["rate"] =
            json!({ "limit": 5000, "remaining": 400, "resetAt": "2026-01-01T14:20:00Z" });
    });
    later(TWO_MINUTES).await;
    listed(&day, shop()).await.unwrap();
    let issues = || listed(&day, json!({ "kind": "issue", "places": ["acme/shop"] }));
    let got = issues().await.unwrap();
    assert!(got.items.is_empty());
    assert_eq!(got.problems[0].code, ProblemCode::RateLimited);
    later(MINUTE * 5).await;
    assert!(!issues().await.unwrap().items.is_empty());
}

pub(super) const FAR: &str = "ghe.example.com";

/// The VPN to an Enterprise Server is off. `waits`: whoever asks it hears
/// nothing, until this says `down`.
pub(super) fn far_is(day: &Day, how: &str) {
    std::fs::write(format!("{}.{FAR}", day.cfg.token), how).unwrap();
}

/// How often somebody asked it since.
fn tries(day: &Day) -> usize {
    let tried = std::fs::read_to_string(format!("{}.tried", day.cfg.token));
    tried.unwrap_or_default().lines().count()
}

/// Whoever asks about github.com does not wait for a server that is silent, and
/// that one is not asked again at once.
#[tokio::test]
async fn a_host_that_is_silent_holds_up_no_other() {
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec![FAR.into()];
    far_is(&day, "waits");
    let mut silent = Box::pin(me(&day.cfg, Some(FAR)));
    let asked_it = async {
        while tries(&day) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::select! {
        _ = &mut silent => panic!("it answered"),
        () = asked_it => {}
    }
    tokio::select! {
        biased;
        _ = &mut silent => panic!("github.com waited for the other one"),
        near = me(&day.cfg, None) => assert_eq!(near.unwrap().login, "ana"),
    }
    far_is(&day, "down");
    let Err(Error::Remote { code, .. }) = silent.await else {
        panic!("it answered");
    };
    assert_eq!(code, "offline");
    let both = listed(&day, json!({ "kind": "pull_request" }));
    let got = both.await.unwrap();
    assert_eq!(got.items.len(), 4);
    let of_far = Some("github:ghe.example.com");
    assert_eq!(got.problems[0].source.as_deref(), of_far);
    assert_eq!(tries(&day), 1);
    later(MINUTE).await;
    assert!(me(&day.cfg, Some(FAR)).await.is_err());
    assert_eq!(tries(&day), 2, "a minute later it is");
}

/// It was read before, and rows of it have checks that run. When the page gets
/// no answer, it is not asked a second time for these.
#[tokio::test]
async fn a_host_that_went_silent_is_asked_once_for_a_list() {
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec![FAR.into()];
    let far = || {
        let source = format!("github:{FAR}");
        listed(&day, json!({ "kind": "pull_request", "sources": [source] }))
    };
    far().await.unwrap();
    day.change(|state| state["now"] = json!("2026-12-18T16:50:00Z"));
    later(TWO_MINUTES).await;
    let running = far().await.unwrap().items[0].checks.clone().unwrap();
    assert!(running.running > 0);
    far_is(&day, "down");
    later(TWO_MINUTES).await;
    let got = far().await.unwrap();
    assert!(got.late.is_some());
    assert_eq!(got.items[0].checks.as_ref(), Some(&running));
    assert_eq!(tries(&day), 1);
}
