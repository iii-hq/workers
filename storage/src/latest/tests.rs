//! The readings, the writes and the calls of observers, through the
//! function's own handler.

use super::changes::testing::Heard;
use super::watched::Watched;
use super::*;
use crate::backend::mock::{Hold, Memory, MemoryBackend, MockBackend};
use crate::handlers::{
    AppState, Catalog, copy_object, delete_object, delete_objects, latest_objects, move_object,
    multipart, parse_request, put_object, upload,
};
use crate::material::Stage;
use serde_json::{Value, json};

type Bucket<'a> = (&'a str, &'a Arc<MemoryBackend>);

/// What tells the news of every bucket, unless a test says otherwise.
const SOURCE: &str = "queue";

fn files(count: usize) -> impl Iterator<Item = (String, i64)> {
    (0..count).map(|n| (format!("in/{n:05}.txt"), n as i64))
}

/// A worker with these buckets, as `config` configures them.
async fn worker(config: Value, buckets: &[Bucket<'_>]) -> (AppState, Arc<Heard>) {
    let heard = Arc::new(Heard::default());
    let state = AppState::new(HashMap::new()).with_announcer(heard.clone());
    publish(&state, config, buckets).await;
    (state, heard)
}

/// Every bucket of `buckets`, configured alike.
async fn plain(buckets: &[Bucket<'_>]) -> (AppState, Arc<Heard>) {
    let entries: serde_json::Map<String, Value> = buckets
        .iter()
        .map(|(name, _)| (name.to_string(), entry("one")))
        .collect();
    worker(json!({ "buckets": entries }), buckets).await
}

fn entry(bucket: &str) -> Value {
    json!({ "provider": "worker", "worker": "shelf", "bucket": bucket })
}

/// What the runtime does when it publishes a configuration.
async fn publish(state: &AppState, config: Value, buckets: &[Bucket<'_>]) {
    publish_with(state, config, buckets, SOURCE).await;
}

async fn publish_with(state: &AppState, config: Value, buckets: &[Bucket<'_>], source: &str) {
    let config = WorkerConfig::from_json_isolating(&config).unwrap();
    let unbuilt = |name: &&String| !buckets.iter().any(|(built, _)| built == name);
    let mut errors: HashMap<String, BucketError> = config
        .buckets
        .keys()
        .filter(unbuilt)
        .map(|name| (name.clone(), BucketError::new(Stage::Secrets, "no secret")))
        .collect();
    for (name, invalid) in &config.invalid {
        let error = BucketError::new(Stage::Config, invalid.message.clone());
        errors.insert(name.clone(), error);
    }
    let identities: HashMap<String, u64> = buckets
        .iter()
        .map(|(name, _)| (name.to_string(), config.generation(name).unwrap()))
        .collect();
    let backends: HashMap<String, Arc<dyn Backend>> = buckets
        .iter()
        .map(|(name, memory)| {
            let watched = Watched::new(
                name.to_string(),
                identities[*name],
                Arc::new(Memory((*memory).clone())),
                state.latest.clone(),
            );
            (name.to_string(), Arc::new(watched) as Arc<dyn Backend>)
        })
        .collect();
    let sources = backends
        .keys()
        .map(|name| (name.clone(), source.to_string()))
        .collect();
    let _gate = state.reconfigure_gate.write().await;
    let latest = &state.latest;
    latest.configure(&config, &errors, &backends, &identities, &sources);
    *state.backends.write().await = backends;
    *state.catalog.write().await = Catalog {
        config,
        errors,
        ..Catalog::default()
    };
}

fn req<T: serde::de::DeserializeOwned>(value: Value) -> T {
    parse_request(value).unwrap()
}

async fn ask(state: &AppState, request: Value) -> Value {
    let answer = latest_objects::handle(state, req(request)).await.unwrap();
    serde_json::to_value(answer).unwrap()
}

fn keys(answer: &Value) -> Vec<&str> {
    let objects = answer["objects"].as_array().unwrap();
    objects
        .iter()
        .map(|object| object["key"].as_str().unwrap())
        .collect()
}

fn bucket<'a>(answer: &'a Value, name: &str) -> &'a Value {
    let buckets = answer["buckets"].as_array().unwrap();
    buckets
        .iter()
        .find(|bucket| bucket["bucket"] == name)
        .unwrap()
}

/// Wait until no bucket is being read.
async fn read_to_the_end(state: &AppState) -> Value {
    loop {
        let answer = ask(state, json!({})).await;
        let buckets = answer["buckets"].as_array().unwrap();
        if buckets.iter().all(|bucket| bucket["state"] != "reading") {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn the_first_question_reads_and_the_next_ones_share_what_it_found() {
    let shelf = MemoryBackend::with(files(2_500));
    let (state, _) = plain(&[("a", &shelf)]).await;
    assert_eq!(shelf.readings(), 0, "nothing is read while nobody asks");
    let answer = ask(&state, json!({ "limit": 3 })).await;
    assert_eq!(keys(&answer)[..2], ["in/02499.txt", "in/02498.txt"]);
    let a = bucket(&answer, "a");
    assert_eq!(
        (&a["state"], &a["files"], &a["all"]),
        (&json!("ready"), &json!(2_500), &json!(true))
    );
    assert_eq!(a["folders"][0]["prefix"], "in/");
    assert_eq!(a["folders"][0]["files"], 2_500);
    assert_eq!(a["latest_at"], json!(MemoryBackend::at(2_499)));
    assert!(a["read_at"].is_string() && a.get("error").is_none());
    let object = &answer["objects"][0];
    assert_eq!(object["uri"], "iii://storage/a/in/02499.txt");
    assert!(object.get("content_type").is_none(), "the list has none");

    tokio::time::advance(Duration::from_secs(299)).await;
    ask(&state, json!({})).await;
    assert_eq!(shelf.readings(), 1);
    tokio::time::advance(Duration::from_secs(2)).await;
    shelf.add("in/new.txt", 9_000);
    // Known, so it answers at once with that; the reading goes on.
    let hold = Hold::default();
    *shelf.hold_list.lock().unwrap() = Some(hold.clone());
    let began = Instant::now();
    let answer = ask(&state, json!({})).await;
    assert_eq!(began.elapsed(), Duration::ZERO);
    let a = bucket(&answer, "a");
    assert_eq!(
        (&a["state"], &a["files"], &a["all"]),
        (&json!("reading"), &json!(2_500), &json!(true))
    );
    assert_eq!(keys(&answer)[0], "in/02499.txt");
    hold.reached().await;
    *shelf.hold_list.lock().unwrap() = None;
    hold.release();
    let answer = read_to_the_end(&state).await;
    assert_eq!(keys(&answer)[0], "in/new.txt");
    assert_eq!(shelf.readings(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_long_reading_is_repeated_ten_times_as_late() {
    let shelf = MemoryBackend::with(files(10));
    *shelf.list_takes.lock().unwrap() = Duration::from_secs(50);
    let (state, _) = plain(&[("a", &shelf)]).await;
    read_to_the_end(&state).await;
    tokio::time::advance(Duration::from_secs(490)).await;
    ask(&state, json!({})).await;
    assert_eq!(shelf.readings(), 1);
    tokio::time::advance(Duration::from_secs(11)).await;
    ask(&state, json!({})).await;
    tokio::task::yield_now().await;
    assert_eq!(shelf.readings(), 2);
}

#[tokio::test(start_paused = true)]
async fn questions_during_a_reading_share_it() {
    let shelf = MemoryBackend::with(files(10));
    *shelf.list_takes.lock().unwrap() = Duration::from_millis(100);
    let (state, _) = plain(&[("a", &shelf)]).await;
    let questions = (0..20).map(|n| ask(&state, json!({ "refresh": n % 2 == 0 })));
    for answer in futures_util::future::join_all(questions).await {
        assert_eq!(bucket(&answer, "a")["files"], 10);
    }
    assert_eq!(shelf.readings(), 1);
}

#[tokio::test(start_paused = true)]
async fn refresh_reads_again_and_waits_for_it() {
    let shelf = MemoryBackend::with(files(10));
    let (state, _) = plain(&[("a", &shelf)]).await;
    ask(&state, json!({})).await;
    *shelf.list_takes.lock().unwrap() = Duration::from_secs(1);
    shelf.add("in/new.txt", 100);
    shelf.take("in/00009.txt");
    assert_eq!(keys(&ask(&state, json!({})).await)[0], "in/00009.txt");
    let answer = ask(&state, json!({ "refresh": true })).await;
    assert_eq!(keys(&answer)[..2], ["in/new.txt", "in/00008.txt"]);
    // Too slow even for that: what was known, and `reading`.
    *shelf.list_takes.lock().unwrap() = Duration::from_secs(5);
    let began = Instant::now();
    let answer = ask(&state, json!({ "refresh": true })).await;
    assert!(began.elapsed() <= Duration::from_millis(1_600));
    assert_eq!(bucket(&answer, "a")["state"], "reading");
    assert_eq!(keys(&answer)[0], "in/new.txt");
}

#[tokio::test(start_paused = true)]
async fn a_slow_bucket_holds_nobody() {
    let (slow, fast) = (MemoryBackend::with(files(5)), MemoryBackend::with(files(5)));
    *slow.list_takes.lock().unwrap() = Duration::from_secs(40);
    let (state, _) = plain(&[("slow", &slow), ("fast", &fast)]).await;
    let began = Instant::now();
    let answer = ask(&state, json!({})).await;
    assert!(began.elapsed() <= Duration::from_millis(400));
    assert_eq!(bucket(&answer, "fast")["state"], "ready");
    let waiting = bucket(&answer, "slow");
    assert_eq!(
        (&waiting["state"], &waiting["files"], &waiting["all"]),
        (&json!("reading"), &json!(0), &json!(false))
    );
    assert_eq!(keys(&answer).len(), 4, "a run of five");
    let began = Instant::now();
    ask(&state, json!({ "buckets": ["slow"] })).await;
    assert!(began.elapsed() <= Duration::from_millis(1_600));
}

#[tokio::test(start_paused = true)]
async fn what_was_found_so_far_shows_during_a_first_reading() {
    let shelf = MemoryBackend::with(files(3_000));
    *shelf.list_takes.lock().unwrap() = Duration::from_secs(1);
    let (state, heard) = plain(&[("a", &shelf)]).await;
    let answer = ask(&state, json!({})).await;
    let a = bucket(&answer, "a");
    assert_eq!(
        (&a["state"], &a["files"], &a["all"]),
        (&json!("reading"), &json!(1_000), &json!(false))
    );
    assert!(a.get("read_at").is_none());
    assert_eq!(keys(&answer)[0], "in/00999.txt");
    let answer = read_to_the_end(&state).await;
    assert_eq!(bucket(&answer, "a")["files"], 3_000);
    assert_eq!(keys(&answer)[0], "in/02999.txt");
    tokio::time::sleep(Duration::from_secs(3)).await;
    // The bucket itself when it was configured, each page, the end.
    let calls = heard.of("a");
    assert!((3..=5).contains(&calls), "{calls} calls");
}

#[tokio::test(start_paused = true)]
async fn a_bucket_that_fails_says_why_and_is_tried_again() {
    let (broken, well) = (MemoryBackend::with(files(5)), MemoryBackend::with(files(5)));
    *broken.fail_list.lock().unwrap() = Some(BackendError::AuthFailed("expired".into()));
    let (state, _) = plain(&[("broken", &broken), ("well", &well)]).await;
    let answer = ask(&state, json!({})).await;
    let failed = bucket(&answer, "broken");
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["error"]["code"], "PROVIDER_AUTH_FAILED");
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("expired")
    );
    assert!(failed.get("files").is_none() && failed.get("folders").is_none());
    assert_eq!(bucket(&answer, "well")["state"], "ready");

    *broken.fail_list.lock().unwrap() = None;
    ask(&state, json!({})).await;
    assert_eq!(broken.readings(), 1, "not at every question");
    tokio::time::advance(Duration::from_secs(31)).await;
    ask(&state, json!({})).await;
    let answer = read_to_the_end(&state).await;
    assert_eq!(bucket(&answer, "broken")["state"], "ready");
    assert!(bucket(&answer, "broken").get("error").is_none());
}

#[tokio::test(start_paused = true)]
async fn a_failure_keeps_what_was_known_unless_the_provider_refused() {
    let busy = || BackendError::Provider {
        inner_code: Some("SlowDown".into()),
        message: "slow down".into(),
    };
    for (error, code, stays) in [
        (busy(), "PROVIDER_ERROR", true),
        (
            BackendError::Unavailable("no worker".into()),
            "BUCKET_UNAVAILABLE",
            true,
        ),
        (
            BackendError::AuthFailed("no".into()),
            "PROVIDER_AUTH_FAILED",
            false,
        ),
        (BackendError::NotFound, "BUCKET_UNAVAILABLE", false),
    ] {
        let shelf = MemoryBackend::with(files(3));
        let (state, _) = plain(&[("a", &shelf)]).await;
        ask(&state, json!({})).await;
        *shelf.fail_list.lock().unwrap() = Some(error);
        let answer = ask(&state, json!({ "refresh": true })).await;
        let a = bucket(&answer, "a");
        assert_eq!(
            (&a["state"], &a["error"]["code"]),
            (&json!("failed"), &json!(code))
        );
        assert_eq!(keys(&answer).len(), if stays { 3 } else { 0 }, "{code}");
        assert_eq!(a.get("files").is_some(), stays);
    }
}

#[tokio::test(start_paused = true)]
async fn a_list_that_panics_or_never_answers_ends_the_reading() {
    struct Panics;
    #[async_trait::async_trait]
    impl Backend for Panics {
        async fn put(
            &self,
            _: crate::backend::PutReq,
        ) -> Result<crate::backend::PutResp, BackendError> {
            unreachable!()
        }
        async fn get(
            &self,
            _: crate::backend::GetReq,
        ) -> Result<crate::backend::GetResp, BackendError> {
            unreachable!()
        }
        async fn head(
            &self,
            _: crate::backend::HeadReq,
        ) -> Result<crate::backend::HeadResp, BackendError> {
            unreachable!()
        }
        async fn delete(
            &self,
            _: crate::backend::DeleteReq,
        ) -> Result<crate::backend::DeleteResp, BackendError> {
            unreachable!()
        }
        async fn list(
            &self,
            _: crate::backend::ListReq,
        ) -> Result<crate::backend::ListResp, BackendError> {
            panic!("a fault in the client")
        }
        async fn presign(
            &self,
            _: crate::backend::PresignReq,
        ) -> Result<crate::backend::PresignResp, BackendError> {
            unreachable!()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn source(&self) -> String {
            String::new()
        }
        fn provider(&self) -> &'static str {
            "panics"
        }
    }
    let silent = MemoryBackend::with(files(3));
    *silent.list_takes.lock().unwrap() = Duration::from_secs(100_000);
    let (state, _) = plain(&[("silent", &silent)]).await;
    let panics: Arc<dyn Backend> = Arc::new(Panics);
    state.backends.write().await.insert("panics".into(), panics);
    let answer = read_to_the_end(&state).await;
    for name in ["silent", "panics"] {
        let failed = bucket(&answer, name);
        assert_eq!(
            (&failed["state"], &failed["error"]["code"]),
            (&json!("failed"), &json!("PROVIDER_ERROR")),
            "{name}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_bucket_changed_while_it_was_read_gets_nothing_of_the_old_one() {
    let (old, new) = (
        MemoryBackend::with(files(1_500)),
        MemoryBackend::with([("only.txt".to_string(), 1)]),
    );
    let hold = Hold::default();
    *old.hold_list.lock().unwrap() = Some(hold.clone());
    let (state, _) = worker(json!({ "buckets": { "a": entry("old") } }), &[("a", &old)]).await;
    let old_client = state.backend("a").await.unwrap();
    let before = ask(&state, json!({})).await;
    assert_eq!(bucket(&before, "a")["state"], "reading");
    hold.reached().await;
    publish(
        &state,
        json!({ "buckets": { "a": entry("new") } }),
        &[("a", &new)],
    )
    .await;
    // The old listing answers only now; a new reading is under way too.
    let slow = Hold::default();
    *new.hold_list.lock().unwrap() = Some(slow.clone());
    let question = ask(&state, json!({}));
    tokio::pin!(question);
    tokio::select! {
        _ = &mut question => unreachable!("it waits for the new reading"),
        () = slow.reached() => {}
    }
    hold.release();
    // And a write through the old client, begun before the change, ends.
    let late = crate::backend::PutReq {
        key: "late.txt".into(),
        body: vec![1],
        content_type: "text/plain".into(),
        cache_control: None,
        metadata: HashMap::new(),
        if_none_match: false,
    };
    old_client.put(late).await.unwrap();
    slow.release();
    let answer = question.await;
    assert_eq!(keys(&answer), ["only.txt"]);
    assert_eq!(bucket(&answer, "a")["files"], 1);
}

#[tokio::test(start_paused = true)]
async fn a_bucket_removed_while_it_was_read_is_forgotten() {
    let (gone, kept) = (
        MemoryBackend::with(files(10)),
        MemoryBackend::with(files(2)),
    );
    let hold = Hold::default();
    *gone.hold_list.lock().unwrap() = Some(hold.clone());
    let config = json!({ "buckets": { "gone": entry("g"), "kept": entry("k") } });
    let (state, heard) = worker(config, &[("gone", &gone), ("kept", &kept)]).await;
    ask(&state, json!({})).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let calls = heard.of("gone");
    publish(
        &state,
        json!({ "buckets": { "kept": entry("k") } }),
        &[("kept", &kept)],
    )
    .await;
    hold.release();
    let answer = read_to_the_end(&state).await;
    assert_eq!(answer["buckets"].as_array().unwrap().len(), 1);
    assert_eq!(bucket(&answer, "kept")["files"], 2);
    assert_eq!(
        kept.readings(),
        1,
        "a bucket that did not change is not read again"
    );
    let answer = ask(&state, json!({ "buckets": ["gone", "kept", "gone"] })).await;
    assert_eq!(answer["buckets"].as_array().unwrap().len(), 2);
    let unknown = bucket(&answer, "gone");
    assert_eq!(
        (&unknown["state"], &unknown["error"]["code"]),
        (&json!("failed"), &json!("UNKNOWN_BUCKET"))
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        heard.of("gone"),
        calls + 1,
        "its observers hear that it went"
    );
}

#[tokio::test(start_paused = true)]
async fn a_bucket_that_cannot_be_used_says_why() {
    let well = MemoryBackend::with(files(2));
    let config = json!({ "buckets": {
        "well": entry("w"), "locked": entry("l"), "odd": { "provider": "nobody" },
    } });
    let (state, _) = worker(config, &[("well", &well)]).await;
    let answer = ask(&state, json!({})).await;
    let names: Vec<_> = answer["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["bucket"].clone())
        .collect();
    assert_eq!(names, ["locked", "odd", "well"]);
    let failed = bucket(&answer, "locked");
    assert_eq!(
        (&failed["state"], &failed["error"]["code"]),
        (&json!("failed"), &json!("BUCKET_UNAVAILABLE"))
    );
    assert_eq!(failed["error"]["message"], "no secret");
    assert_eq!(bucket(&answer, "odd")["state"], "failed");
    assert_eq!(keys(&answer).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn at_most_the_configured_files_are_counted() {
    for (there, most, counted, all) in [
        (1_200, 1_000, 1_000, false),
        (1_000, 1_000, 1_000, true),
        (30, 7, 7, false),
    ] {
        let shelf = MemoryBackend::with(files(there));
        let config = json!({ "buckets": { "a": entry("a") }, "latest_max_files": most });
        let (state, _) = worker(config, &[("a", &shelf)]).await;
        let answer = read_to_the_end(&state).await;
        let a = bucket(&answer, "a");
        assert_eq!(
            (&a["state"], &a["files"], &a["all"]),
            (&json!("ready"), &json!(counted), &json!(all))
        );
        let newest = format!("in/{:05}.txt", counted - 1);
        assert_eq!(keys(&answer)[0], newest, "the newest it saw");
        // What this worker writes is the newest all the same.
        put(&state, "a", "in/mine.txt").await;
        assert_eq!(keys(&ask(&state, json!({})).await)[0], "in/mine.txt");
        // Another limit reads again.
        let config = json!({ "buckets": { "a": entry("a") } });
        publish(&state, config, &[("a", &shelf)]).await;
        let answer = read_to_the_end(&state).await;
        assert_eq!(bucket(&answer, "a")["files"], there + 1);
    }
}

#[tokio::test(start_paused = true)]
async fn zero_turns_it_off() {
    let shelf = MemoryBackend::with(files(3));
    let config = json!({ "buckets": { "a": entry("a") }, "latest_max_files": 0 });
    let (state, _) = worker(config, &[("a", &shelf)]).await;
    let error = latest_objects::handle(&state, req(json!({})))
        .await
        .unwrap_err();
    assert!(error.contains("LATEST_OFF"), "{error}");
    put(&state, "a", "in/mine.txt").await;
    assert_eq!(shelf.readings(), 0);
}

#[tokio::test(start_paused = true)]
async fn nothing_begins_once_the_worker_is_stopping() {
    let shelf = MemoryBackend::with(files(3));
    *shelf.list_takes.lock().unwrap() = Duration::from_secs(20);
    let (state, _) = plain(&[("a", &shelf)]).await;
    ask(&state, json!({})).await;
    state.latest.close();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let answer = ask(&state, json!({ "refresh": true })).await;
    assert!(keys(&answer).is_empty());
    assert_eq!(shelf.readings(), 1);
}

#[tokio::test]
async fn a_question_that_makes_no_sense_is_refused() {
    let (state, _) = plain(&[]).await;
    for (request, words) in [
        (json!({ "limit": 0 }), "limit"),
        (json!({ "limit": 201 }), "limit"),
        (json!({ "per_bucket": 0 }), "per_bucket"),
        (json!({ "before": "nonsense" }), "before"),
    ] {
        let error = latest_objects::handle(&state, req(request))
            .await
            .unwrap_err();
        assert!(
            error.contains("CONFIG_ERROR") && error.contains(words),
            "{error}"
        );
    }
    // `bucket` for `buckets` would quietly answer all of them.
    let error = parse_request::<latest_objects::LatestObjectsReq>(json!({ "bucket": "a" }));
    assert!(error.unwrap_err().contains("bucket"));
    assert_eq!(
        ask(&state, json!({ "before": null })).await["next_cursor"],
        Value::Null
    );
}

async fn put(state: &AppState, bucket: &str, key: &str) {
    let request = json!({ "bucket": bucket, "key": key, "body_base64": "YQ==", "content_type": "text/plain" });
    put_object::handle(state, req(request)).await.unwrap();
}

async fn delete(state: &AppState, bucket: &str, key: &str) {
    let request = json!({ "bucket": bucket, "key": key });
    delete_object::handle(state, req(request)).await.unwrap();
}

/// A page of the listing that was made before a write does not undo it.
#[tokio::test(start_paused = true)]
async fn writes_during_a_reading_win_over_its_older_pages() {
    for known in [false, true] {
        let shelf = MemoryBackend::with(files(4));
        let (state, _) = plain(&[("a", &shelf)]).await;
        if known {
            ask(&state, json!({})).await;
        }
        let hold = Hold::default();
        *shelf.hold_list.lock().unwrap() = Some(hold.clone());
        let request = json!({ "refresh": known });
        let question = ask(&state, request);
        tokio::pin!(question);
        tokio::select! {
            _ = &mut question => unreachable!("it waits for the reading"),
            () = hold.reached() => {}
        }
        // The page is made; now the worker writes.
        put(&state, "a", "in/new.txt").await;
        put(&state, "a", "in/00000.txt").await;
        delete(&state, "a", "in/00003.txt").await;
        hold.release();
        question.await;
        let answer = read_to_the_end(&state).await;
        assert_eq!(
            keys(&answer),
            ["in/00000.txt", "in/new.txt", "in/00002.txt", "in/00001.txt"]
        );
        assert_eq!(bucket(&answer, "a")["files"], 4);
        // The next reading finds the same, and its own instants.
        *shelf.hold_list.lock().unwrap() = None;
        let answer = ask(&state, json!({ "refresh": true })).await;
        assert_eq!(bucket(&answer, "a")["files"], 4);
        assert_eq!(
            answer["objects"][0]["content_type"], "text/plain",
            "told by the write"
        );
    }
}

/// The same bytes written again keep their version and not their instant.
#[tokio::test(start_paused = true)]
async fn the_same_bytes_written_again_during_a_reading_are_news() {
    let shelf = MemoryBackend::with(files(4));
    let (state, _) = plain(&[("a", &shelf)]).await;
    let hold = Hold::default();
    *shelf.hold_list.lock().unwrap() = Some(hold.clone());
    let question = ask(&state, json!({}));
    tokio::pin!(question);
    tokio::select! {
        _ = &mut question => unreachable!("it waits for the reading"),
        () = hold.reached() => {}
    }
    let mut again = event(EventKind::Created, "in/00000.txt", MemoryBackend::at(20));
    again.etag = "0".repeat(32);
    state.latest.heard(SOURCE, &again);
    hold.release();
    let answer = question.await;
    assert_eq!(keys(&answer)[..2], ["in/00000.txt", "in/00003.txt"]);
    assert_eq!(
        answer["objects"][0]["etag"],
        format!("\"{}\"", "0".repeat(32)),
        "the list has the very same version"
    );
}

/// A copy in GCS keeps the type of what it copied, which only the listing
/// tells.
#[tokio::test(start_paused = true)]
async fn the_listing_completes_the_type_of_what_was_written_during_it() {
    let shelf = MemoryBackend::with([("in/copy".to_string(), 0), ("in/other".to_string(), 1)]);
    shelf.set_type("in/copy", "image/png");
    shelf.set_type("in/other", "image/png");
    let (state, _) = plain(&[("a", &shelf)]).await;
    let hold = Hold::default();
    *shelf.hold_list.lock().unwrap() = Some(hold.clone());
    let question = ask(&state, json!({}));
    tokio::pin!(question);
    tokio::select! {
        _ = &mut question => unreachable!("it waits for the reading"),
        () = hold.reached() => {}
    }
    let mut same = event(EventKind::Created, "in/copy", MemoryBackend::at(20));
    same.etag = "0".repeat(32);
    state.latest.heard(SOURCE, &same);
    // Another version than the one the listing has.
    let other = event(EventKind::Created, "in/other", MemoryBackend::at(10));
    state.latest.heard(SOURCE, &other);
    hold.release();
    let answer = question.await;
    assert_eq!(
        keys(&answer),
        ["in/copy", "in/other"],
        "as they were written"
    );
    assert_eq!(answer["objects"][0]["content_type"], "image/png");
    assert!(answer["objects"][1]["content_type"].is_null());
}

/// The answer to a write may come after the news of a later delete.
#[tokio::test(start_paused = true)]
async fn a_write_answered_late_does_not_bring_back_what_was_deleted_since() {
    use EventKind::{Created, Deleted};
    // (what is told while the write waits for its answer, what is shown)
    type Told = fn(&AppState);
    let cases: [(Told, bool); 4] = [
        (
            |state| {
                state
                    .latest
                    .heard(SOURCE, &event(Deleted, "new.txt", Utc::now()))
            },
            false,
        ),
        // Before the write began.
        (
            |state| {
                let before = Utc::now() - chrono::Duration::seconds(60);
                state
                    .latest
                    .heard(SOURCE, &event(Deleted, "new.txt", before));
            },
            true,
        ),
        // The write came after that delete, and its own news says so.
        (
            |state| {
                state
                    .latest
                    .heard(SOURCE, &event(Deleted, "new.txt", Utc::now()));
                state
                    .latest
                    .heard(SOURCE, &event(Created, "new.txt", Utc::now()));
            },
            true,
        ),
        (|_| {}, true),
    ];
    for (n, (told, shown)) in cases.into_iter().enumerate() {
        let shelf = MemoryBackend::with([]);
        let (state, _) = plain(&[("a", &shelf)]).await;
        ask(&state, json!({})).await;
        let hold = Hold::default();
        *shelf.hold_put.lock().unwrap() = Some(hold.clone());
        let write = put(&state, "a", "new.txt");
        tokio::pin!(write);
        tokio::select! {
            () = &mut write => unreachable!("it waits for the answer"),
            () = hold.reached() => {}
        }
        told(&state);
        hold.release();
        write.await;
        let answer = ask(&state, json!({})).await;
        assert_eq!(keys(&answer).len(), usize::from(shown), "case {n}");
        if shown {
            assert_eq!(answer["objects"][0]["content_type"], "text/plain");
        }
    }
}

/// Of two calls of this worker at once nobody says which came last: a file
/// too many until the next reading, rather than one missing.
#[tokio::test(start_paused = true)]
async fn a_delete_of_this_worker_does_not_hold_back_a_write_under_way() {
    let shelf = MemoryBackend::with([]);
    let (state, _) = plain(&[("a", &shelf)]).await;
    ask(&state, json!({})).await;
    let hold = Hold::default();
    *shelf.hold_put.lock().unwrap() = Some(hold.clone());
    let write = put(&state, "a", "new.txt");
    tokio::pin!(write);
    tokio::select! {
        () = &mut write => unreachable!("it waits for the answer"),
        () = hold.reached() => {}
    }
    delete(&state, "a", "new.txt").await;
    hold.release();
    write.await;
    assert_eq!(keys(&ask(&state, json!({})).await), ["new.txt"]);
}

/// Every function that writes, on a bucket whose writes only its client can
/// tell. The bucket is read once, before all of them.
#[tokio::test(start_paused = true)]
async fn every_write_of_this_worker_enters_at_once() {
    let (shelf, other) = (MemoryBackend::with(files(3)), MemoryBackend::with([]));
    let (state, heard) = plain(&[("a", &shelf), ("b", &other)]).await;
    // One that no server-side copy knows: it goes through the worker.
    let mock = Arc::new(MockBackend::default());
    mock.responses.lock().unwrap().get = Some(Ok(crate::backend::GetResp {
        body: vec![1, 2],
        content_type: "image/png".into(),
        etag: "\"m\"".into(),
        last_modified: Utc::now(),
        size: 2,
        offset: 0,
        headers: Some(Default::default()),
    }));
    state.backends.write().await.insert("mock".into(), mock);
    ask(&state, json!({})).await;
    let newest = async |key: &str, files: usize| {
        let answer = ask(&state, json!({ "buckets": ["a"], "limit": 1 })).await;
        assert_eq!(keys(&answer), [key]);
        assert_eq!(bucket(&answer, "a")["files"], files, "{key}");
    };

    put(&state, "a", "put.txt").await;
    newest("put.txt", 4).await;
    let copy = json!({ "source_bucket": "a", "source_key": "in/00000.txt", "bucket": "a", "key": "copy.txt" });
    assert!(
        copy_object::handle(&state, req(copy))
            .await
            .unwrap()
            .server_side
    );
    newest("copy.txt", 5).await;
    let copy =
        json!({ "source_bucket": "mock", "source_key": "x", "bucket": "a", "key": "through.png" });
    assert!(
        !copy_object::handle(&state, req(copy))
            .await
            .unwrap()
            .server_side
    );
    newest("through.png", 6).await;
    let request = json!({ "bucket": "a", "source_key": "put.txt", "key": "moved.txt" });
    move_object::handle(&state, req(request)).await.unwrap();
    newest("moved.txt", 6).await;
    delete(&state, "a", "moved.txt").await;
    newest("through.png", 5).await;
    let request = json!({ "bucket": "a", "keys": ["through.png", "copy.txt", "never.txt"] });
    delete_objects::handle(&state, req(request)).await.unwrap();
    newest("in/00002.txt", 3).await;

    let start =
        json!({ "bucket": "a", "key": "relay.txt", "size": 3, "content_type": "text/plain" });
    let started = upload::start(&state, req(start)).await.unwrap();
    let id = started.upload_id;
    let chunk = json!({ "upload_id": id, "offset": 0, "body_base64": "YWJj" });
    upload::chunk(&state, req(chunk)).await.unwrap();
    newest("in/00002.txt", 3).await;
    upload::finish(&state, req(json!({ "upload_id": id })))
        .await
        .unwrap();
    newest("relay.txt", 4).await;

    let part = json!({
        "part_number": 1, "size": 1, "etag": "\"0123456789abcdef0123456789abcdef\"",
        "checksum_sha256": "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
    });
    let complete = async |key: &str| {
        let request = json!({ "bucket": "a", "key": key, "upload_id": "u", "parts": [part] });
        // The mock proves no integrity, which the function then says; the
        // object is there all the same.
        let _ = multipart::complete(&state, req(request)).await;
    };
    complete("parts.bin").await;
    newest("parts.bin", 5).await;
    let answer = ask(&state, json!({ "buckets": ["a"], "limit": 1 })).await;
    assert_eq!(answer["objects"][0]["size"], 9, "not what the call said");
    // Who may write and not read has the file there with what the call said.
    *shelf.fail_head.lock().unwrap() = Some(BackendError::AuthFailed("no".into()));
    complete("unseen.bin").await;
    newest("unseen.bin", 6).await;
    let answer = ask(&state, json!({ "buckets": ["a"], "limit": 1 })).await;
    assert_eq!(answer["objects"][0]["size"], 1);

    assert_eq!(shelf.readings(), 1, "none of it read the bucket again");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(heard.of("a") >= 2);
    assert_eq!(
        keys(&ask(&state, json!({ "buckets": ["b"] })).await).len(),
        0
    );
}

#[tokio::test(start_paused = true)]
async fn a_write_is_told_even_when_nobody_asked_for_the_bucket_yet() {
    let shelf = MemoryBackend::with(files(3));
    let (state, heard) = plain(&[("a", &shelf)]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let calls = heard.of("a");
    put(&state, "a", "x.txt").await;
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(heard.of("a"), calls + 1);
    // The worker's own keys and a folder marker are no news.
    tokio::time::sleep(Duration::from_secs(2)).await;
    put(&state, "a", "folder/").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(heard.of("a"), calls + 1);
    assert_eq!(shelf.readings(), 0);
}

fn event(kind: EventKind, key: &str, at: DateTime<Utc>) -> ObjectEventNormalized {
    let created = kind == EventKind::Created;
    ObjectEventNormalized {
        bucket: "a".into(),
        key: key.into(),
        size: 5,
        etag: if created {
            "0123456789abcdef0123456789abcdef".into()
        } else {
            String::new()
        },
        content_type: None,
        created_at: created.then_some(at),
        deleted_at: (!created).then_some(at),
        event_kind: kind,
        old_version: false,
        raw_event_id: "e".into(),
    }
}

#[tokio::test(start_paused = true)]
async fn what_a_notifications_source_tells_enters_unless_it_is_old_news() {
    use EventKind::{Created, Deleted};
    let shelf = MemoryBackend::with(files(3));
    let (state, heard) = plain(&[("a", &shelf)]).await;
    ask(&state, json!({})).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let latest = &state.latest;
    let now = Utc::now();
    let ago = |seconds: i64| now - chrono::Duration::seconds(seconds);
    latest.heard(SOURCE, &event(Created, "direct.png", ago(60)));
    let answer = ask(&state, json!({})).await;
    assert_eq!(keys(&answer)[0], "direct.png");
    assert_eq!(
        answer["objects"][0]["etag"], "\"0123456789abcdef0123456789abcdef\"",
        "as the listing writes it"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let calls = heard.of("a");
    // Again, word for word; and a delete from before it was written.
    latest.heard(SOURCE, &event(Created, "direct.png", ago(60)));
    latest.heard(SOURCE, &event(Deleted, "direct.png", ago(90)));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(heard.of("a"), calls, "nothing changed");
    // Deleted, and then the news of its writing comes once more.
    latest.heard(SOURCE, &event(Deleted, "direct.png", ago(30)));
    latest.heard(SOURCE, &event(Created, "direct.png", ago(60)));
    // Told in the other order: the delete first.
    latest.heard(SOURCE, &event(Deleted, "short.png", ago(20)));
    latest.heard(SOURCE, &event(Created, "short.png", ago(21)));
    let answer = ask(&state, json!({})).await;
    assert_eq!(
        keys(&answer),
        ["in/00002.txt", "in/00001.txt", "in/00000.txt"]
    );
    // Written again after all that.
    latest.heard(SOURCE, &event(Created, "short.png", ago(10)));
    assert_eq!(keys(&ask(&state, json!({})).await)[0], "short.png");
    assert_eq!(shelf.readings(), 1);
}

/// A source that was stopped may still tell one thing more: of the bucket the
/// name was, not of the one it is.
#[tokio::test(start_paused = true)]
async fn news_of_the_bucket_a_name_was_do_not_reach_the_one_it_is() {
    let (old, new) = (
        MemoryBackend::with([("theirs.txt".to_string(), 0)]),
        MemoryBackend::with([("mine.txt".to_string(), 0)]),
    );
    let config = |bucket: &str| json!({ "buckets": { "a": entry(bucket) } });
    let (state, _) = worker(config("old"), &[("a", &old)]).await;
    ask(&state, json!({})).await;
    publish_with(&state, config("new"), &[("a", &new)], "another queue").await;
    ask(&state, json!({})).await;
    let created = |key: &str| event(EventKind::Created, key, Utc::now());
    let latest = &state.latest;
    latest.heard(SOURCE, &created("ghost.txt"));
    latest.heard(SOURCE, &event(EventKind::Deleted, "mine.txt", Utc::now()));
    assert_eq!(keys(&ask(&state, json!({})).await), ["mine.txt"]);
    latest.heard("another queue", &created("new.txt"));
    let shown = ["new.txt", "mine.txt"];
    assert_eq!(keys(&ask(&state, json!({})).await), shown);
    // A new key for the bucket: the source goes on, and so do its news.
    publish_with(&state, config("newer"), &[("a", &new)], "another queue").await;
    ask(&state, json!({})).await;
    latest.heard("another queue", &created("last.txt"));
    assert_eq!(keys(&ask(&state, json!({})).await)[0], "last.txt");
}

/// A bucket with three files, read, and what `tell` told of it after that.
async fn keys_after(tell: impl FnOnce(&dyn Fn(Value))) -> Vec<String> {
    use crate::events::normalize::{normalize_gcs, normalize_r2, normalize_s3};
    let shelf = MemoryBackend::with(files(3));
    let (state, _) = plain(&[("a", &shelf)]).await;
    ask(&state, json!({})).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let bucket = |_: &str| Some("a".to_string());
    tell(&|message| {
        let events = if message.get("Records").is_some() {
            normalize_s3(&message, &bucket).unwrap()
        } else if message.get("attributes").is_some() {
            vec![normalize_gcs(&message, &bucket).unwrap()]
        } else {
            vec![normalize_r2(&message, &bucket).unwrap()]
        };
        for event in &events {
            state.latest.heard(SOURCE, event);
        }
    });
    let answer = ask(&state, json!({})).await;
    assert_eq!(shelf.readings(), 1);
    keys(&answer).into_iter().map(str::to_string).collect()
}

fn seconds_ago(seconds: i64) -> String {
    (Utc::now() - chrono::Duration::seconds(seconds)).to_rfc3339()
}

/// A GCS message, with `more` among its attributes.
fn gcs(kind: &str, key: &str, ago: i64, more: Value) -> Value {
    let mut message = json!({
        "messageId": "1",
        "attributes": {
            "eventType": kind,
            "eventTime": seconds_ago(ago),
            "bucketId": "acme-files",
            "objectId": key,
        },
        "data": { "name": key, "size": "5", "etag": format!("{kind}-{ago}") },
    });
    let attributes = message["attributes"].as_object_mut().unwrap();
    attributes.extend(more.as_object().unwrap().clone());
    message
}

fn r2(action: &str, key: &str, ago: i64) -> Value {
    json!({
        "action": action,
        "bucket": "acme-files",
        "object": { "key": key, "size": 5, "eTag": "e" },
        "eventTime": seconds_ago(ago),
    })
}

fn s3(name: &str, key: &str, ago: i64, version: Value) -> Value {
    let mut object = json!({ "key": key, "size": 5, "eTag": "e" });
    if version != "none" {
        object["versionId"] = version;
    }
    json!({ "Records": [{
        "eventName": name,
        "eventTime": seconds_ago(ago),
        "s3": { "bucket": { "name": "acme-files" }, "object": object },
    }] })
}

const UNTOUCHED: [&str; 3] = ["in/00002.txt", "in/00001.txt", "in/00000.txt"];
const WITHOUT_THE_LAST: [&str; 2] = ["in/00001.txt", "in/00000.txt"];

#[tokio::test(start_paused = true)]
async fn a_file_replaced_in_gcs_stays_in_whatever_order_it_is_told() {
    // Without versions the old one is deleted, with them it is archived.
    for gone in ["OBJECT_DELETE", "OBJECT_ARCHIVE"] {
        let written = gcs(
            "OBJECT_FINALIZE",
            "in/00000.txt",
            30,
            json!({ "overwroteGeneration": "1" }),
        );
        let replaced = gcs(
            gone,
            "in/00000.txt",
            30,
            json!({ "overwrittenByGeneration": "2" }),
        );
        for order in [[&written, &replaced], [&replaced, &written]] {
            let keys = keys_after(|tell| order.into_iter().cloned().for_each(tell)).await;
            assert_eq!(keys, ["in/00000.txt", "in/00002.txt", "in/00001.txt"]);
        }
        let keys = keys_after(|tell| tell(gcs(gone, "in/00002.txt", 30, json!({})))).await;
        assert_eq!(keys, WITHOUT_THE_LAST, "deleted, not replaced");
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_event_counts_from_when_it_happened() {
    // Before any file here was written.
    let ago = 20 * 365 * 24 * 60 * 60;
    let old = ["in/00002.txt", "in/00001.txt", "in/00000.txt", "old.png"];
    let keys = keys_after(|tell| {
        tell(gcs("OBJECT_FINALIZE", "old.png", ago, json!({})));
        // Of files written again since.
        tell(gcs("OBJECT_FINALIZE", "in/00000.txt", ago, json!({})));
        tell(gcs("OBJECT_DELETE", "in/00002.txt", ago, json!({})));
    });
    assert_eq!(keys.await, old);
    let keys = keys_after(|tell| {
        tell(r2("PutObject", "old.png", ago));
        tell(r2("PutObject", "in/00000.txt", ago));
        tell(r2("DeleteObject", "in/00002.txt", ago));
    });
    assert_eq!(keys.await, old);
}

#[tokio::test(start_paused = true)]
async fn an_old_version_deleted_in_s3_leaves_the_file() {
    let deleted = |name: &'static str, version: Value| {
        keys_after(move |tell| tell(s3(name, "in/00002.txt", 30, version)))
    };
    let delete = "ObjectRemoved:Delete";
    assert_eq!(deleted(delete, json!("v1")).await, UNTOUCHED);
    // Without versions there is none to name.
    for version in [json!("none"), json!(null), json!(""), json!("null")] {
        assert_eq!(deleted(delete, version).await, WITHOUT_THE_LAST);
    }
    // With them, a delete that names none leaves a marker, which has one.
    let marked = deleted("ObjectRemoved:DeleteMarkerCreated", json!("v3"));
    assert_eq!(marked.await, WITHOUT_THE_LAST);
}

#[tokio::test(start_paused = true)]
async fn an_older_delete_told_late_does_not_make_room_for_a_ghost() {
    let keys = keys_after(|tell| {
        tell(s3("ObjectRemoved:Delete", "ghost.png", 10, json!("none")));
        tell(s3("ObjectRemoved:Delete", "ghost.png", 50, json!("none")));
        tell(s3("ObjectCreated:Put", "ghost.png", 30, json!("none")));
    });
    assert_eq!(keys.await, UNTOUCHED);
}

#[test]
fn only_an_s3_digest_gets_quotes() {
    for (told, listed) in [
        (
            "0123456789abcdef0123456789ABCDEF",
            "\"0123456789abcdef0123456789ABCDEF\"",
        ),
        (
            "0123456789abcdef0123456789abcdef-12",
            "\"0123456789abcdef0123456789abcdef-12\"",
        ),
        (
            "\"0123456789abcdef0123456789abcdef\"",
            "\"0123456789abcdef0123456789abcdef\"",
        ),
        ("CJjw0N7r9IIDEAE=", "CJjw0N7r9IIDEAE="),
        ("", ""),
    ] {
        assert_eq!(as_listed(told), listed);
    }
}

#[tokio::test(start_paused = true)]
async fn pages_go_on_where_the_one_before_ended() {
    let (first, second) = (MemoryBackend::default(), MemoryBackend::default());
    for n in 0..30 {
        first.add(&format!("{n}/file.txt"), n * 2);
        second.add(&format!("{n}/file.txt"), n * 2 + 1);
    }
    let (first, second) = (Arc::new(first), Arc::new(second));
    let (state, _) = plain(&[("a", &first), ("b", &second)]).await;
    let mut seen = Vec::new();
    let mut before = Value::Null;
    loop {
        let answer = ask(&state, json!({ "limit": 7, "before": before })).await;
        for object in answer["objects"].as_array().unwrap() {
            seen.push(format!("{}/{}", object["bucket"], object["key"]));
        }
        put(&state, "a", &format!("new-{}", seen.len())).await;
        before = answer["next_cursor"].clone();
        if before.is_null() {
            break;
        }
    }
    assert_eq!(seen.len(), 60);
    assert_eq!(seen[0], "\"b\"/\"29/file.txt\"");
    assert_eq!(seen[59], "\"a\"/\"0/file.txt\"");
}
