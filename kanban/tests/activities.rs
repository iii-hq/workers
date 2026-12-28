//! The kanban as the provider of tickets, engine-free: which tickets are
//! work, the state each column gives, the project by folder, the record.

use iii_activity::ObservedState;
use iii_kanban::activities::{
    HarnessProject, KIND, PROVIDER, folder_project, manifest, record_of, work_state,
};
use iii_kanban::board::{
    BoardContext, CreateTicketInput, create_ticket, delete_ticket, move_ticket,
};
use iii_kanban::config::{KanbanConfig, normalize};
use iii_kanban::dispatch::{DispatchProject, DispatchRule};
use iii_kanban::store::{Board, Project, Ticket};
use serde_json::json;

fn at(second: u32) -> String {
    format!("2026-01-01T00:00:{second:02}.000Z")
}

struct Fixture {
    board: Board,
    config: KanbanConfig,
    tick: u32,
}

impl Fixture {
    fn new() -> Self {
        Self {
            board: Board::empty(),
            config: KanbanConfig::default(),
            tick: 0,
        }
    }

    fn create(&mut self, title: &str, status: &str) -> String {
        self.tick += 1;
        let context = BoardContext::from(&self.config);
        create_ticket(
            &mut self.board,
            &CreateTicketInput {
                title: title.into(),
                status: Some(status.into()),
                ..CreateTicketInput::default()
            },
            &context,
            &at(self.tick),
        )
        .unwrap()
        .id
    }

    fn move_to(&mut self, id: &str, status: &str) {
        self.tick += 1;
        let context = BoardContext::from(&self.config);
        move_ticket(
            &mut self.board,
            id,
            status,
            None,
            None,
            &context,
            &at(self.tick),
        )
        .unwrap();
    }

    fn ticket(&self, id: &str) -> &Ticket {
        &self.board.tickets[id]
    }

    fn state(&self, id: &str) -> Option<(ObservedState, Option<&'static str>)> {
        work_state(&self.config, self.ticket(id))
    }
}

#[test]
fn to_do_is_pending_and_backlog_or_done_without_starting_is_not_work() {
    let mut f = Fixture::new();
    let backlog = f.create("never started", "backlog");
    let straight_done = f.create("done without starting", "done");
    let planned = f.create("planned", "todo");
    assert_eq!(f.state(&backlog), None);
    assert_eq!(f.state(&straight_done), None);
    assert_eq!(
        f.state(&planned),
        Some((ObservedState::Pending, Some("to_do")))
    );
    f.move_to(&backlog, "todo");
    assert_eq!(
        f.state(&backlog),
        Some((ObservedState::Pending, Some("to_do")))
    );
    f.move_to(&backlog, "backlog");
    assert_eq!(
        f.state(&backlog),
        None,
        "back in Backlog, never started: not work"
    );
    f.move_to(&backlog, "in_progress");
    assert_eq!(f.state(&backlog), Some((ObservedState::Running, None)));
}

#[test]
fn each_column_gives_its_state() {
    let mut f = Fixture::new();
    let id = f.create("t", "in_progress");
    assert_eq!(f.state(&id), Some((ObservedState::Running, None)));
    f.move_to(&id, "in_review");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Waiting, Some("in_review")))
    );
    f.move_to(&id, "done");
    assert_eq!(f.state(&id), Some((ObservedState::Completed, None)));
    f.move_to(&id, "canceled");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("canceled")))
    );
    f.move_to(&id, "todo");
    assert_eq!(f.state(&id), Some((ObservedState::Pending, Some("to_do"))));
    f.move_to(&id, "backlog");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("moved_back")))
    );
    // Its agent ended with the ticket in progress: the dispatcher parked it with the label (D-145).
    let label = |f: &mut Fixture, on: bool| {
        let labels = &mut f.board.tickets.get_mut(&id).unwrap().labels;
        labels.retain(|label| label != "unfinished");
        labels.extend(on.then(|| "unfinished".to_owned()));
    };
    label(&mut f, true);
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("unfinished")))
    );
    label(&mut f, false);
    // The same ticket, so the same activity, when it moves again.
    f.move_to(&id, "in_progress");
    assert_eq!(f.state(&id), Some((ObservedState::Running, None)));
}

#[test]
fn a_deleted_ticket_that_was_work_stops_canceled() {
    let mut f = Fixture::new();
    let id = f.create("t", "in_progress");
    let never = f.create("n", "todo");
    assert_eq!(
        f.state(&never),
        Some((ObservedState::Pending, Some("to_do")))
    );
    f.tick += 1;
    delete_ticket(&mut f.board, &id, "user", &at(f.tick));
    delete_ticket(&mut f.board, &never, "user", &at(f.tick));
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("canceled")))
    );
    assert_eq!(f.state(&never), None);
}

/// A board names its columns as it likes: the stage each has, its own or the
/// one its place gives it, says what a ticket in it is.
#[test]
fn the_stage_of_a_column_gives_the_state_on_other_boards() {
    let mut f = Fixture::new();
    f.config = normalize(&json!({
        "columns": [
            { "id": "ideas" }, { "id": "next", "stage": "todo" }, { "id": "building" },
            { "id": "check" }, { "id": "shipped" }
        ],
        "done_status": "shipped"
    }));
    let idea = f.create("an idea", "ideas");
    assert_eq!(
        f.state(&idea),
        None,
        "before the column that waits to start"
    );
    let id = f.create("t", "next");
    assert_eq!(f.state(&id), Some((ObservedState::Pending, Some("to_do"))));
    f.move_to(&id, "building");
    assert_eq!(f.state(&id), Some((ObservedState::Running, None)));
    f.move_to(&id, "check");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Waiting, Some("in_review")))
    );
    f.move_to(&id, "shipped");
    assert_eq!(f.state(&id), Some((ObservedState::Completed, None)));
    f.move_to(&id, "ideas");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("moved_back")))
    );
    // The board lost the column it is in.
    f.config.columns.retain(|column| column.id != "ideas");
    assert_eq!(
        f.state(&id),
        Some((ObservedState::Stopped, Some("moved_back")))
    );
}

fn harness(id: &str, folders: &[&str]) -> HarnessProject {
    HarnessProject {
        id: id.into(),
        folders: folders.iter().map(|f| f.to_string()).collect(),
    }
}

#[test]
fn the_project_is_the_one_harness_project_that_holds_the_folder() {
    let one = [
        harness("prj_a", &["/work/app"]),
        harness("prj_b", &["/other"]),
    ];
    assert_eq!(folder_project(&one, "/work/app").as_deref(), Some("prj_a"));
    assert_eq!(
        folder_project(&one, "/work/app/sub").as_deref(),
        Some("prj_a")
    );
    assert_eq!(
        folder_project(&one, "/work/application"),
        None,
        "a prefix is not a folder"
    );
    assert_eq!(folder_project(&one, "/elsewhere"), None);
    let two = [
        harness("prj_a", &["/work"]),
        harness("prj_b", &["/work/app"]),
    ];
    assert_eq!(folder_project(&two, "/work/app"), None, "two hold it: none");
    assert_eq!(folder_project(&[], "/work/app"), None);
}

fn with_dispatch(f: &mut Fixture) -> String {
    f.board.projects.insert(
        "kp1".into(),
        Project {
            id: "kp1".into(),
            name: "App".into(),
            created_at: at(0),
            updated_at: at(0),
            ..Project::default()
        },
    );
    f.config.dispatch = vec![DispatchRule {
        assignee: "deepwork".into(),
        agent: None,
        model: "m/x".into(),
        args: String::new(),
        actors: vec!["user".into()],
        max_total_tokens: None,
        projects: vec![DispatchProject {
            project: "App".into(),
            root: "/work/app".into(),
            max_running: 1,
        }],
    }];
    let id = f.create("Ship it", "in_progress");
    f.board.tickets.get_mut(&id).unwrap().project_id = Some("kp1".into());
    id
}

#[test]
fn the_record_says_what_the_contract_lists_and_no_more() {
    let mut f = Fixture::new();
    let id = with_dispatch(&mut f);
    let projects = [harness("prj_a", &["/work"])];
    let record = record_of("default", &f.board, &f.config, &projects, f.ticket(&id)).unwrap();
    assert_eq!(record.id, format!("default:kanban:ticket:{id}"));
    assert_eq!(
        (record.provider.as_str(), record.kind.as_str()),
        (PROVIDER, KIND)
    );
    assert_eq!(record.external_id, id);
    assert_eq!(record.name, "KAN-1 · Ship it");
    assert_eq!(record.capabilities, ["delegate", "inspect"]);
    assert_eq!(record.management, iii_activity::Management::Managed);
    assert_eq!(record.parent_id, None);
    assert_eq!(record.context.project_id.as_deref(), Some("prj_a"));
    assert_eq!(record.context.started_from.as_deref(), Some("console"));
    assert_eq!(record.context.started_from_ref, None);
    assert_eq!(record.attributes["key"], "KAN-1");
    assert_eq!(record.attributes["column"], "In progress");
    assert_eq!(record.attributes.len(), 2);
    assert!(record.description.is_none());

    // No project when none, or two, hold the dispatch folder.
    let none = record_of("default", &f.board, &f.config, &[], f.ticket(&id)).unwrap();
    assert_eq!(none.context.project_id, None);
    let two = [harness("a", &["/work"]), harness("b", &["/work/app"])];
    let both = record_of("default", &f.board, &f.config, &two, f.ticket(&id)).unwrap();
    assert_eq!(both.context.project_id, None);
    // A ticket of a project no rule dispatches has no folder, so no project.
    f.board.tickets.get_mut(&id).unwrap().project_id = None;
    let loose = record_of("default", &f.board, &f.config, &projects, f.ticket(&id)).unwrap();
    assert_eq!(loose.context.project_id, None);
}

#[test]
fn a_subtask_hangs_under_its_parent_only_when_the_parent_is_published() {
    let mut f = Fixture::new();
    let parent = f.create("parent", "backlog");
    let child = f.create("child", "in_progress");
    f.board.tickets.get_mut(&child).unwrap().parent_id = Some(parent.clone());
    let record =
        |f: &Fixture| record_of("default", &f.board, &f.config, &[], f.ticket(&child)).unwrap();
    assert_eq!(
        record(&f).parent_id,
        None,
        "the parent was never in progress"
    );
    f.move_to(&parent, "in_progress");
    assert_eq!(
        record(&f).parent_id.as_deref(),
        Some(format!("default:kanban:ticket:{parent}").as_str())
    );
}

#[test]
fn the_manifest_is_the_ticket_kind() {
    let m = manifest();
    assert_eq!(m.provider, "kanban");
    let kind = &m.kinds[0];
    assert_eq!(
        (kind.kind.as_str(), kind.label.as_str()),
        ("ticket", "Ticket")
    );
    assert!(kind.snapshot_complete && !kind.process);
    assert_eq!(kind.capabilities, ["delegate", "inspect"]);
    assert_eq!(kind.attributes, ["key", "column"]);
}

#[test]
fn a_ticket_shows_the_origin_of_whoever_created_it() {
    let mut f = Fixture::new();
    let by_person = f.create("on the board", "todo");
    let by_chat = f.create("from the chat", "todo");
    let by_dispatch = f.create("from the board's own run", "todo");
    f.board.tickets.get_mut(&by_chat).unwrap().started_from = Some("chat".into());
    f.board.tickets.get_mut(&by_dispatch).unwrap().started_from = Some("kanban".into());
    let record = |id: &str| record_of("default", &f.board, &f.config, &[], f.ticket(id)).unwrap();
    assert_eq!(
        record(&by_person).context.started_from.as_deref(),
        Some("console")
    );
    assert_eq!(record(&by_person).context.started_from_ref, None);
    assert_eq!(
        record(&by_chat).context.started_from.as_deref(),
        Some("chat")
    );
    assert_eq!(record(&by_chat).context.started_from_ref, None);
    let kanban = record(&by_dispatch);
    assert_eq!(kanban.context.started_from.as_deref(), Some("kanban"));
    assert_eq!(
        kanban.context.started_from_ref.as_deref(),
        Some(kanban.id.as_str())
    );
}
