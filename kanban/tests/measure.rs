//! What the board costs with 3,000 tickets, and what a ticket that comes after
//! others adds with 5,000. Run by hand, on a release build:
//! `cargo test --release --test measure -- --ignored --nocapture`.

mod world;

use std::sync::{Arc, RwLock};
use std::time::Instant;

use iii_kanban::board::{BoardContext, UpdatePatch, find_ticket, next_at, update_ticket};
use iii_kanban::config::KanbanConfig;
use iii_kanban::days::{Calendar, instant, zone};
use iii_kanban::functions::{
    BoardGetInput, TicketListInput, TicketSort, board_view, ticket_get_view, ticket_list_view,
};
use iii_kanban::overview::{OverviewInput, overview};
use iii_kanban::progress::{StepInput, set_plan};
use iii_kanban::store::{Board, BoardStore};
use iii_kanban::working::{Moment, Sessions, who_works};

const AT: &str = "2026-12-15T14:26:00.000Z";

fn store(dir: &std::path::Path) -> BoardStore {
    BoardStore::new(Arc::new(RwLock::new(KanbanConfig {
        data_path: dir.display().to_string(),
        ..KanbanConfig::default()
    })))
}

/// The middle one of `times` runs, in milliseconds.
macro_rules! median {
    ($times:expr, $run:expr) => {{
        let mut spent = Vec::new();
        for _ in 0..$times {
            let started = Instant::now();
            let _ = $run;
            spent.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        spent.sort_by(f64::total_cmp);
        spent[spent.len() / 2]
    }};
}

#[tokio::test]
#[ignore]
async fn three_thousand_tickets() {
    for version in [3, 4] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("board.json");
        let raw = serde_json::to_string_pretty(&world::big(version, 3000)).unwrap();
        std::fs::write(&file, &raw).unwrap();
        println!("version {version}: board.json of {} KB", raw.len() / 1024);

        let cold = store(dir.path());
        println!(
            "  first read: {:.1} ms",
            median!(1, cold.read().await.unwrap())
        );
        println!(
            "  next reads: {:.2} ms",
            median!(20, cold.read().await.unwrap())
        );
        let write = |board: &mut iii_kanban::store::Board, _: &KanbanConfig| {
            board
                .tickets
                .get_mut("t-1500")
                .unwrap()
                .labels
                .push("x".into());
            Ok(())
        };
        println!(
            "  first write: {:.1} ms",
            median!(1, cold.update(write).await.unwrap())
        );
        println!(
            "  next writes: {:.1} ms",
            median!(20, cold.update(write).await.unwrap())
        );
        println!(
            "  size after: {} KB",
            std::fs::metadata(&file).unwrap().len() / 1024
        );

        // Every ticket with a plan of eight steps, then one of them written alone.
        let steps: Vec<StepInput> = (0..8)
            .map(|n| StepInput::Title(format!("Step {n}: sign the payload and check it")))
            .collect();
        cold.update(|board, _| {
            for id in board.tickets.keys().cloned().collect::<Vec<_>>() {
                set_plan(board, &id, Some(&steps), Some(Some("Running")), "qa", AT)?;
            }
            Ok(())
        })
        .await
        .unwrap();
        let plans = std::fs::metadata(dir.path().join("plans.json")).unwrap();
        let mut n = 0;
        let mut plan = |board: &mut iii_kanban::store::Board, _: &KanbanConfig| {
            n += 1;
            let at = next_at(board, 0);
            let words = format!("Running the tests, {n} of 96");
            Ok(set_plan(
                board,
                "t-1500",
                None,
                Some(Some(&words)),
                "qa",
                &at,
            )?)
        };
        println!("  plans.json of {} KB", plans.len() / 1024);
        println!(
            "  one plan written: {:.1} ms",
            median!(20, cold.update(&mut plan).await.unwrap())
        );
    }
}

#[tokio::test]
#[ignore]
async fn the_overview_of_three_thousand_tickets() {
    let dir = tempfile::tempdir().unwrap();
    let raw = serde_json::to_string(&world::big(4, 3000)).unwrap();
    std::fs::write(dir.path().join("board.json"), raw).unwrap();
    let store = store(dir.path());
    let (board, config) = (store.read().await.unwrap(), store.config());
    let context = BoardContext::from(&config);
    let now = instant(AT).unwrap();
    let mut sessions = Sessions::default();
    for n in 0..10 {
        sessions.began(&format!("session-{n}"), now.timestamp_millis(), true);
    }
    // As a screen asks: with a zone, and so with its offsets.
    let given = Some("America/New_York".to_string());
    let moment = || Moment {
        calendar: Calendar::new(now, zone(given.as_deref()).unwrap()),
        workers: who_works(&board, &context, &sessions),
        person: Default::default(),
    };
    println!("  who works, 10 sessions: {:.1} ms", median!(20, moment()));
    let told = |name: &str, spent: f64, size: usize| {
        println!("  {name}: {spent:.1} ms, {} KB", size / 1024);
    };
    for project in [None, Some("Project 3".to_string())] {
        let input = OverviewInput {
            project,
            zone: given.clone(),
            ..OverviewInput::default()
        };
        let read = || overview(&board, &config, &input, &moment()).unwrap();
        let size = serde_json::to_vec(&read()).unwrap().len();
        let name = format!("overview of {}", input.project.as_deref().unwrap_or("all"));
        told(&name, median!(20, read()), size);
    }
    for limit in [None, Some(50)] {
        let input = BoardGetInput {
            limit,
            zone: given.clone(),
            ..BoardGetInput::default()
        };
        let read = || board_view(&board, &config, &input, &moment());
        let size = serde_json::to_vec(&read()).unwrap().len();
        let name = format!("board::get, {limit:?} a column");
        told(&name, median!(20, read()), size);
    }
    let input = TicketListInput {
        sort: TicketSort::NeedsYou,
        limit: Some(50),
        zone: given.clone(),
        ..TicketListInput::default()
    };
    let read = || ticket_list_view(&board, &config, &input, &moment()).unwrap();
    let size = serde_json::to_vec(&read()).unwrap().len();
    told("ticket::list by needs_you", median!(20, read()), size);
}

/// The same with no ticket after another, and with each but the last after the
/// three before it: a chain of the whole board, which a write walks to the end.
#[test]
#[ignore]
fn five_thousand_tickets_that_come_after_others() {
    let config = KanbanConfig::default();
    let context = BoardContext::from(&config);
    let moment = Moment {
        calendar: Calendar::new(instant(AT).unwrap(), zone(None).unwrap()),
        workers: Vec::new(),
        person: Default::default(),
    };
    for many in [0, 3] {
        let mut board: Board = serde_json::from_value(world::big(4, 5000)).unwrap();
        for n in 1..5000 {
            let before = (1..=many).filter(|back| n > *back);
            let ids = before.map(|back| format!("t-{}", n - back)).collect();
            board.tickets.get_mut(&format!("t-{n}")).unwrap().after_ids = ids;
        }
        println!("each after {many} others");
        let told = |name: &str, spent: f64, size: usize| {
            println!("  {name}: {spent:.1} ms, {} KB", size / 1024);
        };
        let input = BoardGetInput::default();
        let read = || serde_json::to_vec(&board_view(&board, &config, &input, &moment)).unwrap();
        told("board::get", median!(20, read()), read().len());
        let input = OverviewInput {
            project: Some("Project 3".into()),
            ..OverviewInput::default()
        };
        let read = || {
            let answer = overview(&board, &config, &input, &moment).unwrap();
            serde_json::to_vec(&answer).unwrap()
        };
        told("overview of one", median!(20, read()), read().len());
        let ticket = find_ticket(&board, "KAN-2500").unwrap();
        let read = || {
            let answer = ticket_get_view(&board, ticket, &config, &moment);
            serde_json::to_vec(&answer).unwrap()
        };
        told("ticket::get", median!(20, read()), read().len());
        let mut put = |key: &str, after: &str| {
            let patch = UpdatePatch {
                after: Some(vec![after.into()]),
                ..UpdatePatch::default()
            };
            update_ticket(&mut board, key, &patch, "user", &context, AT)
        };
        // The end of the chain and the one before it, in turns: each a change.
        let mut ends = ["KAN-4999", "KAN-4998"].into_iter().cycle();
        let mut write = || {
            let written = put("KAN-5000", ends.next().unwrap()).unwrap().unwrap();
            assert_eq!(written.changes.len(), 1);
        };
        println!("  one put after another: {:.2} ms", median!(20, write()));
        if many > 0 {
            let mut refuse = || assert!(put("KAN-1", "KAN-4999").is_err());
            println!("  a circle refused: {:.2} ms", median!(20, refuse()));
        }
    }
}
