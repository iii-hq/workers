use std::sync::Arc;

use tokio::time::Instant;

use super::*;
use crate::config::SkillsConfig;
use crate::functions::registry::RegistryCache;
use crate::functions::search::{
    Deps, SearchFunctionsRequest, failed_guidance, missing_note, search_functions,
};
use crate::functions::search_judge::JudgeSearch;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// An engine with functions in one namespace, `area::f000` and so on.
#[derive(Clone)]
struct Engine {
    state: Arc<std::sync::Mutex<State>>,
    refresh: &'static CatalogRefresh,
    cell: CatalogCell,
}

#[derive(Default)]
struct State {
    /// Id and `functions::info` entry, in listed order.
    functions: BTreeMap<String, Value>,
    /// A batch with one of these ids times out.
    silent: Vec<String>,
    /// Left out of the answer to their batch, without an error.
    left_out: Vec<String>,
    /// How long an answer takes.
    delay: Duration,
    list_fails: bool,
    /// When each info batch was asked for, and its ids.
    batches: Vec<(Instant, Vec<String>)>,
}

fn id(n: usize) -> String {
    format!("area::f{n:03}")
}

fn contract(id: &str, description: &str) -> Value {
    json!({ "function_id": id, "description": description })
}

impl Engine {
    fn new(functions: usize) -> Self {
        let engine = Self {
            state: Arc::default(),
            refresh: Box::leak(Box::new(CatalogRefresh::new())),
            cell: CatalogCell::default(),
        };
        for n in 0..functions {
            engine.set(&id(n), contract(&id(n), "first"));
        }
        engine
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn set(&self, id: &str, entry: Value) {
        self.state().functions.insert(id.into(), entry);
    }

    fn silence(&self, ids: &[String]) {
        self.state().silent = ids.to_vec();
    }

    async fn change(&self) -> Result<bool, String> {
        let state = self.state.clone();
        let call = move |function_id: &'static str, payload: Value| {
            let state = state.clone();
            async move {
                if function_id == "engine::functions::list" {
                    if state.lock().unwrap().list_fails {
                        tokio::time::sleep(CALL_TIMEOUT).await;
                        return Err("timed out");
                    }
                    let state = state.lock().unwrap();
                    let row = |(id, entry): (&String, &Value)| json!({ "function_id": id, "private": entry["private"], "metadata": entry["metadata"] });
                    let rows: Vec<Value> = state.functions.iter().map(row).collect();
                    return Ok(json!({ "functions": rows }));
                }
                let ids: Vec<String> =
                    serde_json::from_value(payload["function_ids"].clone()).unwrap();
                let (silent, delay) = {
                    let mut state = state.lock().unwrap();
                    state.batches.push((Instant::now(), ids.clone()));
                    let silent = ids.iter().any(|id| state.silent.contains(id));
                    (silent, state.delay)
                };
                tokio::time::sleep(if silent { CALL_TIMEOUT } else { delay }).await;
                if silent {
                    return Err("timed out");
                }
                let state = state.lock().unwrap();
                let entry = |id: &String| match state.functions.get(id) {
                    Some(entry) => entry.clone(),
                    None => json!({ "function_id": id, "error": "not_found" }),
                };
                let answered = ids.iter().filter(|id| !state.left_out.contains(id));
                Ok(json!({ "functions": answered.map(entry).collect::<Vec<_>>() }))
            }
        };
        self.refresh
            .refresh(call, self.cell.clone(), SemanticSearch::default())
            .await
    }

    /// A search for the function `id`: whether it is found, and the guidance.
    async fn search(&self, id: &str) -> (bool, String) {
        let config = SkillsConfig {
            registry_search: false,
            ..SkillsConfig::default()
        };
        let deps = Deps {
            config: config.into_shared(),
            catalog: self.cell.clone(),
            sessions: Arc::default(),
            registry_cache: RegistryCache::new(Duration::ZERO),
            semantic: SemanticSearch::default(),
            judge: JudgeSearch::default(),
            registered_workers: None,
            iii: None,
        };
        let request = SearchFunctionsRequest {
            capabilities: vec![id.into()],
            namespace: None,
        };
        let answer = search_functions(&deps, request).await.unwrap();
        let mut found = answer.workers.iter().flat_map(|worker| &worker.functions);
        (found.any(|row| row.function_id == id), answer.guidance)
    }

    /// The live catalog: id to description.
    async fn catalog(&self) -> BTreeMap<String, String> {
        let catalog = self.cell.read().await;
        let row = |tool: &ToolSchema| (tool.name.clone(), tool.description.clone());
        catalog.iter().map(row).collect()
    }

    /// The info batches since the last call: seconds after it, and ids.
    fn batches_since(&self, start: Instant) -> Vec<(u64, Vec<String>)> {
        std::mem::take(&mut self.state().batches)
            .into_iter()
            .map(|(at, ids)| ((at - start).as_secs(), ids))
            .collect()
    }
}

/// Longer than every pause and timeout of the retries together.
const AN_HOUR: Duration = Duration::from_secs(3600);

#[tokio::test(start_paused = true)]
async fn an_incomplete_round_keeps_contracts_and_still_drops_unlisted_functions() {
    let engine = Engine::new(200);
    assert_eq!(engine.change().await, Ok(true));
    assert_eq!(engine.catalog().await.len(), 200);

    // f000 to f031 are one batch, f192 to the end another; both get no answer.
    engine.state().functions.remove(&id(1));
    engine.state().functions.remove(&id(100));
    engine.set("area::new", contract("area::new", "new"));
    engine.set("area::a-new", contract("area::a-new", "new"));
    engine.silence(&[id(5), id(199)]);
    assert_eq!(engine.change().await, Ok(true));

    let catalog = engine.catalog().await;
    let expected: Vec<String> = (0..200).filter(|n| ![1, 100].contains(n)).map(id).collect();
    assert_eq!(catalog.keys().cloned().collect::<Vec<_>>(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_round_without_any_answer_fails_and_still_drops_unlisted_functions() {
    let engine = Engine::new(3);
    engine.change().await.unwrap();
    engine.state().functions.remove(&id(1));
    engine.silence(&[id(0)]);
    assert_eq!(
        engine.change().await,
        Err("catalog info failed for every function".into())
    );
    let left: Vec<String> = engine.catalog().await.into_keys().collect();
    assert_eq!(left, [id(0), id(2)]);
}

#[tokio::test(start_paused = true)]
async fn what_is_missing_is_asked_for_again_without_a_change() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    assert_eq!(engine.change().await, Ok(true));
    assert_eq!(engine.catalog().await.len(), 100 - CATALOG_INFO_BATCH);
    let start = Instant::now();
    engine.batches_since(start);

    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.catalog().await.len(), 100);
    // Once, and only the batch that failed.
    let missing: Vec<String> = (32..64).map(id).collect();
    assert_eq!(
        engine.batches_since(start),
        [(RETRY_PAUSE.as_secs(), missing)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_list_is_asked_for_again_too() {
    let engine = Engine::new(3);
    engine.state().list_fails = true;
    assert_eq!(engine.change().await, Err("catalog list failed".into()));
    engine.state().list_fails = false;
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.catalog().await.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn retries_pause_longer_each_time_and_end() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let start = Instant::now();
    engine.batches_since(start);
    tokio::time::sleep(AN_HOUR).await;

    let asked: Vec<u64> = engine
        .batches_since(start)
        .iter()
        .map(|(at, _)| *at)
        .collect();
    // Each pause begins when the pass before it timed out.
    let mut quiet_since = 0;
    let mut pauses = Vec::new();
    for at in asked {
        pauses.push(at - quiet_since);
        quiet_since = at + CALL_TIMEOUT.as_secs();
    }
    assert_eq!(pauses, [5, 10, 20, 40, 80, 160, 320]);
}

#[tokio::test(start_paused = true)]
async fn a_change_during_a_running_retry_waits_for_it() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let start = Instant::now();
    engine.batches_since(start);

    // The retry runs from 5 s to 10 s, the change comes at 7 s.
    tokio::time::sleep(Duration::from_secs(7)).await;
    engine.set("area::new", contract("area::new", "new"));
    let change = tokio::spawn({
        let engine = engine.clone();
        async move { engine.change().await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    engine.silence(&[]);
    assert_eq!(change.await.unwrap(), Ok(true));
    assert_eq!(engine.catalog().await.len(), 101);
    tokio::time::sleep(AN_HOUR).await;
    // One batch of the retry, then the change's own four, then nothing.
    let asked: Vec<u64> = engine
        .batches_since(start)
        .iter()
        .map(|(at, _)| *at)
        .collect();
    assert_eq!(asked, [5, 10, 10, 10, 10]);
}

#[tokio::test(start_paused = true)]
async fn a_change_replaces_the_waiting_retry() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let start = Instant::now();
    engine.batches_since(start);
    engine.silence(&[]);
    assert_eq!(engine.change().await, Ok(true));
    tokio::time::sleep(AN_HOUR).await;
    // The change's own four batches, nothing after them.
    let batches = engine.batches_since(start);
    assert_eq!(batches.len(), 4);
    assert!(batches.iter().all(|(at, _)| *at == 0));
}

#[tokio::test(start_paused = true)]
async fn a_function_left_out_of_an_answer_is_unanswered() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    for n in [40, 41] {
        engine.set(&id(n), contract(&id(n), "second"));
    }
    engine.state().left_out = vec![id(40)];
    engine.change().await.unwrap();
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 100);
    assert_eq!(
        (&*catalog[&id(40)], &*catalog[&id(41)]),
        ("first", "second")
    );

    // Only that one is asked for again.
    let start = Instant::now();
    engine.batches_since(start);
    engine.state().left_out.clear();
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.catalog().await[&id(40)], "second");
    let again = [(RETRY_PAUSE.as_secs(), vec![id(40)])];
    assert_eq!(engine.batches_since(start), again);
}

#[tokio::test(start_paused = true)]
async fn an_entry_error_is_an_answer_and_ends_the_previous_contract() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.set(
        &id(2),
        json!({ "function_id": id(2), "error": "forbidden" }),
    );
    engine.set(
        &id(3),
        json!({ "function_id": id(3), "error": "not_found" }),
    );
    // Another batch of the same round fails.
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 98);
    assert!(!catalog.contains_key(&id(2)) && !catalog.contains_key(&id(3)));

    // The retry does not ask for them.
    let start = Instant::now();
    engine.batches_since(start);
    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    let asked = engine.batches_since(start);
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].1.contains(&id(2)));

    // Nor is a round of nothing but such answers a failure.
    for n in 0..100 {
        engine.set(
            &id(n),
            json!({ "function_id": id(n), "error": "forbidden" }),
        );
    }
    assert_eq!(engine.change().await, Ok(true));
    assert!(engine.catalog().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_entry_error_in_a_retry_ends_the_previous_contract_too() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    assert!(engine.catalog().await.contains_key(&id(40)));
    engine.set(
        &id(40),
        json!({ "function_id": id(40), "error": "forbidden" }),
    );
    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 99);
    assert!(!catalog.contains_key(&id(40)));
}

#[tokio::test(start_paused = true)]
async fn a_function_that_became_private_or_internal_is_not_kept() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    let mut private = contract(&id(40), "private now");
    private["private"] = json!(true);
    engine.set(&id(40), private);
    let mut internal = contract(&id(41), "internal now");
    internal["metadata"] = json!({ "internal": true });
    engine.set(&id(41), internal);
    engine.silence(&[id(42)]);
    engine.change().await.unwrap();
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 98);
    assert!(!catalog.contains_key(&id(40)) && !catalog.contains_key(&id(41)));
}

#[tokio::test(start_paused = true)]
async fn a_changed_function_keeps_its_old_contract_until_the_retry() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.set(&id(40), contract(&id(40), "second"));
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    assert_eq!(engine.catalog().await[&id(40)], "first");
    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.catalog().await[&id(40)], "second");
}

#[test]
fn a_kept_contract_is_the_one_of_its_own_namespace() {
    let row = |namespace: &str, description: &str| ToolSchema {
        name: "ops::run".into(),
        description: description.into(),
        parameters: json!({ "type": "object" }),
        namespaces: vec![namespace.into()],
    };
    let pair = |namespace: &str| (namespace.to_string(), "ops::run".to_string());
    let previous = [row("alpha", "alpha text"), row("proj", "proj text")];
    let mut round = Round {
        unanswered: vec![pair("proj"), pair("other")],
        ..Round::default()
    };
    round.keep(&previous);
    assert_eq!(round.entries.len(), 1);
    assert_eq!(round.entries[&pair("proj")]["description"], "proj text");
}

#[tokio::test(start_paused = true)]
async fn an_incomplete_round_is_logged_once_with_its_counts() {
    #[derive(Clone, Default)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Capture::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    // Avoid tracing's single-dispatcher cache using a concurrent test's empty subscriber.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    // The retries run on this test's thread too.
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let lines = || {
        let logs = String::from_utf8(std::mem::take(&mut *output.0.lock().unwrap())).unwrap();
        logs.lines().map(str::to_string).collect::<Vec<_>>()
    };

    let engine = Engine::new(96);
    engine.change().await.unwrap();
    assert_eq!(lines(), [""; 0]);

    // Three of four batches fail: 64 known functions and 4 new ones.
    for n in 96..100 {
        engine.set(&id(n), contract(&id(n), "new"));
    }
    engine.silence(&[id(0), id(40), id(99)]);
    engine.change().await.unwrap();
    let logged = lines();
    assert_eq!(logged.len(), 1, "{logged:?}");
    for part in ["WARN", "kept=64", "missing=4", "timed out"] {
        assert!(logged[0].contains(part), "{part}: {logged:?}");
    }

    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    let logged = lines();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(logged[0].contains("complete again"), "{logged:?}");
}

#[tokio::test(start_paused = true)]
async fn a_search_says_how_many_functions_have_no_contract_until_they_are_read() {
    let engine = Engine::new(600);
    let unanswered: Vec<String> = (1..19).map(|n| id(n * CATALOG_INFO_BATCH)).collect();
    engine.silence(&unanswered);
    assert_eq!(engine.change().await, Ok(true));
    let note = missing_note(600 - CATALOG_INFO_BATCH, true);
    // In every answer, whether it has a match or not.
    let (found, guidance) = engine.search(&id(599)).await;
    assert!(!found && guidance.starts_with(&note), "{guidance}");
    let (found, guidance) = engine.search(&id(0)).await;
    assert!(found && guidance.starts_with(&note), "{guidance}");

    engine.silence(&[]);
    tokio::time::sleep(RETRY_PAUSE + Duration::from_secs(1)).await;
    let (found, guidance) = engine.search(&id(599)).await;
    assert!(found && !guidance.contains("Not loaded yet"), "{guidance}");
}

#[tokio::test(start_paused = true)]
async fn the_count_of_missing_functions_follows_every_answer() {
    let engine = Engine::new(100);
    let missing = || engine.cell.state().missing;
    // f096 to f099 are the last batch.
    engine.silence(&[id(99)]);
    engine.change().await.unwrap();
    assert_eq!(missing(), 4);
    // One of them disappears.
    engine.state().functions.remove(&id(98));
    engine.change().await.unwrap();
    assert_eq!(missing(), 3);
    // An entry's own error is an answer, in a retry too.
    engine.set(
        &id(97),
        json!({ "function_id": id(97), "error": "not_found" }),
    );
    engine.silence(&[]);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(missing(), 0);
    assert_eq!(engine.catalog().await.len(), 98);
    // A known function that gets no answer keeps its contract.
    engine.silence(&[id(0)]);
    engine.change().await.unwrap();
    assert_eq!(missing(), 0);
    // One that was gone is new when it comes back. f097 is gone for good, or it
    // would count again: its "not_found" ends at the next list.
    engine.silence(&[]);
    engine.state().functions.remove(&id(97));
    engine.state().functions.remove(&id(5));
    engine.change().await.unwrap();
    engine.set(&id(5), contract(&id(5), "back"));
    engine.silence(&[id(5)]);
    engine.change().await.unwrap();
    assert_eq!(missing(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_search_says_that_the_first_load_failed_until_one_succeeds() {
    for list_fails in [true, false] {
        let engine = Engine::new(20);
        engine.state().list_fails = list_fails;
        engine.silence(&[id(0)]);
        assert!(engine.change().await.is_err());
        let (_, guidance) = engine.search(&id(0)).await;
        assert_eq!(guidance, failed_guidance(true));
        // The retries have ended: nothing is promised any more.
        tokio::time::sleep(AN_HOUR).await;
        let (_, guidance) = engine.search(&id(0)).await;
        assert_eq!(guidance, failed_guidance(false));

        engine.state().list_fails = false;
        engine.silence(&[]);
        engine.change().await.unwrap();
        let (found, guidance) = engine.search(&id(0)).await;
        assert!(found && !guidance.contains("failed"), "{guidance}");
        // A later failure says nothing about the catalog that is there.
        engine.state().list_fails = true;
        assert!(engine.change().await.is_err());
        let (found, guidance) = engine.search(&id(0)).await;
        assert!(found && !guidance.contains("failed"), "{guidance}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_note_does_not_promise_a_retry_when_none_is_left() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let (_, guidance) = engine.search(&id(40)).await;
    assert!(guidance.starts_with(&missing_note(32, true)), "{guidance}");
    tokio::time::sleep(AN_HOUR).await;
    let (_, guidance) = engine.search(&id(40)).await;
    assert!(guidance.starts_with(&missing_note(32, false)), "{guidance}");
}

#[tokio::test(start_paused = true)]
async fn a_row_of_two_namespaces_keeps_only_the_one_that_got_no_answer() {
    let refresh: &'static CatalogRefresh = Box::leak(Box::new(CatalogRefresh::new()));
    let cell = CatalogCell::default();
    let round = |later: bool| {
        let call = move |function_id: &'static str, payload: Value| async move {
            let row =
                |namespace: &str| json!({ "function_id": "ops::run", "namespace": namespace });
            let entry = match (function_id, payload["namespace"].as_str()) {
                ("engine::functions::list", _) => {
                    return Ok(json!({ "functions": [row("alpha"), row("proj")] }));
                }
                (_, Some("alpha")) if later => {
                    json!({ "function_id": "ops::run", "error": "forbidden" })
                }
                _ if later => return Err("timed out"),
                _ => contract("ops::run", "first"),
            };
            Ok(json!({ "functions": [entry] }))
        };
        refresh.refresh(call, cell.clone(), SemanticSearch::default())
    };
    assert_eq!(round(false).await, Ok(true));
    assert_eq!(cell.read().await[0].namespaces, ["alpha", "proj"]);
    assert_eq!(round(true).await, Ok(true));
    let catalog = cell.read().await.clone();
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].namespaces, ["proj"]);
    assert_eq!(cell.state().missing, 0);
}

#[tokio::test(start_paused = true)]
async fn a_new_function_counts_as_missing_while_the_round_still_runs() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.set("area::new", contract("area::new", "new"));
    engine.state().delay = Duration::from_secs(4);
    let change = tokio::spawn({
        let engine = engine.clone();
        async move { engine.change().await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    // Only that one: the others have a contract, if an old one.
    let (found, guidance) = engine.search("area::new").await;
    assert!(
        !found && guidance.starts_with(&missing_note(1, true)),
        "{guidance}"
    );
    assert!(!change.is_finished());
    assert_eq!(change.await.unwrap(), Ok(true));
    let (found, guidance) = engine.search("area::new").await;
    assert!(found && !guidance.contains("Not loaded yet"), "{guidance}");
}

#[tokio::test(start_paused = true)]
async fn a_function_that_was_not_found_is_missing_when_the_next_list_has_it() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.state().delay = Duration::from_secs(4);
    let change = tokio::spawn({
        let engine = engine.clone();
        async move { engine.change().await }
    });
    // Its worker restarts between the list and the answer.
    tokio::time::sleep(Duration::from_secs(1)).await;
    engine.state().functions.remove(&id(5));
    assert_eq!(change.await.unwrap(), Ok(true));
    assert!(!engine.catalog().await.contains_key(&id(5)));
    assert_eq!(engine.cell.state().missing, 0);

    engine.set(&id(5), contract(&id(5), "back"));
    engine.silence(&[id(5)]);
    engine.change().await.unwrap();
    assert_eq!(engine.cell.state().missing, 1);
}

#[tokio::test(start_paused = true)]
async fn a_forbidden_contract_does_not_come_back_when_a_later_round_gets_no_answer() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.set(
        &id(40),
        json!({ "function_id": id(40), "error": "forbidden" }),
    );
    engine.change().await.unwrap();
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 99);
    assert!(!catalog.contains_key(&id(40)));
    // Nor does it count as missing: the engine has answered for it.
    assert_eq!(engine.cell.state().missing, 0);
}
