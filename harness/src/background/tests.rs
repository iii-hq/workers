use super::*;
use crate::side_chat::tests::Fake;

const ROOT: &str = "s_root";
const CHILD: &str = "s_child";

fn job(id: &str, session: &str, state: &str, rev: u64) -> Value {
    json!({ "id": id, "session_id": session, "tool_call_id": format!("call-{id}"),
        "command": "npm run dev", "description": "Dev server", "state": state,
        "started_at_ms": 1_000, "bytes": 8, "last_line": "two", "rev": rev })
}

fn parsed(value: Value) -> Job {
    serde_json::from_value(value).unwrap()
}

fn conversation() -> Conversation {
    Conversation {
        session_id: ROOT.into(),
        ..Conversation::default()
    }
}

fn sessions(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// One shell's answer, in the namespace `ns`.
fn answer(ns: &str, jobs: &[Value]) -> Vec<(String, Option<Vec<Job>>)> {
    let jobs = jobs.iter().cloned().map(parsed).collect();
    vec![(ns.into(), Some(jobs))]
}

fn silence(ns: &str) -> Vec<(String, Option<Vec<Job>>)> {
    vec![(ns.into(), None)]
}

fn states(c: &Conversation) -> Vec<(String, State, u64)> {
    let items = c.items(None).into_iter();
    items.map(|i| (i.id, i.state, i.rev)).collect()
}

// ---------------------------------------------------------------------------
// What is known of a conversation's jobs

#[test]
fn jobs_are_numbered_as_they_started_and_listed_oldest_first() {
    let mut c = conversation();
    let mut late = job("late", CHILD, "running", 1);
    late["started_at_ms"] = json!(2_000);
    let changes = c.compare(
        &sessions(&[ROOT, CHILD]),
        answer("default", &[late, job("early", ROOT, "exited", 3)]),
        Instant::now(),
        5_000,
    );
    assert_eq!(
        changes,
        [
            ("early".into(), Change::Added),
            ("late".into(), Change::Added)
        ]
    );
    let items = c.items(None);
    assert_eq!(
        items.iter().map(|i| (i.n, &*i.id)).collect::<Vec<_>>(),
        [(1, "early"), (2, "late")]
    );
    // The sub-agent's says whose it is, and its own session gets only that.
    assert_eq!(items[0].subagent_session_id, None);
    assert_eq!(items[1].subagent_session_id.as_deref(), Some(CHILD));
    assert_eq!(items[1].transcript_session_id, CHILD);
    let own = c.items(Some(CHILD));
    assert_eq!((own.len(), &*own[0].id, own[0].n), (1, "late", 2));
}

#[test]
fn a_notice_out_of_order_changes_nothing() {
    let mut c = conversation();
    let at = Instant::now();
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 5)), at),
        Some(Change::Added)
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 7)), at),
        Some(Change::Output)
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 6)), at),
        None
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "exited", 8)), at),
        Some(Change::State)
    );
    assert_eq!(states(&c), [("a".into(), State::Exited, 8)]);
}

#[test]
fn a_running_job_its_shell_no_longer_has_is_lost_and_stays_listed_a_while() {
    let mut c = conversation();
    let asked = Instant::now();
    let live = [job("live", ROOT, "stopping", 4)];
    c.compare(&sessions(&[ROOT]), answer("default", &live), asked, 5_000);
    let changes = c.compare(
        &sessions(&[ROOT]),
        answer("default", &[]),
        asked + Duration::from_secs(1),
        6_000,
    );
    assert_eq!(changes, [("live".into(), Change::State)]);
    // Its `rev` grew, or the apps would not take it.
    assert_eq!(states(&c), [("live".into(), State::Lost, 5)]);
    let item = &c.items(None)[0];
    assert_eq!(item.ended_at_ms, Some(6_000));
    assert_eq!((item.exit_code, item.stopped_by), (None, None));
    assert!(!c.has_live());

    // Lost once, and gone after as long as a shell keeps one that ended.
    let later = |ms| {
        let mut c = c.clone();
        let changes = c.compare(
            &sessions(&[ROOT]),
            answer("default", &[]),
            asked + Duration::from_secs(2),
            ms,
        );
        (changes.len(), c.jobs.len())
    };
    assert_eq!(later(7_000), (0, 1));
    assert_eq!(later(6_000 + KEPT_MS), (0, 0));
}

/// A shell that stops ends its jobs, says so, and comes back without them.
#[test]
fn what_ended_stays_listed_when_its_shell_no_longer_has_it() {
    let mut c = conversation();
    let asked = Instant::now();
    let mut over = job("over", ROOT, "stopped", 9);
    over["ended_at_ms"] = json!(5_000);
    c.compare(&sessions(&[ROOT]), answer("default", &[over]), asked, 5_000);
    let mut ask = |ms| {
        let at = asked + Duration::from_secs(1);
        let changes = c.compare(&sessions(&[ROOT]), answer("default", &[]), at, ms);
        assert!(changes.is_empty());
        (states(&c), c.jobs.values().any(Known::has_output))
    };
    assert_eq!(
        ask(6_000),
        (vec![("over".into(), State::Stopped, 9)], false)
    );
    // As long as a shell keeps one, whose record is over then too.
    assert_eq!(ask(5_000 + KEPT_MS - 1).0.len(), 1);
    assert_eq!(ask(5_000 + KEPT_MS).0.len(), 0);
}

#[test]
fn what_a_list_brings_first_is_told_once_by_the_shell_s_notice() {
    let mut c = conversation();
    let at = Instant::now();
    let ids = sessions(&[ROOT]);
    let list = |c: &mut Conversation, rev| {
        c.compare(
            &ids,
            answer("default", &[job("a", ROOT, "running", rev)]),
            at,
            5_000,
        )
    };
    assert_eq!(list(&mut c, 1), [("a".into(), Change::Added)]);
    // Asked again and again, a list tells nothing of what it wrote.
    for rev in 2..6 {
        assert!(list(&mut c, rev).is_empty());
    }
    let mut notice = |rev| c.apply("default", parsed(job("a", ROOT, "running", rev)), at);
    assert_eq!(notice(4), Some(Change::Output));
    assert_eq!(notice(5), None);
    assert_eq!(states(&c), [("a".into(), State::Running, 5)]);
}

#[test]
fn an_answer_older_than_the_news_loses_nothing() {
    let mut c = conversation();
    let asked = Instant::now();
    // Added while the shell was answering.
    c.apply(
        "default",
        parsed(job("new", ROOT, "running", 1)),
        asked + Duration::from_millis(1),
    );
    let changes = c.compare(&sessions(&[ROOT]), answer("default", &[]), asked, 5_000);
    assert!(changes.is_empty());
    assert_eq!(states(&c), [("new".into(), State::Running, 1)]);
}

#[test]
fn an_answer_says_nothing_of_the_sessions_it_was_not_asked_for() {
    let mut c = conversation();
    let asked = Instant::now();
    c.compare(
        &sessions(&[CHILD]),
        answer("default", &[job("a", CHILD, "running", 1)]),
        asked,
        5_000,
    );
    let changes = c.compare(
        &sessions(&[ROOT]),
        answer("default", &[]),
        asked + Duration::from_secs(1),
        6_000,
    );
    assert!(changes.is_empty() && c.has_live());
}

#[test]
fn a_shell_that_does_not_answer_has_a_moment_to_come_back() {
    let mut c = conversation();
    let asked = Instant::now();
    let ids = sessions(&[ROOT]);
    let running = [job("a", ROOT, "running", 10)];
    c.compare(&ids, answer("default", &running), asked, 5_000);
    let at = |secs| asked + Duration::from_secs(secs);
    assert!(c.compare(&ids, silence("default"), at(1), 6_000).is_empty());
    assert!(
        c.compare(&ids, silence("default"), at(20), 6_000)
            .is_empty()
    );
    // Another shell's silence is not its shell's.
    assert!(c.compare(&ids, silence("other"), at(90), 6_000).is_empty());
    // It answers: the wait starts over.
    c.compare(&ids, answer("default", &running), at(25), 6_000);
    assert!(
        c.compare(&ids, silence("default"), at(40), 6_000)
            .is_empty()
    );
    assert!(
        c.compare(&ids, silence("default"), at(69), 6_000)
            .is_empty()
    );
    let changes = c.compare(&ids, silence("default"), at(70), 7_000);
    assert_eq!(changes, [("a".into(), Change::State)]);
    assert_eq!(states(&c), [("a".into(), State::Lost, 11)]);

    // It was only away: the job is back, above what the apps have seen.
    let changes = c.compare(&ids, answer("default", &running), at(80), 8_000);
    assert_eq!(changes, [("a".into(), Change::State)]);
    assert_eq!(states(&c), [("a".into(), State::Running, 12)]);
    let next = parsed(job("a", ROOT, "running", 11));
    assert_eq!(c.apply("default", next, at(81)), Some(Change::Output));
    assert_eq!(states(&c), [("a".into(), State::Running, 13)]);
}

#[test]
fn what_is_kept_reads_back_and_is_compared_at_once() {
    let mut c = conversation();
    let asked = Instant::now();
    let ids = sessions(&[ROOT]);
    c.compare(
        &ids,
        answer("shop", &[job("a", ROOT, "running", 10)]),
        asked,
        5_000,
    );
    let kept = serde_json::to_value(&c).unwrap();
    let mut back: Conversation = serde_json::from_value(kept).unwrap();
    assert_eq!(states(&back), states(&c));
    // Both workers restarted: the shell answers, and has nothing.
    let changes = back.compare(&ids, answer("shop", &[]), asked, 9_000);
    assert_eq!(changes, [("a".into(), Change::State)]);
    // Numbers go on.
    back.apply("shop", parsed(job("b", ROOT, "running", 1)), asked);
    assert_eq!(back.items(None).last().unwrap().n, 2);
}

// ---------------------------------------------------------------------------
// The wire the other harnesses answer with

/// provider-claude-code's published schema of `claude-code::background::*`:
/// the wire the apps read.
fn assert_h26(function: &str, value: &Value) {
    let path = format!(
        "{}/../provider-claude-code/tests/golden/schemas/claude-code.background.{function}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let schema = &golden["response_schema"];
    let compiled = jsonschema::JSONSchema::compile(schema).unwrap();
    if let Err(errors) = compiled.validate(value) {
        let errors: Vec<String> = errors.map(|e| e.to_string()).collect();
        panic!("{function}: {errors:?}\n{value:#}");
    }
    // Nor anything the apps would not know.
    let known = serde_json::to_string(schema).unwrap();
    let mut objects = vec![value];
    while let Some(value) = objects.pop() {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    assert!(known.contains(&format!("\"{key}\"")), "{function}: {key}");
                    objects.push(value);
                }
            }
            Value::Array(items) => objects.extend(items),
            _ => {}
        }
    }
}

fn wire(value: impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn every_state_has_the_wire_of_h26() {
    let mut c = conversation();
    let mut exited = job("exited", ROOT, "exited", 3);
    exited["exit_code"] = json!(1);
    exited["ended_at_ms"] = json!(2_000);
    let mut stopped = job("stopped", ROOT, "stopped", 3);
    stopped["stopped_by"] = json!("user");
    stopped["stop_requested_at_ms"] = json!(1_500);
    let bare = json!({ "id": "bare", "session_id": ROOT, "state": "stopped",
        "started_at_ms": 1_000, "rev": 1 });
    let all = [
        job("running", CHILD, "running", 2),
        job("stopping", ROOT, "stopping", 2),
        exited,
        job("unknown", ROOT, "exited", 3),
        stopped,
        bare,
        job("lost", ROOT, "running", 1),
    ];
    let asked = Instant::now();
    let ids = sessions(&[ROOT, CHILD]);
    c.compare(&ids, answer("default", &all), asked, 5_000);
    c.compare(
        &ids,
        answer("default", &all[..6]),
        asked + Duration::from_secs(1),
        6_000,
    );
    let list = wire(ListAnswer {
        items: c.items(None),
        now_ms: 6_000,
    });
    assert_h26("list", &list);
    let item = |id: &str| {
        let items = list["items"].as_array().unwrap();
        items.iter().find(|i| i["id"] == id).unwrap().clone()
    };
    assert_eq!(item("exited")["exit_code"], 1);
    // Present and null, as the others': nobody knows.
    assert_eq!(item("unknown").get("exit_code"), Some(&Value::Null));
    assert_eq!(item("bare").get("stopped_by"), Some(&Value::Null));
    assert!(item("running").get("exit_code").is_none());
    assert_eq!(item("lost")["state"], "lost");
    // The apps drop an item without a call.
    assert_eq!(item("bare")["tool_call_id"], "bare");
    for id in ["running", "exited", "lost"] {
        let change = Change::State;
        assert_h26("on-changed", &wire(notice(&c, id, change, 6_000).unwrap()));
    }
}

// ---------------------------------------------------------------------------
// The functions, over a fake engine

async fn fake(jobs: Option<Vec<Value>>) -> Fake {
    let fake = Fake::new().await;
    {
        let mut data = fake.data.lock().unwrap();
        for (id, parent) in [(ROOT, None), (CHILD, Some(ROOT)), ("s_other", None)] {
            let metadata = match parent {
                Some(parent) => json!({ "parent_session_id": parent }),
                None => json!({}),
            };
            data.sessions.insert(
                id.into(),
                json!({ "session_id": id, "title": id, "metadata": metadata,
                    "status": "idle", "created_at": 1, "updated_at": 1, "message_count": 1 }),
            );
        }
        data.shell = jobs;
    }
    fake
}

async fn listed(fake: &Fake, session: &str) -> Value {
    let request = ListRequest {
        session_id: session.into(),
        all: true,
    };
    wire(list(&fake.deps, request).await.unwrap())
}

fn ids(list: &Value) -> Vec<&str> {
    let items = list["items"].as_array().unwrap().iter();
    items.map(|i| i["id"].as_str().unwrap()).collect()
}

async fn notices(fake: &Fake, count: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let calls = fake.calls_to(ON_CHANGED_ID);
        if calls.len() >= count || Instant::now() > deadline {
            assert_eq!(calls.len(), count, "{calls:#?}");
            return calls;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_lists_its_own_jobs_and_its_sub_agents() {
    let fake = fake(Some(vec![
        job("a", ROOT, "running", 1),
        job("b", CHILD, "running", 1),
        job("c", "s_other", "running", 1),
    ]))
    .await;
    let conversation = listed(&fake, ROOT).await;
    assert_h26("list", &conversation);
    assert_eq!(ids(&conversation), ["a", "b"]);
    assert_eq!(conversation["items"][1]["subagent_session_id"], CHILD);
    assert_eq!(ids(&listed(&fake, CHILD).await), ["b"]);
    assert_eq!(ids(&listed(&fake, "s_other").await), ["c"]);
    assert_eq!(ids(&listed(&fake, "s_nobody").await), Vec::<&str>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_too_old_or_absent_has_none() {
    let fake = fake(None).await;
    let answer = listed(&fake, ROOT).await;
    assert_h26("list", &answer);
    assert!(ids(&answer).is_empty());
    let request = StopRequest {
        session_id: ROOT.into(),
        id: "a".into(),
    };
    let error = stop(&fake.deps, request).await.unwrap_err();
    assert!(error.to_string().contains("no background task a"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn by_default_what_ended_leaves_after_a_minute() {
    let now = now_ms();
    let mut recent = job("recent", ROOT, "exited", 1);
    recent["ended_at_ms"] = json!(now - 30_000);
    let mut old = job("old", ROOT, "exited", 1);
    old["ended_at_ms"] = json!(now - 90_000);
    let fake = fake(Some(vec![old, recent, job("live", ROOT, "running", 1)])).await;
    let request = ListRequest {
        session_id: ROOT.into(),
        all: false,
    };
    let answer = wire(list(&fake.deps, request).await.unwrap());
    assert_eq!(ids(&answer), ["recent", "live"]);
    assert_eq!(ids(&listed(&fake, ROOT).await), ["old", "recent", "live"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_is_read_and_stopped_only_by_its_conversation() {
    let fake = fake(Some(vec![
        job("a", ROOT, "running", 4),
        job("b", CHILD, "running", 4),
        job("over", ROOT, "exited", 4),
    ]))
    .await;
    let read_of = async |session: &str, id: &str| {
        let request = ReadRequest {
            session_id: session.into(),
            id: id.into(),
            after: Some(4),
            limit: None,
        };
        read(&fake.deps, request).await.map(wire)
    };
    let stop_of = async |session: &str, id: &str| {
        let request = StopRequest {
            session_id: session.into(),
            id: id.into(),
        };
        stop(&fake.deps, request).await.map(wire)
    };
    for (session, id) in [(ROOT, "a"), (ROOT, "b"), (CHILD, "b"), (ROOT, "over")] {
        let output = read_of(session, id).await.unwrap();
        assert_h26("read", &output);
        assert_eq!((&output["from"], &output["next"]), (&json!(4), &json!(8)));
    }
    let answer = stop_of(ROOT, "b").await.unwrap();
    assert_h26("stop", &answer);
    assert_eq!(
        answer,
        json!({ "id": "b", "state": "stopping", "via": "signal" })
    );
    // A sub-agent's session reaches only its own, and another conversation none.
    for (session, id) in [(CHILD, "a"), ("s_other", "a"), (ROOT, "nope")] {
        let expected = format!("This conversation has no background task {id}.");
        for error in [read_of(session, id).await, stop_of(session, id).await] {
            assert!(error.unwrap_err().to_string().contains(&expected));
        }
    }
    let asked = fake.calls_to(SHELL_STOP);
    assert_eq!(asked, [json!({ "session_ids": [CHILD], "id": "b" })]);
    let error = stop_of(ROOT, "over").await.unwrap_err().to_string();
    assert!(error.contains("already ended (exited)"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_that_restarted_leaves_a_lost_job_with_nothing_to_read() {
    let fake = fake(Some(vec![job("a", ROOT, "running", 4)])).await;
    listed(&fake, ROOT).await;
    fake.data.lock().unwrap().shell = Some(Vec::new());
    let request = ReadRequest {
        session_id: ROOT.into(),
        id: "a".into(),
        after: Some(0),
        limit: None,
    };
    let output = wire(read(&fake.deps, request).await.unwrap());
    assert_h26("read", &output);
    assert_eq!(output["state"], "lost");
    assert_eq!(
        (&output["text"], &output["more"]),
        (&json!(""), &json!(false))
    );
    assert_eq!(
        (&output["next"], &output["truncated"]),
        (&json!(8), &json!(true))
    );
    let request = StopRequest {
        session_id: ROOT.into(),
        id: "a".into(),
    };
    let error = stop(&fake.deps, request).await.unwrap_err().to_string();
    assert!(error.contains("already ended (lost)"), "{error}");
    let sent = notices(&fake, 2).await;
    assert_eq!(
        (&sent[0]["change"], &sent[1]["change"]),
        (&json!("added"), &json!("state"))
    );
    assert_eq!(sent[1]["state"], "lost");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_that_restarted_leaves_how_a_job_ended_without_its_output() {
    let mut over = job("a", ROOT, "exited", 4);
    over["exit_code"] = json!(2);
    over["ended_at_ms"] = json!(now_ms());
    let fake = fake(Some(vec![over])).await;
    listed(&fake, ROOT).await;
    fake.data.lock().unwrap().shell = Some(Vec::new());
    let request = ListRequest {
        session_id: ROOT.into(),
        all: false,
    };
    let answer = wire(list(&fake.deps, request).await.unwrap());
    assert_eq!(answer["items"][0]["state"], "exited");
    let request = ReadRequest {
        session_id: ROOT.into(),
        id: "a".into(),
        after: None,
        limit: None,
    };
    let output = wire(read(&fake.deps, request).await.unwrap());
    assert_h26("read", &output);
    assert_eq!(
        (&output["state"], &output["exit_code"]),
        (&json!("exited"), &json!(2))
    );
    assert_eq!(
        (&output["text"], &output["truncated"]),
        (&json!(""), &json!(true))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_s_notice_reaches_the_conversation_and_is_kept() {
    let fake = fake(None).await;
    let mut event = job("b", CHILD, "running", 1);
    event["change"] = json!("added");
    event["now_ms"] = json!(1);
    on_job_changed(&fake.deps, None, event.clone()).await;
    let kept = fake.state(SCOPE, ROOT);
    assert_eq!(kept["jobs"]["b"]["job"]["session_id"], CHILD);
    assert_eq!(kept["jobs"]["b"]["namespace"], json!(own_shell()));

    // The same news again, and what it wrote: only the second is news.
    on_job_changed(&fake.deps, None, event.clone()).await;
    event["rev"] = json!(2);
    event["bytes"] = json!(12);
    on_job_changed(&fake.deps, None, event.clone()).await;
    event["rev"] = json!(3);
    event["state"] = json!("exited");
    event["exit_code"] = json!(0);
    on_job_changed(&fake.deps, None, event).await;
    let sent = notices(&fake, 3).await;
    for notice in &sent {
        assert_h26("on-changed", notice);
        assert_eq!(notice["session_id"], ROOT);
        assert_eq!(notice["transcript_session_id"], CHILD);
    }
    let changes: Vec<&Value> = sent.iter().map(|n| &n["change"]).collect();
    assert_eq!(changes, ["added", "output", "state"]);
    assert_eq!(sent[2]["exit_code"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_harness_loses_what_a_shell_lost_meanwhile() {
    let before = fake(Some(vec![job("a", ROOT, "running", 4)])).await;
    listed(&before, ROOT).await;
    let kept = before.state(SCOPE, ROOT);
    assert!(kept["jobs"]["a"].is_object(), "{kept}");

    let after = fake(Some(Vec::new())).await;
    crate::state::state_set(&after.deps.iii, SCOPE, ROOT, kept, 2_000)
        .await
        .unwrap();
    let answer = listed(&after, ROOT).await;
    assert_eq!(answer["items"][0]["state"], "lost");
    assert_eq!(answer["items"][0]["n"], 1);

    // A deleted conversation keeps nothing.
    forget(&after.deps, ROOT).await;
    assert_eq!(after.state(SCOPE, ROOT), Value::Null);
    assert!(ids(&listed(&after, ROOT).await).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_sub_agent_takes_only_its_jobs() {
    let fake = fake(Some(vec![
        job("a", ROOT, "running", 1),
        job("b", CHILD, "running", 1),
    ]))
    .await;
    listed(&fake, ROOT).await;
    forget(&fake.deps, CHILD).await;
    let kept = fake.state(SCOPE, ROOT);
    assert!(kept["jobs"]["a"].is_object() && kept["jobs"]["b"].is_null());
}

/// A list and the shell's notices bring the same news at once: whoever comes
/// first tells it, once, and in the order it happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_beside_the_shell_s_notices_tells_everything_in_order() {
    let fake = fake(Some(vec![job("a", ROOT, "running", 3)])).await;
    let notices_of = async {
        for rev in 1..=20 {
            let mut event = job("a", ROOT, "running", rev);
            event["change"] = json!(if rev == 1 { "added" } else { "output" });
            on_job_changed(&fake.deps, None, event).await;
        }
    };
    let lists = async {
        for _ in 0..10 {
            listed(&fake, ROOT).await;
        }
    };
    tokio::join!(notices_of, lists);
    let sent = fake.calls_to(ON_CHANGED_ID);
    assert_eq!(sent[0]["change"], "added");
    let revs: Vec<u64> = sent.iter().map(|n| n["rev"].as_u64().unwrap()).collect();
    assert!(revs.windows(2).all(|pair| pair[0] < pair[1]), "{revs:?}");
    assert_eq!(revs.last(), Some(&20));
}
