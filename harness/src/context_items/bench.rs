//! Measurements of `harness::context-items` on long synthetic sessions, no
//! engine: the in-memory work of one call (the index cache, the lists, the
//! `files` rows, the change-count lookups, the response's JSON), the size of
//! what it keeps, and the read ledger's and writers map's stored size.
//!
//! ```sh
//! cargo test --release --lib context_items::bench -- --ignored --nocapture --test-threads 1
//! ```
//!
//! RPCs are not timed here; each call's RPC count, and the bytes the turn
//! log and the ledger bring when read, are printed instead.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::file_ledger::{LEDGER_FILES, Ledger, WRITERS_KEPT, Writer, writers_past};

const ROOT: &str = "/work/perf-acme";

/// One measured shape.
#[derive(Debug, Clone, Copy)]
struct Shape {
    entries: usize,
    files: usize,
    subagents: usize,
}

/// A transcript in `session::messages-range` items, and what it did.
struct Transcript {
    items: Vec<Value>,
    reads: Vec<(String, i64)>,
    writes: usize,
}

/// Paths `0..n` of the synthetic folder.
fn paths(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("{ROOT}/src/mod_{:02}/file_{i:05}.ts", i % 40))
        .collect()
}

/// A conversation of about `entries` entries over `files`: user turns of
/// three steps, four calls a step. Reads cover every file once (batched
/// when the entries are few), then edits cycle over a third of the files
/// (many edits per file), every tenth call a create; a link every turn.
fn transcript(prefix: &str, entries: usize, files: &[String], start_ms: i64) -> Transcript {
    const CALLS: usize = 4;
    const STEPS: usize = 3;
    // A turn: user + STEPS × (assistant + CALLS results) + a closing text.
    let per_turn = 1 + STEPS * (1 + CALLS) + 1;
    let turns = entries.div_ceil(per_turn).max(1);
    let ops = turns * STEPS * CALLS;
    let batch = files.len().div_ceil((ops / 2).max(1)).max(1);
    let edited = (files.len() / 3).max(1);
    let mut items = Vec::with_capacity(turns * per_turn);
    let mut reads = Vec::new();
    let mut writes = 0;
    let mut at = start_ms;
    let mut read_cursor = 0;
    let mut edit_cursor = 0;
    let mut op = 0;
    for turn in 0..turns {
        at += 1_000;
        items.push(json!({ "entry_id": format!("e_{prefix}t{turn}_user"), "message": {
            "role": "user", "timestamp": at,
            "content": [{ "type": "text", "text": format!(
                "Turn {turn}: see https://docs.example.com/{prefix}/page{} and fix it.", turn % 50) }],
        }}));
        for step in 0..STEPS {
            at += 100;
            let mut calls = Vec::new();
            let mut results = Vec::new();
            for call in 0..CALLS {
                let id = format!("call_{prefix}{turn}_{step}_{call}");
                let entry_id = format!("e_{prefix}t{turn}_{id}");
                at += 10;
                let (function, payload, details) = if read_cursor < files.len() {
                    let chunk: Vec<&String> = files[read_cursor..].iter().take(batch).collect();
                    read_cursor += chunk.len();
                    let mtime = at / 1000;
                    for path in &chunk {
                        reads.push(((*path).clone(), at));
                    }
                    let results: Vec<Value> = chunk
                        .iter()
                        .map(|path| {
                            json!({ "path": path, "success": true,
                                            "content": "export const x = 1;\n".repeat(20),
                                            "mtime": mtime })
                        })
                        .collect();
                    (
                        "coder::read-file",
                        json!({ "paths": chunk }),
                        json!({ "results": results }),
                    )
                } else if op % 10 == 9 {
                    let path = format!("{ROOT}/new/{prefix}created_{op:05}.ts");
                    writes += 1;
                    (
                        "coder::create-file",
                        json!({ "files": [{ "path": path, "content": "x\n" }] }),
                        json!({ "results": [{ "path": path, "success": true, "bytes_written": 2,
                                              "change_id": format!("chg_{prefix}{op}") }] }),
                    )
                } else {
                    let path = &files[edit_cursor % edited];
                    edit_cursor += 1;
                    writes += 1;
                    (
                        "coder::update-file",
                        json!({ "files": [{ "path": path, "ops": [] }] }),
                        json!({ "results": [{ "path": path, "success": true, "applied": 1,
                                              "new_line_count": 21,
                                              "change_id": format!("chg_{prefix}{op}") }] }),
                    )
                };
                op += 1;
                calls.push(
                    json!({ "type": "function_call", "id": id, "function_id": "agent_call",
                                   "arguments": { "function": function, "payload": payload,
                                                  "description": "work" } }),
                );
                results.push(json!({ "entry_id": entry_id, "message": {
                    "role": "function_result", "function_call_id": id, "function_id": function,
                    "content": [{ "type": "text", "text": "ok" }],
                    "details": details, "is_error": false, "timestamp": at,
                }}));
            }
            items.push(
                json!({ "entry_id": format!("e_{prefix}t{turn}_{step}_assistant"), "message": {
                    "role": "assistant", "timestamp": at, "content": calls,
                }}),
            );
            items.extend(results);
        }
        at += 100;
        items.push(
            json!({ "entry_id": format!("e_{prefix}t{turn}_end"), "message": {
                "role": "assistant", "timestamp": at,
                "content": [{ "type": "text", "text": "Done." }],
            }}),
        );
    }
    Transcript {
        items,
        reads,
        writes,
    }
}

fn summary(id: &str, parent: Option<&str>, index: usize, updated_at: i64) -> SessionSummary {
    let mut metadata = serde_json::Map::new();
    metadata.insert(
        crate::types::turn::FS_SCOPE_KEY.into(),
        json!({ "root": ROOT }),
    );
    if let Some(parent) = parent {
        metadata.insert("parent_session_id".into(), json!(parent));
        metadata.insert("parent_turn_id".into(), json!(format!("t_spawn{index}")));
        metadata.insert(
            "function_call_id".into(),
            json!(format!("call_spawn{index}")),
        );
        metadata.insert("subagent_display".into(), json!({ "name": "Explore" }));
    }
    SessionSummary {
        session_id: id.into(),
        title: format!("perf {id}"),
        description: String::new(),
        status: Some("idle".into()),
        status_reason: None,
        forked_from: None,
        metadata: Some(metadata),
        message_count: 0,
        created_at: 1,
        updated_at,
        kind: Some("user".into()),
    }
}

/// A session of the shape: the conversation and its subagents.
struct Built {
    root: SessionSummary,
    root_items: Vec<Value>,
    children: Vec<(Descendant, Vec<Value>)>,
    reads: Vec<(String, i64)>,
    writes: usize,
}

fn build(shape: Shape) -> Built {
    let files = paths(shape.files);
    let root = transcript("r", shape.entries, &files, 1_765_000_000_000);
    let mut reads = root.reads.clone();
    let mut writes = root.writes;
    let mut children = Vec::new();
    let child_entries = (shape.entries / 5).max(100);
    for c in 0..shape.subagents {
        // Each subagent reads and edits a quarter of the files, overlapping.
        let quarter = (shape.files / 4).max(1);
        let offset = c * shape.files / shape.subagents.max(1);
        let slice: Vec<String> = (0..quarter)
            .map(|i| files[(offset + i) % files.len()].clone())
            .collect();
        let start = 1_765_000_000_000 + (c as i64) * 7_919_000;
        let t = transcript(&format!("c{c}"), child_entries, &slice, start);
        reads.extend(t.reads.iter().cloned());
        writes += t.writes;
        let id = format!("s_child{c}");
        let mut child = summary(&id, Some("s_root"), c, start + 1_000_000);
        child.message_count = t.items.len() as u64;
        children.push((
            Descendant {
                by: files::FileBy {
                    session_id: id.clone(),
                    name: child.subagent_name(),
                },
                link_entry_id: spawn_entry_id(&child),
                summary: child,
            },
            t.items,
        ));
    }
    let mut root_summary = summary("s_root", None, 0, 2_000_000_000_000);
    root_summary.message_count = root.items.len() as u64;
    Built {
        root: root_summary,
        root_items: root.items,
        children,
        reads,
        writes,
    }
}

/// Scan a whole transcript as `refresh` does from the start: pages of
/// [`PAGE`] items.
fn full_scan(items: &[Value], summary: &SessionSummary) -> SessionIndex {
    let mut index = SessionIndex::default();
    for page in items.chunks(PAGE as usize) {
        index.apply(page, false);
    }
    index.scanned = true;
    index.message_count = summary.message_count;
    index.updated_at = summary.updated_at;
    index
}

/// A session's index as `refresh` finds it unchanged: from the cache.
fn fresh(cache: &ContextIndex, summary: &SessionSummary) -> Arc<SessionIndex> {
    let index = cache.get(&summary.session_id).expect("indexed");
    assert!(
        index.scanned
            && index.message_count == summary.message_count
            && index.updated_at == summary.updated_at,
        "warm"
    );
    index
}

/// What `files` reads besides the transcripts, as the engine sends it: the
/// shell's turn log (40 turns of 30 files, about the test engine's at its
/// largest) and the conversation's read ledger.
struct Inputs {
    turns: Vec<u8>,
    ledger: Vec<u8>,
}

impl Inputs {
    fn of(built: &Built, ledger: &Ledger) -> Self {
        let turns: Vec<Value> = (0..40)
            .map(|t| {
                let files: Vec<Value> = (0..30)
                    .map(|f| {
                        let n = t * 30 + f;
                        let mut file = json!({
                            "kind": if n % 5 == 0 { "created" } else { "modified" },
                            "path": format!("{ROOT}/src/mod_{:02}/file_{n:05}.ts", n % 40),
                            "root": ROOT,
                        });
                        if let Some((child, _)) = built.children.get(n % 3) {
                            file["agent"] = json!({ "session_id": child.summary.session_id });
                        }
                        file
                    })
                    .collect();
                json!({
                    "turn_id": format!("t_{t:032x}"),
                    "title": format!("Turn {t}: continue."),
                    "started_at": 1_765_000_000_000_i64 + t as i64 * 60_000,
                    "ended_at": 1_765_000_030_000_i64 + t as i64 * 60_000,
                    "file_count": files.len(),
                    "files": files,
                })
            })
            .collect();
        let mut ledger = ledger.clone();
        for (n, entry) in ledger.files.values_mut().enumerate() {
            entry.stale = n % 10 == 0;
        }
        Self {
            turns: serde_json::to_vec(&json!({ "session_id": "s_root", "turns": turns }))
                .expect("json"),
            ledger: serde_json::to_vec(&ledger).expect("json"),
        }
    }

    /// What a call makes of them once read.
    fn read(&self) -> (Arc<Vec<files::TurnFile>>, Arc<files::StalePaths>) {
        let turns: Value = serde_json::from_slice(&self.turns).expect("json");
        let ledger: Ledger = serde_json::from_slice(&self.ledger).expect("json");
        (
            Arc::new(files::turn_files(&turns, "s_root")),
            Arc::new(ledger.stale_paths()),
        )
    }
}

/// How a call gets the turn log and the ledger: read (and parsed) on every
/// call, as before they were kept, or kept from an earlier call.
enum Fetch<'a> {
    Read(&'a Inputs),
    Kept(&'a (Arc<Vec<files::TurnFile>>, Arc<files::StalePaths>)),
}

/// One call's in-memory work, as [`handle`] and [`files_of`] do it with
/// every session unchanged since the last call (so `refresh` reads
/// nothing): the cache, the lists, the `files` rows, their counts and the
/// response. Its RPCs and the bytes they bring are counted.
fn warm_call(
    cache: &ContextIndex,
    built: &Built,
    fetch: Fetch<'_>,
) -> (ContextItemsResponse, usize, usize) {
    let mut rpcs = 1; // session::get
    let index = fresh(cache, &built.root);
    let (pull_requests, mut links, attachments, images, mut truncated) =
        aggregate(&index, built.root.metadata.as_ref());
    rpcs += 1 + built.children.len(); // session::list: the conversation's children, then each one's
    let mut descendants: Vec<&Descendant> = built.children.iter().map(|(d, _)| d).collect();
    descendants.sort_by_key(|d| std::cmp::Reverse(d.summary.updated_at));
    let mut scanned = Vec::new();
    let mut child_links = Vec::new();
    for descendant in descendants.into_iter().take(FILES_SESSIONS) {
        let child_index = fresh(cache, &descendant.summary);
        child_links.extend(fetched_links(&child_index, &descendant.summary.session_id));
        scanned.push((descendant.clone(), child_index));
    }
    rpcs += 1; // session::list (side chats)
    let mut fetched = 0;
    let (turn_files, stale) = match fetch {
        Fetch::Read(inputs) => {
            rpcs += 2; // shell::turns::list, state::get (the ledger)
            fetched += inputs.turns.len() + inputs.ledger.len();
            inputs.read()
        }
        Fetch::Kept((turn_files, stale)) => (turn_files.clone(), stale.clone()),
    };
    let mut table = files::table_of(
        &file_sources(&index, &scanned),
        &turn_files,
        Some(ROOT),
        &stale,
    );
    let known = files::known_counts(table.changes.iter().flatten());
    // coder::change-diff, the 50 newest missing; the ide answers each as
    // lost (its journal keeps the newest 128 changes of the whole engine).
    let missing = table.missing_changes(|id| known.get(id).copied());
    rpcs += missing.len().min(50);
    for id in missing.into_iter().take(50) {
        files::remember_count(id, None);
    }
    table.fill_counts(|id| known.get(id).copied());
    truncated.files = table.left;
    if !child_links.is_empty() {
        (links, truncated.links) = links_with(&index, &child_links);
    }
    cache.touch(&built.root.session_id);
    let response = ContextItemsResponse {
        session_id: built.root.session_id.clone(),
        message_count: built.root.message_count,
        generated_at_ms: 0,
        subagents: Vec::new(),
        nested_subagents: Vec::new(),
        subagent_turns: Vec::new(),
        pull_requests,
        links,
        attachments,
        images,
        side_chats: Vec::new(),
        files: table.rows,
        truncated,
    };
    (response, rpcs, fetched)
}

/// A rough heap size of an index: strings and vectors by their length.
fn index_bytes(index: &SessionIndex) -> usize {
    let touch = |t: &files::Touch| {
        std::mem::size_of::<files::Touch>()
            + t.path.len()
            + t.from.as_ref().map_or(0, String::len)
            + t.change_id.as_ref().map_or(0, String::len)
    };
    let link = |l: &LinkHit| {
        std::mem::size_of::<LinkHit>() + l.url.len() + l.title.as_ref().map_or(0, String::len)
    };
    index
        .entries
        .iter()
        .map(|e| {
            std::mem::size_of::<EntryItems>()
                + e.entry_id.len()
                + e.files.iter().map(touch).sum::<usize>()
                + e.links.iter().map(link).sum::<usize>()
                + e.prs.len() * std::mem::size_of::<PrHit>()
        })
        .sum::<usize>()
        + std::mem::size_of::<SessionIndex>()
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let at = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[at.min(sorted.len() - 1)]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
}

fn measure(shape: Shape, iterations: usize) {
    let built = build(shape);
    let cache = ContextIndex::default();
    let child_entries: usize = built.children.iter().map(|(_, items)| items.len()).sum();

    // Cold: every transcript scanned from the start (a new process, or an
    // index the LRU dropped).
    let cold_started = Instant::now();
    cache.put(
        &built.root.session_id,
        Arc::new(full_scan(&built.root_items, &built.root)),
    );
    for (descendant, items) in &built.children {
        cache.put(
            &descendant.summary.session_id,
            Arc::new(full_scan(items, &descendant.summary)),
        );
    }
    let cold_scan = cold_started.elapsed();

    // The change counts as earlier calls left them: every change read once
    // (the ide's journal keeps 128 changes, so most read as lost).
    files::clear_counts();
    let mut change_ids = file_hits(&fresh(&cache, &built.root), None, None);
    for (descendant, _) in &built.children {
        change_ids.extend(file_hits(&fresh(&cache, &descendant.summary), None, None));
    }
    for (n, hit) in change_ids.iter().enumerate() {
        if let Some(id) = &hit.touch.change_id {
            files::remember_count(id.clone(), (n % 10 == 0).then_some((3, 1)));
        }
    }
    let counted = files::counts_cached();

    // The read ledger after every read of the conversation (a subagent
    // keeps its own; the conversation's is the largest), and what the turn
    // log and it weigh as the engine sends them.
    let mut ledger = Ledger::default();
    for (path, at) in &built.reads {
        let touch = files::Touch {
            path: path.clone(),
            action: files::Action::Read,
            from: None,
            change_id: None,
            mtime_ms: Some(*at),
        };
        ledger.record_reads(&[touch], *at, "e_perf_read_entry_0123456789");
    }
    let ledger_bytes = serde_json::to_vec(&ledger).expect("json").len();
    let inputs = Inputs::of(&built, &ledger);
    let kept = inputs.read();

    // A call while a turn runs: the conversation grew by its last turn
    // since the previous call (the index brought up to date in place, its
    // file summary built again), its subagents unchanged.
    let turn = 1 + 3 * (1 + 4) + 1;
    let split = built.root_items.len().saturating_sub(turn).max(1);
    let mut before = SessionIndex::default();
    for page in built.root_items[..split].chunks(PAGE as usize) {
        before.apply(page, false);
    }
    let mut changed = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let mut index = before.clone();
        let _ = index.files();
        let started = Instant::now();
        index.apply(&built.root_items[split - 1..], true);
        index.scanned = true;
        index.message_count = built.root.message_count;
        index.updated_at = built.root.updated_at;
        cache.put(&built.root.session_id, Arc::new(index));
        let (response, _, _) = warm_call(&cache, &built, Fetch::Read(&inputs));
        let _ = serde_json::to_vec(&response).expect("json");
        changed.push(started.elapsed());
    }
    changed.sort();

    // Unchanged since the last call: the turn log and the ledger read again
    // (before the cache), then kept.
    let mut read_times = Vec::with_capacity(iterations);
    let mut read_rpcs = 0;
    let mut read_bytes = 0;
    let mut read_json = Vec::new();
    for _ in 0..iterations {
        let started = Instant::now();
        let (response, calls, fetched) = warm_call(&cache, &built, Fetch::Read(&inputs));
        read_json = serde_json::to_vec(&response).expect("json");
        read_times.push(started.elapsed());
        read_rpcs = calls;
        read_bytes = fetched;
    }
    read_times.sort();
    let mut times = Vec::with_capacity(iterations);
    let mut bytes = 0;
    let mut files_bytes = 0;
    let mut rows = 0;
    let mut left = None;
    let mut rpcs = 0;
    let mut kept_bytes = 0;
    for _ in 0..iterations {
        let started = Instant::now();
        let (response, calls, fetched) = warm_call(&cache, &built, Fetch::Kept(&kept));
        let json = serde_json::to_vec(&response).expect("json");
        times.push(started.elapsed());
        assert_eq!(json, read_json, "the same answer either way");
        bytes = json.len();
        files_bytes = serde_json::to_vec(&response.files).expect("json").len();
        rows = response.files.len();
        left = response.truncated.files;
        rpcs = calls;
        kept_bytes = fetched;
    }
    times.sort();

    let root_index = fresh(&cache, &built.root);
    let index_total: usize = index_bytes(&root_index)
        + built
            .children
            .iter()
            .map(|(d, _)| index_bytes(&fresh(&cache, &d.summary)))
            .sum::<usize>();
    let hits = file_hits(&root_index, None, None).len()
        + built
            .children
            .iter()
            .map(|(d, _)| file_hits(&fresh(&cache, &d.summary), None, None).len())
            .sum::<usize>();

    // The writers map after every write.
    let writer = Writer {
        session_id: "s_0123456789abcdef0123456789abcdef".into(),
        at_ms: 1_765_000_000_000,
        path: format!("{ROOT}/src/mod_00/file_00000.ts"),
    };
    let writer_bytes = serde_json::to_vec(&writer).expect("json").len() + 64;
    let writers_kept = built.writes.min(WRITERS_KEPT);

    println!(
        "| {:>5} | {:>5} | {:>2} | {:>6} | {:>7} | {:>8.1} | {:>6.2} | {:>6.2} | {:>6.2} | {:>6.2} | {:>3} {:>5} | {:>7} | {:>6} | {:>2} → {:>2} | {:>4} → {:>1} | {:>8} | {:>3} | {:>7} | {:>6} | {:>7} | {:>7} |",
        shape.entries,
        shape.files,
        shape.subagents,
        built.root_items.len(),
        child_entries,
        ms(cold_scan),
        ms(percentile(&read_times, 0.95)),
        ms(percentile(&times, 0.5)),
        ms(percentile(&times, 0.95)),
        ms(percentile(&changed, 0.95)),
        rows,
        left.map_or("-".into(), |l| l.to_string()),
        bytes,
        files_bytes,
        read_rpcs,
        rpcs,
        read_bytes / 1024,
        kept_bytes / 1024,
        hits,
        cache.len(),
        index_total / 1024,
        counted,
        ledger_bytes,
        writers_kept * writer_bytes / 1024,
    );
}

/// The matrix: 200 / 1,000 / 5,000 entries × 100 / 500 / 2,000 files ×
/// 0 / 5 / 20 subagents (each with a transcript a fifth of the
/// conversation's, at least 100 entries).
#[test]
#[ignore = "a benchmark: run with --release --ignored --nocapture"]
fn context_items_files_bench() {
    println!(
        "| entries | files | sub | root entries | child entries | cold scan ms | inputs read p95 ms | warm p50 ms | warm p95 ms | grown p95 ms | rows left | response B | files B | rpcs read → kept | fetched KB read → kept | hits | cached | index KB | counts | ledger B | writers KB |"
    );
    let _ = (LEDGER_FILES, writers_past(Vec::new(), WRITERS_KEPT));
    for entries in [200, 1_000, 5_000] {
        for files in [100, 500, 2_000] {
            for subagents in [0, 5, 20] {
                let iterations = if entries == 5_000 { 40 } else { 100 };
                measure(
                    Shape {
                        entries,
                        files,
                        subagents,
                    },
                    iterations,
                );
            }
        }
    }
    println!("peak RSS {} MB", peak_rss_kb() / 1024);
}

/// The per-session summaries merge to the same table as every touch does,
/// on the benchmark's shapes (with subagents pointing at their spawns) and
/// with the shell's turn log.
#[test]
fn the_summaries_merge_as_the_touches_do() {
    for shape in [
        Shape {
            entries: 200,
            files: 100,
            subagents: 0,
        },
        Shape {
            entries: 300,
            files: 500,
            subagents: 5,
        },
        Shape {
            entries: 600,
            files: 300,
            subagents: 3,
        },
    ] {
        let built = build(shape);
        let index = full_scan(&built.root_items, &built.root);
        let children: Vec<(Descendant, Arc<SessionIndex>)> = built
            .children
            .iter()
            .map(|(d, items)| (d.clone(), Arc::new(full_scan(items, &d.summary))))
            .collect();
        let mut hits = file_hits(&index, None, None);
        for (descendant, child) in &children {
            hits.extend(file_hits(
                child,
                Some(&descendant.by),
                descendant.link_entry_id.as_deref(),
            ));
        }
        let turn_files = vec![
            files::TurnFile {
                path: format!("{ROOT}/src/mod_00/file_00000.ts"),
                action: files::Action::Deleted,
                by: None,
                at_ms: 1_765_000_500_000,
                entry_id: "e_turn_0_assistant".into(),
            },
            files::TurnFile {
                path: "shell/only.txt".into(),
                action: files::Action::Created,
                by: None,
                at_ms: 1_765_000_900_000,
                entry_id: "e_turn_1_assistant".into(),
            },
        ];
        let stale = files::StalePaths::from([(format!("{ROOT}/src/mod_01/file_00001.ts"), None)]);
        assert_eq!(
            files::table_of(
                &file_sources(&index, &children),
                &turn_files,
                Some(ROOT),
                &stale
            ),
            files::table(hits, &turn_files, Some(ROOT), &stale),
            "{shape:?}"
        );
    }
}
