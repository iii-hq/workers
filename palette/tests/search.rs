//! The functions over an engine whose parts are slow, away or full.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_palette::bus::{Answer, Bus};
use iii_palette::functions::{Palette, PickedRequest, SearchAnswer, SearchRequest};
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::time::Instant;

/// What a function does when it is called.
#[derive(Clone)]
enum Does {
    Answers(Value),
    Fails,
    /// Longer than anybody waits.
    Hangs,
    After(Duration, Value),
}

#[derive(Default)]
struct Fake {
    does: Mutex<HashMap<&'static str, Does>>,
    calls: Mutex<Vec<(&'static str, Value)>>,
    state: Mutex<Value>,
    running: AtomicUsize,
    most: AtomicUsize,
}

impl Fake {
    fn on(self: &Arc<Self>, id: &'static str, does: Does) {
        self.does.lock().unwrap().insert(id, does);
    }

    fn calls(&self, id: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        let of = calls.iter().filter(|(called, _)| *called == id);
        of.map(|(_, payload)| payload.clone()).collect()
    }
}

impl Bus for Fake {
    fn call(&self, id: &'static str, payload: Value, timeout: Duration) -> Answer<'_> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((id, payload.clone()));
            let does = self.does.lock().unwrap().get(id).cloned();
            match does {
                Some(Does::Answers(value)) => Ok(value),
                Some(Does::Fails) => Err(Error::NotConnected),
                Some(Does::Hangs) => {
                    let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
                    self.most.fetch_max(running, Ordering::SeqCst);
                    tokio::time::sleep(timeout).await;
                    self.running.fetch_sub(1, Ordering::SeqCst);
                    Err(Error::Timeout)
                }
                Some(Does::After(long, value)) => {
                    tokio::time::sleep(long).await;
                    Ok(value)
                }
                None if id == "state::get" => Ok(self.state.lock().unwrap().clone()),
                None if id == "state::set" => {
                    *self.state.lock().unwrap() = payload["value"].clone();
                    Ok(json!({ "new_value": payload["value"] }))
                }
                None => Err(Error::Remote {
                    code: "function_not_found".into(),
                    message: id.into(),
                    stacktrace: None,
                }),
            }
        })
    }
}

fn chats(titles: &[&str]) -> Does {
    let chat = |title: &&str| json!({ "session_id": title, "title": title, "updated_at": 7, "metadata": {} });
    let sessions: Vec<_> = titles.iter().map(chat).collect();
    Does::Answers(json!({ "sessions": sessions }))
}

fn engine() -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    fake.on("session::list", chats(&["Fix the queue"]));
    let workers = json!([
        { "name": "queue", "version": "0.22.0", "function_count": 28 },
        { "name": "iii-cli:call", "function_count": 0 },
        { "name": "iii-desktop-eacffa83", "function_count": 4 },
        { "name": "ide-android-1f0c9d2ab34e-5d6e7f80", "function_count": 2 },
        { "name": "ide-apple-1f0c9d2ab34e-5d6e7f80", "function_count": 2 },
        { "name": "browser:1f0c9d2a", "function_count": 3 },
        { "name": "sandbox-code-runner:run", "function_count": 0 },
        { "name": "iii-engine-functions", "function_count": 1 },
        { "name": null },
    ]);
    fake.on(
        "engine::workers::list",
        Does::Answers(json!({ "workers": workers })),
    );
    let functions = json!([
        { "function_id": "queue::list", "worker_name": "queue", "description": "The queues." },
        { "function_id": "queue::on-message", "worker_name": "queue", "private": true },
    ]);
    fake.on(
        "engine::functions::list",
        Does::Answers(json!({ "functions": functions })),
    );
    fake
}

fn palette(fake: &Arc<Fake>) -> Palette {
    Palette::new(fake.clone())
}

fn asks(ask: Value) -> SearchRequest {
    serde_json::from_value(ask).unwrap()
}

async fn search(palette: &Palette, ask: Value) -> SearchAnswer {
    palette.search(asks(ask)).await
}

fn ids(answer: &SearchAnswer) -> Vec<&str> {
    let rows = answer.groups.iter().flat_map(|group| &group.rows);
    rows.map(|row| row.id.as_str()).collect()
}

async fn picks(palette: &Palette, id: &str) -> bool {
    let picked = palette.picked(PickedRequest { id: id.into() }).await;
    picked.unwrap().kept
}

#[tokio::test(start_paused = true)]
async fn the_callers_rows_and_the_engines_in_one_answer() {
    let palette = palette(&engine());
    let ask = json!({
        "query": "queue",
        "rows": [
            { "id": "clear", "kind": "command", "title": "Clear the queue" },
            { "id": "home", "kind": "page", "title": "Home" },
        ],
    });
    let answer = serde_json::to_value(search(&palette, ask).await).unwrap();
    let row = |id: &str| {
        let groups = answer["groups"].as_array().unwrap().iter();
        let mut rows = groups.flat_map(|group| group["rows"].as_array().unwrap());
        rows.find(|row| row["id"] == id).cloned()
    };
    assert_eq!(answer["groups"][0]["title"], "Best match");
    assert_eq!(
        answer["groups"][0]["rows"][0],
        json!({
            "id": "worker:queue",
            "kind": "worker",
            "title": "queue",
            "detail": "28 functions",
            "title_ranges": [[0, 5]],
            "version": "0.22.0",
        })
    );
    assert_eq!(
        row("chat:Fix the queue").unwrap(),
        json!({
            "id": "chat:Fix the queue",
            "kind": "chat",
            "title": "Fix the queue",
            "title_ranges": [[8, 13]],
            "updated_at": 7,
        })
    );
    assert!(row("clear").is_some());
    assert_eq!(row("home"), None);
    assert_eq!(answer["missing"], Value::Null);
    // The private one is not there; the other is counted, and not listed.
    assert_eq!(
        answer["counts"],
        json!({ "chat": 1, "worker": 1, "command": 1, "function": 1 })
    );
}

#[tokio::test(start_paused = true)]
async fn devices_and_command_lines_are_no_workers_to_open() {
    let palette = palette(&engine());
    let answer = search(&palette, json!({ "kinds": ["worker"] })).await;
    assert_eq!(
        ids(&answer),
        ["worker:queue", "worker:iii-engine-functions"]
    );
}

#[tokio::test(start_paused = true)]
async fn side_chats_and_homes_own_are_not_listed() {
    let fake = engine();
    let sessions = json!([
        { "session_id": "a", "title": " ", "description": "About it", "metadata": null },
        { "session_id": "b", "title": "Aside", "metadata": { "side_chat_of": "a" } },
        { "session_id": "c", "title": "Home", "metadata": { "home": { "v": 1 } } },
    ]);
    fake.on(
        "session::list",
        Does::Answers(json!({ "sessions": sessions })),
    );
    let answer = search(&palette(&fake), json!({ "query": "@" })).await;
    assert_eq!(ids(&answer), ["chat:a"]);
    let chat = &answer.groups[0].rows[0];
    assert_eq!(chat.title, "Untitled");
    assert_eq!(chat.detail.as_deref(), Some("About it"));
    let asked = &fake.calls("session::list")[0];
    assert_eq!(asked["archived"], "exclude");
    assert_eq!(asked["side_chats"], false);
    assert_eq!(asked["roots"], true);
}

#[tokio::test(start_paused = true)]
async fn a_part_that_hangs_costs_its_own_rows_and_only_the_first_key() {
    let fake = engine();
    fake.on("session::list", Does::Hangs);
    let palette = palette(&fake);
    let start = Instant::now();
    let answer = search(&palette, json!({ "query": "queue" })).await;
    assert_eq!(ids(&answer), ["worker:queue"]);
    assert_eq!(answer.missing, ["chats"]);
    assert_eq!(start.elapsed(), Duration::from_secs(2));

    let start = Instant::now();
    let answer = search(&palette, json!({ "query": "queu" })).await;
    assert_eq!(answer.missing, ["chats"]);
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert_eq!(fake.calls("session::list").len(), 1, "one read at a time");
}

#[tokio::test(start_paused = true)]
async fn an_engine_without_chats_misses_nothing() {
    let fake = engine();
    fake.does.lock().unwrap().remove("session::list");
    let answer = search(
        &palette(&fake),
        json!({ "query": "queue", "messages": true }),
    )
    .await;
    assert_eq!(answer.missing, [""; 0]);
}

#[tokio::test(start_paused = true)]
async fn keys_go_by_what_was_read_and_a_palette_that_opens_reads_again() {
    let fake = engine();
    let palette = palette(&fake);
    search(&palette, json!({})).await;
    fake.on("session::list", chats(&["Fix the queue", "Queue again"]));
    tokio::time::advance(Duration::from_secs(3)).await;
    let answer = search(&palette, json!({ "query": "again" })).await;
    assert_eq!(ids(&answer), [""; 0]);
    assert_eq!(fake.calls("session::list").len(), 1);

    let answer = search(&palette, json!({})).await;
    assert!(ids(&answer).contains(&"chat:Queue again"));

    // A slow one: what was there the last time, and the new one when it comes.
    let slow = json!({ "sessions": [{ "session_id": "new", "title": "New" }] });
    let long = Duration::from_secs(3);
    fake.on("session::list", Does::After(long, slow));
    tokio::time::advance(Duration::from_secs(3)).await;
    let answer = search(&palette, json!({})).await;
    assert!(ids(&answer).contains(&"chat:Queue again"));
    tokio::time::sleep(long).await;
    let answer = search(&palette, json!({ "query": "new" })).await;
    assert_eq!(ids(&answer), ["chat:new"]);
}

#[tokio::test(start_paused = true)]
async fn a_key_during_a_read_has_its_answer() {
    let fake = engine();
    let long = Duration::from_millis(900);
    let slow = json!({ "sessions": [{ "session_id": "a", "title": "Queue" }] });
    fake.on("session::list", Does::After(long, slow));
    let palette = palette(&fake);
    let start = Instant::now();
    let key = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let answer = search(&palette, json!({ "query": "queue" })).await;
        (ids(&answer).contains(&"chat:a"), start.elapsed())
    };
    let (_, (found, took)) = tokio::join!(search(&palette, json!({})), key);
    assert!(found);
    assert_eq!(took, long);
    assert_eq!(fake.calls("session::list").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn rows_of_long_ago_are_given_and_said() {
    let fake = engine();
    let palette = palette(&fake);
    search(&palette, json!({})).await;
    fake.on("session::list", Does::Hangs);
    let hour = Duration::from_secs(3600);
    tokio::time::advance(hour).await;
    // A filter alone is a key, which waits for nothing.
    let start = Instant::now();
    let answer = search(&palette, json!({ "query": "@" })).await;
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert!(ids(&answer).contains(&"chat:Fix the queue"));
    assert_eq!(answer.missing, ["chats", "workers", "functions"]);
    let answer = search(&palette, json!({})).await;
    assert!(ids(&answer).contains(&"chat:Fix the queue"));
    assert_eq!(answer.missing, ["chats"]);
}

#[tokio::test(start_paused = true)]
async fn a_part_that_fails_keeps_what_it_had() {
    let fake = engine();
    let palette = palette(&fake);
    search(&palette, json!({})).await;
    fake.on("session::list", Does::Fails);
    tokio::time::advance(Duration::from_secs(3)).await;
    let answer = search(&palette, json!({})).await;
    assert!(ids(&answer).contains(&"chat:Fix the queue"));
    assert_eq!(answer.missing, ["chats"]);
}

// ---- what was said ----------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn chats_by_what_was_said_only_when_asked() {
    let fake = engine();
    let hits = json!([
        {
            "session_id": "old",
            "title": "An old one",
            "updated_at": 3,
            "snippet": { "text": "the queue is stuck", "ranges": [[4, 9]] },
        },
        { "session_id": "aside", "title": "Aside", "relation": "side_chat" },
    ]);
    fake.on("session::search", Does::Answers(json!({ "results": hits })));
    let palette = palette(&fake);
    search(&palette, json!({ "query": "queue" })).await;
    search(&palette, json!({ "query": "q", "messages": true })).await;
    assert_eq!(fake.calls("session::search").len(), 0);

    let answer = search(&palette, json!({ "query": "@ queue ", "messages": true })).await;
    assert_eq!(ids(&answer), ["chat:Fix the queue", "chat:old"]);
    let found = &answer.groups[0].rows[1];
    assert_eq!(found.snippet.as_ref().unwrap().ranges, [[4, 9]]);
    assert_eq!(found.updated_at, Some(3));
    assert_eq!(fake.calls("session::search")[0]["query"], "queue");
}

#[tokio::test(start_paused = true)]
async fn a_search_that_hangs_is_the_only_one_on_the_engine() {
    let fake = engine();
    fake.on("session::search", Does::Hangs);
    let palette = palette(&fake);
    let start = Instant::now();
    for query in ["queue", "queue is", "queue is stuck"] {
        let ask = json!({ "query": query, "messages": true });
        assert_eq!(search(&palette, ask).await.missing, ["messages"]);
    }
    assert_eq!(start.elapsed(), Duration::from_secs(24), "8 s each");
    assert_eq!(fake.calls("session::search").len(), 1);

    // It ended by itself: the next one has its turn.
    tokio::time::sleep(Duration::from_secs(60)).await;
    search(&palette, json!({ "query": "queue", "messages": true })).await;
    assert_eq!(fake.calls("session::search").len(), 2);
    assert_eq!(fake.most.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn homes_chat_is_not_found_by_what_was_said_in_it() {
    let fake = engine();
    let home = json!({ "session_id": "home", "title": "Home", "metadata": { "home": { "v": 1 } } });
    fake.on(
        "session::list",
        Does::Answers(json!({ "sessions": [home] })),
    );
    let hits = json!([
        { "session_id": "home", "title": "Home" },
        { "session_id": "a", "title": "  Deploy notes", "title_ranges": [[2, 8]] },
        { "session_id": "b", "title": " ", "title_ranges": [[0, 1]] },
    ]);
    fake.on("session::search", Does::Answers(json!({ "results": hits })));
    let ask = json!({ "query": "deploy", "messages": true });
    let answer = search(&palette(&fake), ask).await;
    assert_eq!(ids(&answer), ["chat:a", "chat:b"]);
    let rows = &answer.groups[0].rows;
    assert_eq!(rows[0].title, "  Deploy notes");
    assert_eq!(rows[0].title_ranges, [[2, 8]]);
    assert_eq!(rows[1].title, "Untitled");
    assert_eq!(rows[1].title_ranges, [[0; 2]; 0]);
}

#[tokio::test(start_paused = true)]
async fn the_last_text_has_the_next_turn() {
    let fake = engine();
    let long = Duration::from_secs(3);
    let none = json!({ "results": [] });
    fake.on("session::search", Does::After(long, none));
    let palette = palette(&fake);
    let start = Instant::now();
    let ask = |after: u64, query: &'static str| {
        let palette = &palette;
        async move {
            tokio::time::sleep(Duration::from_millis(after)).await;
            let answer = search(palette, json!({ "query": query, "messages": true })).await;
            (answer.missing.is_empty(), start.elapsed().as_millis())
        }
    };
    let answers = tokio::join!(
        ask(0, "qu"),
        ask(300, "que"),
        ask(600, "queu"),
        ask(900, "queue")
    );
    assert_eq!(
        answers,
        ((true, 3000), (false, 600), (false, 900), (true, 6000))
    );
    let asked = fake.calls("session::search");
    let asked: Vec<_> = asked.iter().map(|ask| &ask["query"]).collect();
    assert_eq!(asked, ["qu", "queue"]);
}

/// "q" is in every message and is not looked for: "queue" is of no use all the
/// same.
#[tokio::test(start_paused = true)]
async fn a_text_too_short_ends_the_wait_of_the_one_before() {
    let fake = engine();
    let long = Duration::from_secs(3);
    fake.on(
        "session::search",
        Does::After(long, json!({ "results": [] })),
    );
    let palette = palette(&fake);
    let ask = |after: u64, query: &'static str| {
        let palette = &palette;
        async move {
            tokio::time::sleep(Duration::from_millis(after)).await;
            search(palette, json!({ "query": query, "messages": true })).await
        }
    };
    tokio::join!(ask(0, "retry"), ask(300, "queue"), ask(600, "q"));
    tokio::time::sleep(Duration::from_secs(10)).await;
    let asked = fake.calls("session::search");
    let asked: Vec<_> = asked.iter().map(|ask| &ask["query"]).collect();
    assert_eq!(asked, ["retry"]);
}

#[tokio::test(start_paused = true)]
async fn a_long_text_is_searched_by_its_first_words() {
    let fake = engine();
    fake.on("session::search", Does::Answers(json!({ "results": [] })));
    let text = "one two three four five six seven eight nine ten one two three four five six seven";
    search(&palette(&fake), json!({ "query": text, "messages": true })).await;
    let asked = fake.calls("session::search")[0]["query"].clone();
    assert_eq!(asked.as_str().unwrap().split(' ').count(), 16);
}

// ---- what was picked --------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_slow_state_keeps_the_first_palettes_only_and_is_read_in_the_end() {
    let fake = engine();
    let stored = json!({ "v": 1, "picks": [{ "id": "worker:queue", "at": 1 }] });
    fake.on("state::get", Does::After(Duration::from_secs(2), stored));
    let palette = palette(&fake);
    let start = Instant::now();
    let took = async || {
        let start = Instant::now();
        search(&palette, json!({})).await;
        start.elapsed().as_millis()
    };
    let first = tokio::join!(took(), took(), took());
    assert_eq!(first, (500, 500, 500));
    assert_eq!(took().await, 50);
    tokio::time::sleep_until(start + Duration::from_secs(3)).await;
    let answer = search(&palette, json!({})).await;
    assert_eq!(answer.groups[0].title, "Recent");
    assert_eq!(fake.calls("state::get").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn what_state_has_that_is_not_ours_is_no_pick() {
    for stored in [json!("text"), json!(3), json!([1]), json!({ "picks": "a" })] {
        let fake = engine();
        *fake.state.lock().unwrap() = stored;
        let palette = palette(&fake);
        search(&palette, json!({})).await;
        assert!(picks(&palette, "worker:queue").await);
        assert!(picks(&palette, "chat:Fix the queue").await);
        let answer = search(&palette, json!({ "limit": 1 })).await;
        assert_eq!(answer.groups[0].title, "Recent");
        assert_eq!(
            answer.groups[0].rows.len(),
            1,
            "`limit` is of this group too"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn what_was_picked_leads_after_a_restart_too() {
    let fake = engine();
    let first = palette(&fake);
    for id in ["worker:queue", "home", "chat:Fix the queue", "home"] {
        assert!(picks(&first, id).await);
        tokio::time::advance(Duration::from_millis(1)).await;
    }
    let again = palette(&fake);
    let ask = json!({ "rows": [{ "id": "home", "kind": "page", "title": "Home" }] });
    let answer = search(&again, ask).await;
    assert_eq!(answer.groups[0].title, "Recent");
    assert_eq!(ids(&answer), ["home", "chat:Fix the queue", "worker:queue"]);
    let typed = search(&again, json!({ "query": "queue" })).await;
    assert_ne!(typed.groups[0].title, "Recent");
}

#[tokio::test(start_paused = true)]
async fn picks_made_while_state_is_away_join_the_ones_it_has() {
    let fake = engine();
    *fake.state.lock().unwrap() =
        json!({ "v": 1, "picks": [{ "id": "home", "at": 1 }, { "id": "worker:queue", "at": 0 }] });
    fake.on("state::get", Does::Fails);
    let palette = palette(&fake);
    assert!(!picks(&palette, "chat:Fix the queue").await);
    assert_eq!(fake.calls("state::set").len(), 0, "nothing is written over");
    assert_eq!(
        ids(&search(&palette, json!({})).await),
        ["chat:Fix the queue"],
        "it leads all the same"
    );

    fake.does.lock().unwrap().remove("state::get");
    assert!(picks(&palette, "worker:queue").await);
    let kept: Vec<_> = fake.state.lock().unwrap()["picks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pick| pick["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(kept, ["worker:queue", "chat:Fix the queue", "home"]);
}

/// The clock was set back: what State has is of tomorrow, and as many as fit.
#[tokio::test(start_paused = true)]
async fn a_pick_leads_whatever_the_clock_says() {
    let fake = engine();
    let late = i64::MAX;
    let stored: Vec<_> = (0..60)
        .map(|nth| json!({ "id": format!("row {nth}"), "at": late }))
        .collect();
    *fake.state.lock().unwrap() = json!({ "v": 1, "picks": stored });
    assert!(picks(&palette(&fake), " worker:x ").await);
    let state = fake.state.lock().unwrap().clone();
    assert_eq!(state["picks"][0]["id"], " worker:x ", "its id as it is");
    assert_eq!(state["picks"][1]["id"], "row 0");
    assert_eq!(state["picks"].as_array().unwrap().len(), 60);
}

#[tokio::test(start_paused = true)]
async fn sixty_are_kept_and_an_id_has_an_end() {
    let fake = engine();
    let palette = palette(&fake);
    for nth in 0..70 {
        picks(&palette, &format!("row {nth}")).await;
    }
    assert_eq!(
        fake.state.lock().unwrap()["picks"]
            .as_array()
            .unwrap()
            .len(),
        60
    );
    for id in ["  ", &"x".repeat(1025)] {
        let refused = palette.picked(PickedRequest { id: id.into() }).await;
        assert!(matches!(refused, Err(Error::Remote { code, .. }) if code == "PALETTE_BAD_ID"));
    }
}

#[test]
fn a_row_of_a_kind_nobody_knows_is_refused() {
    let ask = json!({ "rows": [{ "id": "a", "kind": "planet", "title": "Mars" }] });
    assert!(serde_json::from_value::<SearchRequest>(ask).is_err());
}
