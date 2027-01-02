//! Somebody saves the same file over and over with their own tools, as fast as
//! they can, while this worker writes it too. Which of them wins each time is
//! the machine's affair; that nothing is lost isn't. What happens at each
//! moment is told one by one in `src/folder/meanwhile_tests.rs`.
#![cfg(any(target_os = "linux", target_vendor = "apple"))]

mod support;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iii_canvas::error::codes;
use iii_canvas::folder::objects::sha256;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde_json::{Value, json};
use support::desk;

/// Saves `text(n)` over and over until told to stop, each in exchange for what
/// was in the place: so it knows which of its saves somebody else went over,
/// and with what.
fn saves(place: &Path, text: fn(u32) -> String, stop: &AtomicBool) -> Vec<(u32, String)> {
    let half = place.with_file_name(".saving");
    let (mut over, began) = (Vec::new(), Instant::now());
    for n in 0.. {
        // A test that failed tells nobody to stop.
        if stop.load(Ordering::Relaxed) || began.elapsed() > Duration::from_secs(120) {
            break;
        }
        std::fs::write(&half, text(n)).unwrap();
        match renameat_with(CWD, &half, CWD, place, RenameFlags::EXCHANGE) {
            Ok(()) => {
                let was = std::fs::read_to_string(&half).unwrap();
                if n > 0 && was != text(n - 1) {
                    over.push((n - 1, was));
                }
            }
            Err(_) => std::fs::rename(&half, place).unwrap(),
        }
        std::thread::sleep(Duration::from_micros(u64::from(n % 40) * 100));
    }
    let _ = std::fs::remove_file(&half);
    over
}

/// Runs `work` while somebody saves this file. Which saves were gone over.
async fn while_saving(
    place: &Path,
    text: fn(u32) -> String,
    work: impl Future<Output = ()>,
) -> Vec<(u32, String)> {
    let stop = Arc::new(AtomicBool::new(false));
    let (place, told) = (place.to_path_buf(), stop.clone());
    let saving = tokio::task::spawn_blocking(move || saves(&place, text, &told));
    work.await;
    stop.store(true, Ordering::Relaxed);
    saving.await.unwrap()
}

fn kept(folder: &Path) -> Vec<String> {
    let shelves = std::fs::read_dir(folder.join("objects")).into_iter();
    let shelves = shelves.flatten().map(|shelf| shelf.unwrap().path());
    let files = shelves.flat_map(|shelf| std::fs::read_dir(shelf).unwrap());
    files
        .map(|file| std::fs::read(file.unwrap().path()).unwrap())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect()
}

/// Those that are in no version.
fn nowhere(folder: &Path, over: &[(u32, String)], text: fn(u32) -> String) -> Vec<u32> {
    let kept = kept(folder);
    let lost = over.iter().filter(|(n, _)| !kept.contains(&text(*n)));
    lost.map(|(n, _)| *n).collect()
}

fn theirs(n: u32) -> String {
    format!("<p>theirs {n}</p><b>price</b>")
}

#[tokio::test(flavor = "multi_thread")]
async fn no_save_is_lost_to_a_screen_drawn_over_it() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>first").await;
    let folder = desk.worker.store.folder_of(&canvas);
    let place = folder.join("boards/cart.html");
    let over = while_saving(&place, theirs, async {
        for n in 0..100 {
            let draw =
                json!({ "canvas_id": canvas, "board": "cart", "html": format!("<p>ours {n}") });
            desk.call("canvas::board::write", draw).await;
        }
    });
    let over = over.await;
    // Whole, whoever's it is.
    let whole = |text: &str| text.starts_with("<p>ours ") || text.ends_with("</p><b>price</b>");
    assert!(over.iter().all(|(_, now)| whole(now)), "{over:?}");
    assert_eq!(nowhere(&folder, &over, theirs), [0; 0]);
    // The canvas shows what is there.
    let last = std::fs::read_to_string(&place).unwrap();
    assert!(whole(&last), "{last}");
    let read = json!({ "canvas_id": canvas, "board": "cart" });
    let read = desk.call("canvas::board::read", read).await;
    assert_eq!(read["text"].as_str().unwrap().trim_end(), last);
}

/// An edit is made in what is there, or says that it wasn't.
#[tokio::test(flavor = "multi_thread")]
async fn no_save_is_lost_to_an_edit() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", &theirs(0)).await;
    let folder = desk.worker.store.folder_of(&canvas);
    let edits = json!([{ "old": "<b>price</b>", "new": "<b>price</b><i>new</i>" }]);
    let place = folder.join("boards/cart.html");
    let over = while_saving(&place, theirs, async {
        for n in 0..60 {
            let mut edit = json!({ "canvas_id": canvas, "board": "cart", "edits": edits });
            // Half of them say which version they were made for.
            if n % 2 == 0 {
                let seen = desk.get(&canvas).await;
                edit["version"] = seen["boards"][0]["version"].clone();
            }
            if let Err(refusal) = desk.try_call("canvas::board::edit", edit).await {
                assert_eq!(refusal.code, codes::CHANGED, "{refusal}");
            }
        }
    });
    let over = over.await;
    for (_, now) in &over {
        let of = now.strip_prefix("<p>theirs ").unwrap_or_default();
        assert!(of.contains("</p><b>price</b>"), "{now}");
    }
    assert_eq!(nowhere(&folder, &over, theirs), [0; 0]);
}

/// A round brought back can be undone, with what was saved while it was.
#[tokio::test(flavor = "multi_thread")]
async fn no_save_is_lost_to_a_round_brought_back() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>first").await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", done).await;
    let folder = desk.worker.store.folder_of(&canvas);
    let place = folder.join("boards/cart.html");
    let over = while_saving(&place, theirs, async {
        for _ in 0..60 {
            let back = json!({ "canvas_id": canvas, "round": 1 });
            desk.call("canvas::rounds::bring-back", back).await;
        }
    });
    let over = over.await;
    assert_eq!(nowhere(&folder, &over, theirs), [0; 0]);
    // Each is how a round began, and can be brought back from it.
    let rounds = std::fs::read_dir(folder.join("rounds")).unwrap();
    let rounds: Vec<Value> = rounds
        .map(|round| std::fs::read(round.unwrap().path()).unwrap())
        .map(|round| serde_json::from_slice(&round).unwrap())
        .collect();
    let versions: Vec<&str> = rounds
        .iter()
        .filter_map(|round| round["before"]["boards"][0]["version"].as_str())
        .collect();
    let kept = kept(&folder);
    let shown = |n: u32| {
        let sha = sha256(theirs(n).as_bytes());
        kept.iter().any(|version| {
            version.contains(&sha) && versions.contains(&&*sha256(version.as_bytes()))
        })
    };
    let unshown: Vec<_> = over.iter().filter(|(n, _)| !shown(*n)).collect();
    assert!(unshown.is_empty(), "{unshown:?} of {}", over.len());
}

/// What was agreed is one file for all: a line saved there is never dropped.
#[tokio::test(flavor = "multi_thread")]
async fn no_save_is_lost_to_what_was_agreed() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let folder = desk.worker.store.folder_of(&canvas);
    let text = |n| format!("- Theirs {n}\n");
    let place = folder.join("agreed.md");
    let over = while_saving(&place, text, async {
        for n in 0..100 {
            let add = json!({ "canvas_id": canvas, "add": [format!("Ours {n}")] });
            if let Err(refusal) = desk.try_call("canvas::agreed::write", add).await {
                assert_eq!(refusal.code, codes::CHANGED, "{refusal}");
            }
        }
    });
    let over = over.await;
    let kept = kept(&folder);
    for (n, now) in over {
        // It is in what was put there, or among the versions.
        assert!(
            now.starts_with(&text(n)) || kept.contains(&text(n)),
            "{n}: {now}"
        );
    }
}
