use super::*;
use crate::writing::ask::named_models;
use crate::writing::fake_router::Fake;
use crate::writing::router::{FUNCTIONS_ID, MODELS_ID, PROVIDERS_ID};

fn row(function: &str, worker: &str, kind: Value) -> Value {
    json!({ "function_id": function, "worker_name": worker, "metadata": { "writing_kind": kind } })
}

fn kind(id: &str, label: &str) -> Value {
    json!({ "id": id, "label": label, "instructions": "Short" })
}

/// The ids without the everyday ones, which are always there.
fn others(kinds: &RunningKinds) -> Vec<&str> {
    let ids = kinds.keys().map(String::as_str);
    ids.filter(|id| !everyday::is_everyday(id)).collect()
}

#[test]
fn an_everyday_kind_is_there_until_a_worker_brings_its_own() {
    let mut broken = kind("ticket", "Broken");
    broken["max_char"] = json!(80);
    let listed = parse(&json!({ "functions": [
        row("a::send", "a", kind("email", "Mail of a")),
        row("b::send", "b", kind("email", "Mail of b")),
        row("c::create", "c", broken),
    ] }));
    let Listed { kinds, refused, .. } = &listed;
    assert_eq!(kinds["email"].kind.label, "Mail of a");
    assert_eq!(kinds["email"].worker, "a");
    assert_eq!(kinds["message"].worker, "llm-router");
    // The router's own rules don't stand in for the ones that can't be read.
    assert!(!kinds.contains_key("ticket"));
    let problems: Vec<_> = refused
        .iter()
        .map(|row| (&*row.function, &*row.problem))
        .collect();
    assert_eq!(problems[0], ("b::send", "a::send already brings this kind"));
    assert_eq!(problems[1].0, "c::create");
    assert_eq!(problems.len(), 2);
    let config = WritingConfig::default();
    let shown = list(listed, &config, &[], &[], Named::default());
    let ticket = shown.kinds.iter().find(|kind| kind.id == "ticket").unwrap();
    assert!(!ticket.running && ticket.defaults.is_none());
}

#[test]
fn every_everyday_kind_can_be_asked_for() {
    for kind in everyday::kinds() {
        assert!(is_kind(&kind.id), "{}", kind.id);
        // The prompt cuts longer rules.
        assert!(kind.instructions.chars().count() < 4_000, "{}", kind.id);
        assert!(!kind.label.is_empty());
    }
}

#[test]
fn kinds_are_read_from_the_metadata_of_functions() {
    let mut misspelled = kind("release", "Release notes");
    misspelled["max_char"] = json!(80);
    let Listed { kinds, refused, .. } = parse(&json!({ "functions": [
        row("b::two", "b", kind("commit", "Second")),
        row("a::one", "a", kind("commit", "First")),
        // Once more, from another namespace.
        row("a::one", "a", kind("commit", "First")),
        row("c::three", "c", kind("title", "Taken")),
        row("d::four", "d", kind("Not A Kind", "Bad")),
        row("e::five", "e", json!({ "id": "half" })),
        row("g::seven", "g", misspelled),
        { "function_id": "f::six", "worker_name": "f" },
    ] }));
    assert_eq!(others(&kinds), [CHAT, "commit", TITLE]);
    assert_eq!(kinds["commit"].kind.label, "First");
    assert_eq!(kinds["commit"].worker, "a");
    assert_eq!(kinds[TITLE].worker, "llm-router");

    // Each one that doesn't count says where it is and why.
    let named: Vec<_> = refused
        .iter()
        .map(|row| (&*row.function, row.id.as_deref()))
        .collect();
    assert_eq!(
        named,
        [
            ("b::two", Some("commit")),
            ("c::three", Some("title")),
            ("d::four", Some("Not A Kind")),
            ("e::five", Some("half")),
            ("g::seven", Some("release"))
        ]
    );
    for (row, word) in refused.iter().zip([
        "a::one already",
        "built in",
        "lowercase",
        "label",
        "max_char",
    ]) {
        assert!(row.problem.contains(word), "{row:?}");
    }
}

/// Prevents a worker's mistake from taking a kind that another one brings.
#[test]
fn a_broken_declaration_leaves_a_whole_one_of_the_same_kind() {
    let mut broken = kind("commit", "Broken");
    broken["max_char"] = json!(80);
    for ids in [["a::one", "b::two"], ["b::two", "a::one"]] {
        let Listed { kinds, refused, .. } = parse(&json!({ "functions": [
            row(ids[0], "x", broken.clone()),
            row(ids[1], "y", kind("commit", "Whole")),
        ] }));
        assert_eq!(kinds["commit"].kind.label, "Whole");
        assert_eq!(refused.len(), 1);
    }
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
    assert_eq!(others(&fresh.kinds), [CHAT, TITLE]);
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

#[tokio::test]
async fn a_person_sees_a_worker_that_just_stopped() {
    let mut engine = Fake::new([]);
    engine.functions = json!([row("a::one", "a", kind("commit", "Commit message"))]);
    let registry = Registry::default();
    let shown = async |engine: &Fake| registry.shown(engine).await.kinds.contains_key("commit");
    assert!(shown(&engine).await);
    engine.functions = json!([]);
    assert!(!shown(&engine).await);
}

#[test]
fn a_stopped_kind_is_listed_with_its_settings() {
    let config = WritingConfig::from_json(&json!({
        "title_instructions": "In Latin",
        "kinds": { "memo": { "max_chars": 900 } },
        "scopes": { "repo:o/n": { "kinds": { "commit": { "model": "a::b" } } } },
    }))
    .unwrap();
    let of = |complete| Listed {
        complete,
        ..parse(&Value::Null)
    };
    let shown = |complete| list(of(complete), &config, &[], &[], Named::default());
    assert!(shown(true).complete);
    let KindsResponse {
        kinds, complete, ..
    } = shown(false);
    assert!(!complete);
    let kinds: Vec<_> = kinds
        .into_iter()
        .filter(|kind| !everyday::is_everyday(&kind.id))
        .collect();
    let ids: Vec<_> = kinds.iter().map(|kind| (&*kind.id, kind.running)).collect();
    assert_eq!(
        ids,
        [
            (CHAT, true),
            ("commit", false),
            ("memo", false),
            (TITLE, true)
        ]
    );
    assert_eq!(
        serde_json::to_value(&kinds[2]).unwrap(),
        json!({ "id": "memo", "label": "memo", "worker": null, "running": false,
            "settings": { "max_chars": 900 }, "defaults": null, "asks": null })
    );
    assert_eq!(kinds[3].settings.instructions.as_deref(), Some("In Latin"));
}

#[test]
fn a_running_kind_is_listed_with_what_its_worker_says() {
    let mut commit = kind("commit", "Commit message");
    commit["template"] = json!("Subject\n\nBody");
    commit["max_chars"] = json!(0);
    let listed = parse(&json!({ "functions": [row("a::one", "a", commit)] }));
    let config = WritingConfig::from_json(&json!({
        "kinds": { "commit": { "instructions": "In Latin" } },
    }))
    .unwrap();
    let models = Named {
        automatic: Some("a::tiny".into()),
        chosen: Some("a::own".into()),
        is_chosen: true,
        provider_chosen: true,
        lists: None,
    };
    let listed = list(listed, &config, &[], &[], models);
    assert_eq!(listed.automatic_model.as_deref(), Some("a::tiny"));
    assert_eq!(listed.chosen_model.as_deref(), Some("a::own"));
    assert!(listed.model_chosen);
    assert!(listed.provider_chosen);
    assert_eq!(
        serde_json::to_value(&listed.kinds[1]).unwrap(),
        json!({ "id": "commit", "label": "Commit message", "worker": "a", "running": true,
            "settings": { "instructions": "In Latin" },
            // No limit is none, not one of zero.
            "defaults": { "instructions": "Short", "template": "Subject\n\nBody", "max_chars": null },
            "asks": null })
    );
    let title = listed.kinds.iter().find(|kind| kind.id == TITLE).unwrap();
    let title = title.defaults.as_ref().unwrap();
    assert_eq!(title.max_chars, Some(title_prompt::MAX_TITLE_CHARS));
}

fn order(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

/// Prevents: a page that tells a person where their text goes, and leaves out a
/// model of the project or the one that gets it when the first can't write.
#[tokio::test]
async fn a_kind_names_every_model_that_may_get_its_text() {
    let config = WritingConfig::from_json(&json!({
        "kinds": { "chat": { "model": "local::tiny" } },
        "scopes": { "repo:o/n": { "model": "claude-haiku-5-5" } },
    }))
    .unwrap();
    let small = order(&["gpt-6-luna", "claude-haiku-5-5"]);
    let mut router = Fake::new([]);
    let asks = async |router: &Fake, small: &[String], scope: &[String]| {
        let models = named_models(router, &config, small).await;
        let listed = list(parse(&Value::Null), &config, small, scope, models);
        let kinds = listed.kinds.into_iter().map(|kind| (kind.id, kind.asks));
        kinds.collect::<BTreeMap<_, _>>()
    };
    let (codex, claude) = ("codex::codex/gpt-6-luna", "claude::claude-haiku-5-5");
    let here = asks(&router, &small, &[]).await;
    assert_eq!(here[TITLE], Some(vec![codex.into(), claude.into()]));
    assert_eq!(here[CHAT].as_ref().unwrap()[0], "local::tiny");
    let there = asks(&router, &small, &["repo:o/n".into()]).await;
    assert_eq!(there[TITLE], Some(vec![claude.into(), codex.into()]));

    let nobody = asks(&router, &order(&["none"]), &[]).await;
    assert_eq!(nobody[TITLE], Some(vec![]));
    // The rest of the order can't be told, so nothing is said of the first either.
    router.down = vec![MODELS_ID];
    assert_eq!(asks(&router, &small, &[]).await[CHAT], None);
}

#[tokio::test]
async fn the_automatic_model_is_the_first_one_the_router_has() {
    let automatic = async |router: &Fake, names: &[&str]| {
        let config = WritingConfig::default();
        named_models(router, &config, &order(names)).await.automatic
    };
    let mut router = Fake::new([]);
    let both = ["claude-haiku-5-5", "gpt-6-luna"];
    let model = automatic(&router, &both).await;
    assert_eq!(model.as_deref(), Some("claude::claude-haiku-5-5"));
    assert_eq!(automatic(&router, &["none"]).await, None);
    // As when it writes: a provider's default needs no list of models.
    router.down = vec![MODELS_ID];
    let model = automatic(&router, &["default"]).await;
    assert_eq!(model.as_deref(), Some("claude::claude-haiku-5-5"));
    router.down = vec![PROVIDERS_ID, MODELS_ID];
    assert_eq!(automatic(&router, &both).await, None);
}

/// Prevents: another worker that follows the person's choice asking a model
/// nobody chose, or none because a shorter name was saved.
#[tokio::test]
async fn the_chosen_model_is_written_out() {
    let named = async |router: &Fake, saved: &Value| {
        let config = WritingConfig::from_json(&json!({ "model": saved })).unwrap();
        named_models(router, &config, &order(&["default"])).await
    };
    let mut router = Fake::new([]);
    for (saved, chosen, provider) in [
        (json!(null), None, false),
        (
            json!("claude-haiku-5-5"),
            Some("claude::claude-haiku-5-5"),
            false,
        ),
        (
            json!("claude::default"),
            Some("claude::claude-haiku-5-5"),
            true,
        ),
        // Named with its provider, it is asked even when the lists lack it.
        (json!("local::tiny"), Some("local::tiny"), true),
        (
            json!(" gpt-6-luna "),
            Some("codex::codex/gpt-6-luna"),
            false,
        ),
        (json!("  "), None, false),
        (json!("none"), None, false),
    ] {
        let named = named(&router, &saved).await;
        assert_eq!(named.chosen.as_deref(), chosen, "{saved}");
        // "none" is saved and nobody has it: chosen all the same.
        let is_blank = saved.as_str().is_none_or(|model| model.trim().is_empty());
        assert_eq!(named.is_chosen, !is_blank, "{saved}");
        assert_eq!(named.provider_chosen, provider, "{saved}");
        assert!(named.automatic.is_some(), "{saved}");
    }
    // Without the router's lists only a name with its provider can be told.
    router.down = vec![PROVIDERS_ID, MODELS_ID];
    for (saved, chosen) in [("gpt-6-luna", None), ("local::tiny", Some("local::tiny"))] {
        let named = named(&router, &json!(saved)).await;
        assert_eq!(named.chosen.as_deref(), chosen, "{saved}");
        assert!(named.is_chosen, "{saved}");
        assert_eq!(named.provider_chosen, saved == "local::tiny", "{saved}");
    }
    assert!(!named(&router, &Value::Null).await.is_chosen);
}
