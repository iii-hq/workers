//! `kanban::project::options` and `kanban::milestone::options`, what the form
//! of a widget offers, on the world of the approved boards.

mod world;

use std::path::Path;

use chrono::{DateTime, Utc};
use iii_kanban::board::BoardContext;
use iii_kanban::choices::{self, ANY, Choice};
use iii_kanban::config::KanbanConfig;
use iii_kanban::days::{Calendar, instant, zone};
use iii_kanban::overview::{Overview, OverviewInput, overview};
use iii_kanban::store::Board;
use iii_kanban::working::{Moment, Sessions, who_works};
use serde_json::{Value, json};
use world::boards;

const AT: &str = "2026-12-15T14:26:00.000Z";

fn now() -> DateTime<Utc> {
    instant(AT).unwrap()
}

/// What the two functions read.
fn read(board: &Board, config: &KanbanConfig) -> Overview {
    let context = BoardContext::from(config);
    let moment = Moment {
        calendar: Calendar::new(now(), zone(None).unwrap()),
        workers: who_works(board, &context, &Sessions::default()),
        person: Default::default(),
    };
    overview(board, config, &OverviewInput::default(), &moment).unwrap()
}

fn projects(board: &Board) -> Vec<Choice> {
    choices::projects(&read(board, &boards::config())).options
}

fn milestones(board: &Board) -> Vec<Choice> {
    choices::milestones(&read(board, &boards::config())).options
}

/// The board of the approved screens, changed.
fn board(change: impl FnOnce(&mut Value)) -> Board {
    let mut value = serde_json::to_value(boards::board(now())).unwrap();
    change(&mut value);
    serde_json::from_value(value).unwrap()
}

fn project(id: &str, name: &str, lead: &str, created_at: &str) -> Value {
    json!({ "id": id, "name": name, "description": "", "lead": lead, "color": null, "created_at": created_at, "updated_at": AT })
}

fn milestone(id: &str, project: &str, name: &str, order: usize, due: Option<&str>) -> Value {
    json!({
        "id": id, "project_id": project, "name": name, "description": "", "order": order,
        "start_at": null, "target_at": due, "completed_at": null, "completed_by": null,
        "created_at": AT, "updated_at": AT,
    })
}

fn labels(choices: &[Choice]) -> Vec<&str> {
    choices.iter().map(|choice| choice.label.as_str()).collect()
}

fn values(choices: &[Choice]) -> Vec<&str> {
    choices.iter().map(|choice| choice.value.as_str()).collect()
}

#[test]
fn any_is_first_then_every_project_with_how_much_of_it_is_done() {
    let board = board(|_| {});
    let found = projects(&board);
    assert_eq!(
        serde_json::to_value(&found[..2]).unwrap(),
        json!([
            { "value": "any", "label": "Every project" },
            { "value": "webhooks", "label": "Webhooks v2", "detail": "24 of 44 done" },
        ])
    );
    // The same projects in the same order, and the same numbers, as what the widgets show.
    let shown = read(&board, &boards::config());
    assert_eq!(found.len(), shown.projects.len() + 1);
    for (choice, project) in found[1..].iter().zip(&shown.projects) {
        assert_eq!(choice.value, project.id);
        let counts = format!("{} of {} done", project.counts.done, project.counts.total);
        assert_eq!(choice.detail.as_deref(), Some(counts.as_str()));
    }
}

#[test]
fn the_open_milestones_stand_by_project_and_place() {
    let found = milestones(&board(|_| {}));
    assert_eq!(
        serde_json::to_value(&found[..4]).unwrap(),
        json!([
            { "value": "any", "label": "The next one due" },
            { "value": "sp", "label": "Signed payloads", "detail": "Webhooks v2, 7 of 12 done" },
            { "value": "sa", "label": "Security audit", "detail": "Webhooks v2, 4 of 10 done" },
            { "value": "ga", "label": "Dashboard GA", "detail": "Webhooks v2, 0 of 9 done" },
        ])
    );
    // Retry policy is completed.
    assert!(!values(&found).contains(&"rp"));
}

#[test]
fn an_empty_board_still_has_any() {
    let empty: Board = serde_json::from_value(json!({
        "version": 4, "next_number": 1, "tickets": {}, "projects": {}, "releases": {}, "milestones": {},
    }))
    .unwrap();
    assert_eq!(values(&projects(&empty)), [ANY]);
    assert_eq!(values(&milestones(&empty)), [ANY]);
}

#[test]
fn an_archived_project_goes_with_its_milestones_and_a_kits_run_is_no_choice() {
    let board = board(|board| {
        board["projects"]["webhooks"]["archived_at"] = json!(AT);
        for lead in ["deepwork", "workflow"] {
            board["projects"][lead] = project(lead, &format!("{lead} run"), lead, AT);
            let id = format!("{lead}-m");
            board["milestones"][&id] = milestone(&id, lead, "First pass", 0, None);
        }
    });
    let found = projects(&board);
    assert!(found.len() > 1);
    for gone in ["webhooks", "deepwork", "workflow"] {
        assert!(!values(&found).contains(&gone), "{gone}");
    }
    let found = milestones(&board);
    assert!(found.len() > 1);
    for gone in ["sp", "sa", "ga", "deepwork-m", "workflow-m"] {
        assert!(!values(&found).contains(&gone), "{gone}");
    }
}

#[test]
fn of_more_than_a_form_shows_the_ones_due_last_are_left_out() {
    let board = board(|board| {
        board["projects"] = json!({ "p": project("p", "One", "product-manager", AT) });
        board["tickets"] = json!({});
        board["milestones"] = json!({});
        for n in 0..70 {
            // The last in place are the first due; two of the first have no date.
            let due = format!("2027-{:02}-{:02}", 1 + (69 - n) / 28, 1 + (69 - n) % 28);
            let id = format!("m{n}");
            let due = (n > 1).then_some(due.as_str());
            board["milestones"][&id] = milestone(&id, "p", &format!("Step {n}"), n, due);
        }
        for n in 0..70 {
            let id = format!("p{n}");
            let at = format!("2026-12-15T10:{:02}:{:02}.000Z", n / 60, n % 60);
            board["projects"][&id] = project(&id, &format!("Project {n}"), "product-manager", &at);
        }
    });
    let found = milestones(&board);
    assert_eq!(found.len(), 64);
    // In their places still.
    let kept: Vec<String> = (7..70).map(|n| format!("m{n}")).collect();
    assert_eq!(values(&found)[0], ANY);
    assert_eq!(values(&found)[1..], kept);
    let found = projects(&board);
    assert_eq!(found.len(), 64);
    assert_eq!(values(&found)[..2], [ANY, "p0"]);
}

#[test]
fn sixty_three_milestones_all_have_their_place() {
    for (many, shown) in [(63, 64), (64, 64)] {
        let board = board(|board| {
            board["projects"] = json!({ "p": project("p", "One", "product-manager", AT) });
            board["tickets"] = json!({});
            board["milestones"] = json!({});
            for n in 0..many {
                let id = format!("m{n}");
                board["milestones"][&id] = milestone(&id, "p", &id, n, None);
            }
        });
        let found = milestones(&board);
        assert_eq!(found.len(), shown);
        assert_eq!(values(&found)[63], "m62");
    }
}

#[test]
fn a_name_is_given_whole_in_any_script() {
    let thai = "การชำระเงิน".repeat(18) + "ก์";
    let long = "項目管理画面".repeat(33) + "完了";
    for name in [thai.as_str(), long.as_str()] {
        assert_eq!(name.chars().count(), 200);
        let board = board(|board| {
            board["projects"]["docs-long"] = project(
                "docs-long",
                name,
                "product-manager",
                "2020-01-01T00:00:00.000Z",
            );
            board["milestones"]["long"] = milestone("long", "docs-long", name, 0, None);
        });
        let found = projects(&board);
        assert!(labels(&found).contains(&name));
        let found = milestones(&board);
        let long = found.iter().find(|choice| choice.value == "long").unwrap();
        assert_eq!(long.label, name);
        let detail = format!("{name}, no tickets yet");
        assert_eq!(long.detail.as_deref(), Some(detail.as_str()));
    }
}

#[test]
fn a_project_with_no_ticket_says_so() {
    let board = board(|board| {
        board["projects"]["new"] = project("new", "New", "product-manager", AT);
    });
    let found = projects(&board);
    let new = found.iter().find(|choice| choice.value == "new").unwrap();
    assert_eq!(new.detail.as_deref(), Some("No tickets yet"));
}

#[test]
fn agents_are_denied_what_only_a_form_asks() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in [
        own.join("iii-permissions.yaml"),
        own.join("../iii-permissions.yaml"),
    ] {
        let yaml = std::fs::read_to_string(&file).unwrap();
        for id in [choices::PROJECTS_FN, choices::MILESTONES_FN] {
            assert!(yaml.contains(&format!("  - '!{id}'\n")), "{id} in {file:?}");
            assert!(iii_kanban::functions::FUNCTION_IDS.contains(&id));
        }
    }
}
