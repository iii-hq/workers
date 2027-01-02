//! The context-items rules, ported from the ADE's `chat-aside.test.ts`
//! (`collectChatLinks`, `collectChatImages`, `collectChatFiles`,
//! `dismissedPullRequests`, `summarizeChecks`), plus incremental scanning.

use super::*;

fn say(id: &str, role: &str, text: &str) -> Value {
    json!({ "entry_id": id, "message": {
        "role": role, "timestamp": 1,
        "content": [{ "type": "text", "text": text }],
    }})
}

fn result(id: &str, call: &str, function: &str, content: Value, details: Value) -> Value {
    json!({ "entry_id": id, "message": {
        "role": "function_result", "function_call_id": call, "function_id": function,
        "content": content, "details": details, "is_error": false, "timestamp": 1,
    }})
}

fn scan(items: &[Value]) -> SessionIndex {
    let mut index = SessionIndex::default();
    index.apply(items, false);
    index
}

type Lists = (
    Vec<PullRequestItem>,
    Vec<LinkItem>,
    Vec<AttachmentItem>,
    Vec<ImageItem>,
    Truncated,
);

fn lists(items: &[Value], metadata: Value) -> Lists {
    aggregate(&scan(items), metadata.as_object())
}

/// chat-aside: "splits pull requests from other links, newest first, deduped".
#[test]
fn splits_pull_requests_from_other_links_newest_first_deduped() {
    let items = [
        say("e1", "user", "see https://docs.example.com/console."),
        say(
            "e2",
            "assistant",
            "Opened https://github.com/iii-hq/workers/pull/1371 and https://docs.example.com/console",
        ),
        say(
            "e3",
            "assistant",
            "Again: https://github.com/iii-hq/workers/pull/1371/files",
        ),
    ];
    let (prs, links, ..) = lists(&items, json!({}));
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0].repo, "iii-hq/workers");
    assert_eq!(prs[0].number, 1371);
    assert_eq!(prs[0].url, "https://github.com/iii-hq/workers/pull/1371");
    assert_eq!(prs[0].entry_id, "e3", "the newest mention");
    assert_eq!(prs[0].source, "mentioned");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, "https://docs.example.com/console");
    assert_eq!(links[0].host, "docs.example.com");
    assert_eq!(links[0].count, 2, "two mentions, one row");
    assert_eq!(links[0].entry_id, "e2");
}

/// chat-aside: "reads the PR a github::pr::create call returned".
#[test]
fn reads_the_pr_a_github_pr_create_call_returned() {
    let items = [
        say("e1", "user", "Is https://github.com/o/r/pull/7 merged?"),
        result(
            "e2",
            "c1",
            "github::pr::create",
            json!([{ "type": "text", "text": "created" }]),
            json!({ "url": "https://github.com/o/r/pull/7" }),
        ),
        result(
            "e3",
            "c2",
            "github::pr::list",
            json!([{ "type": "text", "text": "https://github.com/o/r/pull/9" }]),
            Value::Null,
        ),
    ];
    let (prs, links, ..) = lists(&items, json!({}));
    assert_eq!(
        prs.iter()
            .map(|p| (p.number, p.source.as_str(), p.entry_id.as_str()))
            .collect::<Vec<_>>(),
        [(9, "mentioned", "e3"), (7, "created", "e2")]
    );
    assert!(links.is_empty(), "function results give PRs, never links");
}

/// chat-aside review fixes: a malformed escape keeps its link, and PR URLs
/// are case-insensitive.
#[test]
fn keeps_a_link_with_a_malformed_escape_and_reads_pr_urls_without_case() {
    let (_, links, ..) = lists(
        &[say(
            "e1",
            "assistant",
            "GET https://api.example.com/users/%s please",
        )],
        json!({}),
    );
    assert_eq!(links[0].url, "https://api.example.com/users/%s");
    assert_eq!(links[0].host, "api.example.com");

    let (prs, ..) = lists(
        &[
            say("e1", "user", "https://github.com/IIi-hq/Workers/pull/5"),
            say("e2", "user", "https://github.com/iii-hq/workers/pull/5"),
        ],
        json!({}),
    );
    assert_eq!(prs.len(), 1);
}

/// Spec §1.2.4 links: thinking blocks, call arguments and data URLs are left
/// out; trailing `).,;:!?'"` is trimmed; a Markdown link's text is its title.
#[test]
fn links_skip_thinking_and_call_arguments_and_take_markdown_titles() {
    let assistant = json!({ "entry_id": "e2", "message": {
        "role": "assistant", "timestamp": 1,
        "content": [
            { "type": "thinking", "text": "maybe https://thinking.example.com" },
            { "type": "text", "text": "Read [the guide](https://docs.example.com/guide). Also (https://b.example.com/x), 'https://c.example.com/y'! data:image/png;base64,AAAA" },
            { "type": "function_call", "id": "c1", "function_id": "agent_call",
              "arguments": { "function": "web::fetch", "payload": { "url": "https://args.example.com" } } },
        ],
    }});
    let (_, links, ..) = lists(&[assistant], json!({}));
    assert_eq!(
        links
            .iter()
            .map(|l| (l.url.as_str(), l.title.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("https://docs.example.com/guide", Some("the guide")),
            ("https://b.example.com/x", None),
            ("https://c.example.com/y", None),
        ]
    );
}

/// chat-aside: "reads the dismissed PRs off the session metadata".
#[test]
fn dismissed_pull_requests_are_left_out() {
    let items = [say(
        "e1",
        "user",
        "https://github.com/o/r/pull/7 and https://github.com/o/r/pull/8",
    )];
    let (prs, ..) = lists(&items, json!({ "context_dismissed_prs": ["o/r#7", 3] }));
    assert_eq!(prs.iter().map(|p| p.number).collect::<Vec<_>>(), [8]);
}

/// chat-aside: "lists attached and tool images, newest first" — by block:
/// sent in a user message, received in a function result.
#[test]
fn lists_attached_and_tool_images_newest_first() {
    let attached = json!({ "entry_id": "u1", "message": {
        "role": "user", "timestamp": 1,
        "content": [
            { "type": "text", "text": "look" },
            { "type": "image", "mime": "image/png", "data": "", "attachment_id": "a1" },
            { "type": "file", "attachment_id": "a2", "name": "notes.md", "mime": "text/markdown", "size": 10 },
        ],
    }});
    let tool = result(
        "c1r",
        "c1",
        "browser::screenshot",
        json!([
            { "type": "text", "text": "done" },
            { "type": "image", "mime": "image/jpeg", "data": "AAAA" },
        ]),
        Value::Null,
    );
    let (_, _, attachments, images, _) = lists(&[attached, tool], json!({}));
    assert_eq!(
        images
            .iter()
            .map(|i| (
                i.entry_id.as_str(),
                i.block_index,
                i.mime.as_str(),
                i.direction.as_str(),
                i.attachment_id.as_deref()
            ))
            .collect::<Vec<_>>(),
        [
            ("c1r", 1, "image/jpeg", "received", None),
            ("u1", 1, "image/png", "sent", Some("a1")),
        ]
    );
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].name, "notes.md");
    assert_eq!(attachments[0].direction, "sent");
    assert_eq!(attachments[0].size, Some(10));
}

/// Prevents: a picture or file another chat's agent sent listed as the
/// person's own.
#[test]
fn what_another_chat_sent_was_not_sent_by_the_person() {
    let directions = |sender: Value| {
        let mut message = json!({ "entry_id": "u1", "message": {
            "role": "user", "timestamp": 1,
            "content": [
                { "type": "text", "text": "look" },
                { "type": "image", "mime": "image/png", "data": "", "attachment_id": "a1" },
                { "type": "file", "attachment_id": "a2", "name": "notes.md",
                  "mime": "text/markdown", "size": 10 },
            ],
        }});
        message["sender"] = sender;
        let (_, _, attachments, images, _) = lists(&[message], json!({}));
        (
            attachments[0].direction.clone(),
            images[0].direction.clone(),
        )
    };
    let chat = json!({ "kind": "session", "session_id": "s_2", "title": "Fix login bug" });
    let both = |direction: &str| (direction.to_string(), direction.to_string());
    assert_eq!(directions(chat), both("received"));
    assert_eq!(directions(Value::Null), both("sent"));
}

/// collectChatFiles: attached files are sent; a file the agent wrote outside
/// the working folder is received; one inside it, a failed write, or a
/// sandbox write is not listed.
#[test]
fn files_the_agent_wrote_count_as_received() {
    let calls = json!({ "entry_id": "a1", "message": {
        "role": "assistant", "timestamp": 1,
        "content": [
            { "type": "function_call", "id": "w1", "function_id": "agent_call",
              "arguments": { "function": "shell::fs::write",
                             "payload": { "path": "/tmp/report.md", "content": "hello" } } },
            { "type": "function_call", "id": "w2", "function_id": "shell::fs::write",
              "arguments": { "files": [ { "path": "/work/proj/src/a.rs", "content": "x" },
                                        { "path": "/tmp/out.json", "content": "{}" } ] } },
            { "type": "function_call", "id": "w3", "function_id": "shell::fs::write",
              "arguments": { "path": "/tmp/failed.txt", "content": "no" } },
            { "type": "function_call", "id": "w4", "function_id": "sandbox::fs::write",
              "arguments": { "path": "/tmp/sandboxed.txt", "content": "no" } },
        ],
    }});
    let ok = |id: &str, call: &str| result(id, call, "shell::fs::write", json!([]), Value::Null);
    let mut failed = ok("r3", "w3");
    failed["message"]["is_error"] = json!(true);
    let items = [
        calls,
        ok("r1", "w1"),
        ok("r2", "w2"),
        failed,
        ok("r4", "w4"),
    ];
    let (_, _, attachments, ..) = lists(&items, json!({ "fs_scope": { "root": "/work/proj" } }));
    assert_eq!(
        attachments
            .iter()
            .map(|a| (
                a.name.as_str(),
                a.direction.as_str(),
                a.entry_id.as_str(),
                a.size,
                a.mime.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            ("out.json", "received", "r2", Some(2), "application/json"),
            ("report.md", "received", "r1", Some(5), "text/markdown"),
        ]
    );
    assert_eq!(attachments[1].path.as_deref(), Some("/tmp/report.md"));
}

/// Caps: 200 links, 100 attachments, 200 images, and `truncated` says so.
#[test]
fn caps_mark_the_lists_truncated() {
    let links: String = (0..205)
        .map(|i| format!("https://x{i}.example.com "))
        .collect();
    let blocks: Vec<Value> = std::iter::once(json!({ "type": "text", "text": links }))
        .chain((0..105).map(|i| {
            json!({ "type": "file", "attachment_id": format!("a{i}"),
                    "name": format!("f{i}.txt"), "mime": "text/plain", "size": 1 })
        }))
        .chain((0..205).map(|_| json!({ "type": "image", "mime": "image/png", "data": "" })))
        .collect();
    let user = json!({ "entry_id": "u", "message": {
        "role": "user", "timestamp": 1, "content": blocks,
    }});
    let (_, links, attachments, images, truncated) = lists(&[user], json!({}));
    assert_eq!(
        (links.len(), attachments.len(), images.len()),
        (200, 100, 200)
    );
    assert_eq!(
        truncated,
        Truncated {
            links: Some(true),
            attachments: Some(true),
            images: Some(true),
            files: None,
        }
    );
    let (.., truncated) = lists(&[say("e", "user", "https://a.example.com")], json!({}));
    assert_eq!(serde_json::to_value(truncated).unwrap(), json!({}));
}

/// chat-aside: "summarizes checks by their worst bucket", on `gh pr view`'s
/// `statusCheckRollup`.
#[test]
fn summarizes_checks_by_their_worst_state() {
    let word = |rollup: &[serde_json::Value]| count_checks(rollup).map(checks_word);
    assert_eq!(word(&[]), None);
    let pass = json!({ "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS" });
    let skip = json!({ "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED" });
    let running = json!({ "__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": "" });
    let failed =
        json!({ "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "FAILURE" });
    let status_pass = json!({ "__typename": "StatusContext", "state": "SUCCESS" });
    let status_pending = json!({ "__typename": "StatusContext", "state": "PENDING" });
    let status_error = json!({ "__typename": "StatusContext", "state": "ERROR" });
    assert_eq!(word(&[pass.clone(), skip.clone()]), Some("passing"));
    assert_eq!(word(std::slice::from_ref(&skip)), Some("passing"));
    assert_eq!(word(&[pass.clone(), running.clone()]), Some("pending"));
    assert_eq!(
        word(&[pass.clone(), status_pending.clone()]),
        Some("pending")
    );
    assert_eq!(word(&[pass.clone(), failed.clone()]), Some("failing"));
    assert_eq!(
        word(&[running.clone(), status_error.clone()]),
        Some("failing")
    );
    // A skipped check never ran: it is in no count, the total included.
    assert_eq!(
        count_checks(&[
            pass,
            status_pass,
            skip,
            running,
            status_pending,
            failed,
            status_error,
        ]),
        Some(CheckCounts {
            total: 6,
            passed: 2,
            failed: 2,
            running: 2
        })
    );

    // A later run of the same check stands in for one that passed or was
    // cancelled, never for one that failed.
    let run = |conclusion: &str, started: &str| {
        json!({
            "__typename": "CheckRun", "name": "test", "workflowName": "CI",
            "status": if conclusion.is_empty() { "QUEUED" } else { "COMPLETED" },
            "conclusion": conclusion, "startedAt": started,
        })
    };
    let (early, late) = ("2026-01-01T10:00:00Z", "2026-01-01T11:00:00Z");
    let never = "0001-01-01T00:00:00Z";
    let one = |passed: u32, failed: u32, running: u32| {
        Some(CheckCounts {
            total: passed + failed + running,
            passed,
            failed,
            running,
        })
    };
    for (rollup, expected) in [
        (
            [run("CANCELLED", early), run("SUCCESS", late)],
            one(1, 0, 0),
        ),
        ([run("SUCCESS", late), run("SUCCESS", early)], one(1, 0, 0)),
        ([run("SUCCESS", early), run("", never)], one(0, 0, 1)),
        // A skipped run says nothing, so it replaces nothing.
        ([run("SUCCESS", early), run("SKIPPED", late)], one(1, 0, 0)),
        (
            [run("CANCELLED", early), run("SKIPPED", late)],
            one(0, 1, 0),
        ),
        // Cancelled while it waited, and the next one waits too.
        ([run("CANCELLED", never), run("", never)], one(0, 0, 1)),
        ([run("", never), run("CANCELLED", never)], one(0, 0, 1)),
        (
            [run("CANCELLED", never), run("CANCELLED", never)],
            one(0, 2, 0),
        ),
        (
            [run("CANCELLED", never), run("SUCCESS", early)],
            one(1, 0, 0),
        ),
        ([run("FAILURE", early), run("SUCCESS", late)], one(1, 1, 0)),
        (
            [run("SUCCESS", early), run("CANCELLED", late)],
            one(0, 1, 0),
        ),
        ([run("SUCCESS", early), run("SUCCESS", early)], one(2, 0, 0)),
    ] {
        assert_eq!(count_checks(&rollup), expected, "{rollup:?}");
    }
    let mut other = run("SUCCESS", late);
    other["workflowName"] = json!("Release");
    assert_eq!(count_checks(&[run("SUCCESS", early), other]), one(2, 0, 0));

    let view = r#"{"number":482,"title":"Login form","state":"OPEN","isDraft":true,"statusCheckRollup":[]}"#;
    assert_eq!(
        parse_pr_view(view),
        Some(PrReading {
            title: Some("Login form".into()),
            state: Some("draft".into()),
            checks: None,
            check_counts: None
        })
    );
    assert_eq!(
        parse_pr_view(r#"{"state":"MERGED","isDraft":false}"#)
            .unwrap()
            .state
            .as_deref(),
        Some("merged")
    );
    let running = parse_pr_view(
        r#"{"state":"OPEN","statusCheckRollup":[{"status":"QUEUED"},{"status":"COMPLETED","conclusion":"SUCCESS"}]}"#,
    )
    .unwrap();
    assert_eq!(running.checks.as_deref(), Some("pending"));
    assert_eq!(running.check_counts, one(1, 0, 1));
    assert_eq!(parse_pr_view("not json"), None);
}

#[test]
fn a_subagent_renamed_since_it_started_goes_by_its_title() {
    let child = |title: &str, metadata: serde_json::Value| {
        let title = title.into();
        let metadata = metadata.as_object().cloned();
        SessionSummary {
            title,
            metadata,
            ..SessionSummary::default()
        }
        .subagent_name()
    };
    let display = json!({ "name": "Explore" });
    let spawned = json!({ "subagent_display": display });
    let by_agent = json!({ "subagent_display": display, "title_by": "agent" });
    let by_person = json!({ "subagent_display": display, "title_manual": true });
    assert_eq!(child("A title", spawned).as_deref(), Some("Explore"));
    assert_eq!(
        child("Auth review", by_agent.clone()).as_deref(),
        Some("Auth review")
    );
    assert_eq!(
        child("Auth review", by_person).as_deref(),
        Some("Auth review")
    );
    assert_eq!(child(" ", by_agent).as_deref(), Some("Explore"));
    assert_eq!(child("A title", json!({})).as_deref(), Some("A title"));
    assert_eq!(child("", json!({})), None);
}

#[test]
fn subagents_read_their_status_and_label() {
    let child = SessionSummary {
        session_id: "s_child".into(),
        title: "".into(),
        status: Some("working".into()),
        metadata: json!({ "parent_session_id": "s", "subagent_display": { "name": "Explore" } })
            .as_object()
            .cloned(),
        created_at: 10,
        updated_at: 20,
        ..SessionSummary::default()
    };
    let item = subagent_item(&child, 2);
    assert_eq!(item.status, "running");
    assert_eq!(item.display.as_deref(), Some("Explore"));
    assert_eq!(item.title, "Explore");
    assert_eq!(item.ended_at_ms, None);
    assert_eq!(item.descendants, 2);
    assert_eq!(subagent_status(Some("error")), "failed");
    assert_eq!(subagent_status(Some("idle")), "done");
    assert_eq!(subagent_status(Some("done")), "done");
}

/// The index scans only what was added since, plus the last entry again (it
/// may have been streaming): the result equals one full scan.
#[test]
fn incremental_scanning_equals_a_full_scan() {
    let streaming = say("e2", "assistant", "Working on https://a.example.com");
    let finished = say(
        "e2",
        "assistant",
        "Working on https://a.example.com, opened https://github.com/o/r/pull/1",
    );
    let call = json!({ "entry_id": "e3", "message": {
        "role": "assistant", "timestamp": 1,
        "content": [{ "type": "function_call", "id": "w", "function_id": "shell::fs::write",
                      "arguments": { "path": "/tmp/x.txt", "content": "abc" } }],
    }});
    let written = result("e4", "w", "shell::fs::write", json!([]), Value::Null);
    let first = say("e1", "user", "start");

    let mut index = SessionIndex::default();
    index.apply(&[first.clone(), streaming], false);
    assert_eq!(index.last_entry_id.as_deref(), Some("e2"));
    // Next call: from the last entry again (now finished) to the newest.
    index.apply(&[finished.clone(), call.clone()], true);
    index.apply(&[call.clone(), written.clone()], true);
    // And once more with nothing new but the last entry.
    index.apply(std::slice::from_ref(&written), true);

    let full = scan(&[first, finished, call, written]);
    assert_eq!(index.entries, full.entries);
    let (prs, links, attachments, ..) = aggregate(&index, None);
    assert_eq!(prs.len(), 1);
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0].count, 1,
        "the rescanned entry is not counted twice"
    );
    assert_eq!(attachments.len(), 1);
}

#[test]
fn the_index_keeps_256_sessions() {
    let cache = ContextIndex::default();
    for i in 0..260 {
        cache.put(&format!("s{i}"), Arc::new(SessionIndex::default()));
    }
    assert_eq!(cache.len(), INDEX_SESSIONS);
    // A read refreshes recency: s6 survives the next eviction.
    assert!(cache.get("s6").is_some());
    cache.put("s260", Arc::new(SessionIndex::default()));
    assert!(cache.get("s6").is_some());
    assert!(cache.get("s4").is_none(), "the least recently used went");
    assert!(cache.get("s5").is_some());
    assert_eq!(cache.len(), INDEX_SESSIONS);
    cache.forget("s6");
    assert!(cache.get("s6").is_none());
}

/// A session past the weight bound evicts the least recently used; one
/// heavier than the bound stays, alone.
#[test]
fn the_index_is_bounded_by_weight() {
    let heavy = |n: usize| {
        let items: Vec<Value> = (0..n)
            .map(|i| {
                say(
                    &format!("e{i}"),
                    "user",
                    &format!("https://example.com/{i}"),
                )
            })
            .collect();
        Arc::new(scan(&items))
    };
    let index = heavy(1_000);
    assert_eq!(index.weight, 2_000, "each entry and its link");
    let cache = ContextIndex::default();
    let per = INDEX_WEIGHT / 2_000;
    for i in 0..per {
        cache.put(&format!("s{i}"), index.clone());
    }
    assert_eq!(cache.len(), per);
    assert_eq!(cache.weight(), INDEX_WEIGHT);
    cache.put("one-more", index.clone());
    assert_eq!(cache.len(), per);
    assert!(cache.get("s0").is_none());
    assert!(cache.weight() <= INDEX_WEIGHT);

    let giant = heavy(INDEX_WEIGHT / 2 + 1);
    cache.put("giant", giant.clone());
    assert_eq!(cache.len(), 1, "alone");
    assert_eq!(cache.weight(), giant.weight);
    // Rescanning the last entry takes its weight out before adding it again.
    let mut grown = (*giant).clone();
    let last = format!("e{}", INDEX_WEIGHT / 2);
    grown.apply(&[say(&last, "user", "no link now")], true);
    assert_eq!(grown.weight, giant.weight - 2, "the entry and its link");
}

#[test]
fn hosts_and_urls() {
    assert_eq!(
        host_of("https://user@Example.com:8080/x?y").as_deref(),
        Some("example.com:8080")
    );
    assert_eq!(host_of("ftp://x"), None);
    assert_eq!(
        urls_in("(see https://a.example.com/b)."),
        ["https://a.example.com/b"]
    );
    assert_eq!(
        urls_in("\"https://a.example.com/q?x=1\";"),
        ["https://a.example.com/q?x=1"]
    );
    assert!(parse_pull_request_url("https://github.com/o/r/issues/1").is_none());
}

// ── fetched pages (chat-ux W3.4) ──

fn fetch_call(id: &str, call: &str, url: &str, format: Option<&str>, at: i64) -> Value {
    let mut payload = json!({ "url": url });
    if let Some(format) = format {
        payload["format"] = json!(format);
    }
    json!({ "entry_id": id, "message": {
        "role": "assistant", "timestamp": at,
        "content": [{ "type": "function_call", "id": call, "function_id": "agent_call",
                      "arguments": { "function": "web::fetch", "payload": payload } }],
    }})
}

fn fetched(id: &str, call: &str, details: Value, at: i64) -> Value {
    let mut item = result(id, call, "web::fetch", json!([]), details);
    item["message"]["timestamp"] = json!(at);
    item
}

const NODE_PAGE: &str = "https://nodejs.org/en/about/previous-releases";

fn node_page() -> Value {
    json!({ "ok": true, "status": 200, "transformed": "markdown", "response_format": "text",
            "body": "Skip to content\n\n# Node.js Releases\n\nNode.js 26 reaches end of life on…" })
}

#[test]
fn fetched_links_listed() {
    let items = [
        say(
            "e1",
            "user",
            "When does Node 26 reach end of life? See https://nodejs.org/en/about/previous-releases",
        ),
        fetch_call("a1", "f1", NODE_PAGE, Some("markdown"), 2),
        fetched("r1", "f1", node_page(), 3),
        fetch_call("a2", "f2", "https://api.example.com/v1/status", None, 4),
        fetched(
            "r2",
            "f2",
            json!({ "ok": true, "status": 200, "body": "{\"up\":true}" }),
            5,
        ),
    ];
    let (_, links, ..) = lists(&items, json!({}));
    let rows: Vec<_> = links
        .iter()
        .map(|l| {
            (
                l.url.as_str(),
                l.source.as_str(),
                l.title.as_deref(),
                l.entry_id.as_str(),
                l.count,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "https://api.example.com/v1/status",
                "fetched",
                None,
                "r2",
                1
            ),
            (NODE_PAGE, "fetched", Some("Node.js Releases"), "r1", 2),
        ],
        "named and fetched is one fetched row; the entry is the call's result"
    );
    assert!(links.iter().all(|l| l.session_id.is_none()));
    let wire = serde_json::to_value(&links[1]).unwrap();
    assert_eq!(wire["source"], "fetched");
    assert!(wire.get("session_id").is_none());
    // A row read back without `source` (an older harness) is a text row.
    let old: LinkItem = serde_json::from_value(json!({
        "url": "https://a.example.com", "host": "a.example.com", "entry_id": "e1", "count": 1 }))
    .unwrap();
    assert_eq!(old.source, "text");
    let (_, text_only, ..) = lists(&items[..1], json!({}));
    assert_eq!(text_only[0].source, "text");
}

#[test]
fn fetched_link_from_subagent_has_session_id() {
    let parent = scan(&[
        say(
            "e1",
            "user",
            "Use a subagent to find when Node 26 reaches end of life.",
        ),
        say(
            "e3",
            "assistant",
            "Node 26 reaches end of life in April 2029.",
        ),
    ]);
    assert!(parent.entries.is_empty(), "no link of its own");
    let child = scan(&[
        fetch_call("c_a1", "f1", NODE_PAGE, Some("markdown"), 5_000),
        fetched("c_r1", "f1", node_page(), 6_000),
        say(
            "c_e2",
            "assistant",
            "End of life: April 2029, per https://nodejs.org/en/about/previous-releases",
        ),
    ]);
    let children = fetched_links(&child, "s_child");
    assert_eq!(children.len(), 1, "a subagent's text mentions stay its own");
    let (links, truncated) = links_with(&parent, &children);
    assert_eq!(truncated, None);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].url, NODE_PAGE);
    assert_eq!(links[0].source, "fetched");
    assert_eq!(links[0].session_id.as_deref(), Some("s_child"));
    assert_eq!(
        links[0].entry_id, "c_r1",
        "the call's result, in the subagent"
    );
    assert_eq!(links[0].title.as_deref(), Some("Node.js Releases"));

    // Named in this conversation too: one row, anchored here, still fetched.
    let named = scan(&[say(
        "e1",
        "user",
        "Check https://nodejs.org/en/about/previous-releases with a subagent",
    )]);
    let mut named = named;
    named.entries[0].at_ms = 1_000;
    let (links, _) = links_with(&named, &children);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source, "fetched");
    assert_eq!(links[0].session_id, None);
    assert_eq!(links[0].entry_id, "e1");
    assert_eq!(links[0].count, 2);
}

#[test]
fn redirect_final_url() {
    let items = [
        fetch_call(
            "a1",
            "f1",
            "https://nodejs.org/releases",
            Some("markdown"),
            2,
        ),
        fetched(
            "r1",
            "f1",
            json!({ "ok": true, "status": 200, "transformed": "markdown",
                    "body": "## Previous releases\n…",
                    "redirect_chain": ["https://nodejs.org/releases"],
                    "final_url": NODE_PAGE }),
            3,
        ),
        // An older web worker: no `final_url`, so the request URL.
        fetch_call("a2", "f2", "https://example.com/old", None, 4),
        fetched(
            "r2",
            "f2",
            json!({ "ok": true, "status": 200, "body": "moved",
                    "redirect_chain": ["https://example.com/old"] }),
            5,
        ),
    ];
    let (_, links, ..) = lists(&items, json!({}));
    assert_eq!(
        links
            .iter()
            .map(|l| (l.url.as_str(), l.title.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("https://example.com/old", None),
            (NODE_PAGE, Some("Previous releases")),
        ]
    );
}

#[test]
fn failed_fetch_ignored() {
    let mut errored = fetched(
        "r1",
        "f1",
        json!({ "ok": true, "status": 200, "body": "x" }),
        3,
    );
    errored["message"]["is_error"] = json!(true);
    let items = [
        fetch_call("a1", "f1", "https://a.example.com/x", None, 2),
        errored,
        fetch_call("a2", "f2", "https://b.example.com/x", None, 4),
        fetched(
            "r2",
            "f2",
            json!({ "ok": false, "error": "timeout", "message": "timed out" }),
            5,
        ),
        fetch_call("a3", "f3", "https://c.example.com/missing", None, 6),
        fetched(
            "r3",
            "f3",
            json!({ "ok": true, "status": 404, "body": "Not Found" }),
            7,
        ),
        fetch_call("a4", "f4", "http://127.0.0.1:3000/health", None, 8),
        fetched(
            "r4",
            "f4",
            json!({ "ok": true, "status": 200, "body": "ok" }),
            9,
        ),
    ];
    let (_, links, ..) = lists(&items, json!({}));
    assert_eq!(
        links.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(),
        ["http://127.0.0.1:3000/health"],
        "only the fetch that came back 2xx/3xx"
    );
    assert_eq!(
        first_heading("text\n#hashtag\n### Real one ##\n# Later"),
        Some("Real one".into())
    );
    assert_eq!(first_heading("no heading"), None);
}

/// The PR cache is bounded: the expired readings go first, then the oldest.
#[test]
fn the_pr_cache_is_bounded() {
    let mut cache: HashMap<String, PrCacheEntry> = HashMap::new();
    let old = Instant::now() - PR_TTL - Duration::from_secs(1);
    cache.insert("expired".into(), (old, None));
    let now = Instant::now();
    cache.insert("fresh-0".into(), (now, None));
    cache.insert("fresh-1".into(), (now + Duration::from_millis(1), None));
    remember_pr(
        &mut cache,
        "new-0".into(),
        (now + Duration::from_millis(2), None),
        3,
    );
    assert_eq!(cache.len(), 3);
    assert!(!cache.contains_key("expired"));
    remember_pr(
        &mut cache,
        "new-1".into(),
        (now + Duration::from_millis(3), None),
        3,
    );
    assert_eq!(cache.len(), 3);
    assert!(!cache.contains_key("fresh-0"), "the oldest went");
    // Reading one again replaces it in place.
    remember_pr(
        &mut cache,
        "new-1".into(),
        (now + Duration::from_millis(4), None),
        3,
    );
    assert_eq!(cache.len(), 3);
}

fn descendant(id: &str, message_count: u64, updated_at: i64, status: &str) -> Descendant {
    Descendant {
        summary: SessionSummary {
            session_id: id.into(),
            status: Some(status.into()),
            message_count,
            updated_at,
            ..SessionSummary::default()
        },
        by: files::FileBy {
            session_id: id.into(),
            name: None,
        },
        link_entry_id: None,
    }
}

/// The tree's state changes with any of its sessions, and tells its newest
/// change and whether one of them works.
#[test]
fn the_tree_state_follows_every_session() {
    let root = descendant("s", 10, 100, "done").summary;
    let children = vec![
        descendant("s_a", 4, 300, "done"),
        descendant("s_b", 2, 200, "done"),
    ];
    let (key, newest, working) = tree_state(&root, &children);
    assert_eq!((newest, working), (300, false));
    assert_eq!(tree_state(&root, &children).0, key);
    for changed in [
        vec![descendant("s_a", 5, 300, "done"), children[1].clone()],
        vec![descendant("s_a", 4, 301, "done"), children[1].clone()],
        vec![children[0].clone()],
    ] {
        assert_ne!(tree_state(&root, &changed).0, key);
    }
    let busy = vec![children[0].clone(), descendant("s_b", 2, 200, "working")];
    let (busy_key, _, working) = tree_state(&root, &busy);
    assert!(working);
    assert_ne!(busy_key, key);
}

fn inputs(key: u64, settled: bool, read_at: Instant, turn_files: usize) -> FilesInputs {
    let file = files::TurnFile {
        path: "/w/a.ts".into(),
        action: files::Action::Edited,
        by: None,
        at_ms: 1,
        entry_id: "e_t_1_0_assistant".into(),
    };
    FilesInputs {
        key,
        read_at,
        settled,
        turn_files: Arc::new(vec![file; turn_files]),
        stale: Arc::new(files::StalePaths::new()),
    }
}

/// Settled inputs serve until the tree changes; others only for a moment.
#[test]
fn the_inputs_serve_until_the_tree_changes() {
    let now = Instant::now();
    let Some(past) = now.checked_sub(INPUTS_TTL + Duration::from_millis(10)) else {
        return;
    };
    assert!(inputs(1, true, past, 0).serves(1));
    assert!(!inputs(1, true, now, 0).serves(2));
    assert!(inputs(1, false, now, 0).serves(1));
    assert!(!inputs(1, false, past, 0).serves(1));
}

#[test]
fn the_inputs_cache_is_bounded() {
    let mut cache = InputsCache::default();
    for i in 0..=INPUTS_SESSIONS {
        cache.put(&format!("s{i}"), inputs(1, true, Instant::now(), 1));
    }
    assert_eq!(cache.map.len(), INPUTS_SESSIONS);
    assert!(!cache.map.contains_key("s0"));
    cache.put("big", inputs(1, true, Instant::now(), INPUTS_WEIGHT));
    assert_eq!(cache.map.len(), 1);
    assert_eq!(cache.weight, INPUTS_WEIGHT + 1);
    cache.remove("big");
    assert_eq!((cache.map.len(), cache.weight), (0, 0));
}

/// What an ACP agent's fetch tool leaves: its input or its title names the
/// page, and its result is only text (acp-client).
#[test]
fn pages_an_acp_agent_fetched_are_listed() {
    let call = |id: &str, title: &str, input: Value| {
        json!({ "entry_id": format!("a_{id}"), "message": { "role": "assistant", "timestamp": 1,
            "content": [{ "type": "function_call", "id": id, "function_id": "agent::fetch",
                          "arguments": { "title": title, "kind": "fetch", "input": input } }] }})
    };
    let text = json!([{ "type": "text", "text": "Example Domain" }]);
    let mut failed = result("r3", "f3", "agent::fetch", text.clone(), Value::Null);
    failed["message"]["is_error"] = json!(true);
    let items = [
        call(
            "f1",
            "webfetch",
            json!({ "url": "https://example.com/docs" }),
        ),
        result("r1", "f1", "agent::fetch", text.clone(), Value::Null),
        call(
            "f2",
            "Fetch https://example.com/title",
            json!({ "prompt": "x" }),
        ),
        result("r2", "f2", "agent::fetch", text.clone(), Value::Null),
        call(
            "f3",
            "webfetch",
            json!({ "url": "https://example.com/gone" }),
        ),
        failed,
        call("f4", "Web search", json!({ "query": "iii" })),
        result("r4", "f4", "agent::fetch", text, Value::Null),
    ];
    let (_, links, _, _, _) = lists(&items, json!({}));
    let mut seen: Vec<(&str, &str, &str)> = links
        .iter()
        .map(|l| (l.url.as_str(), l.source.as_str(), l.entry_id.as_str()))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("https://example.com/docs", "fetched", "r1"),
            ("https://example.com/title", "fetched", "r2"),
        ]
    );
}

/// A session-manager that holds `entries`, and the entries it was asked for
/// one by one.
async fn session_manager(
    entries: Arc<Mutex<Vec<Value>>>,
) -> (SessionClient, Arc<Mutex<Vec<String>>>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let read = asked.clone();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let hello =
            json!({ "type": "workerregistered", "worker_id": "context-items", "features": [] });
        let _ = socket.send(Message::Text(hello.to_string().into())).await;
        while let Some(Ok(frame)) = socket.next().await {
            let request: Value =
                serde_json::from_str(frame.to_text().unwrap_or("")).unwrap_or(Value::Null);
            if request["type"] != "invokefunction" {
                continue;
            }
            let (function, payload) = (&request["function_id"], &request["data"]);
            let result = {
                let entries = entries.lock().unwrap();
                let at = |key: &str| entries.iter().position(|e| e["entry_id"] == payload[key]);
                match function.as_str().unwrap() {
                    "session::messages-tail" => json!({ "messages": [entries.last()] }),
                    "session::messages" => json!({ "messages": entries[..1] }),
                    "session::messages-range" => json!({ "messages":
                        entries[at("from_entry_id").unwrap()..=at("to_entry_id").unwrap()] }),
                    "session::get-message" => {
                        let id = payload["entry_id"].as_str().unwrap();
                        read.lock().unwrap().push(id.to_string());
                        json!({ "entry": entries[at("entry_id").unwrap()] })
                    }
                    _ => Value::Null,
                }
            };
            let reply = json!({ "type": "invocationresult", "function_id": function,
                                "invocation_id": request["invocation_id"], "result": result });
            let _ = socket.send(Message::Text(reply.to_string().into())).await;
        }
    });
    let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
    (SessionClient::new(Arc::new(iii), 5_000), asked)
}

/// acp-client completes a call where it is while it runs, and entries after
/// it can be scanned before that.
#[tokio::test]
async fn an_agents_call_completed_after_it_was_scanned_lists_what_it_did() {
    let calls = |fetch: Value, edit: Value| {
        json!({ "entry_id": "e1", "message": { "role": "assistant", "timestamp": 1, "content": [
            fetch, edit,
            { "type": "function_call", "id": "z", "function_id": "agent::other", "arguments": {} },
        ]}})
    };
    let call = |id: &str, kind: &str, arguments: Value| {
        json!({ "type": "function_call", "id": id, "function_id": format!("agent::{kind}"),
                "arguments": arguments })
    };
    let text = json!([{ "type": "text", "text": "ok" }]);
    let entries = Arc::new(Mutex::new(vec![
        calls(
            call("f", "other", json!({ "title": "webfetch" })),
            call("w", "edit", json!({ "title": "edit" })),
        ),
        result("r1", "z", "agent::other", text.clone(), Value::Null),
    ]));
    let (session, asked) = session_manager(entries.clone()).await;
    let summary: SessionSummary = serde_json::from_value(json!({ "session_id": "s1" })).unwrap();
    let index = rescan(&session, &summary, SessionIndex::default())
        .await
        .unwrap();
    assert_eq!(index.last_entry_id.as_deref(), Some("r1"));
    assert!(asked.lock().unwrap().is_empty());

    {
        let mut entries = entries.lock().unwrap();
        entries[0] = calls(
            call(
                "f",
                "fetch",
                json!({ "input": { "url": "https://example.com/docs" } }),
            ),
            call(
                "w",
                "edit",
                json!({ "locations": [{ "path": "/work/a.rs" }] }),
            ),
        );
        entries.push(result("r2", "f", "agent::fetch", text.clone(), Value::Null));
        entries.push(result("r3", "w", "agent::edit", text, Value::Null));
    }
    let index = rescan(&session, &summary, index).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), ["e1"], "read once for both results");
    let (_, links, ..) = aggregate(&index, None);
    let links: Vec<_> = links.iter().map(|l| (&*l.url, &*l.source)).collect();
    assert_eq!(links, [("https://example.com/docs", "fetched")]);
    assert_eq!(index.entries, scan(&entries.lock().unwrap()).entries);
    assert!(index.entries.iter().any(|e| !e.files.is_empty()));

    // The newest entry again asks for nothing more.
    let again = rescan(&session, &summary, index.clone()).await.unwrap();
    assert_eq!(again.entries, index.entries);
    assert_eq!(asked.lock().unwrap().len(), 1);
}
