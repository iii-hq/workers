use std::sync::Arc;

use super::*;
use crate::config::SkillsConfig;
use crate::functions::registry::RegistryCache;
use crate::functions::search::{
    Deps, SEARCH_LOADING_GUIDANCE, SearchFunctionsRequest, failed_guidance, missing_note,
    search_functions,
};
use crate::functions::search_judge::JudgeSearch;

const CALL_TIMEOUT: Duration = Duration::from_millis(CATALOG_TIMEOUT_MS);

/// An engine with functions in one namespace, `area::f0000` and so on.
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
    /// The answer to a batch with one of these ids has no list of functions.
    malformed: Vec<String>,
    /// Every batch asked for after this many times out.
    stalls_after: Option<usize>,
    /// How long an answer takes.
    delay: Duration,
    list_fails: bool,
    /// When each info batch was asked for, and its ids.
    batches: Vec<(Instant, Vec<String>)>,
}

fn id(n: usize) -> String {
    format!("area::f{n:04}")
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
                        return Err(Error::Timeout);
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
                    let stalled = state.stalls_after.is_some_and(|n| state.batches.len() >= n);
                    let silent = stalled || ids.iter().any(|id| state.silent.contains(id));
                    state.batches.push((Instant::now(), ids.clone()));
                    (silent, state.delay)
                };
                tokio::time::sleep(if silent { CALL_TIMEOUT } else { delay }).await;
                if silent {
                    return Err(Error::Timeout);
                }
                let state = state.lock().unwrap();
                if ids.iter().any(|id| state.malformed.contains(id)) {
                    return Ok(json!({ "contracts": [] }));
                }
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

    // f0000 to f0031 are one batch, f0192 to the end another, the new ones a
    // third; none of them gets an answer.
    engine.state().functions.remove(&id(1));
    engine.state().functions.remove(&id(100));
    engine.set("area::new", contract("area::new", "new"));
    engine.set("area::a-new", contract("area::a-new", "new"));
    engine.silence(&[id(5), id(199), "area::new".into()]);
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
    // One batch of the retry, then the change's own five (known, new and once
    // silent functions go apart), then nothing.
    let asked: Vec<u64> = engine
        .batches_since(start)
        .iter()
        .map(|(at, _)| *at)
        .collect();
    assert_eq!(asked, [5, 10, 10, 10, 10, 10]);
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

#[derive(Clone, Default)]
struct Output(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What is logged on this test's thread, where the retries run too.
struct Logs {
    output: Output,
    _subscriber: tracing::subscriber::DefaultGuard,
    /// Avoid tracing's single-dispatcher cache using a concurrent test's empty subscriber.
    _other_dispatch: tracing::Dispatch,
}

impl Logs {
    fn capture() -> Self {
        let output = Output::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone())
            .finish();
        let other = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        Self {
            output,
            _other_dispatch: other,
            _subscriber: tracing::subscriber::set_default(subscriber),
        }
    }

    /// The lines since the last call.
    fn lines(&self) -> Vec<String> {
        let bytes = std::mem::take(&mut *self.output.0.lock().unwrap());
        let logs = String::from_utf8(bytes).unwrap();
        logs.lines().map(str::to_string).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn an_incomplete_round_is_logged_once_with_its_counts() {
    let logs = Logs::capture();
    let lines = || logs.lines();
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
async fn a_malformed_answer_is_named_as_the_cause_and_a_missing_one_is_not() {
    let logs = Logs::capture();
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    logs.lines();

    // The known contracts stay, and the batch is asked for again after the
    // usual pause.
    engine.state().malformed = vec![id(40)];
    engine.change().await.unwrap();
    let logged = logs.lines();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(logged[0].contains("kept=32"), "{logged:?}");
    assert!(logged[0].contains("response was malformed"), "{logged:?}");
    assert_eq!(engine.catalog().await.len(), 100);
    let start = Instant::now();
    engine.batches_since(start);
    engine.state().malformed.clear();
    tokio::time::sleep(AN_HOUR).await;
    let again: Vec<String> = (32..64).map(id).collect();
    assert_eq!(
        engine.batches_since(start),
        [(RETRY_PAUSE.as_secs(), again)]
    );
    logs.lines();

    // No answer at all, and an answer that leaves a function out.
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    engine.silence(&[]);
    engine.state().left_out = vec![id(40)];
    engine.change().await.unwrap();
    let logged = logs.lines();
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert!(logged[0].contains("timed out"), "{logged:?}");
    assert!(
        logged[1].contains("no answer for some functions"),
        "{logged:?}"
    );
    assert!(logged.iter().all(|line| !line.contains("malformed")));
}

/// An engine with more functions than one round may ask for at once, in two
/// namespaces: some of them internal or forbidden.
fn many_functions() -> (Value, HashMap<(String, String), Value>) {
    let mut listed = Vec::new();
    let mut entries = HashMap::new();
    for n in 0..600 {
        let id = format!("worker{}::run-{n}", n % 7);
        let namespace = if n % 3 == 0 { "proj" } else { "default" };
        listed.push(json!({ "function_id": id, "namespace": namespace }));
        let entry = match n % 50 {
            0 => json!({ "function_id": id, "error": "forbidden" }),
            1 => json!({ "function_id": id, "metadata": { "internal": true } }),
            _ => json!({ "function_id": id, "description": format!("Runs {n}.") }),
        };
        entries.insert((namespace.to_string(), id), entry);
    }
    (json!({ "functions": listed }), entries)
}

/// Its functions in one namespace.
fn listed_in(namespace: &str) -> Vec<String> {
    let listed = listed_functions(&many_functions().0).unwrap();
    let here = listed.into_iter().filter(|(ns, _)| ns == namespace);
    here.map(|(_, id)| id).collect()
}

/// That engine's answer to one `functions::info` batch.
fn info_response(entries: &HashMap<(String, String), Value>, batch: &Value) -> Value {
    let namespace = batch["namespace"].as_str().unwrap();
    let ids = batch["function_ids"].as_array().unwrap();
    assert!(ids.len() <= CATALOG_INFO_BATCH);
    let functions: Vec<&Value> = ids
        .iter()
        .map(|id| &entries[&(namespace.into(), id.as_str().unwrap().into())])
        .collect();
    json!({ "functions": functions })
}

fn refusal() -> Error {
    Error::Remote {
        code: "FORBIDDEN".into(),
        message: "not for you".into(),
        stacktrace: None,
    }
}

/// What a first round against that engine leaves.
struct Fetched {
    result: Result<bool, String>,
    tools: Vec<ToolSchema>,
    missing: usize,
    /// The info batches asked for.
    asked: usize,
    most_in_flight: usize,
}

/// `info(n, batch)` is what happens to the n-th batch: after how many ms, and
/// the error instead of an answer.
async fn fetch_many(
    info: impl Fn(usize, &Value) -> (u64, Option<Error>) + Send + Sync + 'static,
) -> Fetched {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let (list, entries) = many_functions();
    let entries = Arc::new(entries);
    let asked = Arc::new(AtomicUsize::new(0));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let (all_asked, all_most) = (asked.clone(), most.clone());
    let call = move |function_id: &'static str, payload: Value| {
        let is_list = function_id == "engine::functions::list";
        let (after, answer) = if is_list {
            (0, Ok(list.clone()))
        } else {
            assert_eq!(function_id, "engine::functions::info");
            let (after, error) = info(asked.fetch_add(1, SeqCst), &payload);
            let answer = error.map_or_else(|| Ok(info_response(&entries, &payload)), Err);
            (after, answer)
        };
        let (in_flight, most) = (in_flight.clone(), most.clone());
        async move {
            if !is_list {
                most.fetch_max(in_flight.fetch_add(1, SeqCst) + 1, SeqCst);
            }
            tokio::time::sleep(Duration::from_millis(after)).await;
            if !is_list {
                in_flight.fetch_sub(1, SeqCst);
            }
            answer
        }
    };
    let refresh: &'static CatalogRefresh = Box::leak(Box::new(CatalogRefresh::new()));
    let cell = CatalogCell::default();
    let result = refresh
        .refresh(call, cell.clone(), SemanticSearch::default())
        .await;
    Fetched {
        result,
        tools: cell.read().await.to_vec(),
        missing: cell.state().missing,
        asked: all_asked.load(SeqCst),
        most_in_flight: all_most.load(SeqCst),
    }
}

fn whole_catalog() -> Vec<ToolSchema> {
    let (list, entries) = many_functions();
    catalog_from_entries(&listed_functions(&list).unwrap(), &entries)
}

/// The batches of a round that asks for everything.
fn all_batches() -> usize {
    let batches = |namespace| listed_in(namespace).len().div_ceil(CATALOG_INFO_BATCH);
    batches("default") + batches("proj")
}

#[tokio::test(start_paused = true)]
async fn a_round_bounds_its_info_batches_and_builds_the_same_catalog() {
    let expected = whole_catalog();
    assert!(expected.len() > CATALOG_INFO_IN_FLIGHT * CATALOG_INFO_BATCH);
    // Paused time: of the batches in flight, the last answers first.
    let fetched = fetch_many(|n, _| (1_000 - 10 * n as u64, None)).await;
    assert_eq!(fetched.most_in_flight, CATALOG_INFO_IN_FLIGHT);
    assert_eq!((fetched.result, fetched.missing), (Ok(true), 0));
    assert_eq!(fetched.asked, all_batches());
    assert_eq!(fetched.tools, expected);
}

#[tokio::test(start_paused = true)]
async fn a_failed_info_batch_drops_only_its_functions() {
    let fetched = fetch_many(|_, batch| (0, (batch["namespace"] == "proj").then(refusal))).await;
    let mut expected = whole_catalog();
    expected.retain(|tool| tool.namespaces == ["default"]);
    assert_eq!(fetched.result, Ok(true));
    assert_eq!(fetched.tools, expected);
    // They count as not loaded: a retry asks for them again.
    assert_eq!(fetched.missing, listed_in("proj").len());
}

#[tokio::test(start_paused = true)]
async fn a_round_no_info_batch_answers_fails_after_one_timeout() {
    let start = Instant::now();
    let fetched = fetch_many(|_, _| (CATALOG_TIMEOUT_MS, Some(Error::Timeout))).await;
    assert_eq!(
        fetched.result.err().as_deref(),
        Some("catalog info failed for every function")
    );
    let took = start.elapsed().as_millis() as u64;
    assert!(took < CATALOG_TIMEOUT_MS + 100, "took {took} ms");
    assert_eq!(fetched.asked, CATALOG_INFO_IN_FLIGHT);
}

#[tokio::test(start_paused = true)]
async fn a_round_the_engine_stops_answering_ends_incomplete_after_one_more_timeout() {
    let start = Instant::now();
    let fetched = fetch_many(|n, _| match n {
        0 => (0, None),
        _ => (CATALOG_TIMEOUT_MS, Some(Error::Timeout)),
    })
    .await;
    let took = start.elapsed().as_millis() as u64;
    assert!(took < CATALOG_TIMEOUT_MS + 100, "took {took} ms");
    // Everything but the answered batch, whether it was asked for or not.
    assert_eq!(fetched.missing, 600 - CATALOG_INFO_BATCH);
    assert!(!fetched.tools.is_empty() && fetched.tools.len() < whole_catalog().len());
    assert_eq!(fetched.asked, 1 + CATALOG_INFO_IN_FLIGHT);
}

#[tokio::test(start_paused = true)]
async fn slow_refusals_do_not_stop_a_round() {
    // For longer than the timeout nothing but refusals arrives.
    let slow = CATALOG_TIMEOUT_MS * 3 / 5;
    let refused = 3 * CATALOG_INFO_IN_FLIGHT;
    let fetched = fetch_many(move |n, _| (slow, (n < refused).then(refusal))).await;
    assert_eq!(fetched.asked, all_batches());
    assert!(!fetched.tools.is_empty());
}

#[tokio::test(start_paused = true)]
async fn refused_batches_do_not_stop_a_round_that_others_answer() {
    // The first batches are refused at once. The others answer slowly enough
    // that the round still asks after the timeout has passed.
    let start = Instant::now();
    let slow = CATALOG_TIMEOUT_MS * 3 / 4;
    let fetched = fetch_many(move |n, _| match n {
        0..8 => (0, Some(refusal())),
        _ => (slow, None),
    })
    .await;
    let refused = &listed_in("default")[..8 * CATALOG_INFO_BATCH];
    let mut expected = whole_catalog();
    expected.retain(|tool| !refused.contains(&tool.name));
    assert_eq!(fetched.asked, all_batches());
    assert_eq!(fetched.missing, refused.len());
    assert_eq!(fetched.tools, expected);
    assert!(start.elapsed().as_millis() as u64 > 2 * CATALOG_TIMEOUT_MS);
}

#[tokio::test(start_paused = true)]
async fn a_load_that_breaks_off_is_kept_only_until_there_is_a_whole_one() {
    let engine = Engine::new(600);
    let round = async |answered: Option<usize>| {
        engine.batches_since(Instant::now());
        engine.state().stalls_after = answered;
        let _ = engine.change().await;
        let (_, guidance) = engine.search(&id(0)).await;
        (engine.catalog().await.len(), guidance)
    };

    // Nothing to protect yet: what was read is searched, and said to be a part.
    let (rows, guidance) = round(Some(2)).await;
    assert_eq!(rows, 2 * CATALOG_INFO_BATCH);
    let note = missing_note(600 - rows, true);
    assert!(guidance.starts_with(&note), "{guidance}");
    // A round that reads less takes nothing away, one that reads more adds.
    let (rows, _) = round(Some(0)).await;
    assert_eq!(rows, 2 * CATALOG_INFO_BATCH);
    let (rows, guidance) = round(Some(3)).await;
    assert!(rows > 2 * CATALOG_INFO_BATCH && rows < 600, "{rows}");
    let note = missing_note(600 - rows, true);
    assert!(guidance.starts_with(&note), "{guidance}");

    let (rows, guidance) = round(None).await;
    assert_eq!(rows, 600);
    assert!(!guidance.contains("Not loaded yet"), "{guidance}");
    // From here on a round that breaks off loses nothing.
    let (rows, guidance) = round(Some(1)).await;
    assert_eq!(rows, 600);
    assert!(!guidance.contains("Not loaded yet"), "{guidance}");
}

#[tokio::test(start_paused = true)]
async fn a_first_load_that_breaks_off_is_completed_by_the_retry() {
    let engine = Engine::new(600);
    engine.state().stalls_after = Some(1);
    let _ = engine.change().await;
    let read = CATALOG_INFO_BATCH;
    assert_eq!(engine.catalog().await.len(), read);
    let (found, guidance) = engine.search(&id(0)).await;
    assert!(found && guidance.starts_with(&missing_note(600 - read, true)));
    // One statement about the catalog, not two.
    for other in ["still loading", "failed"] {
        assert!(!guidance.contains(other), "{guidance}");
    }

    // The engine answers again. No function changes.
    engine.state().stalls_after = None;
    let start = Instant::now();
    engine.batches_since(start);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.catalog().await.len(), 600);
    let (found, guidance) = engine.search(&id(599)).await;
    assert!(found && !guidance.contains("Not loaded yet"), "{guidance}");
    // One retry was enough, and it did not ask for what was read.
    let asked = engine.batches_since(start);
    assert!(asked.iter().all(|(at, _)| *at == RETRY_PAUSE.as_secs()));
    let ids: HashSet<&String> = asked.iter().flat_map(|(_, ids)| ids).collect();
    assert_eq!(ids.len(), 600 - read);
    assert!(!ids.contains(&id(0)));
}

#[tokio::test(start_paused = true)]
async fn a_first_load_that_reads_only_refusals_has_failed() {
    let engine = Engine::new(600);
    for n in 0..CATALOG_INFO_BATCH {
        engine.set(
            &id(n),
            json!({ "function_id": id(n), "error": "forbidden" }),
        );
    }
    engine.state().stalls_after = Some(1);
    assert!(engine.change().await.is_err());
    let (_, guidance) = engine.search(&id(599)).await;
    assert_eq!(guidance, failed_guidance(true));
    tokio::time::sleep(AN_HOUR).await;
    let (_, guidance) = engine.search(&id(599)).await;
    assert_eq!(guidance, failed_guidance(false));
}

#[tokio::test(start_paused = true)]
async fn a_stalled_engine_costs_one_timeout_loses_nothing_and_heals() {
    let engine = Engine::new(600);
    engine.change().await.unwrap();
    let before = engine.catalog().await;

    // It answers one batch of the next round, with one changed function in it
    // and another behind it, and no more.
    engine.set(&id(0), contract(&id(0), "second"));
    engine.set(&id(599), contract(&id(599), "second"));
    let start = Instant::now();
    engine.batches_since(start);
    engine.state().stalls_after = Some(1);
    assert_eq!(engine.change().await, Ok(true));
    assert_eq!(start.elapsed().as_secs(), CALL_TIMEOUT.as_secs());
    let mut expected = before;
    expected.insert(id(0), "second".into());
    assert_eq!(engine.catalog().await, expected);

    // It works again: the next retry reads the rest, without a change.
    engine.state().stalls_after = None;
    tokio::time::sleep(RETRY_PAUSE + Duration::from_secs(1)).await;
    expected.insert(id(599), "second".into());
    assert_eq!(engine.catalog().await, expected);
    let start = Instant::now();
    engine.batches_since(start);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.batches_since(start), []);
}

#[tokio::test(start_paused = true)]
async fn batches_that_never_answer_do_not_keep_the_others_from_being_asked() {
    let engine = Engine::new(600);
    // Enough silent batches at the front to end a pass.
    let silent: Vec<String> = (0..2 * CATALOG_INFO_IN_FLIGHT)
        .map(|batch| id(batch * CATALOG_INFO_BATCH))
        .collect();
    engine.silence(&silent);
    assert!(engine.change().await.is_err());
    tokio::time::sleep(AN_HOUR).await;
    let read = 600 - silent.len() * CATALOG_INFO_BATCH;
    assert_eq!(engine.catalog().await.len(), read);
}

#[tokio::test(start_paused = true)]
async fn silent_batches_do_not_block_the_others_while_changes_keep_coming() {
    // More silent batches than one round and all its retries ask for.
    let silent = CATALOG_INFO_IN_FLIGHT * (RETRIES as usize + 1) + 8;
    let engine = Engine::new((silent + 3) * CATALOG_INFO_BATCH);
    let ids: Vec<String> = (0..silent)
        .map(|batch| id(batch * CATALOG_INFO_BATCH))
        .collect();
    engine.silence(&ids);
    // Every change comes before the first retry.
    for _ in 0..silent / CATALOG_INFO_IN_FLIGHT + 1 {
        let _ = engine.change().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert_eq!(engine.catalog().await.len(), 3 * CATALOG_INFO_BATCH);

    // From then on a change of theirs is read at once.
    let last = id((silent + 3) * CATALOG_INFO_BATCH - 1);
    engine.set(&last, contract(&last, "second"));
    engine.change().await.unwrap();
    assert_eq!(engine.catalog().await[&last], "second");
}

#[tokio::test(start_paused = true)]
async fn only_listed_silent_functions_are_remembered() {
    let engine = Engine::new(100);
    engine.silence(&[id(40)]);
    engine.change().await.unwrap();
    let remembered = async || {
        let state = engine.refresh.state.lock().await;
        state.as_ref().unwrap().silent.len()
    };
    assert_eq!(remembered().await, CATALOG_INFO_BATCH);
    // One of them is no longer listed, then all answer.
    engine.state().functions.remove(&id(41));
    engine.change().await.unwrap();
    assert!(
        !engine
            .refresh
            .state
            .lock()
            .await
            .as_ref()
            .unwrap()
            .silent
            .contains_key(&("default".into(), id(41)))
    );
    engine.silence(&[]);
    engine.change().await.unwrap();
    assert_eq!(remembered().await, 0);
}

#[tokio::test(start_paused = true)]
async fn an_unlisted_function_goes_before_the_contracts_arrive() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.state().functions.remove(&id(40));
    engine.state().delay = Duration::from_secs(4);
    let change = tokio::spawn({
        let engine = engine.clone();
        async move { engine.change().await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let catalog = engine.catalog().await;
    assert_eq!(catalog.len(), 99);
    assert!(!catalog.contains_key(&id(40)));
    assert!(!change.is_finished());
    assert_eq!(change.await.unwrap(), Ok(true));
    assert_eq!(engine.catalog().await, catalog);
}

#[test]
fn a_row_loses_only_the_namespaces_that_are_no_longer_listed() {
    let row = |name: &str, namespaces: &[&str]| ToolSchema {
        name: name.into(),
        description: String::new(),
        parameters: json!({}),
        namespaces: namespaces.iter().map(|ns| ns.to_string()).collect(),
    };
    let previous = [
        row("ops::run", &["alpha", "proj"]),
        row("ops::stop", &["proj"]),
    ];
    let pair = |namespace: &str, id: &str| (namespace.to_string(), id.to_string());
    let (run, run_proj, stop) = (
        pair("alpha", "ops::run"),
        pair("proj", "ops::run"),
        pair("proj", "ops::stop"),
    );
    assert_eq!(
        still_listed(&previous, &HashSet::from([&run, &run_proj, &stop])),
        None
    );
    assert_eq!(
        still_listed(&previous, &HashSet::from([&run])),
        Some(vec![row("ops::run", &["alpha"])])
    );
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
    // f0096 to f0099 are the last batch.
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
    // One that was gone is new when it comes back. f0097 is gone for good, or it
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
        let (_, guidance) = engine.search(&id(0)).await;
        assert_eq!(guidance, SEARCH_LOADING_GUIDANCE);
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
                _ if later => return Err(Error::Timeout),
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
async fn a_round_that_removes_and_adds_counts_the_new_one_at_once() {
    let engine = Engine::new(100);
    engine.change().await.unwrap();
    engine.state().functions.remove(&id(3));
    engine.set("area::new", contract("area::new", "new"));
    engine.state().delay = Duration::from_secs(4);
    let change = tokio::spawn({
        let engine = engine.clone();
        async move { engine.change().await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(engine.catalog().await.len(), 99);
    assert_eq!(engine.cell.state().missing, 1);
    assert_eq!(change.await.unwrap(), Ok(true));
    assert_eq!(engine.cell.state().missing, 0);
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

#[tokio::test(start_paused = true)]
async fn an_answer_starts_the_pauses_again() {
    let engine = Engine::new(4 * CATALOG_INFO_BATCH);
    engine.silence(&[id(0), id(32), id(64)]);
    engine.change().await.unwrap();
    let start = Instant::now();
    engine.batches_since(start);
    // Retries at 5 s and, a timeout and 10 s later, at 20 s. The second one
    // reads one of the three batches, the others time out at 25 s.
    tokio::time::sleep(Duration::from_secs(15)).await;
    engine.silence(&[id(0), id(32)]);
    tokio::time::sleep(AN_HOUR).await;
    let mut asked: Vec<u64> = engine
        .batches_since(start)
        .iter()
        .map(|(at, _)| *at)
        .collect();
    asked.dedup();
    // From there the whole row of seven, then nothing.
    assert_eq!(asked, [5, 20, 30, 45, 70, 115, 200, 365, 690]);

    // All read: no retry is left.
    engine.silence(&[]);
    engine.change().await.unwrap();
    engine.batches_since(start);
    tokio::time::sleep(AN_HOUR).await;
    assert_eq!(engine.batches_since(start), []);
}

#[tokio::test(start_paused = true)]
async fn functions_without_a_contract_are_asked_for_first() {
    let engine = Engine::new(600);
    engine.change().await.unwrap();
    for n in 0..CATALOG_INFO_BATCH {
        let new = format!("zone::f{n:04}");
        engine.set(&new, contract(&new, "new"));
    }
    let start = Instant::now();
    engine.batches_since(start);
    engine.change().await.unwrap();
    assert_eq!(engine.batches_since(start)[0].1[0], "zone::f0000");
}
