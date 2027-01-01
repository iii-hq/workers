//! A page sends its places with the host that a source or a row named. Here gh's
//! own host is the one of `GH_HOST`, and doesn't answer: over the real `github`
//! binary, which was never asked anything before.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, worker};

const OWN: &str = "ghe.example.com";
const OTHER: &str = "github.com";

async fn first_list(how: &str) -> (Value, Value, Value) {
    let engine = Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let state = folder.path().join(format!("day.json.{OWN}"));
    std::fs::write(&state, how).unwrap();
    let more = json!({ "allowed_hosts": [OTHER] });
    let _worker = worker(&engine, folder.path(), more, &[("GH_HOST", OWN)]);
    let places = json!([format!("{OWN}/acme/shop"), format!("{OTHER}/acme/shop")]);
    let mut ask = json!({ "kind": "pull_request", "places": places, "limit": 2 });
    let list = "github::items::list";
    let down = engine.call(list, ask.clone()).await;
    let sources = engine.call("github::items::sources", json!({})).await;
    // The other one goes on, and so does this one when it is back.
    ask["cursor"] = down["next"].clone();
    ask["limit"] = json!(100);
    std::fs::remove_file(&state).unwrap();
    for _ in 0..90 {
        let now = engine.call("github::items::sources", json!({})).await;
        if now["sources"][0]["problem"].is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    (down, sources, engine.call(list, ask).await)
}

fn hosts(list: &Value) -> Vec<&str> {
    let items = list["items"].as_array().unwrap().iter();
    let mut hosts: Vec<_> = items.map(|i| i["host"].as_str().unwrap()).collect();
    hosts.sort_unstable();
    hosts.dedup();
    hosts
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_of_gh_host_that_is_signed_out_is_a_problem_of_its_own() {
    let (list, sources, later) = first_list("out").await;
    assert_eq!(sources["sources"][0]["host"], OWN, "{sources}");
    assert_eq!(hosts(&list), [OTHER], "{list}");
    let [problem] = &list["problems"].as_array().unwrap()[..] else {
        panic!("{list}");
    };
    assert_eq!(problem["code"], "not_signed_in");
    assert_eq!(problem["source"], "github:default");
    let sign_in = format!("https://{OWN}/settings/tokens");
    assert_eq!(problem["sign_in_url"], json!(sign_in));
    assert_eq!(later["problems"], json!([]), "{later}");
    assert_eq!(hosts(&later), [OWN, OTHER]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_of_gh_host_that_is_down_is_a_problem_of_its_own() {
    let (list, sources, later) = first_list("down").await;
    assert_eq!(sources["sources"][0]["host"], OWN, "{sources}");
    assert_eq!(hosts(&list), [OTHER], "{list}");
    assert_eq!(list["problems"][0]["code"], "unavailable", "{list}");
    assert_eq!(list["problems"].as_array().unwrap().len(), 1);
    assert_eq!(later["problems"], json!([]), "{later}");
    assert_eq!(hosts(&later).len(), 2, "{later}");
}
