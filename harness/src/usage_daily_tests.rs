use serde_json::json;

use super::*;

const HAIKU: &str = "anthropic::claude-haiku-5-5";
const OPUS: &str = "anthropic::claude-opus-5-5";
const GPT: &str = "openai::gpt-5.5";

fn usage(input: u64, output: u64, cost: Option<f64>) -> Usage {
    Usage {
        input: Some(input),
        output: Some(output),
        cache_read: Some(input / 2),
        cache_write: Some(10),
        reasoning: None,
        cost_usd: cost,
    }
}

/// A row with `turns` root turns and one generation on `model`.
fn row(model: &str, turns: u64, input: u64, cost: f64) -> DailyRow {
    let mut row = DailyRow::default();
    row.add_generation(model, Some(&usage(input, input / 10, Some(cost))), None);
    for _ in 0..turns {
        row.add_turn(model);
    }
    row
}

fn summary(id: &str, title: &str, metadata: serde_json::Value) -> SessionSummary {
    serde_json::from_value(json!({ "session_id": id, "title": title, "metadata": metadata }))
        .unwrap()
}

fn sessions(list: &[SessionSummary]) -> BTreeMap<String, SessionSummary> {
    list.iter()
        .map(|s| (s.session_id.clone(), s.clone()))
        .collect()
}

fn run(rows: Vec<(i64, &str, DailyRow)>) -> UsageResponseV1 {
    aggregate(
        0,
        DAY_MS,
        rows.into_iter()
            .map(|(day, root, row)| (day, root.to_string(), row))
            .collect(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        true,
    )
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// Prevents: what a conversation without a provider used going under a harness
// that ran the same model, whose name comes first.
#[test]
fn a_call_without_a_provider_is_never_another_harnesss() {
    let mut row = DailyRow::default();
    let key = foreign_key(&row, "acp-codex", Some("gpt-5.5"));
    row.add_generation(&key, Some(&usage(10, 1, None)), None);
    row.models.get_mut(&key).unwrap().other_harness = true;
    assert_eq!(row.key_of(None, "gpt-5.5"), "unknown::gpt-5.5");
    row.add_generation(GPT, Some(&usage(10, 1, Some(0.1))), None);
    assert_eq!(row.key_of(None, "gpt-5.5"), GPT);
    // The mark is in the stored row, and one without it reads as before.
    let stored = serde_json::to_value(&row).unwrap();
    assert_eq!(stored["models"][&key]["other_harness"], true);
    assert!(stored["models"][GPT].get("other_harness").is_none());
    let back: DailyRow = serde_json::from_value(stored).unwrap();
    assert_eq!(back.key_of(None, "gpt-5.5"), GPT);
}

// Prevents: a name another program makes up growing the ledger for ever, or
// getting into it as anything but a name.
#[test]
fn another_harnesss_model_names_are_bounded() {
    let mut row = DailyRow::default();
    let long = "x".repeat(MODEL_NAME_CHARS + 1);
    for bad in [
        None,
        Some(""),
        Some("  "),
        Some("a\nb"),
        Some(long.as_str()),
    ] {
        assert_eq!(foreign_key(&row, "acp-codex", bad), "acp-codex::unknown");
    }
    for n in 0..100 {
        let key = foreign_key(&row, "acp-codex", Some(&format!("made-up-{n}")));
        row.add_turn(&key);
    }
    // Those it took, and `other` for the rest.
    assert_eq!(row.models.len(), OTHER_HARNESS_MODELS + 1);
    assert_eq!(row.models["acp-codex::other"].turns, 80);
    assert_eq!(
        foreign_key(&row, "acp-codex", Some("made-up-3")),
        "acp-codex::made-up-3"
    );
    // Another harness, and iii's own models, aren't held to them.
    assert_eq!(foreign_key(&row, "acp-pi", Some("m")), "acp-pi::m");
}

#[test]
fn usage_totals_and_providers() {
    let answer = run(vec![
        (0, "s_a", row(HAIKU, 2, 1_000, 0.01)),
        (0, "s_b", row(GPT, 1, 3_000, 0.05)),
        (1, "s_a", row(HAIKU, 1, 500, 0.002)),
    ]);
    assert!(answer.complete);
    assert_eq!(answer.totals.turns, 4);
    assert_eq!(answer.totals.input_tokens, 4_500);
    assert_eq!(answer.totals.output_tokens, 450);
    assert_eq!(answer.totals.cache_read_tokens, 2_250);
    assert_eq!(answer.totals.cache_write_tokens, 30);
    assert!(close(answer.totals.cost_usd, 0.062));
    let providers: Vec<(&str, u64)> = answer
        .providers
        .iter()
        .map(|p| (p.provider.as_str(), p.counters.turns))
        .collect();
    assert_eq!(
        providers,
        [("openai", 1), ("anthropic", 3)],
        "highest cost first"
    );
    assert!(close(answer.providers[1].counters.cost_usd, 0.012));
    // The wire shape: counters flattened beside the name.
    let wire = serde_json::to_value(&answer.providers[0]).unwrap();
    assert_eq!(wire["provider"], "openai");
    assert_eq!(wire["input_tokens"], 3_000);
    assert_eq!(wire["models"][0]["model"], GPT);
    assert_eq!(wire["models"][0]["cost_usd"], 0.05);
}

#[test]
fn usage_models_under_provider() {
    let mut a = row(HAIKU, 3, 1_000, 0.01);
    a.add_generation(OPUS, Some(&usage(2_000, 100, Some(0.2))), None);
    a.add_turn(OPUS);
    let answer = run(vec![(0, "s_a", a), (0, "s_b", row(GPT, 1, 10, 0.001))]);
    let anthropic = &answer.providers[0];
    assert_eq!(anthropic.provider, "anthropic");
    let models: Vec<(&str, u64)> = anthropic
        .models
        .iter()
        .map(|m| (m.model.as_str(), m.counters.turns))
        .collect();
    assert_eq!(models, [(OPUS, 1), (HAIKU, 3)]);
    assert_eq!(anthropic.counters.turns, 4);
    assert_eq!(anthropic.counters.input_tokens, 3_000);
    assert!(close(anthropic.counters.cost_usd, 0.21));
    assert_eq!(answer.providers[1].models.len(), 1);
}

/// Prevents: a sub-agent's spend left out of its conversation, or counted
/// as turns of its own.
#[test]
fn conversation_cost_includes_subagents() {
    let mut day0 = row(HAIKU, 1, 1_000, 0.01);
    day0.add_generation(HAIKU, Some(&usage(400, 40, Some(0.004))), Some("s_child"));
    day0.add_generation(HAIKU, Some(&usage(100, 10, Some(0.001))), Some("s_child"));
    assert_eq!(day0.subagents.sessions, ["s_child"], "each sub-agent once");
    assert_eq!(day0.models[HAIKU].turns, 1, "a sub-agent adds no turn");
    let mut day1 = DailyRow::default();
    day1.add_generation(GPT, Some(&usage(50, 5, Some(0.002))), Some("s_other"));
    day1.add_generation(GPT, Some(&usage(70, 7, Some(0.003))), Some("s_child"));
    let answer = run(vec![(0, "s_main", day0), (1, "s_main", day1)]);
    assert_eq!(answer.conversations.len(), 1);
    let conversation = &answer.conversations[0];
    assert_eq!(conversation.session_id, "s_main");
    assert_eq!(conversation.counters.turns, 1);
    assert_eq!(conversation.counters.input_tokens, 1_620);
    assert!(close(conversation.counters.cost_usd, 0.02));
    assert_eq!(conversation.subagents.count, 2);
    assert!(close(conversation.subagents.cost_usd, 0.01));
    assert!(close(answer.totals.cost_usd, 0.02));
    // Stored and read back as the ledger keeps it.
    let stored = serde_json::to_value(row(HAIKU, 1, 10, 0.5)).unwrap();
    assert_eq!(
        stored,
        json!({ "side_chat": false, "models": { HAIKU: { "turns": 1, "input_tokens": 10,
            "output_tokens": 1, "cache_read_tokens": 5, "cache_write_tokens": 10,
            "cost_usd": 0.5 } }, "subagents": { "sessions": [], "cost_usd": 0.0 } })
    );
}

#[test]
fn side_chats_apart() {
    let mut side = row(HAIKU, 2, 300, 0.003);
    side.side_chat = true;
    side.project_id = Some("prj_acme".into());
    let mut kept = row(HAIKU, 1, 100, 0.001);
    kept.side_chat = true;
    let rows = vec![
        (0, "s_main".to_string(), row(HAIKU, 1, 1_000, 0.01)),
        (0, "s_side".to_string(), side),
        (0, "s_kept".to_string(), kept),
    ];
    // s_kept was a side chat and is a conversation now: the session says so.
    let now = sessions(&[
        summary("s_side", "Side chat", json!({ "side_chat_of": "s_main" })),
        summary("s_kept", "Kept", json!({})),
    ]);
    let answer = aggregate(0, DAY_MS, rows, &now, &BTreeMap::new(), true);
    assert_eq!(answer.side_chats.count, 1);
    assert!(close(answer.side_chats.cost_usd, 0.003));
    let ids: Vec<&str> = answer
        .conversations
        .iter()
        .map(|c| c.session_id.as_str())
        .collect();
    assert_eq!(ids, ["s_main", "s_kept"]);
    assert_eq!(answer.totals.turns, 4, "side chats are in the totals");
    assert!(close(answer.providers[0].counters.cost_usd, 0.014));
    assert_eq!(answer.projects.len(), 1);
    assert_eq!(answer.projects[0].conversations, 2);
    assert!(close(answer.projects[0].cost_usd, 0.011));
}

#[test]
fn projects_with_no_project_row() {
    let in_project = |project: Option<&str>, cost: f64| {
        let mut row = row(HAIKU, 1, 10, cost);
        row.project_id = project.map(str::to_string);
        row
    };
    let rows = vec![
        (0, "s_1".to_string(), in_project(Some("prj_acme"), 0.02)),
        (0, "s_2".to_string(), in_project(Some("prj_acme"), 0.01)),
        (0, "s_3".to_string(), in_project(None, 0.5)),
        (0, "s_4".to_string(), in_project(Some("prj_gone"), 0.04)),
        (0, "s_5".to_string(), in_project(Some("prj_acme"), 0.001)),
    ];
    // s_5 moved out of every project since; s_2's session says "none" is
    // not where it is: it still says prj_acme.
    let now = sessions(&[
        summary("s_5", "Moved", json!({ "project_id": "none" })),
        summary("s_2", "Two", json!({ "project_id": "prj_acme" })),
    ]);
    let names = BTreeMap::from([("prj_acme".to_string(), "acme-api".to_string())]);
    let answer = aggregate(0, DAY_MS, rows, &now, &names, true);
    let projects: Vec<(Option<&str>, &str, u64)> = answer
        .projects
        .iter()
        .map(|p| (p.project_id.as_deref(), p.name.as_str(), p.conversations))
        .collect();
    assert_eq!(
        projects,
        [
            (Some("prj_gone"), "prj_gone", 1),
            (Some("prj_acme"), "acme-api", 2),
            (None, "No project", 2),
        ]
    );
    assert!(close(answer.projects[1].cost_usd, 0.03));
    assert!(close(answer.projects[2].cost_usd, 0.501));
    let wire = serde_json::to_value(&answer.projects[2]).unwrap();
    assert_eq!(wire["project_id"], serde_json::Value::Null);
    let s5 = answer
        .conversations
        .iter()
        .find(|c| c.session_id == "s_5")
        .unwrap();
    assert_eq!(s5.project_id, None);
    assert_eq!(s5.title.as_deref(), Some("Moved"));
    let s1 = serde_json::to_value(
        answer
            .conversations
            .iter()
            .find(|c| c.session_id == "s_1")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        s1["title"],
        serde_json::Value::Null,
        "a session gone: no title"
    );
    assert_eq!(s1["project_id"], "prj_acme");
}

#[test]
fn usage_window_days() {
    // 2026-12-08T00:00:00Z.
    let day = parse_day("2026-12-08").unwrap();
    assert_eq!(day * DAY_MS, 1_796_688_000_000);
    assert_eq!(day_label(day), "2026-12-08");
    assert_eq!(day_label(0), "1970-01-01");
    assert_eq!(day_label(parse_day("2028-02-29").unwrap()), "2028-02-29");
    for bad in ["2026-02-30", "2026-13-01", "26-12-08", "2026-12-8", "today"] {
        assert_eq!(parse_day(bad), None, "{bad}");
    }
    assert_eq!(row_key(day, "s_x"), "2026-12-08/s_x");
    assert_eq!(parse_key("2026-12-08/s_x"), Some((day, "s_x")));
    assert_eq!(parse_key("2026-12-08/"), None);
    assert_eq!(parse_key("s_x"), None);
    let start = day * DAY_MS;
    // Whole days overlapping the window.
    assert_eq!(window_days(start, start + DAY_MS), (day, day));
    assert_eq!(window_days(start + 5, start + DAY_MS + 1), (day, day + 1));
    assert_eq!(window_days(start - 1, start + 1), (day - 1, day));
    assert_eq!(window_days(start + 7, start + 7), (day, day));
    assert_eq!(
        window_days(start + DAY_MS - DEFAULT_WINDOW_MS, start + DAY_MS),
        (day - 29, day)
    );
}

#[test]
fn usage_incomplete_before_first_day() {
    let day = parse_day("2026-12-08").unwrap();
    assert!(ledger_started(Some(day), day * DAY_MS));
    assert!(ledger_started(Some(day), day * DAY_MS + 5));
    assert!(!ledger_started(Some(day), day * DAY_MS - 1));
    assert!(!ledger_started(None, day * DAY_MS), "no ledger yet");
    // A cost the provider left unreported counts 0 and clears it too.
    let mut unreported = DailyRow::default();
    unreported.add_generation(HAIKU, Some(&usage(100, 10, None)), None);
    unreported.add_generation(HAIKU, Some(&usage(100, 10, Some(0.01))), None);
    assert_eq!(unreported.models[HAIKU].cost_unreported, 1);
    let answer = run(vec![(0, "s_a", unreported)]);
    assert!(!answer.complete);
    assert_eq!(answer.totals.input_tokens, 200);
    assert!(close(answer.totals.cost_usd, 0.01));
    // So do tokens nobody reported, whatever is known of the cost.
    for (input, output, known) in [
        (None, None, false),
        (Some(5), None, false),
        (Some(0), Some(0), true),
    ] {
        let mut row = DailyRow::default();
        let usage = Usage {
            input,
            output,
            cost_usd: Some(0.5),
            ..Usage::default()
        };
        row.add_generation("acp-opencode::m", Some(&usage), None);
        let unreported = row.models["acp-opencode::m"].tokens_unreported;
        assert_eq!(unreported, u64::from(!known));
        assert_eq!(run(vec![(0, "s_a", row)]).complete, known);
    }
    // Read with `complete: false` from the caller (window, reads): false.
    let answer = aggregate(
        0,
        DAY_MS,
        vec![(0, "s_a".into(), row(HAIKU, 1, 1, 0.1))],
        &BTreeMap::new(),
        &BTreeMap::new(),
        false,
    );
    assert!(!answer.complete);
}

#[test]
fn conversations_capped_at_50() {
    let rows: Vec<(i64, String, DailyRow)> = (0..53)
        .map(|i| {
            let mut row = row(HAIKU, 1, 10, f64::from(i) / 1_000.0);
            row.project_id = Some("prj_acme".into());
            (0, format!("s_{i:02}"), row)
        })
        .collect();
    let answer = aggregate(0, DAY_MS, rows, &BTreeMap::new(), &BTreeMap::new(), true);
    assert_eq!(answer.conversations.len(), CONVERSATIONS_SHOWN);
    assert_eq!(answer.conversations_truncated, 3);
    assert_eq!(answer.conversations[0].session_id, "s_52");
    assert_eq!(answer.conversations[49].session_id, "s_03");
    // The rest still count everywhere else.
    assert_eq!(answer.totals.turns, 53);
    assert_eq!(answer.projects[0].conversations, 53);
}

/// Prevents: the engine's `_caller_worker_id` on an internal call refusing
/// the request (found on the test engine).
#[test]
fn usage_request_takes_the_engine_caller_field() {
    let req: UsageRequestV1 =
        serde_json::from_value(json!({ "_caller_worker_id": "w_1", "from_ms": 5 })).unwrap();
    assert_eq!((req.from_ms, req.to_ms), (Some(5), None));
}

/// Prevents: a conversation with hundreds of sub-agents growing its row
/// without end. The first 50 are listed (each once); past them a sub-agent
/// counts once per turn it runs.
#[test]
fn subagent_ids_are_bounded() {
    let mut day = DailyRow::default();
    for i in 0..SUBAGENTS_LISTED {
        let child = format!("s_child_{i}");
        day.add_generation_of_turn(HAIKU, Some(&usage(10, 1, Some(0.001))), Some(&child), true);
        day.add_generation_of_turn(HAIKU, Some(&usage(10, 1, Some(0.001))), Some(&child), false);
    }
    assert_eq!(day.subagents.sessions.len(), SUBAGENTS_LISTED);
    assert_eq!(day.subagents.count(), 50);
    // Past the list: one per turn, not per generation; a listed one adds none.
    day.add_generation_of_turn(
        HAIKU,
        Some(&usage(10, 1, Some(0.001))),
        Some("s_late"),
        true,
    );
    day.add_generation_of_turn(
        HAIKU,
        Some(&usage(10, 1, Some(0.001))),
        Some("s_late"),
        false,
    );
    day.add_generation_of_turn(
        HAIKU,
        Some(&usage(10, 1, Some(0.001))),
        Some("s_child_0"),
        true,
    );
    assert_eq!(day.subagents.sessions.len(), SUBAGENTS_LISTED);
    assert_eq!(day.subagents.count(), 51);
    assert!(close(day.subagents.cost_usd, 0.103));
    let stored = serde_json::to_value(&day).unwrap();
    assert_eq!(stored["subagents"]["count"], 51);
    // Over two days: listed ids once, the unlisted added.
    let mut next = DailyRow::default();
    next.add_generation_of_turn(
        HAIKU,
        Some(&usage(10, 1, Some(0.001))),
        Some("s_child_0"),
        true,
    );
    let answer = run(vec![(0, "s_main", day), (1, "s_main", next)]);
    assert_eq!(answer.conversations[0].subagents.count, 51);
    // A row from a pre-release build (every id, no count) reads as before.
    let old: DailyRow = serde_json::from_value(json!({
        "models": {}, "subagents": { "sessions": ["a", "b", "c"], "cost_usd": 0.0 } }))
    .unwrap();
    assert_eq!(old.subagents.count(), 3);
}

/// Rows older than 400 days are dropped; others and foreign keys stay.
#[test]
fn rows_older_than_400_days_are_dropped() {
    let today = 20_000;
    let keys = vec![
        row_key(today, "s_a"),
        row_key(today - KEPT_DAYS, "s_b"),
        row_key(today - KEPT_DAYS - 1, "s_c"),
        row_key(today - 2_000, "s_d"),
        "not-a-row".to_string(),
    ];
    let past: Vec<&String> = keys_past(&keys, today);
    assert_eq!(past, [&keys[2], &keys[3]]);
}

/// A window is at most 366 days: longer is refused before anything is read.
#[tokio::test]
async fn usage_window_capped() {
    let request = |from_ms: i64, to_ms: i64| UsageRequestV1 {
        from_ms: Some(from_ms),
        to_ms: Some(to_ms),
        ..Default::default()
    };
    assert_eq!(
        window(&request(0, MAX_WINDOW_DAYS * DAY_MS), 0).unwrap(),
        (0, MAX_WINDOW_DAYS * DAY_MS)
    );
    let now = 400 * DAY_MS;
    assert_eq!(
        window(&UsageRequestV1::default(), now).unwrap(),
        (now - 30 * DAY_MS, now)
    );
    for refused in [
        request(0, MAX_WINDOW_DAYS * DAY_MS + 1),
        request(i64::MIN, DAY_MS),
        request(DAY_MS, 0),
        UsageRequestV1 {
            from_ms: Some(0),
            to_ms: None,
            ..Default::default()
        },
    ] {
        assert!(
            matches!(window(&refused, now), Err(HarnessError::InvalidRequest(_))),
            "{refused:?}"
        );
    }
    // The handler refuses before reading anything.
    let deps = crate::functions::observe::tests::disconnected_deps();
    let error = super::usage(&deps, request(0, (MAX_WINDOW_DAYS + 1) * DAY_MS))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, HarnessError::InvalidRequest(m) if m.contains("366 days")),
        "{error:?}"
    );
}

/// Prevents: one entry per sub-agent that ever generated kept for the
/// process's life. Past the cap the least recently used quarter goes.
#[test]
fn the_root_cache_is_bounded_and_keeps_the_recent() {
    let mut cache = RootCache::default();
    for i in 0..ROOTS_CACHED {
        cache.insert(format!("s_child_{i}"), "s_root".into());
    }
    assert_eq!(cache.len(), ROOTS_CACHED);
    // The first one is used again: it is no longer among the oldest.
    assert_eq!(cache.get("s_child_0").as_deref(), Some("s_root"));
    cache.insert("s_new".into(), "s_other".into());
    assert!(cache.len() <= ROOTS_CACHED);
    assert!(cache.len() > ROOTS_CACHED / 2);
    assert_eq!(cache.get("s_child_0").as_deref(), Some("s_root"));
    assert_eq!(cache.get("s_new").as_deref(), Some("s_other"));
    assert_eq!(cache.get("s_child_1"), None, "the least recently used went");
}

/// Prevents: a day nobody could read, or whose cost nobody named, looking like
/// one with little or no use.
#[test]
fn days_have_every_model_and_say_what_is_missing() {
    let used = |cost: Option<f64>| Usage {
        input: Some(5),
        output: Some(1),
        cost_usd: cost,
        ..Usage::default()
    };
    let row = |models: &[(&str, Option<f64>)]| {
        let mut row = DailyRow::default();
        for (model, cost) in models {
            row.add_generation(model, Some(&used(*cost)), None);
        }
        row
    };
    let mut side = row(&[("a::x", Some(1.0))]);
    side.side_chat = true;
    let rows = vec![
        (
            20_000,
            "s_a".to_string(),
            row(&[("a::x", Some(1.0)), ("b::y", Some(4.0))]),
        ),
        (20_000, "s_b".to_string(), side),
        (20_002, "s_a".to_string(), row(&[("a::x", None)])),
    ];
    let days = by_day::days(20_000, 20_003, &rows, &BTreeSet::from([20_003]));
    let said: Vec<_> = days
        .iter()
        .map(|day| {
            let models = day.models.iter();
            let models = models.map(|m| (m.model.as_str(), m.counters.cost_usd));
            (day.day.as_str(), day.complete, models.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(
        said,
        [
            ("2024-10-04", true, vec![("b::y", 4.0), ("a::x", 2.0)]),
            ("2024-10-05", true, vec![]),
            ("2024-10-06", false, vec![("a::x", 0.0)]),
            ("2024-10-07", false, vec![]),
        ]
    );
    assert_eq!(days[0].models[1].counters.input_tokens, 10);
}
