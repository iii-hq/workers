//! `github::gist::*` end to end against `tests/fixtures/mock-gh.py`: each
//! function builds its argv, runs it through the worker's gh runner and reads
//! GitHub's answer. The fixture answers the gist endpoints offline, in
//! GitHub's shapes, and records each call with the JSON piped on stdin.
//!
//! These tests need `jq` on PATH: the fixture runs each `--jq` program with it,
//! as gh runs them with gojq, and fails the call saying so when it is missing.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use engine::{Engine, wait};
use github::configuration::ConfigCell;
use github::events::{CalledEvent, ON_CALLED_FN, register_on_called};
use iii_sdk::{CallRequest, Capture, Error, RegisterFunction, Source};

use github::config::Config;
use github::functions::gist::{self, ContentOmitted, GistId};
use serde_json::{Value, json};

struct Mock {
    _dir: tempfile::TempDir,
    state: PathBuf,
    cfg: Config,
}

impl Mock {
    fn new(state: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, state.to_string()).unwrap();
        // A private copy, so the mode is ours and no other test edits it.
        let executable = dir.path().join("mock-gh.py");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock-gh.py"),
            &executable,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let cfg = Config {
            gh_executable: executable.display().to_string(),
            // The fixture reads its state path from GH_TOKEN; it is not a token.
            token: path.display().to_string(),
            ..Config::default()
        };
        Self {
            _dir: dir,
            state: path,
            cfg,
        }
    }

    fn state(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn calls(&self) -> Vec<Value> {
        self.state()["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }
}

fn req<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn listed_gist(n: usize) -> Value {
    let id = format!("{n:020x}");
    json!({
        "id": id,
        "description": format!("gist {n}"),
        "public": n.is_multiple_of(2),
        "html_url": format!("https://gist.github.com/{id}"),
        "created_at": "2025-01-01T00:00:00Z",
        "updated_at": format!("2025-06-01T{:02}:{:02}:00Z", n / 60, n % 60),
        "comments": 0,
        "owner": { "login": "octocat" },
        "files": {}
    })
}

#[tokio::test]
async fn a_gist_is_created_read_edited_commented_and_deleted() {
    let mock = Mock::new(json!({}));
    let cfg = &mock.cfg;

    let created = gist::create(
        cfg,
        &req(json!({
            "files": { "notes.md": "# Notes\n", "old.txt": "old", "gone.txt": "bye" },
            "description": "draft",
        })),
    )
    .await
    .unwrap()
    .value;
    assert_eq!(
        created.html_url,
        format!("https://gist.github.com/{}", created.id)
    );
    let create_call = &mock.calls()[0];
    assert_eq!(create_call["method"], "POST");
    assert_eq!(create_call["endpoint"], "gists");
    // The content arrived on stdin, and the gist is secret by default.
    assert_eq!(
        create_call["body"]["files"]["notes.md"]["content"],
        "# Notes\n"
    );
    assert_eq!(create_call["body"]["public"], false);

    let id = created.id.clone();
    let view = gist::view(cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert!(!view.meta.public);
    assert_eq!(view.owner.as_deref(), Some("octocat"));
    let names: Vec<&str> = view.files.iter().map(|f| f.file.name.as_str()).collect();
    assert_eq!(names, ["gone.txt", "notes.md", "old.txt"]);
    assert_eq!(view.files[1].content.as_deref(), Some("# Notes\n"));
    assert_eq!(view.files[1].file.language.as_deref(), Some("Markdown"));
    assert!(!view.files[1].truncated);

    let edited = gist::edit(
        cfg,
        &req(json!({
            "id": id,
            "description": "final",
            "files": {
                "notes.md": { "content": "# Notes\nmore\n" },
                "old.txt": { "filename": "new.txt" },
                "gone.txt": null
            }
        })),
    )
    .await
    .unwrap()
    .value;
    assert_eq!(edited.meta.description.as_deref(), Some("final"));
    let names: Vec<&str> = edited.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["new.txt", "notes.md"]);
    assert_eq!(edited.files[1].size, 13);
    let edit_call = mock.calls().pop().unwrap();
    assert_eq!(edit_call["method"], "PATCH");
    assert_eq!(edit_call["endpoint"], format!("gists/{id}"));
    assert_eq!(edit_call["body"]["files"]["gone.txt"], Value::Null);

    let revisions = gist::revisions(cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    // Newest first: the edit, then the creation.
    assert_eq!(revisions.len(), 2);
    assert_eq!(revisions[0].user.as_deref(), Some("octocat"));
    assert_eq!(revisions[0].change_status.additions, 3);
    assert!(revisions[0].committed_at > revisions[1].committed_at);

    let first = gist::comment(cfg, &req(json!({ "id": id, "body": "first" })))
        .await
        .unwrap()
        .value;
    assert_eq!(first.body, "first");
    gist::comment(cfg, &req(json!({ "id": id, "body": "second" })))
        .await
        .unwrap();
    gist::comment(cfg, &req(json!({ "id": id, "body": "third" })))
        .await
        .unwrap();
    let changed = gist::comment_edit(
        cfg,
        &req(json!({ "id": id, "comment_id": first.id, "body": "first, edited" })),
    )
    .await
    .unwrap()
    .value;
    assert_eq!(changed.body, "first, edited");
    let gone = gist::comment_delete(cfg, &req(json!({ "id": id, "comment_id": first.id })))
        .await
        .unwrap();
    assert_eq!(gone.output, "");
    let comments = gist::comments(cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    // Oldest first.
    let bodies: Vec<&str> = comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(bodies, ["second", "third"]);
    assert_eq!(comments[0].user.as_deref(), Some("octocat"));
    assert_eq!(comments[0].author_association.as_deref(), Some("OWNER"));

    let listed = gist::list(cfg, &req(json!({}))).await.unwrap().value;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].meta.comments, 2);
    assert_eq!(listed[0].meta.description.as_deref(), Some("final"));

    let deleted = gist::delete(cfg, &req(json!({ "id": id }))).await.unwrap();
    assert_eq!(deleted.output, "");
    let err = gist::view(cfg, &req(json!({ "id": id })))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("github::gist::view") && err.contains("404"),
        "{err}"
    );
}

#[tokio::test]
async fn a_list_reads_pages_only_until_the_limit() {
    let gists: serde_json::Map<String, Value> = (1..=205)
        .map(|n| (format!("{n:020x}"), listed_gist(n)))
        .collect();
    let mock = Mock::new(json!({ "gists": gists }));

    let rows = gist::list(&mock.cfg, &req(json!({ "limit": 150 })))
        .await
        .unwrap()
        .value;
    assert_eq!(rows.len(), 150);
    // Newest first, as the fixture serves them.
    assert_eq!(rows[0].meta.id, format!("{:020x}", 205));
    let endpoints: Vec<String> = mock
        .calls()
        .iter()
        .map(|c| c["endpoint"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        endpoints,
        ["gists?per_page=100&page=1", "gists?per_page=100&page=2"]
    );

    // A short page ends the read.
    let all = gist::list(&mock.cfg, &req(json!({ "limit": 1000 })))
        .await
        .unwrap()
        .value;
    assert_eq!(all.len(), 205);
    assert_eq!(mock.calls().len(), 5);

    let one = gist::list(&mock.cfg, &req(json!({ "limit": 1 })))
        .await
        .unwrap()
        .value;
    assert_eq!(one.len(), 1);

    let recent = gist::list(
        &mock.cfg,
        &req(json!({ "since": "2025-06-01T03:20:00Z", "limit": 100 })),
    )
    .await
    .unwrap()
    .value;
    assert_eq!(recent.len(), 5);
    assert_eq!(
        mock.calls().pop().unwrap()["endpoint"],
        "gists?per_page=100&page=1&since=2025-06-01T03:20:00Z"
    );
}

#[tokio::test]
async fn the_pages_of_a_list_share_one_output_cap_and_one_timeout() {
    let gists: serde_json::Map<String, Value> = (1..=205)
        .map(|n| (format!("{n:020x}"), listed_gist(n)))
        .collect();
    let mock = Mock::new(json!({ "gists": gists }));
    // A row is about 200 bytes. 101 rows fit in 30 kB although the second
    // page is fetched whole (200 rows fetched in all, about 40 kB): only the
    // rows kept count. All 205 do not fit.
    let capped = Config {
        max_output_bytes: 30_000,
        ..mock.cfg.clone()
    };
    let kept = gist::list(&capped, &req(json!({ "limit": 101 })))
        .await
        .unwrap()
        .value;
    assert_eq!(kept.len(), 101);
    let err = gist::list(&capped, &req(json!({ "limit": 1000 })))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("max_output_bytes (30000 bytes)") && err.contains("lower limit"),
        "{err}"
    );

    // A page is one gh call, and has to fit by itself: 100 rows, about 20 kB,
    // do not fit in 10 kB, although a smaller limit asks for a smaller page.
    let small = Config {
        max_output_bytes: 10_000,
        ..mock.cfg.clone()
    };
    let err = gist::list(&small, &req(json!({ "limit": 100 })))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("max_output_bytes (10000 bytes)") && err.contains("lower limit"),
        "{err}"
    );
    let kept = gist::list(&small, &req(json!({ "limit": 20 })))
        .await
        .unwrap()
        .value;
    assert_eq!(kept.len(), 20);

    // Each page takes a second; three pages get 2.5 s together. A fresh
    // timeout per page would let all three pages through.
    let slow = Mock::new(json!({ "gists": mock.state()["gists"], "page_delay_s": 1.0 }));
    let budget = Config {
        default_timeout_ms: 2_500,
        ..slow.cfg.clone()
    };
    let started = std::time::Instant::now();
    let err = gist::list(&budget, &req(json!({ "limit": 1000 })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("timed out after 2500 ms"), "{err}");
    assert!(started.elapsed() < std::time::Duration::from_millis(3_500));
    // The page that ran out of time never answered; the ones before it did.
    assert!(slow.calls().len() < 3, "{:?}", slow.calls());

    let err = serde_json::from_value::<gist::ListRequest>(json!({ "limit": 0 })).unwrap_err();
    assert!(err.to_string().contains("limit must be 1 to 1000"), "{err}");
}

#[tokio::test]
async fn a_file_github_cut_and_the_files_after_it_are_reported() {
    let id = "aa5a315d61ae9438b18d";
    let mock = Mock::new(json!({ "gists": { id: {
        "id": id,
        "description": null,
        "public": true,
        "html_url": format!("https://gist.github.com/{id}"),
        "created_at": "2025-01-01T00:00:00Z",
        "updated_at": "2025-01-01T00:00:00Z",
        "comments": 0,
        "owner": { "login": "octocat" },
        "truncated": false,
        // Files in byte order, as GitHub sends them. GitHub returns about
        // 900 KiB (921,600 bytes) of raw content per response: a.png comes
        // before the cut and keeps its content (base64 in 60-column lines);
        // big.log is where the 921,600 bytes run out.
        "files": { "a.png": {
            "filename": "a.png", "size": 4, "language": null,
            "raw_url": "https://gist.githubusercontent.com/octocat/x/raw/a.png",
            "truncated": false, "encoding": "base64", "content": "iVBORw==\n"
        }, "big.log": {
            "filename": "big.log", "size": 2_000_000, "language": null,
            "raw_url": "https://gist.githubusercontent.com/octocat/x/raw/big.log",
            "truncated": true, "encoding": "utf-8", "content": "x".repeat(921_596)
        }, "z.txt": {
            // After the cut: empty and truncated, however small.
            "filename": "z.txt", "size": 3, "language": null,
            "raw_url": "https://gist.githubusercontent.com/octocat/x/raw/z.txt",
            "truncated": true, "encoding": "utf-8", "content": ""
        } }
    } } }));
    let view = gist::view(&mock.cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert!(!view.truncated);
    assert_eq!(view.meta.description, None);
    assert_eq!(
        view.git_pull_url,
        Some(format!("https://gist.github.com/{id}.git"))
    );
    // A binary file before the cut keeps its base64 content, labelled.
    assert_eq!(view.files[0].file.name, "a.png");
    assert!(!view.files[0].truncated);
    assert_eq!(view.files[0].encoding.as_deref(), Some("base64"));
    assert_eq!(view.files[0].content.as_deref(), Some("iVBORw==\n"));
    assert!(view.files[1].truncated);
    assert_eq!(view.files[1].encoding.as_deref(), Some("utf-8"));
    assert_eq!(view.files[1].file.size, 2_000_000);
    assert_eq!(
        view.files[1].file.raw_url,
        "https://gist.githubusercontent.com/octocat/x/raw/big.log"
    );

    assert_eq!(view.files[2].content.as_deref(), Some(""));
    assert!(view.files[2].truncated);
    assert_eq!(view.content_omitted, None);

    // Contents over the output cap: the view comes back without them, saying
    // why, with the links and per-file flags.
    let small = Config {
        max_output_bytes: 4_000,
        ..mock.cfg.clone()
    };
    let calls = mock.calls().len();
    let cut = gist::view(&small, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert_eq!(cut.content_omitted, Some(ContentOmitted::TooLarge));
    assert!(cut.files.iter().all(|f| f.content.is_none()));
    assert_eq!(cut.files[0].encoding.as_deref(), Some("base64"));
    assert!(cut.files[1].truncated);
    assert_eq!(cut.files[1].file.size, 2_000_000);
    assert!(cut.git_pull_url.is_some());
    assert_eq!(
        mock.calls().len(),
        calls + 2,
        "the view, then the view without contents"
    );

    // Asked not to: one call, without contents.
    let calls = mock.calls().len();
    let meta = gist::view(
        &mock.cfg,
        &req(json!({ "id": id, "include_content": false })),
    )
    .await
    .unwrap()
    .value;
    assert_eq!(meta.content_omitted, Some(ContentOmitted::NotRequested));
    assert!(meta.files.iter().all(|f| f.content.is_none()));
    assert_eq!(meta.files[0].file.raw_url, view.files[0].file.raw_url);
    assert_eq!(mock.calls().len(), calls + 1);

    // Even the metadata over the cap: an error that names the cap.
    let tiny = Config {
        max_output_bytes: 64,
        ..mock.cfg.clone()
    };
    let err = gist::view(&tiny, &req(json!({ "id": id })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("max_output_bytes (64 bytes)"), "{err}");
}

#[tokio::test]
async fn refusals_never_reach_gh() {
    let mock = Mock::new(json!({}));
    let err = gist::create(&mock.cfg, &req(json!({ "files": {} })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("github::gist::create") && err.contains("at least one file"));
    let err = gist::edit(&mock.cfg, &req(json!({ "id": "abc" })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("nothing to change"), "{err}");
    let err = gist::edit(&mock.cfg, &req(json!({ "id": "abc", "public": true })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("cannot change a gist's visibility"), "{err}");
    let err = gist::edit(
        &mock.cfg,
        &req(json!({ "id": "abc", "files": { "a.txt": { "content": "" } } })),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("empty content; give null"), "{err}");
    assert!(GistId::parse("../../user/repos").is_err());
    assert!(mock.calls().is_empty());

    // GitHub's own refusal (here, an empty file) comes back with gh's stderr.
    let err = gist::create(&mock.cfg, &req(json!({ "files": { "a.txt": "" } })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("422"), "{err}");
}

/// Each `--jq` program over a gist as GitHub sends it, compared field for
/// field, so a misspelled key or path fails here rather than in production.
/// gh evaluates them with gojq; these programs mean the same in jq.
#[test]
fn the_jq_programs_keep_exactly_what_the_worker_reads() {
    let gist = json!({
        "id": "abc",
        "description": "d",
        "public": false,
        "html_url": "https://gist.github.com/abc",
        "git_pull_url": "https://gist.github.com/abc.git",
        "forks_url": "https://api.github.com/gists/abc/forks",
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-02T00:00:00Z",
        "comments": 1,
        "owner": { "login": "octocat", "url": "https://api.github.com/users/octocat" },
        "truncated": false,
        "history": [{ "version": "1" }],
        "forks": [{ "id": "def" }],
        "files": { "a.md": {
            "filename": "a.md", "type": "text/markdown", "language": "Markdown",
            "raw_url": "https://example.com/a.md", "size": 2,
            "truncated": false, "encoding": "utf-8", "content": "hi"
        } }
    });
    let jq = |program: &str, input: &Value| -> Value {
        let mut child = std::process::Command::new("jq")
            .args(["-c", program])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("these tests need jq on PATH; install jq");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "jq rejected {program}");
        serde_json::from_slice(&out.stdout).unwrap()
    };

    assert_eq!(
        jq(gist::CREATE_JQ, &gist),
        json!({ "id": "abc", "html_url": "https://gist.github.com/abc" })
    );

    let mut viewed = gist.clone();
    let m = viewed.as_object_mut().unwrap();
    m.remove("history");
    m.remove("forks");
    assert_eq!(jq(gist::VIEW_JQ, &gist), viewed);

    let mut bare = viewed.clone();
    bare["files"]["a.md"]
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert_eq!(jq(gist::VIEW_META_JQ, &gist), bare);

    let mut edited = viewed.clone();
    edited["files"]["a.md"]
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert_eq!(jq(gist::EDIT_JQ, &gist), edited);

    assert_eq!(
        jq(gist::LIST_JQ, &json!([gist])),
        json!([{
            "id": "abc",
            "description": "d",
            "public": false,
            "html_url": "https://gist.github.com/abc",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-02T00:00:00Z",
            "comments": 1,
            "files": { "a.md": {
                "size": 2, "language": "Markdown", "raw_url": "https://example.com/a.md"
            } }
        }])
    );

    let user = github_user();
    let body = "A comment of a realistic length. ".repeat(12);
    let comment = json!({
        "id": 7, "node_id": "GC_kwDOAAABc84AAAAH", "body": body, "user": user,
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
        "author_association": "OWNER", "url": "https://api.github.com/gists/abc/comments/7"
    });
    let mut kept = comment.clone();
    kept.as_object_mut().unwrap().remove("node_id");
    kept.as_object_mut().unwrap().remove("url");
    kept["user"] = json!({ "login": "octocat", "avatar_url": user["avatar_url"] });
    let ghost = json!({ "id": 8, "body": "x", "user": null, "created_at": "t", "updated_at": "t",
                        "author_association": "NONE" });
    assert_eq!(
        jq(gist::COMMENTS_JQ, &json!([comment, ghost])),
        json!([kept, ghost])
    );

    let revision = json!({
        "url": "https://api.github.com/gists/abc/57a7f021",
        "version": "57a7f021a713b1c5a6a199b54cc514735d2d462f",
        "user": user,
        "change_status": { "total": 3, "additions": 2, "deletions": 1 },
        "committed_at": "2026-01-01T00:00:00Z"
    });
    let mut kept = revision.clone();
    kept.as_object_mut().unwrap().remove("url");
    kept["user"] = json!({ "login": "octocat" });
    assert_eq!(jq(gist::REVISIONS_JQ, &json!([revision])), json!([kept]));

    // A full page of 100 shrinks to well under a tenth of the default cap, so
    // the 1000 rows a limit allows fit in it together.
    let cap = Config::default().max_output_bytes;
    for (program, row) in [
        (gist::COMMENTS_JQ, &comment),
        (gist::REVISIONS_JQ, &revision),
    ] {
        let page = Value::Array(vec![row.clone(); 100]);
        let trimmed = jq(program, &page).to_string().len();
        assert!(
            trimmed * 10 < cap * 3 / 4,
            "{program}: {trimmed} bytes a page"
        );
        assert!(
            trimmed < page.to_string().len() / 2,
            "{program} trims little"
        );
    }
}

/// A user as GitHub embeds one in a comment or revision, profile URLs included.
fn github_user() -> Value {
    let api = "https://api.github.com/users/octocat";
    let mut user = json!({
        "login": "octocat", "id": 1, "node_id": "MDQ6VXNlcjE=",
        "avatar_url": "https://avatars.githubusercontent.com/u/1?v=4", "gravatar_id": "",
        "url": api, "html_url": "https://github.com/octocat", "type": "User",
        "user_view_type": "public", "site_admin": false
    });
    for k in [
        "followers",
        "following",
        "gists",
        "starred",
        "subscriptions",
        "organizations",
        "repos",
        "events",
        "received_events",
    ] {
        user[format!("{k}_url")] = json!(format!("{api}/{k}"));
    }
    user
}

/// What a `view` call's `github::on-called` event carries, through the
/// registered function: what the gist is, with no file content and, for a
/// secret gist, no id and no link anywhere. Also: `edit` takes the
/// engine's `_caller_worker_id` and refuses `public`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_gists_view_event_carries_no_content_id_or_link() {
    const TARGET: &str = "console::github-activity";
    let mock = Mock::new(json!({}));
    let created = gist::create(
        &mock.cfg,
        &req(json!({ "files": { "secret.env": "TOKEN=hunter2" } })),
    )
    .await
    .unwrap()
    .value;

    let mut engine = Engine::start().await;
    let iii = engine.client("github").await;
    let console = engine.client("console").await;
    let emitter = register_on_called(&iii);
    let cell: ConfigCell = Arc::new(tokio::sync::RwLock::new(Arc::new(mock.cfg.clone())));
    github::functions::register_all(&iii, &cell, &emitter, false);
    engine.function("github", gist::VIEW_ID).await;
    engine.function("github", gist::EDIT_ID).await;
    console.register_function(
        TARGET,
        RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null)),
    );
    engine.function("console", TARGET).await;
    let observer = console.observe(
        Source::function(ON_CALLED_FN)
            .namespace("github")
            .capture([Capture::Output]),
        TARGET,
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer answered")
        .expect("observer accepted");
    wait(|| iii.is_observed(ON_CALLED_FN)).await;

    let call = |function: &str, payload: Value| {
        console.call(
            CallRequest::new(function, payload)
                .namespace("github")
                .timeout(Duration::from_secs(10)),
        )
    };
    let viewed = call(gist::VIEW_ID, json!({ "id": created.id }))
        .await
        .unwrap();
    assert_eq!(viewed["value"]["files"][0]["content"], "TOKEN=hunter2");

    let events = || -> Vec<CalledEvent> {
        engine
            .frames()
            .into_iter()
            .filter(|f| f["type"] == "invokefunction" && f["function_id"] == ON_CALLED_FN)
            .map(|f| serde_json::from_value(f["data"].clone()).unwrap())
            .collect()
    };
    wait(|| !events().is_empty()).await;
    let event = events().remove(0);
    assert_eq!(event.function_id, gist::VIEW_ID);
    assert_eq!(event.args_summary, "api -X GET gists/…");
    assert_eq!(event.result_summary, "1 gist");
    assert_eq!(event.result_preview["public"], false);
    let file = &event.result_preview["files"][0];
    assert_eq!(file["name"], "secret.env");
    let sent = serde_json::to_string(&event).unwrap();
    assert!(!sent.contains("hunter2"), "{sent}");
    assert!(!sent.contains(&created.id), "{sent}");

    // The engine adds _caller_worker_id to every call; edit takes it.
    let edited = call(
        gist::EDIT_ID,
        json!({ "id": created.id, "description": "d" }),
    )
    .await
    .unwrap();
    assert_eq!(edited["value"]["description"], "d");
    let refused = call(gist::EDIT_ID, json!({ "id": created.id, "public": true }))
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("cannot change a gist's visibility"),
        "{refused}"
    );

    // Only the caller of a failed call gets what gh said.
    let missing = "ee5a315d61ae9438b18d";
    let error = call(gist::VIEW_ID, json!({ "id": missing }))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
    wait(|| events().iter().filter(|e| !e.ok).count() == 2).await;
    for failed in events().iter().filter(|e| !e.ok) {
        let sent = serde_json::to_string(failed).unwrap();
        assert!(!sent.contains(missing), "{sent}");
        assert!(!sent.contains(&created.id), "{sent}");
        assert_eq!(
            failed.result_summary,
            "failed; only the caller gets the error"
        );
        assert_eq!(failed.result_preview["text"], failed.result_summary);
    }
    engine.shutdown().await;
}

/// Above 300 files GitHub returns the first 300 and marks the gist itself
/// truncated; the rest are only in a clone of git_pull_url.
#[tokio::test]
async fn a_gist_of_more_than_300_files_is_reported_truncated() {
    let id = "ee5a315d61ae9438b18d";
    let files: serde_json::Map<String, Value> = (0..300)
        .map(|n| {
            let name = format!("f{n:03}.txt");
            let file = json!({
                "filename": name, "size": 1, "language": "Text",
                "raw_url": format!("https://gist.githubusercontent.com/octocat/x/raw/{name}"),
                "truncated": false, "encoding": "utf-8", "content": "x"
            });
            (name, file)
        })
        .collect();
    let mock = Mock::new(json!({ "gists": { id: {
        "id": id, "description": "many", "public": true,
        "html_url": format!("https://gist.github.com/{id}"),
        "created_at": "2025-01-01T00:00:00Z", "updated_at": "2025-01-01T00:00:00Z",
        "comments": 0, "owner": { "login": "octocat" }, "truncated": true,
        "files": files
    } } }));
    let view = gist::view(&mock.cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert!(view.truncated);
    assert_eq!(view.files.len(), 300);
    assert!(view.files.iter().all(|f| !f.truncated));
    assert_eq!(
        view.git_pull_url,
        Some(format!("https://gist.github.com/{id}.git"))
    );
}

/// A gist as GitHub sends it once it has cut the contents. GitHub returns
/// about 900 KiB of raw content per response; base64 inflates a binary file
/// past the default 1 MiB cap, while a text file usually stays under it.
fn cut_gist(id: &str, binary: bool) -> Value {
    let (name, language, encoding, content) = if binary {
        (
            "a.png",
            Value::Null,
            "base64",
            format!("{}\n", "A".repeat(60)).repeat(20_480),
        )
    } else {
        ("a.log", Value::Null, "utf-8", "x".repeat(921_600))
    };
    json!({
        "id": id, "description": "logs", "public": false,
        "html_url": format!("https://gist.github.com/{id}"),
        "created_at": "2025-01-01T00:00:00Z", "updated_at": "2025-01-01T00:00:00Z",
        "comments": 0, "owner": { "login": "octocat" }, "truncated": false,
        "files": {
            name: { "filename": name, "size": 1_362_022, "language": language,
                    "raw_url": format!("https://gist.githubusercontent.com/octocat/x/raw/{name}"),
                    "truncated": true, "encoding": encoding, "content": content },
            "b.log": { "filename": "b.log", "size": 10, "language": null,
                       "raw_url": "https://gist.githubusercontent.com/octocat/x/raw/b.log",
                       "truncated": true, "encoding": "utf-8", "content": "" }
        }
    })
}

fn large_gist(id: &str) -> Value {
    cut_gist(id, true)
}

/// At the default max_output_bytes (1 MiB), a binary gist GitHub cuts prints
/// about 1.3 MB and comes back without contents: the files' flags and
/// raw_url say where the contents are.
#[tokio::test]
async fn a_cut_binary_gist_comes_back_without_contents_at_the_default_cap() {
    let id = "bb5a315d61ae9438b18d";
    let mock = Mock::new(json!({ "gists": { id: large_gist(id) } }));
    assert_eq!(
        mock.cfg.max_output_bytes,
        Config::default().max_output_bytes
    );
    let view = gist::view(&mock.cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert_eq!(view.content_omitted, Some(ContentOmitted::TooLarge));
    assert!(
        view.files
            .iter()
            .all(|f| f.content.is_none() && f.truncated)
    );
    assert_eq!(
        view.files[0].file.raw_url,
        "https://gist.githubusercontent.com/octocat/x/raw/a.png"
    );
    assert!(view.git_pull_url.is_some());
}

/// At the default cap, a text gist GitHub cuts fits: it comes back with its
/// partial content, and only `truncated` says the content is not whole.
#[tokio::test]
async fn a_cut_text_gist_comes_back_with_partial_content_at_the_default_cap() {
    let id = "dd5a315d61ae9438b18d";
    let mock = Mock::new(json!({ "gists": { id: cut_gist(id, false) } }));
    let view = gist::view(&mock.cfg, &req(json!({ "id": id })))
        .await
        .unwrap()
        .value;
    assert_eq!(view.content_omitted, None);
    let log = view.files.iter().find(|f| f.file.name == "a.log").unwrap();
    assert!(log.truncated);
    assert_eq!(log.content.as_deref().map(str::len), Some(921_600));
    assert!(view.files.iter().all(|f| f.truncated));
}

/// The fallback view without contents gets what is left of the first call's
/// timeout, not a fresh one: here each read takes a second and the two get
/// 1.8 s together.
#[tokio::test]
async fn a_view_and_its_fallback_share_one_timeout() {
    let id = "cc5a315d61ae9438b18d";
    let mock = Mock::new(json!({ "gists": { id: large_gist(id) }, "view_delay_s": 1.0 }));
    let budget = Config {
        default_timeout_ms: 1_800,
        ..mock.cfg.clone()
    };
    let started = std::time::Instant::now();
    let err = gist::view(&budget, &req(json!({ "id": id })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("timed out after 1800 ms"), "{err}");
    assert!(started.elapsed() < Duration::from_millis(2_600));
}

/// A first view slower than the whole budget reports the budget, not its own
/// duration.
#[tokio::test]
async fn a_view_slower_than_its_timeout_reports_the_budget() {
    let id = "dd5a315d61ae9438b18d";
    let mock = Mock::new(json!({ "gists": { id: large_gist(id) }, "view_delay_s": 2.0 }));
    let budget = Config {
        default_timeout_ms: 500,
        ..mock.cfg.clone()
    };
    let started = std::time::Instant::now();
    let err = gist::view(&budget, &req(json!({ "id": id })))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("timed out after 500 ms"), "{err}");
    assert!(started.elapsed() < Duration::from_millis(1_500));
}

/// Comments and revisions page like the list: pages of `limit` (at most 100)
/// until `limit` rows are in or a page comes back short.
#[tokio::test]
async fn comments_and_revisions_read_pages_until_the_limit() {
    let id = "ee5a315d61ae9438b18d";
    let mut gist = listed_gist(1);
    gist["id"] = json!(id);
    let comments: Vec<Value> = (1..=250)
        .map(|n| {
            json!({ "id": n, "body": format!("c{n}"), "user": null,
                         "created_at": "t", "updated_at": "t", "author_association": "NONE" })
        })
        .collect();
    let history: Vec<Value> = (1..=7)
        .map(|n| {
            json!({ "version": format!("{n:040x}"), "committed_at": "t",
                         "change_status": {}, "user": null })
        })
        .collect();
    let mock = Mock::new(json!({
        "gists": { id: gist },
        "gist_comments": { id: comments },
        "gist_history": { id: history }
    }));
    let endpoints = |from: usize| -> Vec<String> {
        mock.calls()[from..]
            .iter()
            .map(|c| c["endpoint"].as_str().unwrap().to_string())
            .collect()
    };

    // Page 2 is full (250 comments), so only the limit ends this read.
    let rows = gist::comments(&mock.cfg, &req(json!({ "id": id, "limit": 120 })))
        .await
        .unwrap()
        .value;
    assert_eq!(rows.len(), 120);
    assert_eq!(rows[0].body, "c1");
    assert_eq!(rows[119].body, "c120");
    assert_eq!(
        endpoints(0),
        [
            format!("gists/{id}/comments?per_page=100&page=1"),
            format!("gists/{id}/comments?per_page=100&page=2"),
        ]
    );

    // A full first page of 3 ends the read at the limit: one call.
    let calls = mock.calls().len();
    let rows = gist::revisions(&mock.cfg, &req(json!({ "id": id, "limit": 3 })))
        .await
        .unwrap()
        .value;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        endpoints(calls),
        [format!("gists/{id}/commits?per_page=3&page=1")]
    );

    // A short page ends the read: 7 revisions, pages of 100.
    let calls = mock.calls().len();
    let rows = gist::revisions(&mock.cfg, &req(json!({ "id": id, "limit": 1000 })))
        .await
        .unwrap()
        .value;
    assert_eq!(rows.len(), 7);
    assert_eq!(
        endpoints(calls),
        [format!("gists/{id}/commits?per_page=100&page=1")]
    );
}
