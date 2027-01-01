//! The code of a pull request beyond its first patches: a file at a commit,
//! one commit alone, and more than 300 files, over the real `github` binary
//! and a fake `gh`.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/day.rs"]
mod day;
use day::{Day, on};

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_is_read_as_it_is_at_a_commit() {
    let day = Day::new().await;
    // Longer than GitHub's GraphQL gives, and longer than anybody reads.
    let (long, longest) = ("é\n".repeat(200_000), "0123456789".repeat(100_001));
    // As a file for a terminal has it: spelled out, as itself, and both in a
    // way that leaves its length as it was.
    let escape = |spelled: usize, real: usize| {
        format!(
            "A{}{}[31m",
            "\\u001b".repeat(spelled),
            "\u{1b}".repeat(real)
        )
    };
    let escapes = [escape(1, 0), escape(0, 1), escape(1, 3)];
    let note = "version https://git-lfs.github.com/spec/v1\noid sha256:4cac19\nsize 84977953\n";
    day.change_state(|state| {
        state["code"]["shop"] = json!({
            "src/a b.ts": "ok\n", "run.sh": { "text": "#!/bin/sh\n", "mode": 0o100_755 },
            "long.txt": long, "longest.txt": longest, "logo.png": { "bytes": 4096 }, "film.mp4": note,
            "now": { "text": "src/a b.ts", "mode": 0o120_000 }, "odd": { "text": "a^b", "mode": 0o120_000 },
            "red.0": escapes[0], "red.1": escapes[1], "red.2": escapes[2], "power.md": "2^8\r\n",
            "old.txt": { "text": "São Paulo", "encoding": "latin-1" }, "what": { "text": "é", "unsure": true },
            "lib": { "submodule": { "gitUrl": "https://github.com/acme/lib", "subprojectCommitOid": HEAD } },
        });
    });
    let ask =
        |path: &str| json!({ "repo": "acme/shop", "commit": HEAD.to_uppercase(), "path": path });
    for (path, wants) in [
        (
            "src/a b.ts",
            json!({ "kind": "text", "size": 3, "text": "ok\n" }),
        ),
        (
            "run.sh",
            json!({ "kind": "text", "size": 10, "text": "#!/bin/sh\n", "executable": true }),
        ),
        (
            "long.txt",
            json!({ "kind": "text", "size": 600_000, "text": long }),
        ),
        (
            "longest.txt",
            json!({ "kind": "too_big", "size": 1_000_010 }),
        ),
        ("logo.png", json!({ "kind": "binary", "size": 4096 })),
        (
            "film.mp4",
            json!({ "kind": "lfs", "size": note.len(), "lfs": { "sha256": "4cac19", "size": 84_977_953 } }),
        ),
        (
            "now",
            json!({ "kind": "link", "size": 10, "text": "src/a b.ts" }),
        ),
        (
            "lib",
            json!({ "kind": "submodule", "submodule": { "url": "https://github.com/acme/lib", "commit": HEAD } }),
        ),
        ("src", json!({ "kind": "folder" })),
        ("odd", json!({ "kind": "link", "size": 3, "text": "a^b" })),
        (
            "power.md",
            json!({ "kind": "text", "size": 5, "text": "2^8\r\n" }),
        ),
        // Not UTF-8: as a text it would be another file.
        ("old.txt", json!({ "kind": "other_encoding", "size": 9 })),
        ("what", json!({ "kind": "text", "size": 2, "text": "é" })),
    ] {
        let got = day.call("github::repo::file", ask(path)).await;
        assert!(got == wants, "{path}: {}", got["kind"]);
    }
    // gh writes these in another way. Whoever commits what was read here would
    // commit that.
    for (n, text) in escapes.iter().enumerate() {
        let got = day
            .call("github::repo::file", ask(&format!("red.{n}")))
            .await;
        assert_eq!((&got["kind"], &got["text"]), (&json!("text"), &json!(text)));
    }
    for (call, wants) in [
        (ask("no/such.ts"), "not_found"),
        (ask("../a"), "invalid_path"),
        (ask(""), "invalid_path"),
        (
            json!({ "repo": "acme/shop", "commit": "main", "path": "a" }),
            "invalid_commit",
        ),
        (
            json!({ "repo": "acme/shop", "commit": "a".repeat(40), "path": "a" }),
            "not_found",
        ),
    ] {
        let (code, words) = day.refused("github::repo::file", call).await;
        assert_eq!(code, wants, "{words}");
    }
    // A login that may not read the code is not told that there is none.
    day.change_state(|state| {
        let said = "Resource not accessible by personal access token";
        state["withheld"] = json!({ "repository": ["FORBIDDEN", said] });
    });
    let (code, _) = day.refused("github::repo::file", ask("run.sh")).await;
    assert_eq!(code, "forbidden");
}

fn row(n: usize) -> Value {
    json!({ "filename": format!("f{n}"), "status": "added", "additions": 1, "deletions": 0, "patch": format!("+{n}") })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_commit_is_read_alone_page_by_page() {
    let day = Day::new().await;
    let rows: Vec<Value> = (0..250).map(row).collect();
    day.change_state(|state| {
        state["diffs"][HEAD] = json!({ "message": "Keep it\n\nWhy", "files": rows });
    });
    let mut page = json!(1);
    let mut found = Vec::new();
    while !page.is_null() {
        let ask = json!({ "repo": "acme/shop", "commit": HEAD, "page": page });
        let got = day.call("github::commit::files", ask).await;
        assert_eq!(
            (&got["author"], &got["message"]),
            (&json!("ana"), &json!("Keep it\n\nWhy"))
        );
        let files = got["files"].as_array().unwrap().iter();
        found.extend(files.map(|f| f["path"].as_str().unwrap().to_string()));
        page = got["next_page"].clone();
    }
    let all: Vec<String> = (0..250).map(|n| format!("f{n}")).collect();
    assert_eq!(found, all);
    let one =
        |page: u64| json!({ "repo": "acme/shop", "commit": HEAD, "path": "f120", "page": page });
    let got = day.call("github::commit::files", one(2)).await;
    assert_eq!(got["files"].as_array().unwrap().len(), 1);
    assert_eq!(got["files"][0]["patch"], "+120");
    for (call, wants) in [
        (one(1), "not_found"),
        (one(31), "invalid_page"),
        (
            json!({ "repo": "acme/shop", "commit": "9f2c1ab" }),
            "invalid_commit",
        ),
    ] {
        let (code, words) = day.refused("github::commit::files", call).await;
        assert_eq!(code, wants, "{words}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_the_files_of_a_large_pull_request_can_be_reached() {
    let day = Day::new().await;
    let files: Vec<Value> = (0..450)
        .map(|n| json!([format!("f{n}"), "added", "+x"]))
        .collect();
    day.change(482, json!({ "files": files, "viewed": ["f7", "f420"] }));
    let first = day.call("github::pr::files", on(482, json!({}))).await;
    let count = |got: &Value| got["files"].as_array().unwrap().len();
    let viewed = |got: &Value| -> Vec<Value> {
        let all = got["files"].as_array().unwrap().iter();
        all.filter(|f| f["viewed"] == true)
            .map(|f| f["path"].clone())
            .collect()
    };
    assert_eq!((count(&first), &first["total"]), (300, &json!(450)));
    assert_eq!(viewed(&first), ["f7"]);
    let rest = on(482, json!({ "after": first["next"] }));
    let second = day.call("github::pr::files", rest.clone()).await;
    assert_eq!((count(&second), second.get("next")), (150, None));
    assert_eq!(second["files"][0]["path"], "f300");
    assert_eq!(viewed(&second), ["f420"]);
    // One of them by its name.
    let mut one = on(482, json!({ "path": "f420" }));
    let (code, words) = day.refused("github::pr::files", one.clone()).await;
    assert_eq!(code, "not_found");
    assert!(words.contains("after"), "{words}");
    one["after"] = first["next"].clone();
    let got = day.call("github::pr::files", one).await;
    assert_eq!(got["files"][0]["patch"], "+x");

    let (code, _) = day
        .refused("github::pr::files", on(482, json!({ "after": "300" })))
        .await;
    assert_eq!(code, "invalid_cursor");
    // The list is another one by now.
    day.change(482, json!({ "sha": "eeeeeee" }));
    let other_base = rest.clone();
    let mut rest = rest;
    rest["fresh"] = json!(true);
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (code, _) = day.refused("github::pr::files", rest).await;
    assert_eq!(code, "head_moved");
    day.change(482, json!({ "sha": "9f2c1ab", "base": "release" }));
    let (code, _) = day.refused("github::pr::files", other_base).await;
    assert_eq!(code, "base_moved");
}

fn many(files: usize) -> Value {
    let all = (0..files).map(|n| json!([format!("f{n}"), "added", "+x"]));
    json!({ "files": all.collect::<Vec<_>>() })
}

/// Where a part ends is where GitHub's list does, or there is another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_last_part_says_that_it_is_the_last() {
    let day = Day::new().await;
    for (number, files, parts) in [(482, 300, 1), (481, 301, 2), (477, 600, 2)] {
        day.change(number, many(files));
        let (mut found, mut after, mut read) = (Vec::new(), Value::Null, 0);
        loop {
            let ask = on(number, json!({ "after": after }));
            let got = day.call("github::pr::files", ask).await;
            let part = got["files"].as_array().unwrap().iter();
            found.extend(part.map(|f| f["path"].as_str().unwrap().to_string()));
            read += 1;
            after = got["next"].clone();
            if after.is_null() {
                break;
            }
        }
        let all: Vec<String> = (0..files).map(|n| format!("f{n}")).collect();
        assert!(
            found == all && read == parts,
            "{files} files in {read} parts"
        );
    }
    // GitHub lists 3,000. `total` says that there are more.
    day.change(474, many(3_100));
    let last = on(
        474,
        json!({ "after": format!("{} main 28 2699", head(474, &day)) }),
    );
    let got = day.call("github::pr::files", last).await;
    let files = got["files"].as_array().unwrap();
    assert_eq!((files.len(), &files[0]["path"]), (300, &json!("f2700")));
    assert_eq!(got.get("next"), None);
    assert!(got["total"].as_u64().unwrap() > 3_000);
}

/// The newest commit of a pull request, whole.
fn head(number: u64, day: &Day) -> String {
    let state = day.state();
    let mut items = state["items"].as_array().unwrap().iter();
    let item = items.find(|i| i["number"] == number).unwrap();
    format!("{:0<40}", item["sha"].as_str().unwrap())
}

/// Somebody pushes while its files are being read: they are of two lists then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_push_between_two_pages_is_seen() {
    let day = Day::new().await;
    // After each page, also after the last, which no look at marks follows.
    for (number, page) in [(482, 1), (481, 2), (477, 3)] {
        day.change(number, many(250));
        day.change(number, json!({ "pushed_after": page }));
        let (code, words) = day
            .refused("github::pr::files", on(number, json!({})))
            .await;
        assert_eq!(code, "head_moved", "after page {page}: {words}");
        // Whoever begins again has all of the new one.
        day.change(number, json!({ "pushed_after": null }));
        let got = day.call("github::pr::files", on(number, json!({}))).await;
        assert_eq!(got["files"].as_array().unwrap().len(), 250);
        assert!(got["head_sha"].as_str().unwrap().starts_with("eeeeeee"));
    }
}

/// Whoever joins the parts has each thread once, and none is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threads_come_with_the_first_part() {
    let day = Day::new().await;
    // Its one thread is on a file of neither part.
    day.change(482, many(450));
    let mut ask = on(482, json!({ "patches": true }));
    let first = day.call("github::pr::files", ask.clone()).await;
    assert_eq!(first["threads"].as_array().unwrap().len(), 1);
    ask["after"] = first["next"].clone();
    let second = day.call("github::pr::files", ask).await;
    assert_eq!(second["threads"], json!([]));
    // GitHub gives a hundred.
    day.change_state(|state| {
        let threads = &mut state["items"][0]["threads"];
        *threads = json!(vec![threads[0].clone(); 130]);
    });
    let fresh = on(482, json!({ "patches": true, "fresh": true }));
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let got = day.call("github::pr::files", fresh).await;
    assert_eq!(got["more_threads"], 30);
}
