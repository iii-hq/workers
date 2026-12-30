//! Milestones: the board file that brought them (version 4), a ticket in and
//! out of them, their order, their state, and who may complete one.

use std::path::Path;
use std::sync::{Arc, RwLock};

use iii_kanban::board::{
    BoardContext, CreateTicketInput, UpdatePatch, UpdateResult, create_ticket, delete_ticket,
    find_project, find_ticket, move_ticket, restore_ticket, update_ticket,
};
use iii_kanban::config::{KanbanConfig, normalize};
use iii_kanban::criteria::CriterionInput;
use iii_kanban::functions::ticket_outcome;
use iii_kanban::milestones::{
    self, MilestoneFields, MilestoneState, MilestoneView, OTHER_PROJECT, PERSON_ONLY,
};
use iii_kanban::plan::{
    self, Buckets, ConvertInput, ConvertInto, Converted, EntityView, ProjectFields,
};
use iii_kanban::stages::Stage;
use iii_kanban::store::{Board, BoardStore, Milestone, Ticket, read_board};
use serde_json::{Value, json};

/* ── helpers ──────────────────────────────────────────────────────────── */

fn context() -> BoardContext {
    BoardContext::from(&KanbanConfig::default())
}

fn strs(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// A board with two projects and a clock that moves one minute per write.
struct Env {
    board: Board,
    tick: u32,
}

impl Env {
    fn new() -> Self {
        let mut env = Self {
            board: Board::empty(),
            tick: 0,
        };
        for name in ["Webhooks v2", "Search v2"] {
            let at = env.at();
            let fields = ProjectFields {
                name: Some(name.into()),
                ..ProjectFields::default()
            };
            plan::create_project(&mut env.board, &fields, &context(), &at).unwrap();
        }
        env
    }

    fn at(&mut self) -> String {
        self.tick += 1;
        format!(
            "2026-12-01T{:02}:{:02}:00.000Z",
            self.tick / 60,
            self.tick % 60
        )
    }

    fn milestone(&mut self, project: &str, name: &str) -> String {
        self.try_milestone(project, name, None, None).unwrap()
    }

    fn try_milestone(
        &mut self,
        project: &str,
        name: &str,
        target: Option<&str>,
        after: Option<Option<&str>>,
    ) -> Result<String, String> {
        let at = self.at();
        let fields = MilestoneFields {
            name: Some(name.into()),
            target_at: target.map(|day| Some(day.into())),
            ..MilestoneFields::default()
        };
        milestones::create(&mut self.board, project, &fields, after, &at)
    }

    fn ticket(
        &mut self,
        title: &str,
        status: &str,
        project: Option<&str>,
        steps: &[&str],
    ) -> Ticket {
        self.try_ticket(title, status, project, steps).unwrap()
    }

    fn try_ticket(
        &mut self,
        title: &str,
        status: &str,
        project: Option<&str>,
        steps: &[&str],
    ) -> Result<Ticket, String> {
        let at = self.at();
        let input = CreateTicketInput {
            title: title.into(),
            status: Some(status.into()),
            project: project.map(String::from),
            milestones: (!steps.is_empty()).then(|| strs(steps)),
            ..CreateTicketInput::default()
        };
        create_ticket(&mut self.board, &input, &context(), &at)
    }

    fn update(&mut self, key: &str, patch: UpdatePatch) -> Result<UpdateResult, String> {
        let at = self.at();
        update_ticket(&mut self.board, key, &patch, "user", &context(), &at)
            .map(|result| result.expect("ticket exists"))
    }

    fn add(&mut self, key: &str, steps: &[&str]) -> Result<UpdateResult, String> {
        self.update(
            key,
            UpdatePatch {
                add_milestones: Some(strs(steps)),
                ..UpdatePatch::default()
            },
        )
    }

    fn get(&self, key: &str) -> &Ticket {
        find_ticket(&self.board, key).expect("ticket exists")
    }

    /// The names of the milestones a ticket is in.
    fn of(&self, key: &str) -> Vec<String> {
        milestones::refs(&self.board, &self.get(key).milestone_ids)
            .into_iter()
            .map(|milestone| milestone.name)
            .collect()
    }

    /// `field from>to` for each change of the ticket's last activity.
    fn last(&self, key: &str) -> Vec<String> {
        let name = |value: &Value| value.as_str().unwrap_or("-").to_string();
        self.get(key)
            .activity
            .last()
            .unwrap()
            .changes
            .iter()
            .flatten()
            .map(|change| {
                format!(
                    "{} {}>{}",
                    change.field,
                    name(&change.from),
                    name(&change.to)
                )
            })
            .collect()
    }

    fn names(&self, project: &str) -> Vec<String> {
        let id = find_project(&self.board, project).unwrap().id.clone();
        let steps = milestones::of_project(&self.board, &id);
        assert_eq!(
            steps.iter().map(|step| step.order).collect::<Vec<_>>(),
            (1..=steps.len() as u64).collect::<Vec<_>>(),
            "the places are 1 to n"
        );
        steps.into_iter().map(|step| step.name.clone()).collect()
    }

    fn view(&self, name: &str) -> MilestoneView {
        let milestone = milestones::named(&self.board, name, Some("Webhooks v2")).unwrap();
        milestones::view(
            milestone,
            milestones::members(&self.board)
                .get(milestone.id.as_str())
                .map_or(&[], Vec::as_slice),
            &context().stages(),
        )
    }

    fn complete(
        &mut self,
        name: &str,
        move_open_to: Option<Option<&str>>,
    ) -> Result<Vec<String>, String> {
        let at = self.at();
        milestones::complete(
            &mut self.board,
            name,
            Some("Webhooks v2"),
            move_open_to.map(|target| target.map(String::from)),
            "user",
            &context(),
            &at,
        )
        .map(|(_, moved)| moved)
    }
}

/* ── the file, version 4 ──────────────────────────────────────────────── */

fn store(dir: &Path) -> BoardStore {
    BoardStore::new(Arc::new(RwLock::new(KanbanConfig {
        data_path: dir.display().to_string(),
        ..KanbanConfig::default()
    })))
}

fn on_disk(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("board.json")).unwrap()).unwrap()
}

/// A ticket of an older file: its status and its moves, `(to, day of November)`.
fn old_ticket(number: u32, status: &str, moves: &[(&str, u32)]) -> Value {
    let activity: Vec<Value> = moves
        .iter()
        .enumerate()
        .map(|(index, (to, day))| {
            json!({
                "id": format!("a{number}-{index}"), "ticket_id": format!("t{number}"), "seq": index + 1,
                "type": if index == 0 { "ticket.created" } else { "ticket.moved" }, "actor": "user",
                "at": format!("2026-11-{day:02}T09:00:00.000Z"),
                "changes": [{ "field": "status", "from": null, "to": to }],
            })
        })
        .collect();
    json!({
        "id": format!("t{number}"), "key": format!("KAN-{number}"), "title": format!("Ticket {number}"),
        "status": status, "priority": "low", "created_at": "2026-11-01T09:00:00.000Z",
        "updated_at": "2026-11-29T09:00:00.000Z", "activity": activity,
    })
}

fn old_board(version: u32, tickets: Vec<Value>) -> Value {
    let rows: serde_json::Map<String, Value> = tickets
        .into_iter()
        .map(|ticket| (ticket["id"].as_str().unwrap().to_string(), ticket))
        .collect();
    let mut board = json!({ "version": version, "next_number": rows.len() + 1, "tickets": rows });
    if version >= 2 {
        board["projects"] = json!({ "p1": {
            "id": "p1", "name": "Webhooks v2", "created_at": "2026-11-01T09:00:00.000Z",
            "updated_at": "2026-11-01T09:00:00.000Z" } });
        board["releases"] = json!({});
    }
    board
}

#[tokio::test]
async fn every_older_file_is_brought_up_to_date_with_the_dates_of_its_work() {
    let tickets = [
        // Done once, reopened and done again: the first start, the last end.
        old_ticket(
            1,
            "done",
            &[
                ("backlog", 1),
                ("in_progress", 3),
                ("done", 5),
                ("todo", 6),
                ("in_review", 8),
                ("done", 9),
            ],
        ),
        // Done, then taken back.
        old_ticket(
            2,
            "todo",
            &[("todo", 1), ("in_progress", 2), ("done", 4), ("todo", 7)],
        ),
        // Never started.
        old_ticket(3, "backlog", &[("backlog", 1)]),
        // Done, and nothing says when: the day of its last write.
        old_ticket(4, "done", &[]),
        // Created done.
        old_ticket(5, "done", &[("done", 6)]),
        // A column that is gone says nothing; canceled is not a start.
        old_ticket(6, "canceled", &[("qa", 2), ("canceled", 3)]),
    ];
    let day = |day: u32| Some(format!("2026-11-{day:02}T09:00:00.000Z"));
    let expected = [
        (day(3), day(9)),
        (day(2), None),
        (None, None),
        (None, day(29)),
        (day(6), day(6)),
        (None, None),
    ];
    for version in 1..=3 {
        let dir = tempfile::tempdir().unwrap();
        let raw = serde_json::to_string_pretty(&old_board(version, tickets.to_vec())).unwrap();
        std::fs::write(dir.path().join("board.json"), &raw).unwrap();
        let store = store(dir.path());

        // Reading shows it up to date and leaves the file alone.
        let board = store.read().await.unwrap();
        assert_eq!(board.version, 4);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("board.json")).unwrap(),
            raw
        );
        store.update(|_, _| Ok(())).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("board.v{version}.json"))).unwrap(),
            raw,
            "the file as it was is kept"
        );
        let written = on_disk(dir.path());
        assert_eq!(written["version"], 4);
        assert_eq!(written["milestones"], json!({}));
        for (index, (started, done)) in expected.iter().enumerate() {
            let ticket = &written["tickets"][format!("t{}", index + 1)];
            assert_eq!(ticket["started_at"], json!(started), "v{version} {ticket}");
            assert_eq!(ticket["done_at"], json!(done), "v{version} {ticket}");
            assert_eq!(ticket["milestone_ids"], json!([]));
            assert_eq!(ticket["due_at"], Value::Null);
            assert_eq!(ticket["criteria"], json!([]));
        }
    }
}

#[tokio::test]
async fn an_older_file_follows_the_columns_the_board_has() {
    let dir = tempfile::tempdir().unwrap();
    let raw = old_board(
        3,
        vec![old_ticket(
            1,
            "shipped",
            &[("ideas", 1), ("build", 2), ("shipped", 4)],
        )],
    );
    std::fs::write(dir.path().join("board.json"), raw.to_string()).unwrap();
    let mut config = normalize(&json!({
        "columns": [{ "id": "ideas" }, { "id": "build" }, { "id": "shipped" }],
        "done_status": "build",
    }));
    config.data_path = dir.path().display().to_string();
    let cell = Arc::new(RwLock::new(config));
    let store = BoardStore::new(cell.clone());
    let ticket = store.read().await.unwrap().tickets["t1"].clone();
    assert_eq!(ticket.done_at, None, "build is done here, and it left it");

    // The configuration is put right before the first write: what the file says is read again.
    cell.write().unwrap().done_status = "shipped".into();
    let ticket = store.read().await.unwrap().tickets["t1"].clone();
    assert_eq!(
        ticket.started_at.as_deref(),
        Some("2026-11-02T09:00:00.000Z")
    );
    assert_eq!(ticket.done_at.as_deref(), Some("2026-11-04T09:00:00.000Z"));
}

#[tokio::test]
async fn a_file_cut_in_half_is_refused_and_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("board.json");
    let whole = old_board(3, vec![old_ticket(1, "done", &[("done", 6)])]).to_string();
    let half = &whole[..whole.len() / 2];
    std::fs::write(&file, half).unwrap();
    let store = store(dir.path());
    assert!(store.read().await.unwrap_err().contains("not valid JSON"));
    let error = store.update(|_, _| Ok(())).await.unwrap_err();
    let error = error.0.to_string();
    assert!(error.contains("not valid JSON"), "{error}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), half);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // The file comes back whole: the next read has it, nothing to restart.
    std::fs::write(&file, &whole).unwrap();
    assert_eq!(store.read().await.unwrap().tickets.len(), 1);
}

/// Put a field no worker knows in every object of a file.
fn salt(value: &mut Value, inside_change: bool) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                salt(
                    field,
                    matches!(name.as_str(), "from" | "to") || inside_change,
                );
            }
            // The maps by id, and the values a change records, are data, not records.
            let by_id = fields
                .values()
                .any(|field| field.get("created_at").is_some());
            if !by_id && !inside_change && !fields.is_empty() {
                fields.insert("from_tomorrow".into(), json!({ "kept": [1, null, "ü"] }));
            }
        }
        Value::Array(entries) => entries
            .iter_mut()
            .for_each(|entry| salt(entry, inside_change)),
        _ => {}
    }
}

fn count(value: &Value, name: &str) -> usize {
    match value {
        Value::Object(fields) => {
            usize::from(fields.contains_key(name))
                + fields
                    .values()
                    .map(|field| count(field, name))
                    .sum::<usize>()
        }
        Value::Array(entries) => entries.iter().map(|entry| count(entry, name)).sum(),
        _ => 0,
    }
}

#[tokio::test]
async fn no_write_loses_a_field_this_worker_does_not_know() {
    let at = "2026-11-01T09:00:00.000Z";
    let mut file = json!({
        "version": 4, "next_number": 3,
        "tickets": {
            "t1": {
                "id": "t1", "key": "KAN-1", "title": "One", "status": "todo", "priority": "low",
                "pills": [{ "icon": "clock", "text": "queued" }],
                "project_id": "p1", "milestone_ids": ["m1"], "created_at": at, "updated_at": at,
                "criteria": [{ "id": "k1", "text": "Works", "met": true, "proof": { "text": "12 tests" }, "by": "user", "at": at }],
                "comments": [
                    { "id": "c1", "ticket_id": "t1", "body": "?", "author": "tech-lead", "created_at": at,
                      "question": { "session_id": "s1", "question_id": "q1", "asked_at": 1, "questions": [{ "header": "Keys", "question": "How long?",
                          "options": [{ "label": "7 days", "description": "Short" }, { "label": "90 days", "description": "Long" }] }],
                          "about": { "ticket": "KAN-1", "blocks": ["KAN-1"], "class": "product", "why": "It is a choice" } } },
                    { "id": "c2", "ticket_id": "t1", "parent_id": "c1", "body": "7 days", "author": "user", "created_at": at,
                      "answer": { "answer_text": "7 days", "by": { "channel": "kanban", "user": "user" }, "outcome": "answered" } },
                ],
                "activity": [{ "id": "a1", "ticket_id": "t1", "seq": 1, "type": "ticket.updated", "actor": "user", "at": at,
                    "changes": [{ "field": "labels", "from": [], "to": ["x"] }] }],
            },
            "t2": { "id": "t2", "key": "KAN-2", "title": "Two", "status": "todo", "priority": "low", "created_at": at, "updated_at": at },
        },
        "projects": { "p1": { "id": "p1", "name": "Webhooks v2", "created_at": at, "updated_at": at } },
        "releases": { "r1": { "id": "r1", "name": "December", "created_at": at, "updated_at": at } },
        "milestones": { "m1": { "id": "m1", "project_id": "p1", "name": "Retry policy", "order": 1, "created_at": at, "updated_at": at } },
    });
    salt(&mut file, false);
    let put = count(&file, "from_tomorrow");
    assert_eq!(put, 20, "one in each kind of record");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("board.json"), file.to_string()).unwrap();
    let store = store(dir.path());
    store
        .update(|board, _| {
            let patch = UpdatePatch {
                title: Some("One, renamed".into()),
                status: Some("done".into()),
                criteria: Some(vec![CriterionInput::Text("Works".into())]),
                add_labels: Some(strs(&["y"])),
                ..UpdatePatch::default()
            };
            update_ticket(
                board,
                "KAN-1",
                &patch,
                "user",
                &context(),
                "2026-12-01T00:00:00.000Z",
            )?;
            let fields = MilestoneFields {
                description: Some("Again after a while".into()),
                ..MilestoneFields::default()
            };
            let at = "2026-12-01T00:00:00.000Z";
            Ok(milestones::update(board, "m1", None, &fields, None, at)?)
        })
        .await
        .unwrap();
    let written = on_disk(dir.path());
    assert_eq!(written["tickets"]["t1"]["title"], "One, renamed");
    assert_eq!(
        written["milestones"]["m1"]["description"],
        "Again after a while"
    );
    assert_eq!(count(&written, "from_tomorrow"), put, "{written:#}");
}

#[tokio::test]
async fn a_refused_write_changes_nothing_in_memory_and_two_at_once_both_land() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store(dir.path()));
    store
        .update(|board, _| {
            Ok(create_ticket(
                board,
                &CreateTicketInput {
                    title: "One".into(),
                    ..CreateTicketInput::default()
                },
                &context(),
                "2026-12-01T00:00:00.000Z",
            )?)
        })
        .await
        .unwrap();
    store
        .update(|board, _| {
            board.tickets.values_mut().next().unwrap().title = "Lost".into();
            Err::<(), _>("refused after a change".to_string().into())
        })
        .await
        .unwrap_err();
    let board = store.read().await.unwrap();
    assert_eq!(board.tickets.values().next().unwrap().title, "One");

    // Many writers and readers at once: every write is there, in the file too.
    let mut tasks = Vec::new();
    for n in 0..20 {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            store.read().await.unwrap();
            store
                .update(move |board, _| {
                    let id = board.tickets.keys().next().unwrap().clone();
                    board
                        .tickets
                        .get_mut(&id)
                        .unwrap()
                        .labels
                        .push(n.to_string());
                    Ok(())
                })
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let labels = |board: &Board| board.tickets.values().next().unwrap().labels.len();
    assert_eq!(labels(&store.read().await.unwrap()), 20);
    let config = KanbanConfig::default();
    let file = read_board(&dir.path().join("board.json"), &config)
        .await
        .unwrap();
    assert_eq!(labels(&file), 20);
}

#[tokio::test]
async fn an_edit_of_the_file_by_hand_is_seen_by_the_next_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let file = dir.path().join("board.json");
    for number in [1, 2, 3] {
        let tickets = (1..=number).map(|n| old_ticket(n, "todo", &[])).collect();
        std::fs::write(&file, old_board(4, tickets).to_string()).unwrap();
        assert_eq!(store.read().await.unwrap().tickets.len(), number as usize);
        assert_eq!(store.read().await.unwrap().tickets.len(), number as usize);
    }
    std::fs::remove_file(&file).unwrap();
    assert_eq!(store.read().await.unwrap().tickets.len(), 0);
}

/* ── the dates of a ticket's work ─────────────────────────────────────── */

#[test]
fn started_is_the_first_start_and_done_goes_when_the_ticket_leaves_done() {
    let mut env = Env::new();
    env.ticket("One", "backlog", None, &[]);
    let dates = |env: &Env| {
        let ticket = env.get("KAN-1");
        (ticket.started_at.clone(), ticket.done_at.clone())
    };
    assert_eq!(dates(&env), (None, None));
    let move_to = |env: &mut Env, status: &str| {
        let at = env.at();
        move_ticket(&mut env.board, "KAN-1", status, None, None, &context(), &at).unwrap();
        at
    };
    let started = move_to(&mut env, "in_progress");
    assert_eq!(dates(&env), (Some(started.clone()), None));
    let first = move_to(&mut env, "done");
    assert_eq!(dates(&env), (Some(started.clone()), Some(first.clone())));

    // An edit while it is done keeps the day it was done.
    env.update(
        "KAN-1",
        UpdatePatch {
            title: Some("Uno".into()),
            ..UpdatePatch::default()
        },
    )
    .unwrap();
    assert_eq!(dates(&env).1, Some(first));
    move_to(&mut env, "todo");
    assert_eq!(dates(&env), (Some(started.clone()), None));

    // By an update as by a move; and canceled is not done.
    let patch = |status: &str| UpdatePatch {
        status: Some(status.into()),
        ..UpdatePatch::default()
    };
    env.update("KAN-1", patch("done")).unwrap();
    assert_eq!(
        dates(&env),
        (
            Some(started.clone()),
            Some(env.get("KAN-1").updated_at.clone())
        )
    );
    env.update("KAN-1", patch("canceled")).unwrap();
    assert_eq!(dates(&env), (Some(started), None));

    // Created in the middle of the board.
    let ticket = env.ticket("Two", "done", None, &[]);
    assert_eq!(ticket.started_at, Some(ticket.created_at.clone()));
    assert_eq!(ticket.done_at, Some(ticket.created_at));
}

#[test]
fn a_due_day_is_a_real_one() {
    let mut env = Env::new();
    env.ticket("One", "todo", None, &[]);
    let due = |day: Option<&str>| UpdatePatch {
        due_at: Some(day.map(String::from)),
        ..UpdatePatch::default()
    };
    env.update("KAN-1", due(Some(" 2026-12-18 "))).unwrap();
    assert_eq!(env.get("KAN-1").due_at.as_deref(), Some("2026-12-18"));
    assert_eq!(env.last("KAN-1"), ["due_at ->2026-12-18"]);
    for wrong in [
        "2026-02-30",
        "18/12/2026",
        "2026-12-18T00:00:00Z",
        "tomorrow",
        "26-1-1",
    ] {
        let error = env.update("KAN-1", due(Some(wrong))).unwrap_err();
        assert!(
            error.contains("due_at must be a date as YYYY-MM-DD"),
            "{error}"
        );
    }
    env.update("KAN-1", due(None)).unwrap();
    assert_eq!(env.get("KAN-1").due_at, None);
}

/* ── a ticket's milestones (M1, M2, M6) ───────────────────────────────── */

#[test]
fn a_ticket_is_only_in_milestones_of_its_own_project() {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Retry policy");
    let signed = env.milestone("Webhooks v2", "Signed payloads");
    env.milestone("Search v2", "Index");
    env.ticket("Loose", "todo", None, &[]);
    env.ticket(
        "Filed",
        "todo",
        Some("Webhooks v2"),
        &["signed payloads", "Retry policy", "Retry policy"],
    );

    // Twice is once, and they are in the order of the project.
    assert_eq!(env.of("KAN-2"), ["Retry policy", "Signed payloads"]);

    // Without a project, the ticket gets the milestone's, with a line for each.
    let updated = env.add("KAN-1", &[&signed]).unwrap();
    assert_eq!(updated.ticket.project_id, env.get("KAN-2").project_id);
    assert_eq!(
        env.last("KAN-1"),
        ["project ->Webhooks v2", "milestone ->Signed payloads"]
    );

    // One of another project is refused, with both names, and nothing changes.
    let before = env.get("KAN-1").clone();
    let error = env.add("KAN-1", &["Index"]).unwrap_err();
    assert!(error.starts_with(OTHER_PROJECT), "{error}");
    assert!(
        error.contains("Search v2") && error.contains("Webhooks v2"),
        "{error}"
    );
    assert!(error.contains("KAN-1"), "{error}");
    assert_eq!(*env.get("KAN-1"), before);
    let error = env
        .try_ticket("New", "todo", Some("Search v2"), &["Signed payloads"])
        .unwrap_err();
    assert!(
        error.starts_with(OTHER_PROJECT) && error.contains("\"New\""),
        "{error}"
    );
    let error = env
        .try_ticket("New", "todo", None, &["Index", "Signed payloads"])
        .unwrap_err();
    assert!(error.starts_with(OTHER_PROJECT), "{error}");

    // A name nobody has lists the ones there are.
    let error = env.add("KAN-1", &["Launch"]).unwrap_err();
    assert!(error.contains("milestone not found: Launch"), "{error}");
    assert!(error.contains("Retry policy, Signed payloads"), "{error}");
}

#[test]
fn a_ticket_that_changes_project_leaves_its_milestones() {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Retry policy");
    env.milestone("Webhooks v2", "Signed payloads");
    env.milestone("Search v2", "Index");
    env.ticket("One", "todo", None, &["Retry policy", "Signed payloads"]);
    let to = |project: Option<&str>, add: &[&str]| UpdatePatch {
        project: Some(project.map(String::from)),
        add_milestones: Some(strs(add)),
        ..UpdatePatch::default()
    };
    let moved = env
        .update("KAN-1", to(Some("Search v2"), &["Index"]))
        .unwrap();
    let left: Vec<&str> = moved
        .left_milestones
        .iter()
        .map(|step| step.name.as_str())
        .collect();
    assert_eq!(left, ["Retry policy", "Signed payloads"]);
    assert_eq!(env.of("KAN-1"), ["Index"]);
    assert_eq!(
        env.last("KAN-1"),
        [
            "project Webhooks v2>Search v2",
            "milestone Retry policy>-",
            "milestone Signed payloads>-",
            "milestone ->Index"
        ]
    );
    let moved = env.update("KAN-1", to(None, &[])).unwrap();
    assert_eq!(moved.left_milestones[0].name, "Index");
    assert_eq!(env.get("KAN-1").project_id, None);
    assert!(env.get("KAN-1").milestone_ids.is_empty());

    // By a label turned into a project too.
    env.ticket("Two", "todo", None, &["Retry policy"]);
    env.update(
        "KAN-2",
        UpdatePatch {
            add_labels: Some(strs(&["docs"])),
            ..UpdatePatch::default()
        },
    )
    .unwrap();
    let convert = ConvertInput {
        label: "docs".into(),
        into: ConvertInto::Project,
        id: None,
        name: Some("Docs site".into()),
        project: None,
        description: None,
        target_at: None,
        replace: true,
        remove_label: false,
        mark_released_if_done: false,
        actor: None,
    };
    let at = env.at();
    let planned = plan::plan_convert(&env.board, &convert).unwrap();
    plan::apply_convert(&mut env.board, &planned, &convert, &context(), &at);
    assert!(env.get("KAN-2").milestone_ids.is_empty());
    assert_eq!(
        env.last("KAN-2"),
        ["project Webhooks v2>Docs site", "milestone Retry policy>-"]
    );
}

/* ── a label turned into a milestone ──────────────────────────────────── */

fn into_milestone(label: &str, name: Option<&str>, project: Option<&str>) -> ConvertInput {
    ConvertInput {
        label: label.into(),
        into: ConvertInto::Milestone,
        id: None,
        name: name.map(String::from),
        project: project.map(String::from),
        description: None,
        target_at: None,
        replace: false,
        remove_label: false,
        mark_released_if_done: false,
        actor: None,
    }
}

/// What `kanban::label::convert` does under the store lock.
fn convert(env: &mut Env, input: &ConvertInput) -> Result<(Buckets, Converted), String> {
    let at = env.at();
    let planned = plan::plan_convert(&env.board, input)?;
    let buckets = planned.buckets(&env.board);
    let converted = plan::apply_convert(&mut env.board, &planned, input, &context(), &at);
    Ok((buckets, converted))
}

fn step_of(converted: &Converted) -> &MilestoneView {
    match &converted.entity {
        EntityView::Milestone(view) => view,
        other => panic!("a milestone was expected, not {other:?}"),
    }
}

/// Six tickets, the first five labelled `retry`: in no project, in the project,
/// in another milestone of it, in another project's milestone, deleted.
fn labelled_board() -> Env {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Signed payloads");
    env.milestone("Search v2", "Index");
    env.ticket("Loose", "todo", None, &[]);
    env.ticket("Ours", "done", Some("Webhooks v2"), &[]);
    env.ticket("Two steps", "in_progress", None, &["Signed payloads"]);
    env.ticket("Theirs", "todo", None, &["Index"]);
    env.ticket("Gone", "todo", Some("Webhooks v2"), &[]);
    env.ticket("Not labelled", "todo", Some("Webhooks v2"), &[]);
    for key in ["KAN-1", "KAN-2", "KAN-3", "KAN-4", "KAN-5"] {
        env.update(
            key,
            UpdatePatch {
                add_labels: Some(strs(&["Retry"])),
                ..UpdatePatch::default()
            },
        )
        .unwrap();
    }
    let at = env.at();
    delete_ticket(&mut env.board, "KAN-5", "user", &at).unwrap();
    env
}

#[test]
fn a_label_becomes_a_milestone_of_a_project() {
    let mut env = labelled_board();
    let input = ConvertInput {
        description: Some(" three tries ".into()),
        target_at: Some("2026-12-18".into()),
        remove_label: true,
        ..into_milestone("retry", Some(" Retry policy "), Some("webhooks v2"))
    };
    let (buckets, converted) = convert(&mut env, &input).unwrap();
    assert_eq!(buckets.added, strs(&["KAN-1", "KAN-2", "KAN-3"]));
    assert_eq!(buckets.in_other, strs(&["KAN-4"]), "in another project");
    assert_eq!(buckets.deleted, strs(&["KAN-5"]));
    assert!(buckets.already_here.is_empty());
    assert!(converted.created);
    assert_eq!(converted.changed.len(), 3);

    let step = step_of(&converted);
    assert_eq!(step.milestone.name, "Retry policy");
    assert_eq!(step.milestone.description, "three tries");
    assert_eq!(step.milestone.target_at.as_deref(), Some("2026-12-18"));
    assert_eq!(step.milestone.source_label.as_deref(), Some("retry"));
    assert_eq!(step.milestone.order, 2, "after the ones there are");
    assert_eq!((step.counts.done, step.counts.total), (1, 3));

    // In both, and in the milestone's project.
    assert_eq!(env.of("KAN-1"), ["Retry policy"]);
    assert_eq!(env.of("KAN-3"), ["Signed payloads", "Retry policy"]);
    assert_eq!(
        env.last("KAN-1"),
        [
            "project ->Webhooks v2",
            "milestone ->Retry policy",
            "labels ->-"
        ]
    );
    assert_eq!(env.of("KAN-4"), ["Index"], "kept where it was");
    assert_eq!(env.get("KAN-4").labels, ["Retry"]);
    assert!(env.get("KAN-5").milestone_ids.is_empty());
    assert!(env.of("KAN-6").is_empty(), "not labelled");
}

#[test]
fn a_label_goes_into_an_existing_milestone_once() {
    let mut env = labelled_board();
    let input = ConvertInput {
        replace: true,
        ..into_milestone("retry", Some("signed PAYLOADS"), Some("Webhooks v2"))
    };
    let (buckets, converted) = convert(&mut env, &input).unwrap();
    assert!(!converted.created);
    assert_eq!(buckets.already_here, strs(&["KAN-3"]));
    assert_eq!(buckets.in_other, strs(&["KAN-4"]));
    assert_eq!(converted.changed.len(), 3);
    assert_eq!(step_of(&converted).milestone.source_label, None);
    // The one of another project changes project, and leaves its milestones.
    assert_eq!(env.of("KAN-4"), ["Signed payloads"]);
    assert_eq!(
        env.last("KAN-4"),
        [
            "project Search v2>Webhooks v2",
            "milestone Index>-",
            "milestone ->Signed payloads"
        ]
    );

    let (buckets, again) = convert(&mut env, &input).unwrap();
    assert!(buckets.added.is_empty() && buckets.in_other.is_empty());
    assert!(again.changed.is_empty(), "the second time adds nothing");

    // By its id, no project is needed; by its name neither, when one has it.
    for reference in [step_of(&again).milestone.id.as_str(), "Signed payloads"] {
        let input = ConvertInput {
            id: Some(reference.into()),
            ..into_milestone("retry", None, None)
        };
        let planned = plan::plan_convert(&env.board, &input).unwrap();
        assert_eq!(planned.buckets(&env.board).already_here.len(), 4);
    }
}

#[test]
fn a_label_is_refused_a_milestone_it_cannot_have() {
    let mut env = labelled_board();
    let at = env.at();
    plan::set_project_archived(&mut env.board, "Search v2", true, &context(), &at).unwrap();
    let index = milestones::named(&env.board, "Index", None)
        .unwrap()
        .id
        .clone();
    for (input, expected) in [
        (into_milestone("retry", None, None), "pass id"),
        (
            into_milestone("retry", Some("Retry policy"), None),
            "a milestone is a step of a project: pass the project (id or name) Retry policy is in",
        ),
        (
            into_milestone("retry", Some("Retry policy"), Some("Docs")),
            "project not found: Docs",
        ),
        (
            into_milestone("retry", Some("Crawler"), Some("Search v2")),
            "project Search v2 is archived",
        ),
        (
            into_milestone("retry", Some("Index"), Some("Search v2")),
            "project Search v2 is archived",
        ),
        (
            into_milestone("retry", Some(&index), Some("Webhooks v2")),
            "is the id of another milestone",
        ),
        (
            ConvertInput {
                id: Some("Index".into()),
                ..into_milestone("retry", None, Some("Webhooks v2"))
            },
            OTHER_PROJECT,
        ),
        (
            ConvertInput {
                target_at: Some("Friday".into()),
                ..into_milestone("retry", Some("Retry policy"), Some("Webhooks v2"))
            },
            "YYYY-MM-DD",
        ),
    ] {
        let before = env.board.clone();
        let error = convert(&mut env, &input).unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
        assert_eq!(env.board.milestones, before.milestones);
        assert_eq!(env.board.tickets, before.tickets);
    }
}

#[test]
fn the_set_and_its_edits_are_applied_in_order() {
    let mut env = Env::new();
    for name in ["A", "B", "C"] {
        env.milestone("Webhooks v2", name);
    }
    env.ticket("One", "todo", None, &["A"]);
    env.update(
        "KAN-1",
        UpdatePatch {
            milestones: Some(strs(&["A", "B"])),
            remove_milestones: Some(strs(&["A"])),
            add_milestones: Some(strs(&["C"])),
            ..UpdatePatch::default()
        },
    )
    .unwrap();
    assert_eq!(env.of("KAN-1"), ["B", "C"], "the set, then out, then in");
    assert_eq!(
        env.last("KAN-1"),
        ["milestone A>-", "milestone ->B", "milestone ->C"]
    );
    let writes = env.get("KAN-1").activity.len();
    env.add("KAN-1", &["B"]).unwrap();
    assert_eq!(
        env.get("KAN-1").activity.len(),
        writes,
        "already in: nothing to say"
    );
    env.update(
        "KAN-1",
        UpdatePatch {
            milestones: Some(vec![]),
            ..UpdatePatch::default()
        },
    )
    .unwrap();
    assert!(env.of("KAN-1").is_empty());
}

#[test]
fn subtasks_join_only_when_asked_and_all_or_none() {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Signed payloads");
    env.ticket("Parent", "todo", Some("Webhooks v2"), &[]);
    env.ticket("Child", "todo", None, &[]);
    env.ticket("Elsewhere", "todo", Some("Search v2"), &[]);
    env.ticket("Deleted", "todo", None, &[]);
    for key in ["KAN-2", "KAN-3", "KAN-4"] {
        env.update(
            key,
            UpdatePatch {
                parent: Some(Some("KAN-1".into())),
                ..UpdatePatch::default()
            },
        )
        .unwrap();
    }
    let at = env.at();
    delete_ticket(&mut env.board, "KAN-4", "user", &at);
    env.add("KAN-1", &["Signed payloads"]).unwrap();
    assert!(
        env.of("KAN-2").is_empty(),
        "a subtask is in what it is put in itself"
    );

    let with_subtasks = UpdatePatch {
        add_subtasks: true,
        ..UpdatePatch::default()
    };
    let error = env.update("KAN-1", with_subtasks.clone()).unwrap_err();
    assert!(
        error.starts_with(OTHER_PROJECT) && error.contains("KAN-3"),
        "{error}"
    );
    assert!(env.of("KAN-2").is_empty(), "none of them, when one can't");

    env.update(
        "KAN-3",
        UpdatePatch {
            parent: Some(None),
            ..UpdatePatch::default()
        },
    )
    .unwrap();
    let updated = env.update("KAN-1", with_subtasks).unwrap();
    assert_eq!(updated.related, [env.get("KAN-2").id.clone()]);
    // The parent is as it was: the event is the subtask's, and the same again is told to nobody.
    let told = |env: &Env, result: UpdateResult| -> Vec<String> {
        let (before, after) = (Some(result.ticket.clone()), Some(result.ticket));
        let related = &result.related;
        ticket_outcome(&env.board, &context(), before, after, related)
            .tickets
            .iter()
            .map(|view| view.ticket.key.clone())
            .collect()
    };
    assert_eq!(told(&env, updated), ["KAN-2"]);
    let again = UpdatePatch {
        add_subtasks: true,
        ..UpdatePatch::default()
    };
    let again = env.update("KAN-1", again).unwrap();
    assert!(told(&env, again).is_empty());
    assert_eq!(env.of("KAN-2"), ["Signed payloads"]);
    assert_eq!(env.view("Signed payloads").counts.total, 2);
    assert!(env.of("KAN-4").is_empty());
}

/* ── order, names, state ──────────────────────────────────────────────── */

#[test]
fn milestones_keep_places_one_to_n() {
    let mut env = Env::new();
    let make = |env: &mut Env, name: &str, after: Option<Option<&str>>| {
        env.try_milestone("Webhooks v2", name, None, after).unwrap()
    };
    make(&mut env, "B", None);
    make(&mut env, "D", None);
    make(&mut env, "A", Some(None));
    make(&mut env, "C", Some(Some("b")));
    env.milestone("Search v2", "Other");
    assert_eq!(env.names("Webhooks v2"), ["A", "B", "C", "D"]);
    let place = |env: &mut Env, name: &str, order: u64| {
        let at = env.at();
        let fields = MilestoneFields::default();
        milestones::update(
            &mut env.board,
            name,
            Some("Webhooks v2"),
            &fields,
            Some(order),
            &at,
        )
        .unwrap();
    };
    place(&mut env, "D", 2);
    assert_eq!(env.names("Webhooks v2"), ["A", "D", "B", "C"]);
    place(&mut env, "A", 99);
    assert_eq!(env.names("Webhooks v2"), ["D", "B", "C", "A"]);
    place(&mut env, "A", 0);
    assert_eq!(env.names("Webhooks v2"), ["A", "D", "B", "C"]);
    let at = env.at();
    milestones::delete(&mut env.board, "D", Some("Webhooks v2"), "user", &at).unwrap();
    assert_eq!(env.names("Webhooks v2"), ["A", "B", "C"]);
    assert_eq!(env.names("Search v2"), ["Other"]);
    let error = env
        .try_milestone("Webhooks v2", "E", None, Some(Some("Other")))
        .unwrap_err();
    assert!(error.starts_with(OTHER_PROJECT), "{error}");
}

#[test]
fn a_name_is_one_in_its_project_and_a_name_two_projects_have_needs_the_project() {
    let mut env = Env::new();
    let long = "Payloads signed with the new key, verified by both SDKs, documented and announced everywhere";
    let first = env.milestone("Webhooks v2", long);
    env.milestone("Webhooks v2", "إطلاق النسخة");
    let error = env
        .try_milestone(
            "Webhooks v2",
            &format!(" {} ", long.to_uppercase()),
            None,
            None,
        )
        .unwrap_err();
    assert!(
        error.contains("Webhooks v2 already has a milestone named"),
        "{error}"
    );
    let error = env
        .try_milestone("Search v2", &first, None, None)
        .unwrap_err();
    assert!(error.contains("is the id of another milestone"), "{error}");
    for blank in ["", "  \n"] {
        assert!(env.try_milestone("Search v2", blank, None, None).is_err());
    }
    env.milestone("Search v2", long);

    let error = milestones::named(&env.board, long, None).unwrap_err();
    assert!(
        error.contains("2 projects have a milestone named"),
        "{error}"
    );
    assert!(error.contains("Webhooks v2, Search v2"), "{error}");
    assert_eq!(
        milestones::named(&env.board, &first, None).unwrap().id,
        first
    );
    let found = milestones::named(&env.board, long, Some("Webhooks v2")).unwrap();
    assert_eq!(found.id, first);
    assert!(milestones::named(&env.board, "إطلاق النسخة", None).is_ok());
    for blank in ["", " "] {
        assert!(milestones::named(&env.board, blank, None).is_err());
    }
}

#[test]
fn a_milestone_says_it_in_a_few_words() {
    let mut env = Env::new();
    let long = "é".repeat(milestones::MAX_NAME_CHARS + 1);
    let error = env
        .try_milestone("Webhooks v2", &long, None, None)
        .unwrap_err();
    assert!(
        error.contains("at most 120 characters, got 121") && error.contains("in its description"),
        "{error}"
    );
    let id = env.milestone("Webhooks v2", &long[2..]);
    let fields = MilestoneFields {
        description: Some("x".repeat(milestones::MAX_DESCRIPTION_CHARS + 1)),
        ..MilestoneFields::default()
    };
    let at = env.at();
    let error = milestones::update(&mut env.board, &id, None, &fields, None, &at).unwrap_err();
    assert!(
        error.contains("at most 20000 characters, got 20001"),
        "{error}"
    );
    let input = ConvertInput {
        description: fields.description,
        ..into_milestone("retry", Some("Retry policy"), Some("Webhooks v2"))
    };
    let error = convert(&mut env, &input).unwrap_err();
    assert!(error.contains("at most 20000 characters"), "{error}");
    assert_eq!(env.names("Webhooks v2").len(), 1);
}

#[test]
fn the_dates_of_a_milestone_are_checked() {
    let mut env = Env::new();
    let id = env
        .try_milestone("Webhooks v2", "GA", Some("2027-01-05"), None)
        .unwrap();
    assert!(
        env.try_milestone("Webhooks v2", "X", Some("soon"), None)
            .is_err()
    );
    let start = |env: &mut Env, day: Option<&str>| {
        let at = env.at();
        let fields = MilestoneFields {
            start_at: Some(day.map(String::from)),
            ..MilestoneFields::default()
        };
        milestones::update(&mut env.board, &id, None, &fields, None, &at)
    };
    let error = start(&mut env, Some("2027-01-06")).unwrap_err();
    assert!(
        error.contains("start_at 2027-01-06 is after target_at 2027-01-05"),
        "{error}"
    );
    start(&mut env, Some("2027-01-05")).unwrap();
    start(&mut env, None).unwrap();
    assert_eq!(env.board.milestones[&id].start_at, None);
}

#[test]
fn counts_and_state_follow_the_live_tickets() {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Empty");
    env.milestone("Webhooks v2", "Signed");
    let state = |env: &Env| {
        let view = env.view("Signed");
        (view.state, view.counts.total)
    };
    assert_eq!(env.view("Empty").state, MilestoneState::Planned);
    env.ticket("One", "todo", None, &["Signed"]);
    env.ticket("Two", "backlog", None, &["Signed"]);
    env.ticket("Three", "canceled", None, &["Signed"]);
    env.ticket("Four", "done", None, &["Signed"]);
    let at = env.at();
    delete_ticket(&mut env.board, "KAN-4", "user", &at);
    assert_eq!(
        state(&env),
        (MilestoneState::Planned, 2),
        "canceled and deleted ones don't count"
    );
    let status = |env: &mut Env, key: &str, status: &str| {
        env.update(
            key,
            UpdatePatch {
                status: Some(status.into()),
                ..UpdatePatch::default()
            },
        )
        .unwrap();
    };
    status(&mut env, "KAN-1", "in_review");
    assert_eq!(state(&env), (MilestoneState::Active, 2));
    let counts = env.view("Signed").counts;
    assert_eq!(
        (counts.review, counts.todo, counts.done, counts.doing),
        (1, 1, 0, 0)
    );
    status(&mut env, "KAN-1", "done");
    assert_eq!(state(&env).0, MilestoneState::Active);
    status(&mut env, "KAN-2", "canceled");
    assert_eq!(
        state(&env),
        (MilestoneState::Ready, 1),
        "one done, the rest given up"
    );
    env.complete("Signed", None).unwrap();
    assert_eq!(state(&env).0, MilestoneState::Completed);

    // A ticket that comes back leaves it completed, and says so.
    status(&mut env, "KAN-2", "todo");
    let view = env.view("Signed");
    assert_eq!((view.state, view.reopened), (MilestoneState::Completed, 1));
}

/* ── completing, deleting (M5, M7) ────────────────────────────────────── */

#[test]
fn completing_asks_where_the_open_tickets_go() {
    let mut env = Env::new();
    for name in ["Signed", "Audit", "GA"] {
        env.milestone("Webhooks v2", name);
    }
    env.milestone("Search v2", "Index");
    env.ticket("Done", "done", None, &["Signed"]);
    env.ticket("Open", "todo", None, &["Signed"]);
    env.ticket("In both", "in_review", None, &["Signed", "Audit"]);
    env.ticket("Canceled", "canceled", None, &["Signed"]);

    let error = env.complete("Signed", None).unwrap_err();
    assert!(
        error.contains("2 tickets are not done; choose where they go"),
        "{error}"
    );
    assert_eq!(env.view("Signed").state, MilestoneState::Active);
    for (target, words) in [
        ("Signed", "into Signed itself"),
        ("Index", "is a milestone of Search v2"),
        ("Nowhere", "milestone not found"),
    ] {
        let error = env.complete("Signed", Some(Some(target))).unwrap_err();
        assert!(error.contains(words), "{error}");
    }
    env.complete("GA", None).unwrap();
    let error = env.complete("Signed", Some(Some("GA"))).unwrap_err();
    assert!(error.contains("GA is already completed"), "{error}");

    let moved = env.complete("Signed", Some(Some("Audit"))).unwrap();
    assert_eq!(
        moved,
        [env.get("KAN-2").id.clone(), env.get("KAN-3").id.clone()]
    );
    assert_eq!(env.of("KAN-1"), ["Signed"]);
    assert_eq!(env.of("KAN-2"), ["Audit"]);
    assert_eq!(
        env.last("KAN-2"),
        ["milestone Signed>-", "milestone ->Audit"]
    );
    assert_eq!(env.of("KAN-3"), ["Audit"], "it was there already");
    assert_eq!(env.last("KAN-3"), ["milestone Signed>-"]);
    assert_eq!(env.of("KAN-4"), ["Signed"]);
    let view = env.view("Signed");
    assert_eq!(view.milestone.completed_by.as_deref(), Some("user"));
    assert_eq!((view.counts.total, view.reopened), (1, 0));
    assert!(
        env.complete("Signed", None)
            .unwrap_err()
            .contains("already completed")
    );

    // To none at all.
    let moved = env.complete("Audit", Some(None)).unwrap();
    assert_eq!(moved.len(), 2);
    assert!(env.of("KAN-2").is_empty());
    assert!(
        env.get("KAN-2").project_id.is_some(),
        "it stays in the project"
    );

    // Reopened, it is empty of what left it.
    let at = env.at();
    milestones::reopen(&mut env.board, "Audit", Some("Webhooks v2"), &at).unwrap();
    let view = env.view("Audit");
    assert_eq!(view.state, MilestoneState::Planned);
    assert_eq!(
        (view.milestone.completed_at, view.milestone.completed_by),
        (None, None)
    );
}

#[test]
fn deleting_takes_every_ticket_out_even_a_deleted_one() {
    let mut env = Env::new();
    let id = env.milestone("Webhooks v2", "Signed");
    env.milestone("Webhooks v2", "GA");
    env.ticket("One", "todo", None, &["Signed", "GA"]);
    env.ticket("Two", "todo", None, &["Signed"]);
    let at = env.at();
    delete_ticket(&mut env.board, "KAN-2", "user", &at);
    env.complete("Signed", Some(Some("GA"))).unwrap();
    let delete = |env: &mut Env| {
        let at = env.at();
        milestones::delete(&mut env.board, &id, None, "user", &at)
    };
    assert!(
        delete(&mut env)
            .unwrap_err()
            .contains("reopen it before deleting it")
    );
    let at = env.at();
    milestones::reopen(&mut env.board, &id, None, &at).unwrap();
    env.add("KAN-1", &["Signed"]).unwrap();
    let (_, tickets) = delete(&mut env).unwrap();
    assert_eq!(
        tickets,
        [env.get("KAN-1").id.clone()],
        "only the live ones are told"
    );
    assert_eq!(env.of("KAN-1"), ["GA"]);
    assert_eq!(env.last("KAN-1"), ["milestone Signed>-"]);
    assert!(
        env.board.milestones[&id].deleted_at.is_some(),
        "the row stays"
    );
    assert_eq!(env.names("Webhooks v2"), ["GA"]);
    assert!(delete(&mut env).unwrap_err().contains("was deleted"));

    // The deleted ticket comes back in no milestone, and the name is free again.
    let at = env.at();
    restore_ticket(&mut env.board, "KAN-2", "user", &at).unwrap();
    assert!(env.get("KAN-2").milestone_ids.is_empty());
    env.milestone("Webhooks v2", "Signed");
}

#[test]
fn an_archived_project_keeps_its_milestones_to_read() {
    let mut env = Env::new();
    env.milestone("Webhooks v2", "Signed");
    env.milestone("Search v2", "Index");
    let project = find_project(&env.board, "Webhooks v2").unwrap().id.clone();
    let at = env.at();
    plan::set_project_archived(&mut env.board, "Webhooks v2", true, &context(), &at).unwrap();
    let names = |found: Vec<&Milestone>| -> Vec<String> {
        found
            .into_iter()
            .map(|milestone| milestone.name.clone())
            .collect()
    };
    assert_eq!(names(milestones::list(&env.board, None, true)), ["Index"]);
    assert_eq!(
        names(milestones::list(&env.board, Some(&project), true)),
        ["Signed"]
    );
    let error = env
        .try_milestone("Webhooks v2", "GA", None, None)
        .unwrap_err();
    assert!(error.contains("archived"), "{error}");
    let error = env
        .try_ticket("New", "todo", None, &["Signed"])
        .unwrap_err();
    assert!(error.contains("project Webhooks v2 is archived"), "{error}");
}

#[test]
fn the_permissions_leave_completing_to_a_person() {
    let yaml =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("iii-permissions.yaml"))
            .unwrap();
    for id in iii_kanban::functions::FUNCTION_IDS {
        let group = id.starts_with("kanban::team::") && yaml.contains("- '!kanban::team::*'");
        assert!(group || yaml.contains(id), "{id} has a rule");
    }
    for person in ["complete", "reopen", "delete"] {
        assert!(yaml.contains(&format!("- '!kanban::milestone::{person}'")));
    }
    for agent in ["list", "get", "create", "update"] {
        assert!(yaml.contains(&format!("  - kanban::milestone::{agent}\n")));
    }
    assert!(PERSON_ONLY.starts_with("MILESTONE_"));
    assert_eq!(context().stages().of("in_review"), Stage::Review);
}
