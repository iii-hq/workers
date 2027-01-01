//! Ported from T3 Code's githubStackLink.test.ts. See NOTICE.
#![cfg(unix)]

#[path = "support/loopback.rs"]
mod loopback;

use serde_json::{Value, json};

/// Run the registered function and count every POST, including on refusal.
async fn link(number: u64, repo: Value, posts: Value) -> Result<Value, Value> {
    let engine = loopback::Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let host = repo["host"].as_str();
    let config = json!({
        "gh_executable": concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/stack-gh.py"),
        "allowed_hosts": host.into_iter().collect::<Vec<_>>(),
    });
    let _worker = loopback::worker(&engine, folder.path(), config, &[]);
    let file = folder.path().join("day.json");
    std::fs::write(&file, repo.to_string()).unwrap();
    let name = host.map_or("acme/shop".into(), |h| format!("{h}/acme/shop"));
    let result = engine
        .ask("github::pr::stack", json!({"repo":name, "number":number}))
        .await;
    let state: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(
        state.get("posts").unwrap_or(&json!([])),
        &posts,
        "{result:?}"
    );
    result
}

fn chain(count: u64) -> Value {
    let mut pulls = vec![json!([1, "b1", "main"])];
    for n in 2..=count {
        pulls.push(json!([n, format!("b{n}"), format!("b{}", n - 1)]));
    }
    json!({"pulls":pulls})
}

#[tokio::test]
async fn creates_one_stack_bottom_to_top() {
    // The fork of the same owner has the branch as well, and comes first.
    let repo = json!({"pulls":[[9,"b1","main","acme/fork"],[1,"b1","main"],[2,"feat/x&y#z","b1"],[3,"b3","feat/x&y#z"]]});
    let created = link(3, repo, json!([["stacks",{"pull_requests":[1,2,3]}]]))
        .await
        .unwrap();
    assert_eq!(
        created,
        json!({
            "stack":{"number":7,"url":"https://github.com/acme/shop/stack/7","base":"main","pull_requests":[1,2,3]},
            "added":[1,2,3]
        })
    );
}

#[tokio::test]
async fn an_existing_stack_needs_no_write() {
    let mut repo = chain(3);
    repo["stack"] = json!([1, 2, 3]);
    repo["host"] = json!("ghe.example");
    repo["base"] = json!({"ref":"trunk"});
    let found = link(2, repo, json!([])).await.unwrap();
    assert_eq!(
        found,
        json!({
            "stack":{"number":7,"url":"https://ghe.example/acme/shop/stack/7","base":"trunk","pull_requests":[1,2,3]},
            "added":[]
        })
    );
}

#[tokio::test]
async fn extends_only_the_top_and_names_the_immediate_neighbor() {
    let mut repo = chain(4);
    repo["stack"] = json!([1, 2]);
    let added = link(
        4,
        repo.clone(),
        json!([["stacks/7/add",{"pull_requests":[3,4]}]]),
    )
    .await
    .unwrap();
    assert_eq!(added["stack"]["pull_requests"], json!([1, 2, 3, 4]));
    assert_eq!(added["added"], json!([3, 4]));

    repo["stack"] = json!([1, 2, 9, 10]);
    let error = link(4, repo, json!([])).await.unwrap_err();
    assert_eq!(error["code"], "stack_branched");
    assert!(error["message"].as_str().unwrap().contains("#9"), "{error}");
}

#[tokio::test]
async fn the_default_branch_a_missing_branch_and_a_fork_have_nothing_below() {
    for repo in [
        json!({"pulls":[[2,"b2","main"],[1,"main","b1"]]}),
        json!({"pulls":[[2,"b2","b1"]]}),
        json!({"pulls":[[2,"b2","b1"],[1,"b1","main","acme/fork"]]}),
        json!({"pulls":[[2,"b2","b1"],[1,"b1","main"]],"closed":1}),
    ] {
        assert_eq!(
            link(2, repo, json!([])).await.unwrap(),
            json!({"stack":null,"added":[],"reason":"nothing_below"})
        );
    }
}

#[tokio::test]
async fn only_a_missing_stacks_endpoint_means_stacks_are_unavailable() {
    let mut missing = chain(3);
    missing["error"] = json!("Not Found (HTTP 404)");
    assert_eq!(
        link(3, missing, json!([])).await.unwrap(),
        json!({"stack":null,"added":[],"reason":"stacks_unavailable"})
    );
    let mut limited = chain(3);
    limited["error"] = json!("rate limit exceeded (HTTP 403)");
    assert_eq!(
        link(3, limited, json!([])).await.unwrap_err()["code"],
        "rate_limited"
    );
    // A repository the login can't see has no pull request either.
    let hidden = json!({"error":"Not Found (HTTP 404)"});
    assert_eq!(
        link(3, hidden, json!([])).await.unwrap_err()["code"],
        "not_found"
    );
    // GitHub's answer to a login that may read and not write.
    let mut no_write = chain(2);
    no_write["refused"] = json!("Not Found (HTTP 404)");
    assert_eq!(
        link(2, no_write, json!([])).await.unwrap_err()["code"],
        "not_found"
    );
}

// Prevents: a lost connection taken for a stack that was made, or the other way
// round. Whoever gets that wrong calls again, or never does.
#[tokio::test]
async fn a_lost_connection_says_whether_it_can_have_happened() {
    let refused = |error: Value, code: &str, words: &str| {
        assert_eq!(error["code"], code, "{error}");
        assert!(
            error["message"].as_str().unwrap().contains(words),
            "{error}"
        );
    };
    let mut before = chain(2);
    before["error"] = json!("Get \"https://api.github.com/repos/acme/shop/stacks\": EOF");
    let error = link(2, before, json!([])).await.unwrap_err();
    refused(error, "offline", "Nothing was sent");
    let mut write = chain(2);
    write["refused"] = json!("Bad Gateway (HTTP 502)");
    let error = link(2, write, json!([])).await.unwrap_err();
    refused(error, "unavailable", "may have happened or not");
    // It went through, and the answer is none.
    let mut garbled = chain(2);
    garbled["garbled"] = json!(true);
    let sent = json!([["stacks", { "pull_requests": [1, 2] }]]);
    let error = link(2, garbled, sent).await.unwrap_err();
    refused(error, "github_error", "Look at acme/shop#2 before");
}

// Prevents: a refusal that names a number without its repository, or leaves open
// whether something was written.
#[tokio::test]
async fn a_refusal_says_where_and_that_nothing_was_stacked() {
    let mut closed = chain(3);
    closed["closed"] = json!(3);
    let mut branched = chain(3);
    branched["stack"] = json!([1, 2, 9]);
    let fork = json!({"pulls":[[3,"b3","main","someone/shop"]]});
    let cycle = json!({"pulls":[[3,"b3","b2"],[2,"b2","b3"]]});
    for (repo, about) in [
        (closed, "acme/shop#3 is not open"),
        (branched, "acme/shop#2 already has #9"),
        (fork, "acme/shop#3 comes from a fork"),
        (cycle, "lead back to acme/shop#3"),
    ] {
        let error = link(3, repo, json!([])).await.unwrap_err();
        let said = error["message"].as_str().unwrap();
        assert!(said.contains(about), "{error}");
        assert!(said.ends_with("Nothing was stacked."), "{error}");
    }
}

#[tokio::test]
async fn refuses_a_closed_pull_request_a_fork_and_a_cycle() {
    let fork = json!({"pulls":[[1,"b1","main"],[2,"b2","b1","someone/shop"]]});
    assert_eq!(
        link(2, fork, json!([])).await.unwrap_err()["code"],
        "stack_fork"
    );
    let mut repo = chain(3);
    repo["closed"] = json!(3);
    assert_eq!(
        link(3, repo, json!([])).await.unwrap_err()["code"],
        "pr_not_open"
    );
    let cycle = json!({"pulls":[[1,"b1","b2"],[2,"b2","b1"]]});
    assert_eq!(
        link(2, cycle, json!([])).await.unwrap_err()["code"],
        "stack_cycle"
    );
    let mut stacked = chain(3);
    stacked["stack"] = json!([1, 2]);
    stacked["base"] = json!("b3");
    assert_eq!(
        link(3, stacked, json!([])).await.unwrap_err()["code"],
        "stack_cycle"
    );
}

#[tokio::test]
async fn thirty_layers_fit_including_any_already_stacked() {
    let mut repo = chain(31);
    assert_eq!(
        link(31, repo.clone(), json!([])).await.unwrap_err()["code"],
        "stack_too_tall"
    );
    repo["stack"] = json!((1..30).collect::<Vec<_>>());
    assert_eq!(
        link(31, repo.clone(), json!([])).await.unwrap_err()["code"],
        "stack_too_tall"
    );
    let added = link(30, repo, json!([["stacks/7/add",{"pull_requests":[30]}]]))
        .await
        .unwrap();
    assert_eq!(
        added["stack"]["pull_requests"].as_array().unwrap().len(),
        30
    );
}
