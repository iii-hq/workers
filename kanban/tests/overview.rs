//! `kanban::overview::get` and what `kanban::board::get` and
//! `kanban::ticket::list` gained with it, on the world of the approved boards.
//!
//! `tests/fixtures/overview.json` and `board.json` are these answers as the
//! screens get them. `UPDATE_FIXTURES=1` writes them again.

mod world;

use chrono::{DateTime, Utc};
use iii_kanban::board::BoardContext;
use iii_kanban::config::KanbanConfig;
use iii_kanban::days::{Calendar, instant, zone};
use iii_kanban::functions::{BoardGetInput, TicketListInput, board_view, ticket_list_view};
use iii_kanban::limits;
use iii_kanban::milestones;
use iii_kanban::overview::{OverviewInput, overview};
use iii_kanban::store::Board;
use iii_kanban::working::{Moment, Sessions, who_works};
use serde_json::{Value, json};
use world::boards;

fn now() -> DateTime<Utc> {
    instant("2026-12-15T14:26:00.000Z").unwrap()
}

struct World {
    now: DateTime<Utc>,
    board: Board,
    config: KanbanConfig,
    sessions: Sessions,
}

impl World {
    fn new() -> Self {
        let mut sessions = Sessions::default();
        for (id, _, _, minutes) in boards::RUNNING {
            sessions.began(id, now().timestamp_millis() - minutes * 60_000, true);
        }
        Self {
            now: now(),
            board: boards::board(now()),
            config: boards::config(),
            sessions,
        }
    }

    fn moment(&self, name: Option<&str>) -> Moment {
        let context = BoardContext::from(&self.config);
        Moment {
            calendar: Calendar::new(self.now, zone(name).unwrap()),
            workers: who_works(&self.board, &context, &self.sessions),
            person: Default::default(),
        }
    }

    fn overview(&self, input: Value) -> Value {
        self.try_overview(input).unwrap()
    }

    fn try_overview(&self, input: Value) -> Result<Value, String> {
        let input: OverviewInput = serde_json::from_value(input).unwrap();
        let moment = self.moment(input.zone.as_deref());
        overview(&self.board, &self.config, &input, &moment)
            .map(|answer| serde_json::to_value(answer).unwrap())
    }

    fn board(&self, input: Value) -> Value {
        let input: BoardGetInput = serde_json::from_value(input).unwrap();
        let moment = self.moment(input.zone.as_deref());
        let answer = board_view(&self.board, &self.config, &input, &moment);
        serde_json::to_value(answer).unwrap()
    }

    fn list(&self, input: Value) -> Value {
        let input: TicketListInput = serde_json::from_value(input).unwrap();
        let moment = self.moment(input.zone.as_deref());
        let answer = ticket_list_view(&self.board, &self.config, &input, &moment).unwrap();
        serde_json::to_value(answer).unwrap()
    }

    fn milestones(&self, input: Value) -> Value {
        let input: milestones::ListInput = serde_json::from_value(input).unwrap();
        let calendar = self.moment(input.zone.as_deref()).calendar;
        let answer = milestones::list_view(&self.board, &self.config, &input, &calendar).unwrap();
        serde_json::to_value(answer).unwrap()
    }

    fn milestone(&self, input: Value) -> Value {
        let input: milestones::GetInput = serde_json::from_value(input).unwrap();
        let calendar = self.moment(input.zone.as_deref()).calendar;
        let answer = milestones::get_view(&self.board, &self.config, &input, &calendar).unwrap();
        serde_json::to_value(answer).unwrap()
    }

    fn rows(&self, input: Value) -> Vec<Value> {
        self.list(input)["tickets"].as_array().unwrap().clone()
    }

    fn keys(&self, input: Value) -> Vec<String> {
        let rows = self.rows(input);
        rows.iter().map(|row| text(&row["key"])).collect()
    }

    /// The configuration this makes of the one there is, in force from now.
    fn configure(&mut self, change: impl FnOnce(&mut Value)) {
        let mut stored = self.config.to_json();
        change(&mut stored);
        let next = iii_kanban::config::normalize(&stored);
        let at = self
            .now
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let (old, new) = (&self.config.dispatch, &next.dispatch);
        limits::note(&mut self.board, old, new, &at);
        self.config = next;
    }

    /// What `kanban::project::agents` does.
    fn let_work(&mut self, project: &str, agents: u32) {
        let board = self.board.clone();
        self.configure(|stored| {
            let read = stored.clone();
            limits::change(&board, &read, stored, project, agents).unwrap();
        });
    }

    /// What the answers say of when Webhooks v2 lands: the overview's row and
    /// chart, then its milestones where each function gives them.
    fn landings(&self, agents: Option<u32>, zone: &str) -> (Value, Value) {
        let mut input = json!({ "project": "Webhooks v2", "zone": zone });
        if let Some(agents) = agents {
            input["agents"] = json!(agents);
        }
        let answer = self.overview(input);
        let row = &answer["projects"][0];
        let burn = &answer["burn"];
        let said = json!([
            row["state"],
            row["lands"],
            burn["ahead"],
            burn["low"],
            burn["high"]
        ]);
        (said, days_of(&row["milestones"]))
    }

    fn change(&mut self, number: u32, change: impl FnOnce(&mut iii_kanban::store::Ticket)) {
        change(self.board.tickets.get_mut(&boards::id(number)).unwrap());
    }
}

fn days_of(milestones: &Value) -> Value {
    let rows = milestones.as_array().unwrap().iter();
    rows.map(|row| {
        json!([
            row["id"],
            row["start"],
            row["due"],
            row["lands"],
            row["off_days"]
        ])
    })
    .collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn project<'a>(answer: &'a Value, name: &str) -> &'a Value {
    let projects = answer["projects"].as_array().unwrap();
    projects.iter().find(|row| row["name"] == name).unwrap()
}

/// The end of a day of December 2026 (32 is Jan 1), in UTC.
fn end(day: i64) -> i64 {
    instant("2026-12-01T00:00:00Z").unwrap().timestamp_millis() + day * 86_400_000 - 1
}

/// JSON with one row a line below `depth` levels, so that a change shows as one.
fn lines(value: &Value, depth: usize, indent: usize, out: &mut String) {
    let whole = value.to_string();
    if depth == 0 || whole.len() <= 160 {
        return out.push_str(&whole);
    }
    let pad = " ".repeat(indent + 1);
    let mut each = |open: char, close: char, items: Vec<(String, &Value)>| {
        out.push(open);
        for (index, (key, item)) in items.iter().enumerate() {
            out.push_str(if index == 0 { "\n" } else { ",\n" });
            out.push_str(&pad);
            out.push_str(key);
            lines(item, depth - 1, indent + 1, out);
        }
        out.push('\n');
        out.push_str(&" ".repeat(indent));
        out.push(close);
    };
    match value {
        Value::Array(items) if depth > 0 && !items.is_empty() => {
            each(
                '[',
                ']',
                items.iter().map(|item| (String::new(), item)).collect(),
            );
        }
        Value::Object(items) if depth > 0 && !items.is_empty() => {
            let key = |key: &String| format!("{}: ", json!(key));
            each(
                '{',
                '}',
                items.iter().map(|(name, item)| (key(name), item)).collect(),
            );
        }
        _ => out.push_str(&value.to_string()),
    }
}

fn fixture(name: &str, answer: &Value, depth: usize) {
    let file = format!("tests/fixtures/{name}.json");
    if std::env::var("UPDATE_FIXTURES").is_ok() {
        let mut out = String::new();
        lines(answer, depth, 0, &mut out);
        std::fs::create_dir_all("tests/fixtures").unwrap();
        std::fs::write(&file, out + "\n").unwrap();
    }
    let stored = std::fs::read_to_string(&file).unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert!(
        stored == *answer,
        "{file} is not what the worker answers any more; if that is meant, run this test with UPDATE_FIXTURES=1 and tell the screens"
    );
}

#[test]
fn the_fixtures_are_what_the_worker_answers() {
    let world = World::new();
    fixture("overview", &world.overview(json!({ "zone": "UTC" })), 5);
    for (name, zone) in [
        ("overview-project", "UTC"),
        // The same with days of its own and two changes of clock.
        ("overview-project-new-york", "America/New_York"),
    ] {
        let input = json!({ "project": "Webhooks v2", "zone": zone });
        fixture(name, &world.overview(input), 5);
    }
    fixture("board", &world.board(json!({ "zone": "UTC" })), 4);
}

/// Each answer that takes a zone says its clock when it is given one, and is what it was when it isn't.
#[test]
fn every_answer_of_a_zone_says_its_clock() {
    let world = World::new();
    let answers: [(&str, &dyn Fn(Value) -> Value); 5] = [
        ("overview::get", &|input| world.overview(input)),
        ("board::get", &|input| world.board(input)),
        ("ticket::list", &|input| world.list(input)),
        ("milestone::list", &|input| world.milestones(input)),
        ("milestone::get", &|mut input| {
            input["milestone"] = json!("Signed payloads");
            world.milestone(input)
        }),
    ];
    let changes = [
        json!([
            instant("2027-03-14T07:00:00Z").unwrap().timestamp_millis(),
            -240
        ]),
        json!([
            instant("2027-11-07T06:00:00Z").unwrap().timestamp_millis(),
            -300
        ]),
    ];
    for (name, answer) in answers {
        let mut told = answer(json!({ "zone": "America/New_York" }));
        let offsets = told.as_object_mut().unwrap().remove("offsets");
        let offsets = offsets.unwrap_or_else(|| panic!("{name} says no offsets"));
        let offsets = offsets.as_array().unwrap();
        assert!(
            offsets[0][0].as_i64().unwrap() <= now().timestamp_millis(),
            "{name}: {offsets:?}"
        );
        for change in &changes {
            assert!(offsets.contains(change), "{name}: {offsets:?}");
        }
        let plain = |input: Value| {
            let answer = answer(input);
            assert_eq!(answer.get("offsets"), None, "{name}");
            answer
        };
        assert_eq!(plain(json!({})), plain(json!({ "zone": " " })), "{name}");
    }
}

/// The days of a chart that the answer only counts are in its offsets too.
#[test]
fn the_offsets_reach_the_first_day_that_is_counted() {
    let world = World::new();
    let first = |input: Value| world.overview(input)["offsets"][0][0].as_i64().unwrap();
    let ago = |days: i64| end(15) + 1 - days * 86_400_000;
    let docs = |days: u32| first(json!({ "project": "Docs site", "zone": "UTC", "days": days }));
    assert_eq!(docs(366), ago(366));
    assert!(
        docs(7) <= ago(56),
        "the weeks of a project's row go further back"
    );
}

#[test]
fn the_approved_boards_come_out_of_it() {
    let answer = World::new().overview(json!({}));
    let names: Vec<String> = answer["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| text(&p["name"]))
        .collect();
    assert_eq!(
        names,
        [
            "Webhooks v2",
            "Billing migration",
            "Mobile onboarding",
            "Search v2",
            "Docs site"
        ]
    );
    assert_eq!(
        (&answer["now"], &answer["zone"]),
        (&json!(now().timestamp_millis()), &json!("UTC"))
    );

    let webhooks = project(&answer, "Webhooks v2");
    assert_eq!(
        webhooks["counts"],
        json!({ "done": 24, "review": 3, "doing": 4, "todo": 13, "total": 44 })
    );
    assert_eq!(webhooks["pace"], json!({ "per_week": 5.0, "before": 4.0 }));
    assert_eq!(webhooks["agents"], json!({ "working": 5, "limit": 4 }));
    assert_eq!(
        webhooks["state"],
        json!({ "code": "late", "days": 4, "quiet_days": null, "why": null })
    );
    assert_eq!(
        (&webhooks["due"], &webhooks["lands"]["at"]),
        (&json!(end(36)), &json!(end(40)))
    );
    assert_eq!(webhooks["for_you"], 3);
    let steps: Vec<Value> = webhooks["milestones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            json!([
                m["n"],
                m["name"],
                m["state"],
                m["counts"]["done"],
                m["counts"]["total"],
                m["off_days"],
                m["for_you"]
            ])
        })
        .collect();
    assert_eq!(
        json!(steps),
        json!([
            [1, "Retry policy", "completed", 14, 14, 0, 0],
            [2, "Signed payloads", "active", 7, 12, 2, 1],
            [3, "Security audit", "active", 4, 10, -2, 2],
            [4, "Dashboard GA", "active", 0, 9, 4, 1],
        ])
    );
    assert_eq!(webhooks["milestones"][1]["lands"], json!(end(22)));
    assert_eq!(webhooks["milestones"][0]["lands"], Value::Null);

    let state = |name: &str| {
        let state = &project(&answer, name)["state"];
        json!([
            state["code"],
            state["days"],
            state["quiet_days"],
            state["why"]
        ])
    };
    assert_eq!(state("Billing migration"), json!(["late", 8, null, null]));
    assert_eq!(state("Mobile onboarding"), json!(["early", 1, null, null]));
    assert_eq!(state("Search v2"), json!(["quiet", null, 5, null]));
    assert_eq!(project(&answer, "Search v2")["lands"], Value::Null);
    assert_eq!(
        state("Docs site"),
        json!(["none", null, null, "no_milestones"])
    );

    let waits: Vec<Value> = answer["for_you"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            json!([
                w["kind"],
                w["ticket"]["key"],
                w["who"],
                w["title"],
                w["due"]
            ])
        })
        .collect();
    assert_eq!(
        json!(waits),
        json!([
            [
                "ask",
                "KAN-58",
                "backend-engineer",
                "How long should both keys work?",
                null
            ],
            [
                "ready",
                "KAN-61",
                "frontend-engineer",
                "Show the retry budget of each endpoint",
                null
            ],
            [
                "ask",
                "KAN-77",
                "backend-engineer",
                "Read from both, or only from the new one?",
                null
            ],
            [
                "yours",
                "KAN-72",
                "product-manager",
                "Choose the audit firm",
                "2026-12-18"
            ],
        ])
    );
    assert_eq!(
        answer["for_you"][0]["at"],
        json!(now().timestamp_millis() - 18 * 60_000)
    );
    assert_eq!(
        answer["for_you"][0]["question"]["options"][1],
        json!({ "label": "30 days", "detail": "Covers a monthly release", "advised": true })
    );

    let working: Vec<Value> = answer["working"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            json!([
                w["ticket"]["key"],
                w["who"],
                w["milestone_id"],
                w["doing"],
                w["plan"]["done"],
                w["plan"]["total"]
            ])
        })
        .collect();
    assert_eq!(
        json!(working),
        json!([
            [
                "KAN-62",
                "backend-engineer",
                "sp",
                "Writing the overlap test",
                3,
                6
            ],
            [
                "KAN-64",
                "frontend-engineer",
                "sp",
                "Running the tests, 61 of 96",
                4,
                6
            ],
            [
                "KAN-66",
                "product-manager",
                "sp",
                "Writing the header page",
                1,
                4
            ],
            [
                "KAN-70",
                "qa-engineer",
                "sa",
                "Trying 40 broken payloads",
                2,
                5
            ],
            [
                "KAN-69",
                "qa-engineer",
                null,
                "Checking it in three time zones",
                3,
                4
            ],
        ])
    );
    assert_eq!(answer["done"]["this_week"], 23);
    assert_eq!(answer["done"]["last_week"], 25);
    assert_eq!(answer["done"]["by_day"].as_array().unwrap().len(), 112);
    assert_eq!(answer["recent"].as_array().unwrap().len(), 20);
    assert_eq!(answer["recent"][0]["kind"], "asked");
    assert!(answer.get("burn").is_none(), "only with a project");
}

#[test]
fn a_milestones_tickets_are_its_blocks() {
    let answer = World::new().overview(json!({}));
    let steps = &project(&answer, "Webhooks v2")["milestones"];
    let blocks = steps[2]["tickets"].as_array().unwrap();
    let told: Vec<String> = blocks
        .iter()
        .map(|b| {
            format!(
                "{} {}{}{}",
                text(&b["key"]).trim_start_matches("KAN-"),
                text(&b["stage"]),
                if b["ask"] == true { " ask" } else { "" },
                if b["live"] == true { " live" } else { "" }
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            "49 done",
            "50 done",
            "52 done",
            "56 done",
            "58 review ask",
            "62 doing live",
            "70 doing live",
            "72 todo",
            "71 todo",
            "73 todo"
        ]
    );
}

#[test]
fn one_project_has_its_chart_and_a_preview_of_more_agents() {
    let world = World::new();
    let answer = world.overview(json!({ "project": "webhooks v2", "days": 7 }));
    assert_eq!(answer["projects"].as_array().unwrap().len(), 1);
    assert_eq!(answer["for_you"].as_array().unwrap().len(), 3);
    assert_eq!(answer["done"]["by_day"].as_array().unwrap().len(), 7);
    let burn = &answer["burn"];
    let last = |line: &str| burn[line].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last("scope"), last("done")), (json!(44), json!(24)));
    assert_eq!(
        burn["scope"].as_array().unwrap().len(),
        burn["done"].as_array().unwrap().len()
    );
    assert_eq!(
        (&burn["ahead"][0], last("ahead"), last("low")),
        (&json!(24.0), json!(44.0), json!(44.0))
    );
    assert_eq!(
        burn["ahead"].as_array().unwrap().len(),
        burn["high"].as_array().unwrap().len()
    );

    // Twice the agents: twice the pace, half the days, and nothing written.
    let preview = world.overview(json!({ "project": "Webhooks v2", "agents": 8 }));
    let row = &preview["projects"][0];
    assert_eq!(row["pace"]["per_week"], 10.0);
    assert_eq!(
        (&row["agents"]["limit"], &row["state"]["code"]),
        (&json!(4), &json!("early"))
    );
    // No rule names it: there is nothing to go by.
    let docs = |input: Value| world.overview(input)["projects"][0].clone();
    assert_eq!(
        docs(json!({ "project": "Docs site", "agents": 8 })),
        docs(json!({ "project": "Docs site" }))
    );

    for (input, says) in [
        (json!({ "project": "Nowhere" }), "kanban::project::list"),
        (json!({ "agents": 3 }), "needs a project"),
        (
            json!({ "project": "Webhooks v2", "agents": 0 }),
            "from 1 to 99",
        ),
        (json!({ "days": 6 }), "from 7 to 366"),
    ] {
        let error = world.try_overview(input).unwrap_err();
        assert!(error.contains(says), "{error}");
    }
}

#[test]
fn what_a_trial_says_is_what_there_is_after_the_yes() {
    for (zone, agents) in [
        ("UTC", 6),
        ("UTC", 3),
        ("Pacific/Kiritimati", 6),
        ("Pacific/Midway", 99),
    ] {
        let mut world = World::new();
        let before = world.landings(None, zone);
        let trial = world.landings(Some(agents), zone);
        for part in 0..5 {
            assert_ne!(trial.0[part], before.0[part], "{part}: {zone}, {agents}");
        }
        world.let_work("Webhooks v2", agents);
        assert_eq!(world.landings(None, zone), trial, "{zone}, {agents}");
        // As many as there are is no trial.
        assert_eq!(world.landings(Some(agents), zone), trial);

        // Every function that tells when a milestone lands says the same.
        let whole = world.overview(json!({ "zone": zone }));
        assert_eq!(
            days_of(&project(&whole, "Webhooks v2")["milestones"]),
            trial.1
        );
        let id = &project(&whole, "Webhooks v2")["id"];
        let mut on_the_board = world.board(json!({ "zone": zone }))["milestones"].clone();
        let rows = on_the_board.as_array_mut().unwrap();
        rows.retain(|row| row["project_id"] == *id);
        assert_eq!(days_of(&on_the_board), trial.1);
        let listed = world.milestones(
            json!({ "project": "Webhooks v2", "zone": zone, "include_completed": true }),
        );
        assert_eq!(days_of(&listed["milestones"]), trial.1);
        let last = &listed["milestones"][3];
        let one = world.milestone(json!({ "milestone": last["id"], "zone": zone }));
        assert_eq!(one["lands"], last["lands"]);
        assert_eq!(one["off_days"], last["off_days"]);
    }
}

#[test]
fn the_date_of_the_yes_stays_all_day_and_then_the_days_take_over() {
    let mut world = World::new();
    world.let_work("Webhooks v2", 8);
    let said = world.landings(None, "UTC");
    // Again, and back, the same day: each trial tells what comes after it.
    for agents in [5, 99, 3, 8] {
        world.now += chrono::Duration::minutes(1);
        let trial = world.landings(Some(agents), "UTC");
        world.let_work("Webhooks v2", agents);
        assert_eq!(world.landings(None, "UTC"), trial, "{agents}");
    }
    world.now = instant("2026-12-15T23:59:59.999Z").unwrap();
    assert_eq!(world.landings(None, "UTC"), said, "until the day is over");

    // The same yes, said some days ago: each day more of the pace is of the
    // eight, and in the end all of it.
    let lands = |world: &World, agents: Option<u32>| {
        let (said, _) = world.landings(agents, "UTC");
        said[1]["at"].as_i64().unwrap()
    };
    let measured = lands(&World::new(), None);
    let mut before = lands(&World::new(), Some(8));
    for ago in 0..=28 {
        let mut world = World::new();
        world.now -= chrono::Duration::days(ago);
        world.let_work("Webhooks v2", 8);
        world.now = now();
        let at = lands(&world, None);
        let days = (at - before) / 86_400_000;
        assert!((0..=1).contains(&days), "{ago} days ago: {days} later");
        before = at;
    }
    assert_eq!(before, measured);
}

#[test]
fn the_pace_shown_is_what_was_done_whoever_did_it() {
    let mut world = World::new();
    let pace = |world: &World, input: Value| {
        project(&world.overview(input), "Webhooks v2")["pace"].clone()
    };
    let before = pace(&world, json!({}));
    assert_eq!(before["per_week"], 5.0);
    world.let_work("Webhooks v2", 6);
    assert_eq!(pace(&world, json!({})), before);
    assert_eq!(pace(&world, json!({ "project": "Webhooks v2" })), before);
    let tried = pace(&world, json!({ "project": "Webhooks v2", "agents": 6 }));
    assert_eq!(tried["per_week"], 7.5, "with `agents`, what it would be");
}

#[test]
fn a_number_changed_by_hand_counts_and_the_first_rule_or_the_last_does_not() {
    // By hand, one of the rules: from 4 to 6, as with the function.
    let mut world = World::new();
    let trial = world.landings(Some(6), "UTC");
    world.configure(|stored| {
        stored["dispatch"][0]["projects"][0]["max_running"] = json!(4);
    });
    assert_eq!(world.landings(None, "UTC"), trial);

    // The third rule taken away while others name the project, then put back
    // with two agents: from 4 to 3, to 5.
    let mut world = World::new();
    let mut third = json!(null);
    let trial = world.landings(Some(3), "UTC");
    world.configure(|stored| third = stored["dispatch"].as_array_mut().unwrap().remove(2));
    assert_eq!(world.landings(None, "UTC"), trial);
    let trial = world.landings(Some(5), "UTC");
    third["projects"][0]["max_running"] = json!(2);
    world.configure(|stored| stored["dispatch"].as_array_mut().unwrap().push(third));
    assert_eq!(world.landings(None, "UTC"), trial);

    // Without any rule, then with one again: the date goes by the pace alone.
    let mut world = World::new();
    let measured = world.landings(None, "UTC");
    let rules = world.config.to_json()["dispatch"].clone();
    world.configure(|stored| stored["dispatch"] = json!([]));
    assert_eq!(world.landings(None, "UTC"), measured);
    assert_eq!(world.landings(Some(8), "UTC"), measured, "nothing to go by");
    world.configure(|stored| {
        stored["dispatch"] = json!([rules[0]]);
        stored["dispatch"][0]["projects"][0]["max_running"] = json!(20);
    });
    assert_eq!(world.landings(None, "UTC"), measured);
    let changes = |world: &World| {
        let projects = world.board.projects.values();
        let noted = projects.map(|project| project.agents_changes.len());
        noted.sum::<usize>()
    };
    assert_eq!(changes(&world), 0);

    // The same number shared in another way is no change.
    let mut world = World::new();
    world.configure(|stored| {
        stored["dispatch"][0]["projects"][0]["max_running"] = json!(1);
        stored["dispatch"][1]["projects"][0]["max_running"] = json!(2);
    });
    world.let_work("Webhooks v2", 4);
    assert_eq!(changes(&world), 0);

    // One that nobody noted: the changes known end at another number.
    let mut world = World::new();
    world.let_work("Webhooks v2", 6);
    let stored = world.config.to_json().to_string();
    let missed = stored.replace(r#""max_running":3"#, r#""max_running":5"#);
    world.config = iii_kanban::config::normalize(&serde_json::from_str(&missed).unwrap());
    assert_ne!(stored, missed);
    assert_eq!(world.landings(None, "UTC"), measured);
    // And the next one is right all the same.
    let trial = world.landings(Some(3), "UTC");
    world.let_work("Webhooks v2", 3);
    assert_eq!(world.landings(None, "UTC"), trial);
}

#[test]
fn a_young_project_and_one_with_no_pace_change_their_agents_too() {
    // Everything done lately was done today: a pace over seven days.
    let young = || {
        let mut world = World::new();
        for ticket in world.board.tickets.values_mut() {
            ticket.done_at = ticket.done_at.is_some().then(|| now().to_rfc3339());
            ticket.activity.clear();
        }
        world
    };
    let mut world = young();
    let trial = world.landings(Some(6), "UTC");
    assert_ne!(trial, world.landings(None, "UTC"));
    world.let_work("Webhooks v2", 6);
    assert_eq!(world.landings(None, "UTC"), trial);
    // From 4 to 6 three days ago: of the six days before today, 2.4 with 6.
    let mut world = young();
    world.now -= chrono::Duration::days(3);
    world.let_work("Webhooks v2", 6);
    world.now = now();
    let six = world.overview(json!({ "project": "Webhooks v2", "agents": 6 }));
    assert_eq!(six["projects"][0]["pace"]["per_week"], 30.0, "24 x 6 / 4.8");

    let mut world = World::new();
    world
        .board
        .tickets
        .retain(|_, ticket| ticket.done_at.is_none());
    let none = world.landings(None, "UTC");
    assert_eq!(none.0[1], Value::Null);
    world.let_work("Webhooks v2", 6);
    assert_eq!(world.landings(None, "UTC"), none);
}

#[test]
fn the_changes_are_in_the_file_and_in_no_answer() {
    let mut world = World::new();
    world.let_work("Webhooks v2", 6);
    let kept = serde_json::to_value(&world.board).unwrap();
    assert_eq!(
        kept["projects"]["webhooks"]["agents_changes"],
        json!([{ "at": "2026-12-15T14:26:00.000Z", "from": 4, "to": 6 }])
    );
    assert!(kept["projects"]["docs"].get("agents_changes").is_none());
    for answer in [
        world.board(json!({})),
        world.overview(json!({ "project": "Webhooks v2" })),
        serde_json::to_value(iii_kanban::plan::project_views(
            &world.board,
            &BoardContext::from(&world.config),
            true,
        ))
        .unwrap(),
    ] {
        assert!(!answer.to_string().contains("agents_changes"));
    }
}

#[test]
fn the_days_are_the_persons() {
    let world = World::new();
    // 14:26 in UTC is already Wednesday in Kiritimati.
    let answer = world.overview(json!({ "zone": "Pacific/Kiritimati" }));
    let due = project(&answer, "Webhooks v2")["due"].as_i64().unwrap();
    assert_eq!(answer["zone"], "Pacific/Kiritimati");
    assert_eq!(
        due,
        end(36) - 14 * 3_600_000,
        "Jan 5 is over 14 hours before UTC's"
    );
    let error = zone(Some("Mars/Base")).unwrap_err();
    assert!(error.contains("America/Sao_Paulo"));
}

#[test]
fn an_empty_board_answers_too() {
    let world = World {
        now: now(),
        board: Board::empty(),
        config: KanbanConfig::default(),
        sessions: Sessions::default(),
    };
    let answer = world.overview(json!({ "days": 7 }));
    for part in ["projects", "for_you", "working", "recent"] {
        assert_eq!(answer[part], json!([]), "{part}");
    }
    assert_eq!(
        answer["done"],
        json!({ "this_week": 0, "last_week": 0, "by_day": [0, 0, 0, 0, 0, 0, 0] })
    );
}

#[test]
fn a_project_with_nothing_in_it_has_no_dates() {
    let mut world = World::new();
    world.board.tickets.clear();
    let answer = world.overview(json!({ "project": "Webhooks v2" }));
    let row = &answer["projects"][0];
    assert_eq!(row["pace"], json!({ "per_week": null, "before": null }));
    assert_eq!(
        (&row["state"]["code"], &row["state"]["why"]),
        (&json!("none"), &json!("no_pace"))
    );
    assert_eq!(
        answer["burn"],
        json!({ "from": now().timestamp_millis() / 86_400_000 * 86_400_000, "scope": [0], "done": [0], "ahead": [], "low": [], "high": [] })
    );
}

#[test]
fn what_is_canceled_deleted_or_put_away_is_not_counted() {
    let mut world = World::new();
    world.change(80, |t| t.status = "canceled".into());
    world.change(81, |t| {
        t.deleted_at = Some("2026-12-15T10:00:00.000Z".into())
    });
    world.change(58, |t| {
        t.deleted_at = Some("2026-12-15T10:00:00.000Z".into())
    });
    world.board.projects.get_mut("mobile").unwrap().archived_at =
        Some("2026-12-15T10:00:00.000Z".into());
    world.board.projects.get_mut("billing").unwrap().archived_at =
        Some("2026-12-15T10:00:00.000Z".into());
    let answer = world.overview(json!({}));
    assert_eq!(project(&answer, "Webhooks v2")["counts"]["total"], 41);
    assert_eq!(answer["projects"].as_array().unwrap().len(), 3);
    assert_eq!(answer["done"]["this_week"], 23 - 8 - 6);
    let waits: Vec<String> = answer["for_you"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| text(&w["ticket"]["key"]))
        .collect();
    assert_eq!(
        waits,
        ["KAN-61", "KAN-77", "KAN-72"],
        "an agent of an archived project waits all the same"
    );
    // An archived project can still be read.
    let answer = world.overview(json!({ "project": "Billing migration" }));
    assert_eq!(answer["projects"][0]["counts"]["total"], 50);
}

#[test]
fn done_by_a_clock_ahead_of_ours_is_done_today_everywhere() {
    let mut world = World::new();
    let before = world.overview(json!({ "project": "Webhooks v2" }));
    // Its last move and what is kept from it, two days from now.
    world.change(56, |t| {
        let ahead = "2026-12-17T09:00:00.000Z".to_string();
        t.activity.clear();
        t.done_at = Some(ahead.clone());
        t.updated_at = ahead;
    });
    let after = world.overview(json!({ "project": "Webhooks v2" }));
    let (row, was) = (&after["projects"][0], &before["projects"][0]);
    assert_eq!(row["pace"]["per_week"], was["pace"]["per_week"]);
    let sum = |list: &Value| -> u64 {
        list.as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_u64)
            .sum()
    };
    assert_eq!(sum(&row["weeks"]), sum(&was["weeks"]));
    let last = |list: &Value| list.as_array().unwrap().last().unwrap().as_u64().unwrap();
    assert_eq!(last(&row["days"]), last(&was["days"]) + 1);
    assert_eq!(
        last(&after["done"]["by_day"]),
        last(&before["done"]["by_day"]) + 1
    );
    let burnt = |answer: &Value| last(&answer["burn"]["done"]);
    assert_eq!(burnt(&after), burnt(&before));
}

#[test]
fn a_canceled_ticket_starts_no_milestone() {
    let start = |world: &World, name: &str| {
        let answer = world.overview(json!({ "project": "Webhooks v2" }));
        let steps = answer["projects"][0]["milestones"].as_array().unwrap();
        let step = steps.iter().find(|step| step["name"] == name).unwrap();
        step["start"].as_i64().unwrap()
    };
    let mut world = World::new();
    let name = "Dashboard GA";
    world.board.milestones.get_mut("ga").unwrap().start_at = None;
    let as_is = start(&world, name);
    world.change(75, |t| {
        t.started_at = Some("2026-11-02T09:00:00.000Z".into())
    });
    assert!(start(&world, name) < as_is, "a live one does");
    world.change(75, |t| t.status = "canceled".into());
    assert_eq!(start(&world, name), as_is);
}

#[test]
fn a_new_done_column_counts_from_the_day_each_ticket_came_into_it() {
    let mut world = World::new();
    let count = |world: &World| {
        let answer = world.overview(json!({ "project": "Webhooks v2", "days": 14 }));
        let done: Vec<u64> = serde_json::from_value(answer["done"]["by_day"].clone()).unwrap();
        (answer["projects"][0]["counts"]["done"].clone(), done)
    };
    // The column `done` gives its place to another, and its tickets move there
    // three days ago: what is kept of them still says the old day, or nothing.
    world.config.columns.iter_mut().for_each(|column| {
        if column.id == "done" {
            (column.id, column.label) = ("shipped".into(), "Shipped".into());
        }
    });
    world.config.done_status = "shipped".into();
    let (done, by_day) = count(&world);
    assert_eq!((done, by_day.iter().sum::<u64>()), (json!(0), 0));
    let moved = "2026-12-12T10:00:00.000Z".to_string();
    for (number, kept) in [(56, Some("2026-11-20T10:00:00.000Z")), (55, None)] {
        world.change(number, |t| {
            t.status = "shipped".into();
            t.done_at = kept.map(String::from);
            t.updated_at = "2026-12-14T10:00:00.000Z".into();
            t.activity.push(
                serde_json::from_value(json!({
                    "id": "moved", "ticket_id": t.id, "seq": 9_999, "type": "ticket.moved", "actor": "user", "at": moved,
                    "changes": [{ "field": "status", "from": "done", "to": "shipped" }],
                }))
                .unwrap(),
            );
        });
    }
    let (done, by_day) = count(&world);
    assert_eq!(done, 2);
    assert_eq!(by_day, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
    // One that never moved into it takes its last write.
    world.change(56, |t| {
        t.activity.clear();
        t.done_at = None;
    });
    assert_eq!(count(&world).1, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0]);
}

/// Done, then in a column that was taken away since, then done again: once, the last time.
#[test]
fn a_column_that_is_gone_ends_the_day_a_ticket_was_done() {
    let mut world = World::new();
    world.change(56, |t| {
        t.status = "done".into();
        t.done_at = None;
        t.activity.clear();
        for (seq, to, day) in [(1, "done", 9), (2, "verifying", 10), (3, "done", 13)] {
            let moved = json!({
                "id": format!("moved-{seq}"), "ticket_id": t.id, "seq": seq, "type": "ticket.moved", "actor": "user",
                "at": format!("2026-12-{day:02}T10:00:00.000Z"),
                "changes": [{ "field": "status", "from": "todo", "to": to }],
            });
            t.activity.push(serde_json::from_value(moved).unwrap());
        }
    });
    let before = World::new();
    let by_day = |world: &World| -> Vec<i64> {
        let answer = world.overview(json!({ "project": "Webhooks v2", "days": 14 }));
        serde_json::from_value(answer["done"]["by_day"].clone()).unwrap()
    };
    // The 14 days end on the 15th, so the 9th is the eighth of them and the 13th the twelfth.
    let mut without = before;
    without.board.tickets.shift_remove(&boards::id(56));
    let (with, without) = (by_day(&world), by_day(&without));
    assert_eq!((with[7] - without[7], with[11] - without[11]), (0, 1));
}

#[test]
fn a_run_of_a_kit_comes_after_the_work() {
    let mut world = World::new();
    world.board.projects.get_mut("webhooks").unwrap().lead = Some("deepwork".into());
    let answer = world.overview(json!({}));
    let kinds: Vec<Value> = answer["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["kind"].clone())
        .collect();
    assert_eq!(json!(kinds), json!(["work", "work", "work", "work", "run"]));

    // Hundreds of finished runs don't fill the answer.
    for n in 0..200 {
        let run: iii_kanban::store::Project = serde_json::from_value(json!({
            "id": format!("run-{n}"), "name": format!("Run {n}"), "lead": "workflow",
            "created_at": format!("2026-10-01T00:{:02}:{:02}.000Z", n / 60, n % 60), "updated_at": "2026-10-01T00:00:00.000Z",
        }))
        .unwrap();
        world.board.projects.insert(run.id.clone(), run);
    }
    let answer = world.overview(json!({}));
    assert_eq!(answer["projects"].as_array().unwrap().len(), 4 + 40);
    assert_eq!(answer["left_out"]["projects"], 161);
    assert_eq!(answer["projects"][5]["name"], "Run 199", "the newest first");
}

#[test]
fn what_waits_for_the_person() {
    let mut world = World::new();
    let kinds = |world: &World| {
        let answer = world.overview(json!({ "project": "Webhooks v2" }));
        let waits = answer["for_you"].as_array().unwrap().clone();
        waits
            .iter()
            .map(|w| format!("{} {}", text(&w["ticket"]["key"]), text(&w["kind"])))
            .collect::<Vec<_>>()
    };
    // A criterion taken back, and it is not ready.
    world.change(61, |t| t.criteria[0].met = false);
    assert_eq!(kinds(&world), ["KAN-58 ask", "KAN-72 yours"]);
    // Every criterion met, but somebody works on it.
    world.change(61, |t| t.criteria[0].met = true);
    world.change(69, |t| {
        t.criteria = serde_json::from_value(
            json!([{ "id": "k", "text": "The time is right", "met": true }]),
        )
        .unwrap();
    });
    assert_eq!(
        kinds(&world),
        ["KAN-58 ask", "KAN-61 ready", "KAN-72 yours"]
    );
    world
        .sessions
        .ended("demo-time-zone", now().timestamp_millis());
    assert!(kinds(&world).contains(&"KAN-69 ready".to_string()));
    // Due later than in a week, it can wait; late, it can't.
    for (due, waits) in [
        ("2026-12-22", true),
        ("2026-12-23", false),
        ("2026-11-01", true),
        ("soon", false),
    ] {
        world.change(72, |t| t.due_at = Some(due.into()));
        assert_eq!(
            kinds(&world).contains(&"KAN-72 yours".to_string()),
            waits,
            "{due}"
        );
    }
}

#[test]
fn a_long_question_is_cut_and_its_options_are_not() {
    let mut world = World::new();
    let label = "ש".repeat(300);
    world.change(58, |t| {
        let question = t.comments.last_mut().unwrap().question.as_mut().unwrap();
        question.questions[0].question = "é".repeat(5_000);
        question.questions[0].options[0].label.clone_from(&label);
        let again = question.questions[0].clone();
        question.questions.push(again);
    });
    let answer = world.overview(json!({}));
    let question = &answer["for_you"][0]["question"];
    assert_eq!(text(&question["text"]).chars().count(), 301);
    assert_eq!(
        question["options"][0]["label"],
        json!(label),
        "the answer names it"
    );
    assert_eq!(question["more"], 1);
}

#[test]
fn a_row_says_who_works_on_it() {
    let world = World::new();
    let rows = world.rows(json!({ "milestone_id": "Signed payloads", "project_id": "Webhooks v2", "stages": ["doing", "review"] }));
    let row = |key: &str| rows.iter().find(|row| row["key"] == key).unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(row("KAN-58")["working"], Value::Null);
    assert_eq!(
        row("KAN-64")["working"],
        json!({ "session_id": "demo-node-sdk", "who": "frontend-engineer", "doing": "Running the tests, 61 of 96", "since": now().timestamp_millis() - 11 * 60_000 })
    );
    // Null when nobody is; not there at all in an event, which doesn't know.
    assert!(row("KAN-58").as_object().unwrap().contains_key("working"));
    let ticket = &world.board.tickets[&boards::id(64)];
    let summary =
        serde_json::to_value(iii_kanban::board::summarize(ticket, None, Vec::new())).unwrap();
    assert!(!summary.as_object().unwrap().contains_key("working"));
    let compact = world.rows(json!({ "compact": true, "limit": 1 }));
    assert!(compact[0].get("working").is_none());
}

#[test]
fn a_list_is_narrowed_and_sorted() {
    let world = World::new();
    let webhooks = |mut input: Value| {
        input["project_id"] = json!("Webhooks v2");
        world.keys(input)
    };
    assert_eq!(
        webhooks(json!({ "needs_you": true, "sort": "needs_you" })),
        ["KAN-58", "KAN-61", "KAN-72"]
    );
    let all = webhooks(json!({ "sort": "needs_you" }));
    assert_eq!(all.len(), 44);
    assert_eq!(
        all[..14],
        [
            "58", "61", "72", "69", "62", "64", "66", "70", "67", "71", "73", "75", "76", "79"
        ]
        .map(|n| format!("KAN-{n}"))
    );
    assert_eq!(all[14], "KAN-78", "the backlog after what is to do");
    assert_eq!(
        (all[20].as_str(), all[43].as_str()),
        ("KAN-56", "KAN-31"),
        "done, the last first"
    );
    let after = webhooks(json!({ "sort": "needs_you", "offset": 3, "limit": 2 }));
    assert_eq!(after, ["KAN-69", "KAN-62"], "a page of that order");

    assert_eq!(
        webhooks(json!({ "statuses": ["in_review", "ghost"] })),
        ["KAN-58", "KAN-61", "KAN-69"]
    );
    assert_eq!(webhooks(json!({ "stages": ["review", "doing"] })).len(), 7);
    assert!(webhooks(json!({ "stages": [] })).is_empty());
    assert_eq!(webhooks(json!({ "assignees": ["user", ""] })).len(), 8);
    assert_eq!(
        webhooks(json!({ "milestone_id": "", "stages": ["todo"] })),
        ["KAN-78"]
    );
    assert_eq!(webhooks(json!({ "milestone_id": "sa" })).len(), 10);
    assert_eq!(
        webhooks(json!({ "sort": "priority", "limit": 3 })),
        ["KAN-58", "KAN-62", "KAN-70"]
    );
    assert_eq!(
        webhooks(json!({ "sort": "updated", "limit": 1 })),
        ["KAN-66"],
        "its plan changed last"
    );
    let refused = |input: Value| {
        let input: TicketListInput = serde_json::from_value(input).unwrap();
        ticket_list_view(&world.board, &world.config, &input, &world.moment(None)).unwrap_err()
    };
    assert!(refused(json!({ "milestone_id": "Nothing like it" })).contains("Nothing like it"));
}

#[test]
fn the_board_has_the_milestones_with_their_dates() {
    let world = World::new();
    let input = BoardGetInput {
        limit: Some(1),
        ..BoardGetInput::default()
    };
    let view = board_view(&world.board, &world.config, &input, &world.moment(None));
    let view = serde_json::to_value(view).unwrap();
    let overview = world.overview(json!({}));
    let mut expected = Vec::new();
    for project in overview["projects"].as_array().unwrap() {
        for step in project["milestones"].as_array().unwrap() {
            let mut step = step.clone();
            step.as_object_mut().unwrap().remove("tickets");
            expected.push(step);
        }
    }
    assert_eq!(
        view["milestones"],
        json!(expected),
        "the same as in the overview"
    );
    assert_eq!(view["updated_at"], "2026-12-15T14:26:00.000Z");
}

#[test]
fn the_longest_answer_stays_short() {
    let mut world = World::new();
    let ask = world.board.tickets[&boards::id(58)].clone();
    // 45 projects of 60 tickets with names of 90 characters, and a question in each ticket.
    for p in 0..45 {
        let mut project = world.board.projects["webhooks"].clone();
        (project.id, project.name) = (
            format!("project-{p}"),
            format!("Project {p} {}", "n".repeat(80)),
        );
        for step in ["rp", "sp", "sa", "ga"] {
            let mut milestone = world.board.milestones[step].clone();
            milestone.id = format!("{step}-{p}");
            milestone.project_id.clone_from(&project.id);
            world
                .board
                .milestones
                .insert(milestone.id.clone(), milestone);
        }
        for n in 0..60 {
            let mut ticket = ask.clone();
            ticket.id = format!("0b51319a-0c9c-4061-bf02-{p:05}{n:07}");
            ticket.title = "t".repeat(90);
            ticket.project_id = Some(project.id.clone());
            ticket.milestone_ids = vec![format!("sp-{p}")];
            let question = ticket
                .comments
                .last_mut()
                .unwrap()
                .question
                .as_mut()
                .unwrap();
            question.questions[0].question = "q".repeat(5_000);
            question.about.as_mut().unwrap().why = Some("w".repeat(5_000));
            for option in &mut question.questions[0].options {
                option.description = Some("d".repeat(5_000));
            }
            world.board.tickets.insert(ticket.id.clone(), ticket);
        }
        world.board.projects.insert(project.id.clone(), project);
    }
    let answer = world.overview(json!({}));
    assert_eq!(answer["projects"].as_array().unwrap().len(), 50);
    assert_eq!(answer["for_you"].as_array().unwrap().len(), 40);
    assert_eq!(answer["left_out"]["for_you"], 45 * 60 + 4 - 40);
    let size = answer.to_string().len();
    assert!(size < 200_000, "{size} bytes");
    // A milestone that lost its tickets says nothing of them, rather than that it has none.
    let last = &project(&answer, &format!("Project 44 {}", "n".repeat(80)))["milestones"][1];
    assert_eq!(
        (last["counts"]["total"].as_u64(), last.get("tickets")),
        (Some(60), None)
    );
}

/// A character that JSON writes in six is six in the answer too.
#[test]
fn titles_of_odd_characters_keep_the_answer_short() {
    let mut world = World::new();
    for n in 0..300 {
        let mut ticket = world.board.tickets[&boards::id(58)].clone();
        ticket.id = format!("0b51319a-0c9c-4061-bf02-{n:012}");
        ticket.title = "\u{1}".repeat(200);
        ticket.comments.clear();
        world.board.tickets.insert(ticket.id.clone(), ticket);
    }
    let size = world
        .overview(json!({ "project": "Webhooks v2" }))
        .to_string()
        .len();
    assert!(size < 200_000, "{size} bytes");
}

/// The world as files a worker can be started on, dated from now: a demo.
/// `KANBAN_WORLD=<folder> cargo test --test overview write_the_world -- --ignored`
#[test]
#[ignore]
fn write_the_world() {
    let folder = std::env::var("KANBAN_WORLD").expect("KANBAN_WORLD names the folder");
    boards::write(&boards::board(Utc::now()), std::path::Path::new(&folder));
}
