//! What a look must still know when another one failed, or was older than it.
//! Against `tests/fixtures/demo-gh.py`.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::list::list;
use super::looks::Looks;
use super::on_change_tests::{PACE, args, look, round, shop};
use super::tests::{TWO_MINUTES, later, spent};
use crate::reads::demo::{Day, asked};

/// All that are open fit on one page again, and just the look at what was closed
/// until then fails. It is asked again.
#[tokio::test]
async fn what_was_closed_is_asked_for_until_there_is_an_answer() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    assert!(look(&mut looks, &day, &both).await.is_empty());
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let mut pull = items.iter().find(|i| i["number"] == 58).unwrap().clone();
        pull["updatedAt"] = json!("2026-12-18T17:20:00Z");
        items.extend((0..120).map(|n| {
            let mut pull = pull.clone();
            pull["number"] = json!(2000 + n);
            pull
        }));
    });
    later(PACE).await;
    look(&mut looks, &day, &both).await;
    // #463 was never on that page. It is closed, and so are the many.
    day.change(|state| {
        for item in state["items"].as_array_mut().unwrap() {
            let number = item["number"].as_u64().unwrap();
            if number == 463 || number >= 2000 {
                item["state"] = json!("CLOSED");
            }
            if number == 463 {
                item["updatedAt"] = json!("2026-12-18T17:25:00Z");
            }
        }
        state["fails_on"] = json!("is:closed");
    });
    let gone = "pull_request:github.com/acme/shop#463".to_string();
    for _ in 0..2 {
        later(PACE).await;
        let told = look(&mut looks, &day, &both).await;
        assert!(!told.contains(&gone), "nobody can know it yet");
    }
    day.change(|state| state["fails_on"] = Value::Null);
    later(PACE).await;
    assert!(look(&mut looks, &day, &both).await.contains(&gone));
    // Now there is nothing left to ask for.
    later(PACE).await;
    let before = spent(&day).0;
    assert!(look(&mut looks, &day, &both).await.is_empty(), "told once");
    assert_eq!(spent(&day).0, before + 1);
}

/// A list was read before the last look and is kept. The question that is asked
/// next has that older answer, and what the look had is still known.
#[tokio::test]
async fn an_older_answer_hides_nothing_that_is_known() {
    let day = Day::new().await;
    let cfg = Arc::new(day.cfg.clone());
    let is = |state: &str| {
        day.change(|day| {
            let items = day["items"].as_array_mut().unwrap();
            let pull = items.iter_mut().find(|i| i["number"] == 463).unwrap();
            pull["state"] = json!(state);
        });
    };
    let listed = async |kind: &str| {
        let request = json!({ "kind": kind, "places": ["acme/shop", "acme/docs"], "limit": 100 });
        list(&cfg, &asked(request)).await.unwrap()
    };
    // It becomes the day with the first question.
    listed("issue").await;
    is("CLOSED");
    listed("pull_request").await;
    is("OPEN");
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    let mut looks = Looks::default();
    later(Duration::from_secs(10)).await;
    // No page has that list: else it would be told that #463 is open again.
    super::shown::clear();
    assert!(look(&mut looks, &day, &both[..1]).await.is_empty());
    later(Duration::from_secs(20)).await;
    let before = spent(&day).0;
    assert!(look(&mut looks, &day, &both).await.is_empty());
    assert_eq!(spent(&day).0, before, "it is the answer of the list");
    is("CLOSED");
    later(TWO_MINUTES).await;
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &both).await, [gone]);
}

/// The looks have used what they may. What changes until the hour is over is told
/// after it, and whoever came meanwhile, with a list no look knows, reads again.
#[tokio::test]
async fn looks_that_wait_for_the_hour_lose_nothing() {
    let mut day = Day::new().await;
    day.cfg.max_look_points_per_hour = 1;
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    let mut looks = Looks::default();
    assert!(look(&mut looks, &day, &both[..1]).await.is_empty());
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let pull = items.iter_mut().find(|i| i["number"] == 463).unwrap();
        pull["state"] = json!("CLOSED");
    });
    let before = spent(&day).0;
    for args in [&both[..1], &both[..]] {
        later(PACE).await;
        assert!(look(&mut looks, &day, args).await.is_empty());
    }
    assert_eq!(spent(&day).0, before, "GitHub was asked");
    later(Duration::from_secs(60 * 60)).await;
    let (events, _) = round(&mut looks, &day.cfg, &both).await;
    let items: Vec<_> = events.iter().flat_map(|e| &e.items).collect();
    assert_eq!(items, ["pull_request:github.com/acme/shop#463"]);
    let again = events.iter().find(|e| e.items.is_empty()).unwrap();
    assert!(again.places.iter().any(|at| at.scope == "acme/docs"));
}
