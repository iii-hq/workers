//! cargo test --release --test search_speed -- --ignored --nocapture
//! SEARCH_SPEED_CHATS and SEARCH_SPEED_MB set the corpus size. Set SEARCH_SPEED_COUNT_ARCHIVED=1
//! for the extra case, or SEARCH_SPEED_BASE to a file of timings for the same cases.

use std::collections::HashSet;
use std::hint::black_box;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Instant;

use serde_json::{Value, from_value, json, to_value};
use session_manager::{
    config::WorkerConfig,
    functions::search::SearchRequest,
    service::{Clock, IdGen, SessionService},
    store::FsStore,
};

#[derive(Default)]
struct Sequence(AtomicUsize);

impl IdGen for Sequence {
    fn session_id(&self) -> String {
        format!("s_{}", self.0.fetch_add(1, Ordering::Relaxed))
    }
    fn entry_id(&self) -> String {
        format!("e_{}", self.0.fetch_add(1, Ordering::Relaxed))
    }
}

impl Clock for Sequence {
    fn now_ms(&self) -> i64 {
        1000 + self.0.fetch_add(1, Ordering::Relaxed) as i64
    }
}

fn service(path: &Path) -> SessionService {
    SessionService::with_parts(
        Arc::new(FsStore::new(path).unwrap()),
        Arc::new(Sequence::default()),
        Arc::new(Sequence::default()),
        &WorkerConfig::default(),
    )
}

fn setting(key: &str, default: usize) -> usize {
    std::env::var(key)
        .map(|s| s.parse().unwrap())
        .unwrap_or(default)
}

async fn seed(path: &Path, chats: usize, mb: usize) -> Vec<String> {
    let writer = service(path);
    let mut state = 81_u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as usize
    };
    let weights: Vec<usize> = (0..chats)
        .map(|i| match i % 100 {
            0..=1 => 80,
            2..=14 => 10,
            _ => 1,
        })
        .collect();
    let total: usize = weights.iter().sum();
    let mut bytes = 0;
    let mut ids = Vec::new();
    for (i, weight) in weights.into_iter().enumerate() {
        let (created, _) = writer.create(from_value(json!({})).unwrap()).await.unwrap();
        let id = created.session_id;
        let words = match i % 3 {
            0 => [
                "brel ",
                "cloverin ",
                "frindle ",
                "torm ",
                "weldon ",
                "marn ",
                "sindle ",
                "glade ",
            ],
            1 => [
                "brûlé ",
                "mürrä ",
                "töven ",
                "èlanó ",
                "frönd ",
                "äskel ",
                "ñerí ",
                "größü ",
            ],
            _ => ["山木", "あお", "雨川", "空花", "夕雲", "星水", "海鳥", "。"],
        };
        let mut remaining = mb * 1_000_000 * weight / total;
        let mut messages = Vec::new();
        loop {
            let mut text = String::new();
            if messages.is_empty() {
                text.push_str(match i % 3 {
                    0 if i == 0 => "quillstone meadow ",
                    0 => "meadow ",
                    1 => "pîñätóré ",
                    _ => "青山月光白川",
                });
            }
            let target = remaining.min(512 + next() % 3584);
            while text.len() < target {
                text.push_str(words[next() % words.len()]);
            }
            bytes += text.len();
            remaining = remaining.saturating_sub(text.len());
            messages.push(
                json!({"role":"user","timestamp":1000,"content":[{"type":"text","text":text}]}),
            );
            if remaining == 0 {
                break;
            }
        }
        writer
            .append_many(
                from_value(json!({"session_id":id,"messages":messages})).unwrap(),
                false,
            )
            .await
            .unwrap();
        if i % 10 == 9 {
            writer.archive(&id, None).await.unwrap();
        }
        ids.push(id);
    }
    println!("data {chats} chats {:.3} MB", bytes as f64 / 1_000_000.0);
    ids
}

fn check(answer: Value, expected: &HashSet<&str>, archived: usize) {
    let hits = answer["results"].as_array().unwrap();
    let actual: HashSet<_> = hits
        .iter()
        .map(|hit| hit["session_id"].as_str().unwrap())
        .collect();
    assert_eq!(hits.len(), expected.len().min(20));
    assert_eq!(actual.len(), hits.len());
    assert!(actual.is_subset(expected));
    assert_eq!(
        answer["archived_matches"].as_u64().unwrap_or(0),
        archived as u64
    );
}

fn baseline(output: &str, name: &str, mode: &str) -> f64 {
    output
        .lines()
        .find_map(
            |line| match line.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["speed", case, kind, ms] if *case == name && *kind == mode => {
                    Some(ms.parse().unwrap())
                }
                _ => None,
            },
        )
        .unwrap_or_else(|| panic!("missing baseline for {name} {mode}"))
}

#[tokio::test]
#[ignore = "writes synthetic chats and measures release builds"]
async fn search_speed() {
    let chats = setting("SEARCH_SPEED_CHATS", 1000);
    let mb = setting("SEARCH_SPEED_MB", 40);
    assert!(chats >= 3 && mb > 0);
    let dir = tempfile::tempdir().unwrap();
    let ids = seed(dir.path(), chats, mb).await;
    // Older readers ignore this field even when its type is wrong.
    let modern = from_value::<SearchRequest>(json!({"query":"x","count_archived":0})).is_err();
    let base = std::env::var_os("SEARCH_SPEED_BASE").map(|p| std::fs::read_to_string(p).unwrap());
    let mut failures = Vec::new();
    let mut cases = vec![
        ("rare", "quillstone"),
        ("common", "meadow"),
        ("accent", "pinatore"),
        ("inside", "月光"),
        ("missing", "zorbickle"),
    ];
    if setting("SEARCH_SPEED_COUNT_ARCHIVED", 0) == 1 {
        assert!(modern);
        cases.push(("archive", "meadow"));
    }
    for (name, query) in cases {
        let mut request = json!({"query":query});
        if name == "archive" {
            request["archived"] = json!("exclude");
            request["count_archived"] = json!(true);
        }
        let request: SearchRequest = from_value(request).unwrap();
        let mut expected = HashSet::new();
        let mut archived = 0;
        for (i, id) in ids.iter().enumerate() {
            let matches = match name {
                "rare" => i == 0,
                "common" | "archive" => i % 3 == 0,
                "accent" => i % 3 == 1,
                "inside" => i % 3 == 2,
                _ => false,
            };
            if matches {
                if name == "archive" && i % 10 == 9 {
                    archived += 1;
                } else {
                    expected.insert(id.as_str());
                }
            }
        }
        let reader = service(dir.path());
        let mut samples = Vec::new();
        for _ in 0..11 {
            let req = black_box(request.clone());
            let start = Instant::now();
            let answer = black_box(reader.search(req).await.unwrap());
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
            let answer = to_value(answer).unwrap();
            if modern
                || !matches!(name, "accent" | "inside")
                || !answer["results"].as_array().unwrap().is_empty()
            {
                check(answer, &expected, archived);
            }
        }
        // First call, one discarded warm-up, then nine warm calls.
        samples[2..].sort_by(f64::total_cmp);
        for (mode, ms) in [("cold", samples[0]), ("warm", samples[6])] {
            println!("speed {name} {mode} {ms:.6}");
            if let Some(output) = &base {
                // A release that finds nothing there has no time to compare with: one of its
                // searches that finds as many chats does.
                let like = match name {
                    "accent" | "inside" => "common",
                    name => name,
                };
                let limit = 1.5 * baseline(output, like, mode) + 20.0;
                if ms > limit {
                    failures.push(format!("{name} {mode}: {ms:.3} > {limit:.3} ms"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
