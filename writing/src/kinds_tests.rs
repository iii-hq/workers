use super::*;
use crate::fake_router::Fake;
use crate::router::FUNCTIONS_ID;

fn row(function: &str, worker: &str, kind: Value) -> Value {
    json!({ "function_id": function, "worker_name": worker, "metadata": { "writing_kind": kind } })
}

fn kind(id: &str, label: &str) -> Value {
    json!({ "id": id, "label": label, "instructions": "Short" })
}

#[test]
fn kinds_are_read_from_the_metadata_of_functions() {
    let kinds = parse(&json!({ "functions": [
        row("b::two", "b", kind("commit", "Second")),
        row("a::one", "a", kind("commit", "First")),
        row("c::three", "c", kind("title", "Taken")),
        row("d::four", "d", kind("Not A Kind", "Bad")),
        row("e::five", "e", json!({ "id": "half" })),
        { "function_id": "f::six", "worker_name": "f" },
    ] }));
    assert_eq!(kinds.keys().collect::<Vec<_>>(), [CHAT, "commit", TITLE]);
    assert_eq!(kinds["commit"].kind.label, "First");
    assert_eq!(kinds["commit"].worker, "a");
    assert_eq!(kinds[TITLE].worker, "writing");
}

#[tokio::test]
async fn the_last_good_list_is_kept_while_the_engine_is_silent() {
    let mut engine = Fake::new([]);
    engine.functions = json!([row("a::one", "a", kind("commit", "Commit message"))]);
    let registry = Registry::default();
    assert!(
        registry
            .running(&engine, None)
            .await
            .kinds
            .contains_key("commit")
    );
    engine.down = vec![FUNCTIONS_ID];
    registry.listed.lock().await.as_mut().unwrap().0 -= CACHE_TTL;
    assert!(
        registry
            .running(&engine, None)
            .await
            .kinds
            .contains_key("commit")
    );
    // The engine isn't asked again for every draft in between.
    engine.down.clear();
    engine.functions = json!([]);
    assert!(
        registry
            .running(&engine, None)
            .await
            .kinds
            .contains_key("commit")
    );
    engine.down = vec![FUNCTIONS_ID];

    let fresh = Registry::default().running(&engine, None).await;
    assert_eq!(fresh.kinds.keys().collect::<Vec<_>>(), [CHAT, TITLE]);
    assert!(!fresh.complete);
}

#[tokio::test]
async fn a_worker_that_just_started_is_found() {
    let mut engine = Fake::new([]);
    let registry = Registry::default();
    let found = async |engine: &Fake| {
        let listed = registry.running(engine, Some("commit")).await;
        listed.kinds.contains_key("commit")
    };
    assert!(!found(&engine).await);
    engine.functions = json!([row("a::one", "a", kind("commit", "Commit message"))]);
    registry.listed.lock().await.as_mut().unwrap().0 -= LOOK_AGAIN;
    assert!(found(&engine).await);
}

#[test]
fn a_stopped_kind_is_listed_with_its_settings() {
    let config = WritingConfig::from_json(&json!({
        "title_instructions": "In Latin",
        "kinds": { "email": { "max_chars": 900 } },
        "scopes": { "repo:o/n": { "kinds": { "commit": { "model": "a::b" } } } },
    }))
    .unwrap();
    let running = parse(&Value::Null);
    let of = |complete| Listed {
        kinds: running.clone(),
        complete,
    };
    assert!(list(of(true), &config).complete);
    let KindsResponse { kinds, complete } = list(of(false), &config);
    assert!(!complete);
    let ids: Vec<_> = kinds.iter().map(|kind| (&*kind.id, kind.running)).collect();
    assert_eq!(
        ids,
        [
            (CHAT, true),
            ("commit", false),
            ("email", false),
            (TITLE, true)
        ]
    );
    assert_eq!(
        serde_json::to_value(&kinds[2]).unwrap(),
        json!({ "id": "email", "label": "email", "worker": null, "running": false,
            "settings": { "max_chars": 900 } })
    );
    assert_eq!(kinds[3].settings.instructions.as_deref(), Some("In Latin"));
}
