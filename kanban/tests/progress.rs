//! What is said of the work on a ticket: its criteria, its plan, the file the
//! plans are in, and the events of both.

use std::path::Path;
use std::sync::{Arc, RwLock};

use iii_kanban::board::{
    BoardContext, CreateTicketInput, TicketFilter, UpdatePatch, create_ticket, delete_ticket,
    find_ticket, list_tickets, next_at, summarize, update_ticket, view_of,
};
use iii_kanban::config::KanbanConfig;
use iii_kanban::criteria::{CriterionInput, ProofInput};
use iii_kanban::events::{
    ChangeEvent, PROGRESS_EVENT, PlanEvent, PlanKind, TicketPayload, WORKING_EVENT, WorkingEvent,
    change_metadata, matches_change, matches_plan, matches_working, plan_events, wants_change,
};
use iii_kanban::functions::{change_events, newest_write, views};
use iii_kanban::milestones::{self, MilestoneFields};
use iii_kanban::plan::{self, ProjectFields, ReleaseFields};
use iii_kanban::progress::{MAX_DOING_CHARS, StepInput, count, set_criterion, set_plan};
use iii_kanban::store::{Board, BoardStore, Plan, StepState};
use iii_sdk::Call;
use serde_json::{Value, json};

/* ── helpers ──────────────────────────────────────────────────────────── */

fn context() -> BoardContext {
    BoardContext::from(&KanbanConfig::default())
}

fn at(minute: u32) -> String {
    format!("2026-12-15T14:{minute:02}:00.000Z")
}

/// KAN-1 in project `Webhooks v2`, milestone `Signed payloads` and release
/// `December`, and its subtask KAN-2.
fn board() -> Board {
    let mut board = Board::empty();
    let context = context();
    let project = ProjectFields {
        name: Some("Webhooks v2".into()),
        ..ProjectFields::default()
    };
    plan::create_project(&mut board, &project, &context, &at(0)).unwrap();
    let release = ReleaseFields {
        name: Some("December".into()),
        ..ReleaseFields::default()
    };
    plan::create_release(&mut board, &release, &context, &at(0)).unwrap();
    let milestone = MilestoneFields {
        name: Some("Signed payloads".into()),
        ..MilestoneFields::default()
    };
    milestones::create(&mut board, "Webhooks v2", &milestone, None, &at(0)).unwrap();
    let input = |title: &str, parent: Option<&str>| CreateTicketInput {
        title: title.into(),
        parent: parent.map(String::from),
        release: Some("December".into()),
        milestones: Some(vec!["Signed payloads".into()]),
        criteria: Some(vec![
            CriterionInput::Text("Refuses a wrong signature".into()),
            CriterionInput::Text("Both SDKs verify it".into()),
        ]),
        ..CreateTicketInput::default()
    };
    create_ticket(
        &mut board,
        &input("Sign the payload", None),
        &context,
        &at(1),
    )
    .unwrap();
    create_ticket(
        &mut board,
        &input("Sign in Rust", Some("KAN-1")),
        &context,
        &at(2),
    )
    .unwrap();
    board
}

fn titles(list: &[&str]) -> Vec<StepInput> {
    list.iter()
        .map(|title| StepInput::Title(title.to_string()))
        .collect()
}

fn step(title: &str, state: StepState) -> StepInput {
    StepInput::Step {
        id: None,
        title: title.into(),
        state: Some(state),
    }
}

fn plan_of<'a>(board: &'a Board, key: &str) -> Option<&'a iii_kanban::store::Plan> {
    board.plan(&find_ticket(board, key).unwrap().id)
}

fn store(dir: &Path) -> BoardStore {
    BoardStore::new(Arc::new(RwLock::new(KanbanConfig {
        data_path: dir.display().to_string(),
        ..KanbanConfig::default()
    })))
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

/* ── the plan ─────────────────────────────────────────────────────────── */

#[test]
fn a_plan_is_the_steps_and_what_is_done_now() {
    let mut board = board();
    let writes = find_ticket(&board, "KAN-1").unwrap().activity.len();
    let error = set_plan(&mut board, "KAN-1", None, None, "qa", &at(3)).unwrap_err();
    assert!(
        error.contains("pass steps") && error.contains("doing"),
        "{error}"
    );
    assert_eq!(
        set_plan(&mut board, "KAN-9", None, Some(Some("x")), "qa", &at(3)),
        Ok(None)
    );

    let steps = titles(&[
        "Read the verifier",
        " ",
        "Sign the\n payload",
        "Run the tests",
    ]);
    set_plan(
        &mut board,
        "kan-1",
        Some(&steps),
        None,
        "backend-engineer",
        &at(3),
    )
    .unwrap();
    let plan = plan_of(&board, "KAN-1").unwrap().clone();
    let named: Vec<&str> = plan.steps.iter().map(|step| step.title.as_str()).collect();
    assert_eq!(
        named,
        ["Read the verifier", "Sign the payload", "Run the tests"]
    );
    assert_eq!(
        (plan.by.as_str(), plan.at.as_str()),
        ("backend-engineer", at(3).as_str())
    );
    let counted = count(&plan);
    assert_eq!((counted.done, counted.total, counted.doing), (0, 3, None));

    // The whole list again, by title: the states are the new ones, the ids the same.
    let steps = [
        step("Read the verifier", StepState::Done),
        step("Sign the payload", StepState::Doing),
        StepInput::Title("Run the tests".into()),
    ];
    set_plan(
        &mut board,
        "KAN-1",
        Some(&steps),
        None,
        "backend-engineer",
        &at(4),
    )
    .unwrap();
    let next = plan_of(&board, "KAN-1").unwrap().clone();
    assert_eq!(next.steps[1].id, plan.steps[1].id);
    assert_eq!(next.steps[1].at.as_deref(), Some(at(4).as_str()));
    assert_eq!(next.steps[2], plan.steps[2]);
    assert_eq!(
        count(&next).doing.as_deref(),
        Some("Sign the payload"),
        "the step it is on"
    );

    // Its own words win over the step's.
    set_plan(
        &mut board,
        "KAN-1",
        None,
        Some(Some(" Running the tests,\n 61 of 96 ")),
        "backend-engineer",
        &at(5),
    )
    .unwrap();
    let counted = count(plan_of(&board, "KAN-1").unwrap());
    assert_eq!(
        (counted.done, counted.total),
        (1, 3),
        "the steps are left alone"
    );
    assert_eq!(
        counted.doing.as_deref(),
        Some("Running the tests, 61 of 96")
    );

    // A title or an id with no state keeps the one the step has.
    let steps = [
        StepInput::Title("Read the verifier".into()),
        StepInput::Step {
            id: Some(next.steps[1].id.clone()),
            title: "Sign and send".into(),
            state: None,
        },
    ];
    set_plan(
        &mut board,
        "KAN-1",
        Some(&steps),
        Some(None),
        "backend-engineer",
        &at(6),
    )
    .unwrap();
    let last = plan_of(&board, "KAN-1").unwrap();
    assert_eq!(last.steps.len(), 2);
    assert_eq!(
        (last.steps[0].state, last.steps[1].state),
        (StepState::Done, StepState::Doing)
    );
    assert_eq!(last.steps[1].title, "Sign and send");
    assert_eq!(last.doing, None);

    // The same again writes nothing; nothing at all takes the plan away.
    let again = set_plan(
        &mut board,
        "KAN-1",
        Some(&steps),
        None,
        "backend-engineer",
        &at(7),
    )
    .unwrap();
    assert!(!again.unwrap().1);
    let gone = set_plan(
        &mut board,
        "KAN-1",
        Some(&[]),
        Some(None),
        "backend-engineer",
        &at(8),
    )
    .unwrap();
    assert!(gone.unwrap().1 && plan_of(&board, "KAN-1").is_none());
    assert_eq!(
        find_ticket(&board, "KAN-1").unwrap().activity.len(),
        writes,
        "a plan leaves no line in the activity"
    );
}

#[test]
fn a_plan_has_an_end_and_long_words_are_cut_to_a_line() {
    let mut board = board();
    let many = titles(&(0..51).map(|_| "step").collect::<Vec<_>>());
    let error = set_plan(&mut board, "KAN-1", Some(&many), None, "qa", &at(3)).unwrap_err();
    assert!(error.contains("at most 50 steps"), "{error}");
    let long = "ü".repeat(201);
    let error = set_plan(
        &mut board,
        "KAN-1",
        Some(&titles(&[&long])),
        None,
        "qa",
        &at(3),
    )
    .unwrap_err();
    assert!(error.contains("at most 200 characters, got 201"), "{error}");
    assert!(plan_of(&board, "KAN-1").is_none());
    set_plan(&mut board, "KAN-1", None, Some(Some(&long)), "qa", &at(3)).unwrap();
    let doing = plan_of(&board, "KAN-1").unwrap().doing.clone().unwrap();
    assert_eq!(doing.chars().count(), MAX_DOING_CHARS);
    assert!(doing.ends_with("ü…"));

    delete_ticket(&mut board, "KAN-2", "user", &at(4));
    let error = set_plan(&mut board, "KAN-2", None, Some(Some("x")), "qa", &at(5)).unwrap_err();
    assert!(error.contains("KAN-2 was deleted"), "{error}");
}

/// In the same millisecond the clock says the same twice.
#[test]
fn two_writes_of_a_milestone_never_have_one_time() {
    let mut board = board();
    let id = board.milestones.keys().next().unwrap().clone();
    let mut stamps = vec![board.milestones[&id].updated_at.clone()];
    for name in ["Signed", "Signed and dated"] {
        let before = board.clone();
        let stamp = next_at(&board, 0);
        let fields = MilestoneFields {
            name: Some(name.into()),
            ..MilestoneFields::default()
        };
        milestones::update(&mut board, &id, None, &fields, None, &stamp).unwrap();
        assert_eq!(plan_events(&before, &board, &stamp).len(), 1, "{name}");
        stamps.push(stamp);
    }
    assert!(stamps.is_sorted() && stamps[1] != stamps[2], "{stamps:?}");
}

#[test]
fn a_ticket_changes_when_its_plan_does() {
    let mut board = board();
    let before = find_ticket(&board, "KAN-1").unwrap().updated_at.clone();
    set_plan(
        &mut board,
        "KAN-1",
        Some(&titles(&["One", "Two"])),
        Some(Some("Reading")),
        "qa",
        &at(9),
    )
    .unwrap();
    let ticket = find_ticket(&board, "KAN-1").unwrap();
    assert_eq!(ticket.updated_at, before, "the ticket itself is as it was");

    let summary = summarize(ticket, board.plans.get(&ticket.id), Vec::new());
    assert_eq!(summary.updated_at, at(9));
    let row = serde_json::to_value(&summary).unwrap();
    assert_eq!(
        row["plan"],
        json!({ "done": 0, "total": 2, "doing": "Reading" })
    );
    assert_eq!(row["criteria"], json!({ "met": 0, "total": 2 }));
    let view = view_of(&board, &ticket.id, &context()).unwrap();
    assert_eq!(view.ticket.updated_at, at(9));
    assert_eq!(view.plan.unwrap().steps.len(), 2);
    assert_eq!(newest_write(&board), at(9));
    let since = TicketFilter {
        updated_since: Some(at(8)),
        ..TicketFilter::default()
    };
    assert_eq!(list_tickets(&board, &since).len(), 1);

    // The next write is stamped after it, whatever the clock says.
    assert_eq!(next_at(&board, 0), "2026-12-15T14:09:00.001Z");
    // Clearing it is a write too, told by the same stamp, and the plan is nowhere.
    let clear = |board: &mut Board, minute: u32| {
        let cleared = set_plan(board, "KAN-1", Some(&[]), Some(None), "qa", &at(minute));
        cleared.unwrap().unwrap().1
    };
    assert!(clear(&mut board, 10));
    let since = TicketFilter {
        updated_since: Some(at(9)),
        ..TicketFilter::default()
    };
    assert_eq!(list_tickets(&board, &since).len(), 1);
    let ticket = find_ticket(&board, "KAN-1").unwrap();
    let row = summarize(ticket, board.plans.get(&ticket.id), Vec::new());
    assert_eq!((row.plan, row.updated_at), (None, at(10)));
    let view = view_of(&board, &ticket.id, &context()).unwrap();
    assert_eq!((view.plan, view.ticket.updated_at), (None, at(10)));
    assert!(!clear(&mut board, 11), "there is none to clear");
    assert_eq!(newest_write(&board), at(10));

    let bare = serde_json::to_value(summarize(
        find_ticket(&board, "KAN-2").unwrap(),
        None,
        Vec::new(),
    ))
    .unwrap();
    assert_eq!(bare["plan"], Value::Null);
}

/* ── its file ─────────────────────────────────────────────────────────── */

#[tokio::test]
async fn a_plan_is_written_apart_from_the_board() {
    let dir = tempfile::tempdir().unwrap();
    let here = store(dir.path());
    here.update(|kept, _| {
        *kept = board();
        Ok(())
    })
    .await
    .unwrap();
    assert!(!dir.path().join("plans.json").exists(), "no plan, no file");
    let file = read(dir.path(), "board.json");
    assert!(!file.contains("plans"));

    here.update(|board, _| {
        Ok(set_plan(
            board,
            "KAN-1",
            Some(&titles(&["One"])),
            None,
            "qa",
            &at(5),
        )?)
    })
    .await
    .unwrap();
    assert_eq!(
        read(dir.path(), "board.json"),
        file,
        "the board file is left alone"
    );
    let plans: Value = serde_json::from_str(&read(dir.path(), "plans.json")).unwrap();
    assert_eq!(plans["version"], 1);
    let id = find_ticket(&here.read().await.unwrap(), "KAN-1")
        .unwrap()
        .id
        .clone();
    assert_eq!(plans["plans"][&id]["steps"][0]["title"], "One");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        2,
        "no temp file is left"
    );

    // And a write of the board leaves the plans alone.
    let kept = read(dir.path(), "plans.json");
    here.update(|board, _| {
        let patch = UpdatePatch {
            title: Some("Renamed".into()),
            ..UpdatePatch::default()
        };
        update_ticket(board, "KAN-1", &patch, "user", &context(), &at(6))?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(read(dir.path(), "plans.json"), kept);

    // After a restart both are there, and an edit by hand is seen.
    let there = store(dir.path());
    assert_eq!(
        plan_of(&there.read().await.unwrap(), "KAN-1")
            .unwrap()
            .steps
            .len(),
        1
    );
    std::fs::write(dir.path().join("plans.json"), kept.replace("One", "First")).unwrap();
    for store in [&here, &there] {
        let board = store.read().await.unwrap();
        assert_eq!(plan_of(&board, "KAN-1").unwrap().steps[0].title, "First");
        assert_eq!(find_ticket(&board, "KAN-1").unwrap().title, "Renamed");
    }
}

#[tokio::test]
async fn a_plans_file_that_cannot_be_read_hides_the_plans_and_nothing_else() {
    let newer = r#"{ "version": 2, "plans": {} }"#;
    for (content, reason) in [("{\"version\": 1, \"pla", "EOF"), (newer, "version 2")] {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        store
            .update(|kept, _| {
                *kept = board();
                Ok(())
            })
            .await
            .unwrap();
        std::fs::write(dir.path().join("plans.json"), content).unwrap();

        let found = store.read().await.unwrap();
        assert_eq!((found.tickets.len(), found.plans.len()), (2, 0));
        store
            .update(|board, _| {
                let patch = UpdatePatch {
                    status: Some("todo".into()),
                    ..UpdatePatch::default()
                };
                update_ticket(board, "KAN-1", &patch, "user", &context(), &at(6))?;
                Ok(())
            })
            .await
            .unwrap();
        let error = store
            .update(|board, _| {
                Ok(set_plan(
                    board,
                    "KAN-1",
                    None,
                    Some(Some("x")),
                    "qa",
                    &at(7),
                )?)
            })
            .await
            .unwrap_err()
            .0
            .to_string();
        assert!(
            error.contains("plans.json cannot be read") && error.contains(reason),
            "{error}"
        );
        assert_eq!(read(dir.path(), "plans.json"), content, "never overwritten");
        assert!(plan_of(&store.read().await.unwrap(), "KAN-1").is_none());

        // Moved away, plans start again.
        std::fs::remove_file(dir.path().join("plans.json")).unwrap();
        store
            .update(|board, _| {
                Ok(set_plan(
                    board,
                    "KAN-1",
                    None,
                    Some(Some("x")),
                    "qa",
                    &at(7),
                )?)
            })
            .await
            .unwrap();
        assert!(plan_of(&store.read().await.unwrap(), "KAN-1").is_some());
    }
}

#[tokio::test]
async fn a_plan_write_keeps_what_it_does_not_know_and_two_at_once_both_land() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store(dir.path()));
    store
        .update(|kept, _| {
            *kept = board();
            Ok(())
        })
        .await
        .unwrap();
    let id = find_ticket(&store.read().await.unwrap(), "KAN-1")
        .unwrap()
        .id
        .clone();
    let salted = json!({
        "version": 1, "from_tomorrow": 1,
        "plans": { (&id): {
            "steps": [{ "id": "s1", "title": "One", "state": "todo", "from_tomorrow": 2 }],
            "by": "qa", "at": at(4), "from_tomorrow": 3,
            "writers": [{ "session_id": "s1", "by": "qa", "at": at(4), "from_tomorrow": 4 }],
        } },
    });
    std::fs::write(dir.path().join("plans.json"), salted.to_string()).unwrap();
    let mut tasks = Vec::new();
    for (key, steps) in [
        ("KAN-1", vec![step("One", StepState::Done)]),
        ("KAN-2", titles(&["Two"])),
    ] {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            store
                .update(|board, _| {
                    let at = next_at(board, 0);
                    Ok(set_plan(board, key, Some(&steps), None, "qa", &at)?)
                })
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let raw: Value = serde_json::from_str(&read(dir.path(), "plans.json")).unwrap();
    assert_eq!(raw["plans"].as_object().unwrap().len(), 2);
    assert_eq!(raw["from_tomorrow"], 1);
    assert_eq!(raw["plans"][&id]["from_tomorrow"], 3);
    assert_eq!(raw["plans"][&id]["steps"][0]["from_tomorrow"], 2);
    assert_eq!(raw["plans"][&id]["steps"][0]["state"], "done");
    assert_eq!(raw["plans"][&id]["writers"][0]["from_tomorrow"], 4);
    // Its own next write too.
    let mut plan: Plan = serde_json::from_value(raw["plans"][&id].clone()).unwrap();
    let s1 = iii_kanban::session_links::parse_baggage("iii.session.id=s1");
    plan.written(s1, "qa", &at(8));
    let written = serde_json::to_value(&plan.writers).unwrap();
    let expected =
        json!([{ "session_id": "s1", "by": "qa", "at": at(8), "known": true, "from_tomorrow": 4 }]);
    assert_eq!(written, expected);
    // A call that only says it is that session takes nothing of what is known to be it.
    let said = iii_kanban::session_links::Caller {
        session_id: "s1".into(),
        turn_id: None,
        known: false,
    };
    plan.written(Some(said), "qa", &at(9));
    let known: Vec<_> = plan.writers.iter().map(|w| (&*w.at, w.known)).collect();
    assert_eq!(known, [(&*at(8), true), (&*at(9), false)]);
}

#[tokio::test]
async fn the_plan_of_a_ticket_that_is_gone_goes_with_the_next_plan_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let ids = store
        .update(|kept, _| {
            *kept = board();
            for key in ["KAN-1", "KAN-2"] {
                set_plan(kept, key, Some(&titles(&["One"])), None, "qa", &at(5))?;
            }
            delete_ticket(kept, "KAN-2", "user", &at(6));
            Ok(["KAN-1", "KAN-2"].map(|key| find_ticket(kept, key).unwrap().id.clone()))
        })
        .await
        .unwrap();
    let plans = || -> Vec<String> {
        let raw: Value = serde_json::from_str(&read(dir.path(), "plans.json")).unwrap();
        raw["plans"].as_object().unwrap().keys().cloned().collect()
    };
    let both = |plans: Vec<String>| plans.len() == 2 && ids.iter().all(|id| plans.contains(id));
    assert!(both(plans()), "one deleted can be restored, with its plan");
    // Taken out of the board by hand, or by an older board put back.
    let mut raw: Value = serde_json::from_str(&read(dir.path(), "board.json")).unwrap();
    raw["tickets"].as_object_mut().unwrap().remove(&ids[1]);
    std::fs::write(dir.path().join("board.json"), raw.to_string()).unwrap();
    store.read().await.unwrap();
    assert!(both(plans()), "a read writes nothing");
    store
        .update(|board, _| {
            Ok(set_plan(
                board,
                "KAN-1",
                None,
                Some(Some("x")),
                "qa",
                &at(7),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(plans(), [ids[0].clone()]);
}

/// A call that fails says that nothing was saved, so nothing is.
#[tokio::test]
async fn a_plan_is_not_saved_when_the_board_cannot_be() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store
        .update(|kept, _| {
            *kept = board();
            Ok(())
        })
        .await
        .unwrap();
    // An older board, whose copy can't be kept: something else has the name.
    let mut old: Value = serde_json::from_str(&read(dir.path(), "board.json")).unwrap();
    old["version"] = json!(3);
    std::fs::write(dir.path().join("board.json"), old.to_string()).unwrap();
    std::fs::create_dir(dir.path().join("board.v3.json.tmp")).unwrap();
    let write = || {
        store.update(|board, _| {
            Ok(set_plan(
                board,
                "KAN-1",
                None,
                Some(Some("x")),
                "qa",
                &at(5),
            )?)
        })
    };
    let error = write().await.unwrap_err().0.to_string();
    assert!(error.contains("cannot keep a copy"), "{error}");
    assert!(!dir.path().join("plans.json").exists());
    assert!(plan_of(&store.read().await.unwrap(), "KAN-1").is_none());
    std::fs::remove_dir(dir.path().join("board.v3.json.tmp")).unwrap();
    write().await.unwrap();
    assert!(plan_of(&store.read().await.unwrap(), "KAN-1").is_some());
}

/// The board's folder changes while a plan is being written: the plans of
/// neither folder are lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_written_while_the_folder_changes_keeps_the_others() {
    let (here, there) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let config = Arc::new(RwLock::new(KanbanConfig::default()));
    let point = |dir: &Path| config.write().unwrap().data_path = dir.display().to_string();
    let store = Arc::new(BoardStore::new(config.clone()));
    for dir in [here.path(), there.path()] {
        point(dir);
        store
            .update(|kept, _| {
                *kept = board();
                set_plan(kept, "KAN-1", Some(&titles(&["One"])), None, "qa", &at(5))?;
                Ok(())
            })
            .await
            .unwrap();
    }
    for round in 0..200_u32 {
        point(here.path());
        store.read().await.unwrap();
        // Edited by hand: the board is read again, the plans are not.
        let raw = read(here.path(), "board.json");
        std::fs::write(here.path().join("board.json"), format!("{raw} ")).unwrap();
        let writing = tokio::spawn({
            let store = store.clone();
            async move {
                store
                    .update(|board, _| {
                        let words = format!("round {round}");
                        Ok(set_plan(
                            board,
                            "KAN-2",
                            None,
                            Some(Some(&words)),
                            "qa",
                            &at(7),
                        )?)
                    })
                    .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_micros(u64::from(round) * 5)).await;
        point(there.path());
        store.read().await.unwrap();
        writing.await.unwrap().unwrap();
        for dir in [here.path(), there.path()] {
            let raw: Value = serde_json::from_str(&read(dir, "plans.json")).unwrap();
            let plans = raw["plans"].as_object().unwrap();
            assert!(
                plans
                    .values()
                    .any(|plan| plan["steps"][0]["title"] == "One"),
                "round {round}: {raw}"
            );
        }
    }
}

/* ── the criteria ─────────────────────────────────────────────────────── */

const NOBODY: &str = "a call that says nobody";

#[test]
fn a_criterion_writes_one_line_and_an_agent_shows_its_proof() {
    let mut board = board();
    let mark = |board: &mut Board, met: bool, proof: Option<&str>, actor: &str, minute: u32| {
        let proof = proof.map(|words| ProofInput::Text(words.into()));
        let actor = (actor != NOBODY).then_some(actor);
        set_criterion(
            board,
            "KAN-1",
            "both sdks verify it",
            met,
            proof.as_ref(),
            actor,
            &at(minute),
        )
    };
    let writes = |board: &Board| find_ticket(board, "KAN-1").unwrap().activity.len();
    let before = writes(&board);
    for actor in ["backend-engineer", NOBODY, " "] {
        let error = mark(&mut board, true, None, actor, 5).unwrap_err();
        assert!(error.contains("pass proof"), "{actor}: {error}");
    }
    assert_eq!(writes(&board), before);

    let (_, marked, changed) = mark(
        &mut board,
        true,
        Some("12 tests pass"),
        "backend-engineer",
        5,
    )
    .unwrap()
    .unwrap();
    assert!(changed && marked.met);
    let ticket = find_ticket(&board, "KAN-1").unwrap();
    assert_eq!(ticket.updated_at, at(5));
    let line = ticket.activity.last().unwrap();
    assert_eq!(
        (line.kind.as_str(), line.actor.as_str()),
        ("ticket.updated", "backend-engineer")
    );
    let change = &line.changes.as_ref().unwrap()[0];
    assert_eq!(
        (change.field.as_str(), &change.from, &change.to),
        ("criterion", &Value::Null, &json!("Both SDKs verify it"))
    );
    // Said twice, it is written once.
    assert!(
        !mark(
            &mut board,
            true,
            Some("12 tests pass"),
            "backend-engineer",
            6
        )
        .unwrap()
        .unwrap()
        .2
    );
    assert_eq!(writes(&board), before + 1);

    // A person takes it back, and may meet it without a proof.
    mark(&mut board, false, None, "user", 7).unwrap();
    let ticket = find_ticket(&board, "KAN-1").unwrap();
    assert_eq!(ticket.criteria[1].proof, None);
    let change = &ticket.activity.last().unwrap().changes.as_ref().unwrap()[0];
    assert_eq!(
        (&change.from, &change.to),
        (&json!("Both SDKs verify it"), &Value::Null)
    );
    assert!(mark(&mut board, true, None, "user", 8).unwrap().unwrap().2);
    // Who says nobody is written as before, and takes one back without a word.
    mark(&mut board, false, None, NOBODY, 8).unwrap();
    let ticket = find_ticket(&board, "KAN-1").unwrap();
    assert_eq!(ticket.activity.last().unwrap().actor, "user");

    let unknown = set_criterion(&mut board, "KAN-9", "x", true, None, Some("user"), &at(9));
    assert_eq!(unknown, Ok(None));
    delete_ticket(&mut board, "KAN-1", "user", &at(9));
    assert!(
        mark(&mut board, false, None, "user", 10)
            .unwrap_err()
            .contains("was deleted")
    );
}

#[test]
fn the_list_is_replaced_and_what_was_met_stays_met() {
    let mut board = board();
    let words = ProofInput::Text("12 tests".into());
    set_criterion(
        &mut board,
        "KAN-1",
        "Both SDKs verify it",
        true,
        Some(&words),
        Some("qa"),
        &at(5),
    )
    .unwrap();
    let patch = UpdatePatch {
        criteria: Some(vec![
            CriterionInput::Text("Both SDKs verify it".into()),
            CriterionInput::Text("Is in the docs".into()),
        ]),
        ..UpdatePatch::default()
    };
    let updated = update_ticket(&mut board, "KAN-1", &patch, "user", &context(), &at(6))
        .unwrap()
        .unwrap();
    assert_eq!(updated.changes[0].field, "criteria");
    let met: Vec<bool> = updated
        .ticket
        .criteria
        .iter()
        .map(|criterion| criterion.met)
        .collect();
    assert_eq!(met, [true, false]);
    // What left the list is told, with whether it was met.
    let told = |result: &iii_kanban::board::UpdateResult| -> Vec<Value> {
        let gone = result.changes.iter();
        gone.filter(|change| change.field == "criterion_dropped")
            .map(|change| change.from.clone())
            .collect()
    };
    assert_eq!(
        told(&updated),
        [json!("Refuses a wrong signature (it was not met)")]
    );
    let again = update_ticket(&mut board, "KAN-1", &patch, "user", &context(), &at(7))
        .unwrap()
        .unwrap();
    assert!(again.changes.is_empty(), "the same list changes nothing");

    // The met one with other words is a new one, to be met again.
    let id = again.ticket.criteria[0].id.clone();
    let patch = UpdatePatch {
        criteria: Some(vec![CriterionInput::Known {
            id: Some(id),
            text: "One SDK verifies it".into(),
        }]),
        ..UpdatePatch::default()
    };
    let changed = update_ticket(&mut board, "KAN-1", &patch, "qa", &context(), &at(8))
        .unwrap()
        .unwrap();
    let only = &changed.ticket.criteria[0];
    assert_eq!(
        (only.met, &only.proof, &only.by),
        (false, &None, &None),
        "no proof stands under other words"
    );
    assert_eq!(
        told(&changed),
        [
            json!("Both SDKs verify it (it was met)"),
            json!("Is in the docs (it was not met)")
        ]
    );
}

/* ── the events ───────────────────────────────────────────────────────── */

/// The call an event is delivered by.
fn call(event: &ChangeEvent) -> Call {
    Call {
        input: serde_json::to_value(event).unwrap(),
        metadata: change_metadata(event),
        ..Call::default()
    }
}

#[test]
fn progress_carries_the_summary_and_is_selected_as_any_ticket_event() {
    let mut board = board();
    let id = find_ticket(&board, "KAN-2").unwrap().id.clone();
    set_plan(
        &mut board,
        "KAN-2",
        None,
        Some(Some("Reading")),
        "qa",
        &at(5),
    )
    .unwrap();
    let events = change_events(
        &board,
        PROGRESS_EVENT,
        &views(&board, &context(), [&id]),
        None,
        &at(5),
    );
    let event = &events[0];
    assert!(matches!(event.ticket, TicketPayload::Summary(_)));
    let sent = serde_json::to_value(event).unwrap();
    assert_eq!(sent["event"], "ticket.progress");
    assert_eq!(sent["ticket"]["plan"]["doing"], "Reading");
    assert_eq!(sent["ticket"]["updated_at"], at(5).as_str());
    assert!(sent["ticket"].get("comments").is_none() && sent.get("projects").is_none());

    for (args, wanted) in [
        (json!({}), true),
        (json!({ "ticket_id": "kan-2" }), true),
        (json!({ "ticket_id": "KAN-1" }), false),
        (json!({ "parent_id": "KAN-1" }), true),
        (json!({ "parent_id": "KAN-3" }), false),
        (json!({ "release_id": "december" }), true),
        (json!({ "project_id": "webhooks V2" }), true),
        (json!({ "project_id": "Search v2" }), false),
    ] {
        let mut asked = args.clone();
        asked["events"] = json!(["ticket.updated", "ticket.progress"]);
        assert_eq!(matches_change(&asked, event), wanted, "{asked}");
        assert_eq!(
            wants_change(&asked, &call(event)),
            wanted,
            "{asked}, as called"
        );
        // One that names no events, or others, is not told of every step.
        for events in [Value::Null, json!([]), json!(["ticket.updated"])] {
            asked["events"] = events;
            assert!(!matches_change(&asked, event), "{asked}");
            assert!(!wants_change(&asked, &call(event)), "{asked}, as called");
        }
    }
}

#[test]
fn a_ticket_taken_out_of_a_project_is_told_to_both() {
    let mut board = board();
    let docs = ProjectFields {
        name: Some("Docs site".into()),
        ..ProjectFields::default()
    };
    plan::create_project(&mut board, &docs, &context(), &at(4)).unwrap();
    let patch = UpdatePatch {
        project: Some(Some("Docs site".into())),
        ..UpdatePatch::default()
    };
    let moved = update_ticket(&mut board, "KAN-2", &patch, "user", &context(), &at(5))
        .unwrap()
        .unwrap();
    let events = change_events(
        &board,
        "ticket.updated",
        &views(&board, &context(), [&moved.ticket.id]),
        None,
        &at(5),
    );
    for (project, wanted) in [
        ("Webhooks v2", true),
        ("Docs site", true),
        ("Search v2", false),
    ] {
        assert_eq!(
            wants_change(&json!({ "project_id": project }), &call(&events[0])),
            wanted,
            "{project}"
        );
    }
}

#[test]
fn a_write_to_a_project_a_release_or_a_milestone_is_told_once_each() {
    let before = board();
    let mut after = before.clone();
    assert!(plan_events(&before, &after, &at(5)).is_empty());
    let first = MilestoneFields {
        name: Some("Retry policy".into()),
        ..MilestoneFields::default()
    };
    let id = milestones::create(&mut after, "Webhooks v2", &first, Some(None), &at(5)).unwrap();
    let told = plan_events(&before, &after, &at(5));
    assert_eq!(told.len(), 1, "the one that made room is not told");
    assert_eq!((told[0].kind, &told[0].id), (PlanKind::Milestone, &id));
    let project = after.projects.keys().next().unwrap().clone();
    assert_eq!(told[0].project_id.as_ref(), Some(&project));

    let before = after.clone();
    let lead = ProjectFields {
        lead: Some(Some("tech-lead".into())),
        ..ProjectFields::default()
    };
    plan::update_project(&mut after, "Webhooks v2", &lead, &context(), &at(6)).unwrap();
    let dated = ReleaseFields {
        target_at: Some(Some("2026-12-20".into())),
        ..ReleaseFields::default()
    };
    plan::update_release(&mut after, "December", &dated, &context(), &at(6)).unwrap();
    milestones::delete(&mut after, &id, None, "user", &at(6)).unwrap();
    let kinds: Vec<PlanKind> = plan_events(&before, &after, &at(6))
        .iter()
        .map(|event| event.kind)
        .collect();
    assert_eq!(
        kinds,
        [PlanKind::Project, PlanKind::Milestone, PlanKind::Release]
    );

    // A ticket's own write tells none of them, nor does one that changed nothing.
    let before = after.clone();
    set_plan(&mut after, "KAN-1", None, Some(Some("x")), "qa", &at(7)).unwrap();
    plan::update_project(&mut after, "Webhooks v2", &lead, &context(), &at(7)).unwrap();
    assert!(plan_events(&before, &after, &at(7)).is_empty());
}

#[test]
fn events_without_a_ticket_reach_no_observer_of_one() {
    let mut after = board();
    let before = Board::empty();
    let dated = ReleaseFields {
        name: Some("January".into()),
        ..ReleaseFields::default()
    };
    plan::create_release(&mut after, &dated, &context(), &at(5)).unwrap();
    let told = plan_events(&before, &after, &at(5));
    let of = |kind: PlanKind| told.iter().find(|event| event.kind == kind).unwrap();
    let release = of(PlanKind::Release);
    let working = WorkingEvent {
        event: WORKING_EVENT.into(),
        project_ids: of(PlanKind::Project)
            .project_id
            .clone()
            .into_iter()
            .collect(),
        at: at(5),
        projects: of(PlanKind::Project).projects.clone(),
    };
    let as_call = |input: Value, metadata: Value| Call {
        input,
        metadata: Some(metadata),
        ..Call::default()
    };
    let check = |mut args: Value, plan: &PlanEvent, expected: bool| {
        if args.get("events").is_none() {
            args["events"] = json!(["plan.updated"]);
        }
        let names = json!({ "projects": plan.projects, "releases": plan.releases });
        let call = as_call(serde_json::to_value(plan).unwrap(), names);
        assert_eq!(matches_plan(&args, plan), expected, "{args} {plan:?}");
        assert_eq!(
            wants_change(&args, &call),
            expected,
            "{args} {plan:?}, as called"
        );
    };
    for event in &told {
        check(json!({}), event, true);
        check(json!({ "ticket_id": "KAN-1" }), event, false);
        check(json!({ "parent_id": "KAN-1" }), event, false);
        check(json!({ "events": ["ticket.moved"] }), event, false);
        check(json!({ "events": [] }), event, false);
        check(
            json!({ "project_id": "Webhooks v2" }),
            event,
            event.kind != PlanKind::Release,
        );
        check(json!({ "project_id": "Docs site" }), event, false);
    }
    let mut other = after.clone();
    let fields = ProjectFields {
        name: Some("Webhooks v3".into()),
        ..ProjectFields::default()
    };
    plan::update_project(&mut other, "Webhooks v2", &fields, &context(), &at(6)).unwrap();
    let renaming = plan_events(&after, &other, &at(6)).remove(0);
    for (name, wanted) in [("webhooks v2", true), ("Webhooks v3", true), ("v4", false)] {
        check(json!({ "project_id": name }), &renaming, wanted);
    }
    // By any name it had: an observer keeps the one it was given.
    let named = |board: &mut Board, before: &Board, name: &str| -> PlanEvent {
        let fields = ReleaseFields {
            name: Some(name.into()),
            ..ReleaseFields::default()
        };
        plan::update_release(board, &release.id, &fields, &context(), &at(6)).unwrap();
        plan_events(before, board, &at(6)).remove(0)
    };
    let mut renamed = after.clone();
    let renaming = named(&mut renamed, &after, "New year");
    let mut gone = renamed.clone();
    gone.releases.shift_remove(&release.id);
    let deletion = plan_events(&renamed, &gone, &at(7)).remove(0);
    for (event, names) in [
        (release, &["december"][..]),
        (&renaming, &["December", "new year"]),
        (&deletion, &["New year"]),
    ] {
        check(json!({ "release_id": release.id }), event, true);
        for name in ["january", "January", "new year", "New year", "december"] {
            let wanted = names.iter().any(|known| known.eq_ignore_ascii_case(name));
            check(json!({ "release_id": name }), event, wanted);
        }
    }
    check(
        json!({ "release_id": release.id }),
        of(PlanKind::Milestone),
        false,
    );
    let asked = json!(["working.updated"]);
    for (args, wanted) in [
        (json!({}), false),
        (json!({ "project_id": "webhooks v2" }), false),
        (json!({ "events": asked }), true),
        (
            json!({ "events": asked, "project_id": "webhooks v2" }),
            true,
        ),
        (json!({ "events": asked, "project_id": "Docs site" }), false),
        (json!({ "events": asked, "release_id": release.id }), false),
        (json!({ "events": asked, "ticket_id": "KAN-1" }), false),
    ] {
        let names = json!({ "projects": working.projects });
        let call = as_call(serde_json::to_value(&working).unwrap(), names);
        assert_eq!(matches_working(&args, &working), wanted, "{args}");
        assert_eq!(wants_change(&args, &call), wanted, "{args}, as called");
    }
}
