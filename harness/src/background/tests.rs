use super::*;
use crate::side_chat::tests::Fake;

const ROOT: &str = "s_root";
const CHILD: &str = "s_child";
/// The clock of the tests without an engine.
const NOW: u64 = 5_000;

fn job(id: &str, session: &str, state: &str, rev: u64) -> Value {
    json!({ "id": id, "session_id": session, "tool_call_id": format!("call-{id}"),
        "command": "npm run dev", "description": "Dev server", "state": state,
        "started_at_ms": now_ms() - 4_000, "bytes": 8, "last_line": "two", "rev": rev })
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

/// The change of the item `id`.
fn one(id: &str, change: Change) -> Option<(String, Change)> {
    Some((id.into(), change))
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
    late["started_at_ms"] = json!(now_ms());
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

/// One value this harness doesn't know must not cost a whole answer: its jobs
/// would read `lost`.
#[test]
fn a_newer_shell_may_name_another_stopper() {
    let mut newer = job("a", ROOT, "stopped", 2);
    newer["stopped_by"] = json!("restart");
    let mut known = job("b", ROOT, "stopped", 2);
    known["stopped_by"] = json!("user");
    let answer = json!({ "jobs": [newer, known, job("c", ROOT, "running", 1)] });
    let jobs = serde_json::from_value::<Jobs>(answer).unwrap().jobs;
    let by: Vec<_> = jobs.iter().map(|job| (job.state, job.stopped_by)).collect();
    assert_eq!(
        by,
        [
            (State::Stopped, None),
            (State::Stopped, Some(StoppedBy::User)),
            (State::Running, None),
        ]
    );
    let output = json!({ "state": "stopped", "stopped_by": "restart", "from": 0, "next": 2,
        "text": "ok", "more": false, "truncated": false });
    let output = serde_json::from_value::<Output>(output).unwrap();
    assert_eq!((output.stopped_by, output.text.as_str()), (None, "ok"));
}

#[test]
fn a_notice_out_of_order_changes_nothing() {
    let mut c = conversation();
    let at = Instant::now();
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 5)), at, NOW),
        one("a", Change::Added)
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 7)), at, NOW),
        one("a", Change::Output)
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "running", 6)), at, NOW),
        None
    );
    assert_eq!(
        c.apply("default", parsed(job("a", ROOT, "exited", 8)), at, NOW),
        one("a", Change::State)
    );
    assert_eq!(states(&c), [("a".into(), State::Exited, NOW + 2)]);
}

#[test]
fn a_job_is_its_own_shell_s_to_speak_of() {
    let mut c = conversation();
    let at = Instant::now();
    c.apply("default", parsed(job("a", ROOT, "running", 1)), at, NOW);
    let end = parsed(job("a", ROOT, "exited", 9));
    assert_eq!(c.apply("other", end, at, NOW), None);
    assert_eq!(states(&c), [("a".into(), State::Running, NOW)]);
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
    assert_eq!(states(&c), [("live".into(), State::Lost, 6_000)]);
    let item = &c.items(None)[0];
    assert_eq!(item.ended_at_ms, Some(6_000));
    assert_eq!((item.exit_code, item.stopped_by), (None, None));
    assert!(!c.is_open());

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

// Prevents: a chat that shows a command for good, because the one that was listed again
// ended under the name of its item.
#[test]
fn a_job_that_is_listed_again_ends_by_its_own_id() {
    let ids = sessions(&[ROOT]);
    let later = NOW + KEPT_MS;
    for said in [json!("dev"), Value::Null] {
        let mut run = job("dev@1000", ROOT, "running", 10);
        run["started_at_ms"] = json!(1_000);
        run["job_id"] = said;
        let mut c = conversation();
        let asked = Instant::now();
        c.compare(&ids, answer("default", &[run.clone()]), asked, later);
        run["state"] = json!("exited");
        run["rev"] = json!(11);
        let at = asked + Duration::from_secs(1);
        let (item, change) = c.apply("default", parsed(run), at, later).unwrap();
        assert_eq!(item, format!("dev@1000~{later}"));
        assert_eq!(notice(&c, &item, change, later).unwrap().job_id, "dev");
    }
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
        (vec![("over".into(), State::Stopped, NOW)], false)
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
    let mut notice = |rev| c.apply("default", parsed(job("a", ROOT, "running", rev)), at, NOW);
    assert_eq!(notice(4), one("a", Change::Output));
    assert_eq!(notice(5), None);
    assert_eq!(states(&c), [("a".into(), State::Running, NOW + 4)]);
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
        NOW,
    );
    let changes = c.compare(&sessions(&[ROOT]), answer("default", &[]), asked, 5_000);
    assert!(changes.is_empty());
    assert_eq!(states(&c), [("new".into(), State::Running, NOW)]);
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
    assert!(changes.is_empty() && c.is_open());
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
    assert_eq!(states(&c), [("a".into(), State::Lost, 7_000)]);

    // It was only away: the job is back, as another item, once.
    let lost = ("a".into(), State::Lost, 7_000);
    let changes = c.compare(&ids, answer("default", &running), at(80), 8_000);
    assert_eq!(changes, [("a~8000".into(), Change::Added)]);
    let back = |rev| ("a~8000".into(), State::Running, rev);
    assert_eq!(states(&c), [lost.clone(), back(8_000)]);
    let changes = c.compare(&ids, answer("default", &running), at(81), 8_000);
    assert!(changes.is_empty());
    let mut hear = |job| c.apply("default", parsed(job), at(82), 8_000);
    assert_eq!(
        hear(job("a", ROOT, "running", 11)),
        one("a~8000", Change::Output)
    );
    assert_eq!(
        hear(job("a", ROOT, "exited", 12)),
        one("a~8000", Change::State)
    );
    let over = ("a~8000".into(), State::Exited, 8_002);
    assert_eq!(states(&c), [lost, over]);
}

/// Its shell was away for so long that the lost item is no longer kept, nor the
/// conversation, which had no other: an app still open shows it lost all the same.
#[test]
fn a_job_back_after_its_lost_item_left_is_another_item_too() {
    let ids = sessions(&[ROOT]);
    let mut long = job("a", ROOT, "running", 10);
    long["started_at_ms"] = json!(1_000);
    let running = [long.clone()];
    let mut c = conversation();
    let asked = Instant::now();
    let at = |secs| asked + Duration::from_secs(secs);
    c.compare(&ids, answer("default", &running), at(0), NOW);
    c.compare(&ids, silence("default"), at(1), NOW);
    c.compare(&ids, silence("default"), at(31), NOW);
    assert_eq!(states(&c), [("a".into(), State::Lost, NOW + 1)]);
    let later = NOW + KEPT_MS;
    c.compare(&ids, silence("default"), at(61), later);
    assert!(c.jobs.is_empty());
    let back = format!("a~{later}");
    for mut c in [c, conversation()] {
        let changes = c.compare(&ids, answer("default", &running), at(62), later);
        assert_eq!(changes, [(back.clone(), Change::Added)]);
        // It is the same one from there on, and one that begins like it is not.
        long["rev"] = json!(11);
        let said = c.apply("default", parsed(long.clone()), at(63), later + 5);
        assert_eq!(said, one(&back, Change::Output));
        let other = parsed(job("a~", ROOT, "running", 1));
        let said = c.apply("default", other, at(63), later + 5);
        assert_eq!(said, one("a~", Change::Added));
        let said = c.apply("default", parsed(long.clone()), at(64), later + 6);
        assert_eq!(said, None);
    }
    // One that ended has nothing to stop: it reads as it is.
    let mut c = conversation();
    long["state"] = json!("exited");
    let changes = c.compare(&ids, answer("default", &[long]), at(62), later);
    assert_eq!(changes, [("a".into(), Change::Added)]);
}

/// An app takes no live news of an item that ended, so no name comes twice, even
/// when the clock stands still or goes back.
#[test]
fn a_job_back_again_has_a_new_name_whatever_the_clock_says() {
    let ids = sessions(&[ROOT]);
    let running = [job("a", ROOT, "running", 10)];
    let mut c = conversation();
    let mut asked = Instant::now();
    c.compare(&ids, answer("default", &running), asked, NOW);
    let mut names = vec!["a".to_string()];
    for now in [NOW, NOW, NOW - 5_000, NOW + 9] {
        for silent in [1, 31] {
            let at = asked + Duration::from_secs(silent);
            c.compare(&ids, silence("default"), at, now);
        }
        asked += Duration::from_secs(32);
        let changes = c.compare(&ids, answer("default", &running), asked, now);
        let [(name, Change::Added)] = &changes[..] else {
            panic!("{changes:?}");
        };
        names.push(name.clone());
    }
    let after = |n: u64| format!("a~{}", NOW + n);
    assert_eq!(names, ["a".into(), after(0), after(1), after(2), after(9)]);
}

/// The whole world is locked meanwhile. A look at every job for each one listed
/// takes a debug build over 10 s here; this takes it a tenth of one.
#[test]
fn an_answer_of_many_jobs_takes_no_look_at_each_for_each() {
    let ids = sessions(&[ROOT]);
    let many: Vec<_> = (0..20_000)
        .map(|n| job(&format!("job-{n:05}"), ROOT, "exited", 3))
        .collect();
    let mut c = conversation();
    c.compare(&ids, answer("default", &many), Instant::now(), NOW);
    assert_eq!(c.jobs.len(), many.len());
    let again = answer("default", &many);
    let start = Instant::now();
    assert!(c.compare(&ids, again, start, NOW).is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

/// Two questions are out: the later one's answer came first, from a shell that
/// restarted and has none of the jobs.
#[test]
fn an_answer_from_before_the_loss_does_not_undo_it() {
    let mut c = conversation();
    let ids = sessions(&[ROOT]);
    let running = [job("a", ROOT, "running", 4)];
    let first = Instant::now();
    let at = |ms| first + Duration::from_millis(ms);
    c.compare(&ids, answer("default", &running), at(0), NOW);
    let changes = c.compare(&ids, answer("default", &[]), at(20), NOW + 1);
    assert_eq!(changes, [("a".into(), Change::State)]);
    let lost = [("a".into(), State::Lost, NOW + 1)];
    let changes = c.compare(&ids, answer("default", &running), at(10), NOW + 2);
    assert_eq!((changes.len(), states(&c)), (0, lost.to_vec()));
    // Nor a notice its shell sent before, whose session took a while to find.
    let late = parsed(job("a", ROOT, "running", 5));
    assert_eq!(c.apply("default", late, at(15), NOW + 2), None);
    assert_eq!(states(&c), lost);
}

/// The new shell answered while the old one was still closing.
#[test]
fn how_a_lost_job_ended_is_still_heard() {
    let mut c = conversation();
    let ids = sessions(&[ROOT]);
    let asked = Instant::now();
    let running = [job("a", ROOT, "running", 4)];
    c.compare(&ids, answer("default", &running), asked, NOW);
    let later = asked + Duration::from_secs(1);
    c.compare(&ids, answer("default", &[]), later, NOW);
    let end = parsed(job("a", ROOT, "stopped", 5));
    let changes = c.apply("default", end, later + Duration::from_millis(1), NOW);
    // The apps let an ended item end another way.
    assert_eq!(changes, one("a", Change::State));
    assert_eq!(states(&c), [("a".into(), State::Stopped, NOW + 2)]);
}

/// An NTP correction or a restored snapshot of the machine, then a restart.
#[test]
fn a_clock_that_went_back_takes_no_rev_back() {
    let mut c = conversation();
    let at = Instant::now();
    let wrote = |c: &mut Conversation, rev, now_ms| {
        let changes = c.apply(
            "default",
            parsed(job("a", ROOT, "running", rev)),
            at,
            now_ms,
        );
        assert!(changes.is_some());
        c.reserve()
    };
    assert!(wrote(&mut c, 1, NOW), "never written down");
    let kept = serde_json::to_value(&c).unwrap();
    // Told, and not worth a write.
    assert!(!wrote(&mut c, 2, NOW + 60_000));
    let told = states(&c)[0].2;
    let next: Conversation = serde_json::from_value(kept).unwrap();
    let mut next = next.restored(NOW + 1_000);
    assert!(
        states(&next)[0].2 > told,
        "{:?} after {told}",
        states(&next)
    );
    // The next run writes its own mark, and a job that only writes has one in time.
    assert!(next.reserve() && !next.reserve());
    assert!(!wrote(&mut c, 3, NOW + REV_RESERVE_MS));
    assert!(wrote(&mut c, 4, NOW + REV_RESERVE_MS + 1));
}

/// What ended has its hour also when no shell is there to say it has it.
#[test]
fn what_ended_leaves_without_its_shell_too() {
    let mut c = conversation();
    let asked = Instant::now();
    let mut over = job("over", ROOT, "exited", 9);
    over["ended_at_ms"] = json!(NOW);
    let ids = sessions(&[ROOT]);
    c.compare(&ids, answer("default", &[over]), asked, NOW);
    let mut silent = |secs, ms| {
        let at = asked + Duration::from_secs(secs);
        assert!(c.compare(&ids, silence("default"), at, ms).is_empty());
        c.jobs.len()
    };
    assert_eq!(silent(1, NOW + KEPT_MS), 1);
    assert_eq!(silent(20, NOW + KEPT_MS), 1);
    assert_eq!(silent(31, NOW + KEPT_MS), 0);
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
        NOW,
    );
    let kept = serde_json::to_value(&c).unwrap();
    let mut back: Conversation = serde_json::from_value(kept).unwrap();
    assert_eq!(states(&back), states(&c));
    // What it wrote since is told, and not kept.
    for rev in 11..=63 {
        c.apply("shop", parsed(job("a", ROOT, "running", rev)), asked, NOW);
    }
    assert_eq!(states(&c), [("a".into(), State::Running, NOW + 53)]);
    // Both workers restarted: the shell answers, and has nothing.
    let changes = back.compare(&ids, answer("shop", &[]), asked, 9_000);
    assert_eq!(changes, [("a".into(), Change::State)]);
    assert_eq!(states(&back), [("a".into(), State::Lost, 9_000)]);
    // Numbers go on.
    let next = parsed(job("b", ROOT, "running", 1));
    back.apply("shop", next, asked, 9_000);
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

/// What the state has of [`ROOT`], once all is written down.
async fn kept(fake: &Fake) -> Value {
    assert!(keep(&fake.deps).await);
    fake.state(SCOPE, ROOT)
}

async fn told_of(fake: &Fake, event: Value) {
    on_job_changed(&fake.deps, &own_shell(), event).await;
}

/// The harness that starts next, over what this one kept.
async fn restarted(before: &Fake, jobs: Option<Vec<Value>>) -> Fake {
    let after = fake(jobs).await;
    let key = (SCOPE.to_string(), ROOT.to_string());
    let kept = kept(before).await;
    after.data.lock().unwrap().state.insert(key, kept);
    after
}

async fn notices(fake: &Fake, count: usize) -> Vec<Value> {
    announce(&fake.deps).await;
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
    let started = |id: &str, state: &str, ago: u64| {
        let mut job = job(id, ROOT, state, 1);
        job["started_at_ms"] = json!(now - ago);
        job
    };
    let mut old = started("old", "exited", 95_000);
    old["ended_at_ms"] = json!(now - 90_000);
    let mut recent = started("recent", "exited", 35_000);
    recent["ended_at_ms"] = json!(now - 30_000);
    let fake = fake(Some(vec![old, recent, started("live", "running", 4_000)])).await;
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
    // It is back so lately that the functions list does not have it.
    let other = crate::clients::engine::FunctionDescriptor {
        function_id: "acme::ping".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    crate::discovery::apply(&fake.deps.functions, vec![other]).await;
    assert!(fake.deps.function_known_absent(SHELL_LIST).await);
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

/// What an app that was open all along shows, by the rule of the released ones
/// (`mergeNotice` in the app's repository): an item that ended takes no live
/// news, and only a list replaces it.
fn shown(notices: &[Value]) -> BTreeMap<String, String> {
    let mut items: BTreeMap<String, String> = BTreeMap::new();
    let live = |state: &str| ["running", "stopping"].contains(&state);
    for notice in notices {
        let of = |key: &str| notice[key].as_str().unwrap().to_string();
        let held = items.get(&of("id"));
        if held.is_none_or(|held| live(held) || !live(&of("state"))) {
            items.insert(of("id"), of("state"));
        }
    }
    items
}

/// [`ROOT`]'s jobs `running`, whose shell stopped answering for longer than they
/// are waited for.
fn lost_to_silence(fake: &Fake, running: &[Value]) {
    let ids = sessions(&[ROOT]);
    let shell = own_shell();
    let ago = |secs| Instant::now() - Duration::from_secs(secs);
    let away = [
        (answer(&shell, running), ago(90)),
        (silence(&shell), ago(80)),
        (silence(&shell), ago(40)),
    ];
    for (said, asked) in away {
        let background = &fake.deps.background;
        background.change(ROOT, ago(100), now_ms(), |c| {
            c.compare(&ids, said, asked, now_ms())
        });
    }
}

/// The shell was out of reach for longer than a job is waited for, and nobody
/// opens the conversation again. Its job wrote nothing meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_said_to_be_lost_is_found_again_when_its_shell_is_back() {
    let running = [job("a", ROOT, "running", 4)];
    let fake = fake(Some(Vec::new())).await;
    lost_to_silence(&fake, &running);
    restore(&fake.deps).await.unwrap();
    // The harness that starts next has it too.
    let next = restarted(&fake, Some(running.to_vec())).await;
    restore(&next.deps).await.unwrap();
    fake.data.lock().unwrap().shell = Some(running.to_vec());
    let back = |shown: &BTreeMap<String, String>| {
        let back = shown.keys().find(|id| id.starts_with("a~"));
        back.unwrap().clone()
    };
    for (fake, told) in [(&fake, 3), (&next, 1)] {
        sweep(&fake.deps).await;
        let sent = notices(fake, told).await;
        let shown = shown(&sent);
        assert_eq!(shown[&back(&shown)], "running", "{sent:#?}");
        sweep(&fake.deps).await;
        assert!(fake.deps.background.world().outbox.is_empty());
    }
    let sent = notices(&fake, 3).await;
    let back = back(&shown(&sent));
    let expected = [("a", "lost"), (&back, "running")];
    let expected = expected.map(|(id, state)| (id.to_string(), state.to_string()));
    assert_eq!(shown(&sent), expected.into());
    assert_h26("on-changed", &sent[2]);
    // Its shell knows it by its own name.
    let request = ReadRequest {
        session_id: ROOT.into(),
        id: back.clone(),
        after: None,
        limit: None,
    };
    let output = wire(read(&fake.deps, request).await.unwrap());
    assert_eq!(
        (&output["id"], &output["text"]),
        (&json!(back), &json!("one\ntwo\n"))
    );
    let request = StopRequest {
        session_id: ROOT.into(),
        id: back.clone(),
    };
    assert_eq!(stop(&fake.deps, request).await.unwrap().id, back);
    let asked = fake.calls_to(SHELL_STOP);
    assert_eq!(asked, [json!({ "session_ids": [ROOT], "id": "a" })]);
}

/// Its shell is back without it: nobody asks about it any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_its_shell_has_no_more_is_asked_about_no_more() {
    let fake = fake(Some(Vec::new())).await;
    lost_to_silence(&fake, &[job("a", ROOT, "running", 4)]);
    assert_eq!(fake.deps.background.due(now_ms()), [ROOT]);
    sweep(&fake.deps).await;
    assert!(fake.deps.background.due(now_ms()).is_empty());
    assert_eq!(listed(&fake, ROOT).await["items"][0]["state"], "lost");
}

/// A turn the queue kept goes on as soon as `harness::turn` is registered, and
/// may start a job that ends before anybody else would ask for it.
#[test]
fn the_shells_are_heard_before_queued_turns_go_on() {
    let main = include_str!("../main.rs");
    let at = |call: &str| main.find(call).unwrap_or_else(|| panic!("no {call}"));
    let register = at("harness::background::register(&deps)");
    assert!(register < at("functions::register_all(&iii, &deps)"));
    // Its first read is of a private scope.
    assert!(at("claim_private_namespace_at_boot(") < register);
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
    told_of(&fake, event.clone()).await;
    let state = kept(&fake).await;
    assert_eq!(state["jobs"]["b"]["job"]["session_id"], CHILD);
    assert_eq!(state["jobs"]["b"]["namespace"], json!(own_shell()));

    // The same news again, and what it wrote: only the second is news.
    told_of(&fake, event.clone()).await;
    event["rev"] = json!(2);
    event["bytes"] = json!(12);
    told_of(&fake, event.clone()).await;
    event["rev"] = json!(3);
    event["state"] = json!("exited");
    event["exit_code"] = json!(0);
    told_of(&fake, event).await;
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

/// A direct call could put a command in anyone's conversation, and so could
/// somebody else's observer with the same target: even one of a function with
/// the shell's own id, which any worker may register in its namespace.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_observer_of_a_shell_is_believed() {
    let fake = fake(None).await;
    observe(&fake.deps, "shop");
    let own = fake.deps.background.world().watched["shop"].id().unwrap();
    let delivered = async |observer: Option<&str>| {
        let event = job("a", ROOT, "running", 1);
        let envelope = crate::observed::envelope(SHELL_ON_CHANGED, event);
        let call = iii_sdk::InvocationCtx {
            function_id: ON_JOB_CHANGED_ID.into(),
            invocation_id: "inv-2".into(),
            caller: None,
            activation: observer.map(|id| iii_sdk::protocol::Activation {
                observer_id: id.into(),
                activation_id: Some("act-1".into()),
            }),
            observe_depth: 1,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        let delivered = serde_json::from_value(envelope).unwrap();
        iii_sdk::scope(call, on_delivery(&fake.deps, delivered)).await
    };
    for stranger in [None, Some("obs-1")] {
        assert!(!delivered(stranger).await, "{stranger:?}");
        assert!(fake.deps.background.world().conversations.is_empty());
    }
    assert!(delivered(Some(&own)).await);
    let state = kept(&fake).await;
    // Of the shell that was observed, whatever the delivery says.
    assert_eq!(state["jobs"]["a"]["namespace"], "shop");
}

/// The first job an agent gives a shell is heard of from its start. The agent
/// writes the namespace: one where there is none leaves no observer behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_shell_an_agent_gives_a_job_is_observed() {
    let fake = fake(None).await;
    let exec_bg = crate::clients::engine::FunctionDescriptor {
        function_id: "shell::exec_bg".into(),
        namespace: "shop".into(),
        description: None,
        parameters: None,
    };
    crate::discovery::apply(&fake.deps.functions, vec![exec_bg]).await;
    let engine = fake.deps.engine().await;
    let policy = crate::policy::CompiledPolicy::from(None);
    let observed = || {
        let world = fake.deps.background.world();
        world.watched.keys().cloned().collect::<Vec<_>>()
    };
    for namespace in ["made-up", "shop"] {
        assert!(observed().is_empty(), "{:?}", observed());
        crate::functions::observe::invoke(
            &fake.deps,
            &engine,
            &policy,
            "shell::exec_bg",
            Some(namespace),
            &json!({ "command": "sleep" }),
            ROOT,
            false,
            None,
        )
        .await;
    }
    assert_eq!(observed(), ["shop"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_harness_loses_what_a_shell_lost_meanwhile() {
    let before = fake(Some(vec![job("a", ROOT, "running", 4)])).await;
    listed(&before, ROOT).await;
    let after = restarted(&before, Some(Vec::new())).await;
    let answer = listed(&after, ROOT).await;
    assert_eq!(answer["items"][0]["state"], "lost");
    assert_eq!(answer["items"][0]["n"], 1);

    // A deleted conversation keeps nothing.
    forget(&after.deps, ROOT).await;
    assert_eq!(kept(&after).await, Value::Null);
    assert!(ids(&listed(&after, ROOT).await).is_empty());
}

/// The harness and the shell restart together, with an engine or with an
/// update of both. What the job wrote was told and not kept: 400,000 lines in a
/// few seconds, each of them a `rev` of the shell's, in a few notices.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rev_never_goes_back_after_a_restart() {
    for (shell, state) in [
        (Some(Vec::new()), "lost"),
        (Some(vec![job("a", ROOT, "running", 400_000)]), "running"),
    ] {
        let before = fake(None).await;
        for rev in [1, 100_000, 200_000, 300_000, 400_000] {
            told_of(&before, job("a", ROOT, "running", rev)).await;
            if rev == 1 {
                kept(&before).await;
            }
        }
        let told = notices(&before, 5).await;
        let told = told.last().unwrap()["rev"].as_u64().unwrap();
        let first = before.state(SCOPE, ROOT);
        // A shell takes a second to say so much.
        tokio::time::sleep(Duration::from_millis(60)).await;

        let after = fake(shell).await;
        let key = (SCOPE.to_string(), ROOT.to_string());
        assert!(first["rev_reserved"].as_u64() > Some(told));
        after.data.lock().unwrap().state.insert(key, first);
        let answer = listed(&after, ROOT).await;
        assert_eq!(answer["items"][0]["state"], state);
        let rev = answer["items"][0]["rev"].as_u64().unwrap();
        assert!(rev > told, "{state}: {rev} after {told}");
    }
}

/// Killed before it wrote that it had lost the job.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kill_before_the_write_does_not_take_the_rev_back() {
    let before = fake(Some(vec![job("a", ROOT, "running", 4)])).await;
    listed(&before, ROOT).await;
    let after = restarted(&before, Some(vec![job("a", ROOT, "running", 4)])).await;
    before.data.lock().unwrap().shell = Some(Vec::new());
    tokio::time::sleep(Duration::from_millis(5)).await;
    let told = listed(&before, ROOT).await["items"][0]["rev"].clone();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let answer = listed(&after, ROOT).await;
    assert_eq!(answer["items"][0]["state"], "running");
    assert!(answer["items"][0]["rev"].as_u64() > told.as_u64());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_sub_agent_takes_only_its_jobs() {
    let jobs = vec![job("a", ROOT, "running", 1), job("b", CHILD, "running", 1)];
    let before = fake(Some(jobs.clone())).await;
    listed(&before, ROOT).await;
    let after = restarted(&before, Some(jobs)).await;
    restore(&after.deps).await.unwrap();
    // After a restart nothing but its jobs says whose a sub-agent is.
    for fake in [before, after] {
        let since = Instant::now();
        forget(&fake.deps, CHILD).await;
        // Nor does who asked the shells before bring them back.
        refresh(&fake.deps, ROOT, sessions(&[ROOT, CHILD]), since, false).await;
        let kept = kept(&fake).await;
        assert!(kept["jobs"]["a"].is_object() && kept["jobs"]["b"].is_null());
    }
}

/// Its jobs may outlive a deleted conversation, and their shell speaks of them
/// after it is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_conversation_stays_deleted() {
    let fake = fake(Some(vec![job("a", ROOT, "running", 1)])).await;
    listed(&fake, ROOT).await;
    assert!(kept(&fake).await["jobs"]["a"].is_object());
    let since = Instant::now();
    fake.data.lock().unwrap().sessions.remove(ROOT);
    forget(&fake.deps, ROOT).await;
    let mut end = job("a", ROOT, "stopped", 3);
    end["ended_at_ms"] = json!(now_ms());
    told_of(&fake, end.clone()).await;
    // The shell still has it, whoever asks: one who asked before too, whose
    // answer brings a sub-agent's that nobody deleted yet.
    fake.data.lock().unwrap().shell = Some(vec![end, job("b", CHILD, "running", 1)]);
    assert!(ids(&listed(&fake, ROOT).await).is_empty());
    refresh(&fake.deps, ROOT, sessions(&[ROOT, CHILD]), since, false).await;
    assert_eq!(kept(&fake).await, Value::Null);
    assert!(fake.deps.background.world().conversations.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_deleted_while_the_harness_was_away_leaves_the_state() {
    let jobs = vec![job("a", ROOT, "running", 1), job("b", CHILD, "running", 1)];
    let before = fake(Some(jobs.clone())).await;
    listed(&before, ROOT).await;
    for (gone, left) in [(CHILD, vec!["a"]), (ROOT, Vec::new())] {
        let after = restarted(&before, Some(jobs.clone())).await;
        after.data.lock().unwrap().sessions.remove(gone);
        restore(&after.deps).await.unwrap();
        sweep(&after.deps).await;
        let kept = kept(&after).await;
        let kept = kept["jobs"].as_object().cloned().unwrap_or_default();
        assert_eq!(kept.keys().collect::<Vec<_>>(), left, "without {gone}");
    }
}

/// A command line leaves the state an hour after its command ended, whether
/// or not anyone opens the conversation again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_nobody_opens_again_leaves_the_state() {
    let mut over = job("a", ROOT, "exited", 4);
    over["ended_at_ms"] = json!(now_ms() - KEPT_MS);
    let fake = fake(Some(vec![over.clone()])).await;
    told_of(&fake, over).await;
    // Its shell keeps it longer.
    sweep(&fake.deps).await;
    assert!(kept(&fake).await["jobs"]["a"].is_object());
    fake.data.lock().unwrap().shell = Some(Vec::new());
    sweep(&fake.deps).await;
    assert_eq!(kept(&fake).await, Value::Null);
    assert!(fake.deps.background.world().conversations.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_without_a_job_leaves_nothing() {
    let fake = fake(Some(Vec::new())).await;
    listed(&fake, ROOT).await;
    let world = fake.deps.background.world();
    assert!(world.conversations.is_empty() && world.unsaved.is_empty());
}

/// What the last run knew must not be written over because it could not be
/// read at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_that_could_not_be_read_is_read_again() {
    let before = fake(Some(vec![job("a", ROOT, "running", 4)])).await;
    listed(&before, ROOT).await;
    let after = restarted(&before, Some(Vec::new())).await;
    after.data.lock().unwrap().unread_lists = 2;
    told_of(&after, job("b", ROOT, "running", 1)).await;
    let request = ListRequest {
        session_id: ROOT.into(),
        all: true,
    };
    assert!(list(&after.deps, request).await.is_err());
    assert!(kept(&after).await["jobs"]["a"].is_object());
    told_of(&after, job("b", ROOT, "running", 2)).await;
    let state = kept(&after).await;
    assert!(state["jobs"]["a"].is_object() && state["jobs"]["b"].is_object());
}

/// A conversation is written whole: a thousand jobs must not write it a
/// thousand times, nor have the engine's notices wait for the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_changes_are_written_together_and_wait_for_nobody() {
    let fake = fake(None).await;
    let write = "harness::state::compare-and-set";
    let saves = |fake: &Fake| fake.calls_to(write).len();
    let saver = tokio::spawn(save(fake.deps.clone()));
    let started = Instant::now();
    for n in 0..200 {
        told_of(&fake, job(&format!("j{n}"), ROOT, "running", 1)).await;
        told_of(&fake, job(&format!("j{n}"), ROOT, "exited", 2)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let all_kept = |state: Value| {
        let jobs = state["jobs"].as_object().map(|jobs| jobs.len());
        jobs == Some(200) && !state.to_string().contains("\"running\"")
    };
    while !all_kept(fake.state(SCOPE, ROOT)) {
        assert!(Instant::now() < deadline, "never kept");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let most = 2 + started.elapsed().as_millis() / SAVE_EVERY.as_millis();
    let writes = saves(&fake) as u128;
    assert!((1..=most).contains(&writes), "{writes} writes");

    // The state stops answering in the middle of a write: the next one, as the
    // answer to the last may still be on its way.
    tokio::time::sleep(Duration::from_millis(50)).await;
    fake.data.lock().unwrap().silent = [write.to_string()].into();
    let written = saves(&fake);
    told_of(&fake, job("late", ROOT, "running", 1)).await;
    while saves(&fake) == written {
        assert!(Instant::now() < deadline, "never written");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let more = async {
        told_of(&fake, job("later", ROOT, "running", 1)).await;
        fake.deps.background.world().conversations[ROOT].jobs.len()
    };
    let known = tokio::time::timeout(Duration::from_millis(500), more).await;
    assert_eq!(known, Ok(202));
    saver.abort();
}

/// A list and the shell's notices bring the same news at once: whoever comes
/// first tells it, once, and in the order it happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_beside_the_shell_s_notices_tells_everything_in_order() {
    let wrote = |rev: u64| {
        let mut event = job("a", ROOT, "running", rev);
        event["bytes"] = json!(rev);
        event
    };
    let fake = fake(Some(vec![wrote(3)])).await;
    let teller = tokio::spawn(tell(fake.deps.clone()));
    let notices_of = async {
        for rev in 1..=20 {
            told_of(&fake, wrote(rev)).await;
        }
    };
    let lists = async {
        for _ in 0..10 {
            listed(&fake, ROOT).await;
        }
    };
    tokio::join!(notices_of, lists);
    let deadline = Instant::now() + Duration::from_secs(5);
    let sent = loop {
        let sent = fake.calls_to(ON_CHANGED_ID);
        if sent.last().is_some_and(|n| n["bytes"] == 20) {
            break sent;
        }
        assert!(Instant::now() < deadline, "{sent:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    teller.abort();
    assert_eq!(sent[0]["change"], "added");
    let revs: Vec<u64> = sent.iter().map(|n| n["rev"].as_u64().unwrap()).collect();
    assert!(revs.windows(2).all(|pair| pair[0] < pair[1]), "{revs:?}");
}
