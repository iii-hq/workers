//! `context-items.files` (chat-ux W2.1): the rows from a scanned transcript,
//! its subagents', the shell's turn log and the change counts.

use serde_json::{Value, json};

use super::*;
use crate::context_items::{SessionIndex, file_hits};

const ROOT: &str = "/home/demo/work/acme/api";

fn path(rel: &str) -> String {
    format!("{ROOT}/{rel}")
}

/// An assistant entry making one `agent_call` to `function`.
fn call(entry: &str, id: &str, function: &str, payload: Value, at: i64) -> Value {
    json!({ "entry_id": entry, "message": {
        "role": "assistant", "timestamp": at,
        "content": [{ "type": "function_call", "id": id, "function_id": "agent_call",
                      "arguments": { "function": function, "payload": payload,
                                     "description": "work" } }],
    }})
}

/// Its result.
fn result(entry: &str, id: &str, function: &str, details: Value, is_error: bool, at: i64) -> Value {
    json!({ "entry_id": entry, "message": {
        "role": "function_result", "function_call_id": id, "function_id": function,
        "content": [{ "type": "text", "text": details.to_string() }],
        "details": details, "is_error": is_error, "timestamp": at,
    }})
}

fn scan(items: &[Value]) -> SessionIndex {
    let mut index = SessionIndex::default();
    index.apply(items, false);
    index
}

fn own_rows(items: &[Value]) -> Vec<FileItem> {
    let hits = file_hits(&scan(items), None, None);
    rows(
        hits,
        &[],
        Some(ROOT),
        &ChangeCounts::new(),
        &StalePaths::new(),
    )
    .0
}

/// The Acme conversation: a batch read, an edit, a create, a delete and a
/// move, in the ide's own result shapes.
fn acme() -> Vec<Value> {
    vec![
        call(
            "e_a1",
            "c_read",
            "coder::read-file",
            json!({ "paths": [path("src/webhooks/retry.ts"), { "path": path("src/webhooks/send.ts") },
                              { "path": path("package.json"), "stat": true }] }),
            1_000,
        ),
        result(
            "e_r1",
            "c_read",
            "coder::read-file",
            json!({ "results": [
                { "path": path("src/webhooks/retry.ts"), "success": true, "content": "a\n", "mtime": 1_765_200_000 },
                { "path": path("src/webhooks/send.ts"), "success": true, "content": "b\n", "mtime": 1_765_200_001 },
                { "path": path("package.json"), "success": true, "lines_returned": 0, "mtime": 1_765_200_002 },
            ] }),
            false,
            1_100,
        ),
        call(
            "e_a2",
            "c_edit",
            "coder::update-file",
            json!({ "files": [{ "path": "src/webhooks/retry.ts", "ops": [] }] }),
            2_000,
        ),
        result(
            "e_r2",
            "c_edit",
            "coder::update-file",
            json!({ "results": [{ "path": path("src/webhooks/retry.ts"), "success": true,
                                  "applied": 1, "new_line_count": 60, "change_id": "chg_1" }] }),
            false,
            2_100,
        ),
        call(
            "e_a3",
            "c_new",
            "coder::create-file",
            json!({ "files": [{ "path": path("notes/plan.md"), "content": "# Plan\n" }] }),
            3_000,
        ),
        result(
            "e_r3",
            "c_new",
            "coder::create-file",
            json!({ "results": [{ "path": path("notes/plan.md"), "success": true,
                                  "bytes_written": 7, "change_id": "chg_2" }] }),
            false,
            3_100,
        ),
        call(
            "e_a4",
            "c_del",
            "coder::delete-file",
            json!({ "paths": [path("notes/retries.md")] }),
            4_000,
        ),
        result(
            "e_r4",
            "c_del",
            "coder::delete-file",
            json!({ "results": [{ "path": path("notes/retries.md"), "success": true, "removed": true }] }),
            false,
            4_100,
        ),
        call(
            "e_a5",
            "c_mv",
            "coder::move",
            json!({ "files": [{ "from": path("src/queue/retry.ts"), "to": path("src/queue/backoff.ts") }] }),
            5_000,
        ),
        result(
            "e_r5",
            "c_mv",
            "coder::move",
            json!({ "results": [{ "from": path("src/queue/retry.ts"), "to": path("src/queue/backoff.ts"),
                                  "success": true, "moved": true }] }),
            false,
            5_100,
        ),
    ]
}

fn row<'a>(rows: &'a [FileItem], rel: &str) -> &'a FileItem {
    rows.iter()
        .find(|row| row.path == path(rel))
        .unwrap_or_else(|| panic!("no row for {rel}: {rows:#?}"))
}

#[test]
fn files_from_coder_calls() {
    let rows = own_rows(&acme());
    let order: Vec<&str> = rows
        .iter()
        .map(|r| r.rel_path.as_deref().unwrap())
        .collect();
    assert_eq!(
        order,
        [
            "src/queue/backoff.ts",
            "notes/retries.md",
            "notes/plan.md",
            "src/webhooks/retry.ts",
            "src/webhooks/send.ts",
        ],
        "newest first; a stat probe is no read"
    );
    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!(retry.actions, ["read", "edited"]);
    assert!(retry.own);
    assert!(retry.by.is_empty());
    assert_eq!(retry.count, 2);
    assert_eq!(retry.entry_id, "e_r2", "the newest entry that touched it");
    assert_eq!(retry.last_at_ms, 2_100);
    assert_eq!(retry.read_at_ms, Some(1_100));
    assert_eq!(retry.added, None, "no counts read yet");
    assert_eq!(row(&rows, "notes/plan.md").actions, ["created"]);
    assert_eq!(row(&rows, "notes/retries.md").actions, ["deleted"]);
    let moved = row(&rows, "src/queue/backoff.ts");
    assert_eq!(moved.actions, ["moved"]);
    assert_eq!(
        moved.from.as_deref(),
        Some(path("src/queue/retry.ts").as_str())
    );
    assert_eq!(row(&rows, "src/webhooks/send.ts").actions, ["read"]);

    // The wire row, as the contract's example.
    let wire = serde_json::to_value(retry).unwrap();
    assert_eq!(
        wire,
        json!({ "path": path("src/webhooks/retry.ts"), "rel_path": "src/webhooks/retry.ts",
                "actions": ["read", "edited"], "by": [], "own": true, "entry_id": "e_r2",
                "last_at_ms": 2_100, "read_at_ms": 1_100, "count": 2 })
    );
}

#[test]
fn files_by_subagent() {
    let own = scan(&acme()[..2]);
    let child = scan(&[
        call(
            "e_c1",
            "k_read",
            "coder::read-file",
            json!({ "path": path("src/webhooks/send.ts") }),
            6_000,
        ),
        result(
            "e_c2",
            "k_read",
            "coder::read-file",
            json!({ "path": path("src/webhooks/send.ts"), "content": "b\n", "mtime": 1_765_200_001 }),
            false,
            6_100,
        ),
        call(
            "e_c3",
            "k_lint",
            "coder::read-file",
            json!({ "paths": [path("biome.json")] }),
            6_200,
        ),
        result(
            "e_c4",
            "k_lint",
            "coder::read-file",
            json!({ "results": [{ "path": path("biome.json"), "success": true, "content": "{}" }] }),
            false,
            6_300,
        ),
    ]);
    let lint = FileBy {
        session_id: "s_lint".into(),
        name: Some("Review send.ts".into()),
    };
    let mut hits = file_hits(&own, None, None);
    hits.extend(file_hits(&child, Some(&lint), Some("e_t1_c_spawn")));
    let (rows, _) = rows(
        hits,
        &[],
        Some(ROOT),
        &ChangeCounts::new(),
        &StalePaths::new(),
    );

    let biome = row(&rows, "biome.json");
    assert!(!biome.own, "only the subagent read it");
    assert_eq!(biome.by, std::slice::from_ref(&lint));
    assert_eq!(
        biome.entry_id, "e_t1_c_spawn",
        "the subagent's result in this conversation"
    );
    let send = row(&rows, "src/webhooks/send.ts");
    assert!(send.own);
    assert_eq!(send.by, [lint]);
    assert_eq!(send.count, 2);
    assert!(row(&rows, "src/webhooks/retry.ts").by.is_empty());
}

#[test]
fn files_merge_shell_turns() {
    let answer = json!({ "session_id": "s_main", "turns": [
        { "turn_id": "t_2", "started_at": 9_000, "ended_at": 9_500, "file_count": 2, "files": [
            { "path": path("src/webhooks/send.ts"), "kind": "modified",
              "agent": { "session_id": "s_lint", "name": "Review send.ts" } },
            { "path": path("dist/index.js"), "kind": "created" },
        ] },
        { "turn_id": "t_1", "started_at": 1_000, "ended_at": 5_200, "file_count": 1, "files": [
            { "path": path("src/webhooks/retry.ts"), "kind": "modified",
              "agent": { "session_id": "s_main" } },
        ] },
    ] });
    let turn_files = turn_files(&answer, "s_main");
    assert_eq!(turn_files.len(), 3);
    assert_eq!(turn_files[2].by, None, "this conversation's own change");
    let hits = file_hits(&scan(&acme()), None, None);
    let (rows, _) = rows(
        hits,
        &turn_files,
        Some(ROOT),
        &ChangeCounts::new(),
        &StalePaths::new(),
    );

    let send = row(&rows, "src/webhooks/send.ts");
    assert_eq!(send.actions, ["read", "edited"], "the log adds the edit");
    assert!(send.own);
    assert_eq!(send.by.len(), 1);
    assert_eq!(send.by[0].session_id, "s_lint");
    assert_eq!(send.count, 1, "the log adds no call");
    assert_eq!(send.last_at_ms, 1_100, "the transcript's time stands");

    let dist = row(&rows, "dist/index.js");
    assert_eq!(dist.actions, ["created"]);
    assert!(dist.own);
    assert_eq!(dist.count, 1);
    assert_eq!(dist.last_at_ms, 9_500);
    assert_eq!(dist.entry_id, "e_t_2_0_assistant");
    assert_eq!(rows[0].path, dist.path, "the newest row");

    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!(retry.actions, ["read", "edited"], "no action twice");
    assert!(retry.by.is_empty());
}

#[test]
fn failed_calls_ignored() {
    let items = [
        call(
            "e_a1",
            "c_bad",
            "coder::update-file",
            json!({ "files": [{ "path": path("src/a.ts"), "ops": [] }] }),
            1_000,
        ),
        result(
            "e_r1",
            "c_bad",
            "coder::update-file",
            json!({ "error": { "code": "C301", "message": "stale anchor" } }),
            true,
            1_100,
        ),
        call(
            "e_a2",
            "c_batch",
            "coder::read-file",
            json!({ "paths": [path("src/b.ts"), path("src/missing.ts")] }),
            2_000,
        ),
        result(
            "e_r2",
            "c_batch",
            "coder::read-file",
            json!({ "results": [
                { "path": path("src/b.ts"), "success": true, "content": "b" },
                { "path": path("src/missing.ts"), "success": false,
                  "error": { "code": "C211", "message": "not found" } },
            ] }),
            false,
            2_100,
        ),
        call(
            "e_a3",
            "c_write",
            "shell::fs::write",
            json!({ "path": path("out.txt"), "content": "x" }),
            3_000,
        ),
        result(
            "e_r3",
            "c_write",
            "shell::fs::write",
            json!({ "error": "denied" }),
            true,
            3_100,
        ),
    ];
    let rows = own_rows(&items);
    let paths: Vec<&str> = rows
        .iter()
        .map(|r| r.rel_path.as_deref().unwrap())
        .collect();
    assert_eq!(paths, ["src/b.ts"]);
}

#[test]
fn rel_path_inside_root() {
    let items = [
        call(
            "e_a1",
            "c1",
            "coder::read-file",
            json!({ "path": "./src/webhooks/retry.ts" }),
            1_000,
        ),
        // A capped result: the arguments name the file.
        result(
            "e_r1",
            "c1",
            "coder::read-file",
            json!({ "result_capped": { "original_bytes": 9_000_000, "max_bytes": 1_000_000 } }),
            false,
            1_100,
        ),
        call(
            "e_a2",
            "c2",
            "shell::fs::write",
            json!({ "path": "/tmp/report.txt", "content": "x" }),
            2_000,
        ),
        result(
            "e_r2",
            "c2",
            "shell::fs::write",
            json!({ "ok": true }),
            false,
            2_100,
        ),
    ];
    let rows = own_rows(&items);
    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!(retry.rel_path.as_deref(), Some("src/webhooks/retry.ts"));
    let outside = rows.iter().find(|r| r.path == "/tmp/report.txt").unwrap();
    assert_eq!(outside.rel_path, None);
    assert_eq!(outside.actions, ["edited"]);
    assert_eq!(relative(ROOT, Some(ROOT)), None, "the folder itself");
    assert_eq!(
        relative(&format!("{ROOT}x/a"), Some(ROOT)),
        None,
        "a sibling"
    );
    assert_eq!(absolute("a.ts", None), "a.ts");
}

/// The model's paths are normalized: `src/./a.ts`, `src//a.ts` and
/// `src/lib/../a.ts` are one row with `src/a.ts`; a path that leaves the
/// folder has no `rel_path`.
#[test]
fn dot_segments_and_double_slashes_are_one_row() {
    let read = |entry: &str, id: &str, file: &str, at: i64| {
        [
            call(entry, id, "coder::read-file", json!({ "path": file }), at),
            result(
                &format!("{entry}r"),
                id,
                "coder::read-file",
                // Capped: the arguments name the file.
                json!({ "result_capped": { "original_bytes": 9, "max_bytes": 1 } }),
                false,
                at + 10,
            ),
        ]
    };
    let items: Vec<Value> = [
        read("e_1", "c1", "src/./a.ts", 1_000),
        read("e_2", "c2", "src/a.ts", 2_000),
        read("e_3", "c3", "src//a.ts", 3_000),
        read("e_4", "c4", &format!("{ROOT}/src/lib/../a.ts"), 4_000),
        read("e_5", "c5", "../x", 5_000),
        read("e_6", "c6", "../../etc/hosts", 6_000),
    ]
    .concat();
    let rows = own_rows(&items);
    let a: Vec<_> = rows.iter().filter(|r| r.path.ends_with("/a.ts")).collect();
    assert_eq!(a.len(), 1, "{rows:?}");
    assert_eq!(a[0].path, path("src/a.ts"));
    assert_eq!(a[0].rel_path.as_deref(), Some("src/a.ts"));
    assert_eq!(a[0].count, 4);
    let x = rows.iter().find(|r| r.path.ends_with("/x")).unwrap();
    assert_eq!(x.path, "/home/demo/work/acme/x");
    assert_eq!(x.rel_path, None, "outside the folder");
    let hosts = rows.iter().find(|r| r.path.ends_with("hosts")).unwrap();
    assert_eq!(hosts.path, "/home/demo/work/etc/hosts");
    assert_eq!(hosts.rel_path, None);

    assert_eq!(normalize("/a/./b//c/../d"), "/a/b/d");
    assert_eq!(normalize("/../.."), "/");
    assert_eq!(normalize("../a/./b"), "../a/b");
    assert_eq!(normalize("a/.."), ".");
    assert_eq!(normalize(""), "");
    assert_eq!(relative("../x", Some(ROOT)), None);
    assert_eq!(relative(&format!("{ROOT}/../x"), Some(ROOT)), None);
    assert_eq!(
        relative(&format!("{ROOT}/../api/a.ts"), Some(ROOT)).as_deref(),
        Some("a.ts")
    );
    assert_eq!(
        relative(&format!("{ROOT}/a.ts"), Some(&format!("{ROOT}/"))).as_deref(),
        Some("a.ts")
    );
    assert_eq!(
        relative("/etc/hosts", Some("/")).as_deref(),
        Some("etc/hosts")
    );
}

#[test]
fn counts_from_change_diff() {
    assert_eq!(line_counts("a\nb\nc\n", "a\nb\nc\n"), (0, 0));
    assert_eq!(line_counts("a\nb\nc\n", "a\nB\nc\nd\n"), (2, 1));
    assert_eq!(line_counts("", "x\ny\n"), (2, 0));
    assert_eq!(line_counts("x\ny\n", ""), (0, 2));
    // A line moved down: one out, one in.
    assert_eq!(line_counts("1\n2\n3\n4\n", "2\n3\n4\n1\n"), (1, 1));
    let answer = json!({ "path": path("src/webhooks/retry.ts"),
        "old_contents": "export const a = 1\nexport const b = 2\nexport const c = 3\n",
        "new_contents": "export const a = 1\nexport const b = 20\nexport const c = 3\nexport const d = 4\n",
        "is_binary": false });
    assert_eq!(diff_counts(&answer), Some((2, 1)));
    assert_eq!(
        diff_counts(&json!({ "path": "/a.png", "is_binary": true })),
        None
    );

    let mut items = acme();
    // A second edit of retry.ts.
    items.push(call(
        "e_a6",
        "c_edit2",
        "coder::update-file",
        json!({ "files": [{ "path": path("src/webhooks/retry.ts"), "ops": [] }] }),
        6_000,
    ));
    items.push(result(
        "e_r6",
        "c_edit2",
        "coder::update-file",
        json!({ "results": [{ "path": path("src/webhooks/retry.ts"), "success": true,
                              "change_id": "chg_3" }] }),
        false,
        6_100,
    ));
    let hits = file_hits(&scan(&items), None, None);
    let table = table(hits.clone(), &[], Some(ROOT), &StalePaths::new());
    assert_eq!(
        table.missing_changes(|_| None),
        ["chg_3", "chg_1", "chg_2"],
        "newest row first (retry.ts, then plan.md), newest change first"
    );
    let counts = ChangeCounts::from([
        ("chg_1".to_string(), Some((6, 3))),
        ("chg_2".to_string(), Some((1, 0))),
        ("chg_3".to_string(), Some((2, 2))),
    ]);
    assert!(
        table
            .missing_changes(|id| counts.get(id).copied())
            .is_empty()
    );
    let (rows, _) = rows(hits, &[], Some(ROOT), &counts, &StalePaths::new());
    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!((retry.added, retry.removed), (Some(8), Some(5)));
    let plan = row(&rows, "notes/plan.md");
    assert_eq!((plan.added, plan.removed), (Some(1), Some(0)));
    let send = row(&rows, "src/webhooks/send.ts");
    assert_eq!((send.added, send.removed), (None, None), "a read only");
}

#[test]
fn counts_absent_after_restart() {
    let hits = file_hits(&scan(&acme()), None, None);
    // The ide restarted: chg_1 is gone from its journal, chg_2 was read before.
    let counts = ChangeCounts::from([
        ("chg_1".to_string(), None),
        ("chg_2".to_string(), Some((1, 0))),
    ]);
    assert!(
        table(hits.clone(), &[], Some(ROOT), &StalePaths::new())
            .missing_changes(|id| counts.get(id).copied())
            .is_empty(),
        "a change the journal lost is not asked again"
    );
    let (rows, _) = rows(hits, &[], Some(ROOT), &counts, &StalePaths::new());
    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!((retry.added, retry.removed), (None, None));
    assert_eq!(row(&rows, "notes/plan.md").added, Some(1));
    let wire = serde_json::to_value(retry).unwrap();
    assert!(wire.get("added").is_none() && wire.get("removed").is_none());
}

#[test]
fn files_truncated() {
    let mut items = Vec::new();
    for i in 0..205_i64 {
        items.push(call(
            &format!("e_a{i}"),
            &format!("c{i}"),
            "coder::read-file",
            json!({ "path": path(&format!("src/f{i}.ts")) }),
            i * 10,
        ));
        items.push(result(
            &format!("e_r{i}"),
            &format!("c{i}"),
            "coder::read-file",
            json!({ "path": path(&format!("src/f{i}.ts")), "content": "x" }),
            false,
            i * 10 + 1,
        ));
    }
    let hits = file_hits(&scan(&items), None, None);
    let (rows, left) = rows(
        hits,
        &[],
        Some(ROOT),
        &ChangeCounts::new(),
        &StalePaths::new(),
    );
    assert_eq!(rows.len(), MAX_FILES);
    assert_eq!(left, Some(5));
    assert_eq!(rows[0].rel_path.as_deref(), Some("src/f204.ts"));
    assert_eq!(rows[199].rel_path.as_deref(), Some("src/f5.ts"));

    let (_, left) = rows_of_one();
    assert_eq!(left, None);
}

fn rows_of_one() -> (Vec<FileItem>, Option<u32>) {
    let hits = file_hits(&scan(&acme()[..2]), None, None);
    rows(
        hits,
        &[],
        Some(ROOT),
        &ChangeCounts::new(),
        &StalePaths::new(),
    )
}

/// The read ledger's stale paths reach the rows.
#[test]
fn stale_rows_carry_who_changed_them() {
    let hits = file_hits(&scan(&acme()[..2]), None, None);
    let stale = StalePaths::from([(
        path("src/webhooks/retry.ts"),
        Some(ChangedBy {
            session_id: "s_w".into(),
            title: Some("Webhook retries".into()),
        }),
    )]);
    let (rows, _) = rows(hits, &[], Some(ROOT), &ChangeCounts::new(), &stale);
    let retry = row(&rows, "src/webhooks/retry.ts");
    assert_eq!(retry.stale, Some(true));
    assert_eq!(
        serde_json::to_value(&retry.changed_by).unwrap(),
        json!({ "session_id": "s_w", "title": "Webhook retries" })
    );
    assert_eq!(row(&rows, "src/webhooks/send.ts").stale, None);
}

/// Only the rows sent need their counts: a file past the first 200 asks
/// for no change diff, and a row with a change the journal lost asks for no
/// more of its changes.
#[test]
fn counts_read_for_the_rows_sent_only() {
    let mut items = Vec::new();
    for i in 0..205_i64 {
        let file = path(&format!("src/f{i}.ts"));
        items.push(call(
            &format!("e_a{i}"),
            &format!("c{i}"),
            "coder::update-file",
            json!({ "files": [{ "path": file, "ops": [] }] }),
            i * 10,
        ));
        items.push(result(
            &format!("e_r{i}"),
            &format!("c{i}"),
            "coder::update-file",
            json!({ "results": [{ "path": file, "success": true, "change_id": format!("chg_{i}") }] }),
            false,
            i * 10 + 1,
        ));
    }
    let hits = file_hits(&scan(&items), None, None);
    let mut table = table(hits, &[], Some(ROOT), &StalePaths::new());
    assert_eq!(table.left, Some(5));
    let missing = table.missing_changes(|_| None);
    assert_eq!(missing.len(), MAX_FILES, "one per row sent");
    assert_eq!(missing[0], "chg_204");
    assert!(
        !missing.iter().any(|id| id == "chg_0" || id == "chg_4"),
        "rows left out"
    );

    // f204 lost its change; the rest are counted.
    let known = |id: &str| -> Known {
        match id {
            "chg_204" => Some(None),
            "chg_203" => None,
            _ => Some(Some((2, 1))),
        }
    };
    assert_eq!(table.missing_changes(known), ["chg_203"]);
    table.fill_counts(known);
    assert_eq!(
        (table.rows[0].added, table.rows[0].removed),
        (None, None),
        "lost"
    );
    assert_eq!(table.rows[1].added, None, "not read yet");
    assert_eq!(
        (table.rows[2].added, table.rows[2].removed),
        (Some(2), Some(1))
    );
}

/// A row with two changes, one lost: nothing more to read for it.
#[test]
fn a_row_with_a_lost_change_needs_no_more() {
    let mut items = acme();
    items.push(call(
        "e_a6",
        "c_edit2",
        "coder::update-file",
        json!({ "files": [{ "path": path("src/webhooks/retry.ts"), "ops": [] }] }),
        6_000,
    ));
    items.push(result(
        "e_r6",
        "c_edit2",
        "coder::update-file",
        json!({ "results": [{ "path": path("src/webhooks/retry.ts"), "success": true,
                              "change_id": "chg_3" }] }),
        false,
        6_100,
    ));
    let table = table(
        file_hits(&scan(&items), None, None),
        &[],
        Some(ROOT),
        &StalePaths::new(),
    );
    let lost_first = |id: &str| -> Known { (id == "chg_1").then_some(None) };
    assert_eq!(
        table.missing_changes(lost_first),
        ["chg_2"],
        "retry.ts needs no chg_3"
    );
}

/// The cache keeps the changes learnt last: past its size the oldest go,
/// one at a time (it never starts over).
#[test]
fn the_count_cache_drops_the_oldest() {
    let mut cache = CountCache::default();
    for i in 0..5 {
        cache.remember(format!("c{i}"), Some((i, 0)), 3);
    }
    assert_eq!(cache.counts.len(), 3);
    assert!(!cache.counts.contains_key("c0") && !cache.counts.contains_key("c1"));
    assert_eq!(cache.counts.get("c4"), Some(&Some((4, 0))));
    // Learning one again keeps its place.
    cache.remember("c2".into(), None, 3);
    cache.remember("c5".into(), None, 3);
    assert!(!cache.counts.contains_key("c2"), "c2 was the oldest learnt");
    assert_eq!(cache.order.len(), 3);
}

/// One tool call of an ACP agent, as acp-client writes it, and its result.
fn agent(
    id: &str,
    kind: &str,
    arguments: Value,
    text: &str,
    is_error: bool,
    at: i64,
) -> [Value; 2] {
    let function_id = format!("agent::{kind}");
    [
        json!({ "entry_id": format!("a_{id}"), "message": {
            "role": "assistant", "timestamp": at,
            "content": [{ "type": "function_call", "id": id, "function_id": function_id,
                          "arguments": arguments }],
        }}),
        json!({ "entry_id": format!("r_{id}"), "message": {
            "role": "function_result", "function_call_id": id, "function_id": function_id,
            "content": [{ "type": "text", "text": text }], "is_error": is_error,
            "timestamp": at + 1,
        }}),
    ]
}

#[test]
fn an_acp_agents_tools_name_their_files() {
    let at = |rel: &str| json!([{ "path": path(rel), "line": 3 }]);
    let items = [
        // OpenCode leaves its locations empty: the path is in its input.
        agent(
            "c1",
            "read",
            json!({ "title": "a.ts", "kind": "read", "locations": [],
                    "input": { "filePath": path("src/a.ts") } }),
            "a",
            false,
            1_000,
        ),
        agent(
            "c2",
            "edit",
            json!({ "title": "Edit", "kind": "edit", "locations": at("src/a.ts"),
                    "input": { "path": "elsewhere.ts" } }),
            "Edited /elsewhere.ts",
            false,
            2_000,
        ),
        // Only the diff of its result says what changed.
        agent(
            "c3",
            "edit",
            json!({ "title": "Apply patch", "kind": "edit" }),
            &format!("Done.\nEdited {}\nEdited nothing", path("src/b.ts")),
            false,
            3_000,
        ),
        agent(
            "c4",
            "delete",
            json!({ "title": "Delete", "kind": "delete", "input": { "TargetFile": "src/c.ts" } }),
            "",
            false,
            4_000,
        ),
        agent(
            "c5",
            "move",
            json!({ "title": "Move", "kind": "move",
                    "locations": [{ "path": path("src/d.ts") }, { "path": path("src/e.ts") }] }),
            "",
            false,
            5_000,
        ),
        // A failed edit changed nothing, and a search reads no file.
        agent(
            "c6",
            "edit",
            json!({ "title": "Edit", "kind": "edit", "locations": at("src/f.ts") }),
            "no match",
            true,
            6_000,
        ),
        agent(
            "c7",
            "search",
            json!({ "title": "grep", "kind": "search", "input": { "path": path("src") } }),
            "",
            false,
            7_000,
        ),
    ]
    .concat();
    let rows = own_rows(&items);
    let seen: Vec<(&str, Vec<&str>)> = rows
        .iter()
        .map(|r| {
            let actions = r.actions.iter().map(String::as_str).collect();
            (r.rel_path.as_deref().unwrap(), actions)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("src/e.ts", vec!["moved"]),
            ("src/c.ts", vec!["deleted"]),
            ("src/b.ts", vec!["edited"]),
            ("src/a.ts", vec!["read", "edited"]),
        ]
    );
    assert_eq!(rows[0].from.as_deref(), Some(path("src/d.ts").as_str()));
    assert_eq!(rows[3].entry_id, "r_c2");
}
