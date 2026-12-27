//! What the board costs with 3,000 tickets. Run by hand, on a release build:
//! `cargo test --release --test measure -- --ignored --nocapture`.

mod world;

use std::sync::{Arc, RwLock};
use std::time::Instant;

use iii_kanban::board::next_at;
use iii_kanban::config::KanbanConfig;
use iii_kanban::progress::{StepInput, set_plan};
use iii_kanban::store::BoardStore;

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
            set_plan(board, "t-1500", None, Some(Some(&words)), "qa", &at)
        };
        println!("  plans.json of {} KB", plans.len() / 1024);
        println!(
            "  one plan written: {:.1} ms",
            median!(20, cold.update(&mut plan).await.unwrap())
        );
    }
}
