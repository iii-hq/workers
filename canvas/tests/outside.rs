//! Somebody writes a screen's file with their own tools at the very moment
//! this worker writes it too.
#![cfg(unix)]

mod support;

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iii_canvas::error::codes;
use iii_canvas::folder::objects::sha256;
use serde_json::{Value, json};
use support::desk;

/// Saves a file as editors do: whole, and then in its place.
fn save(place: &Path, text: &str) {
    let half = place.with_file_name(".saving");
    std::fs::write(&half, text).unwrap();
    std::fs::rename(&half, place).unwrap();
}

/// As simpler programs do: over what is there, in two goes.
fn save_in_place(place: &Path, text: &str) {
    let mut file = std::fs::File::create(place).unwrap();
    let (first, rest) = text.split_at(text.len() / 2);
    file.write_all(first.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(1));
    file.write_all(rest.as_bytes()).unwrap();
}

type Save = fn(&Path, &str);

fn kept(folder: &Path) -> Vec<String> {
    let shelves = std::fs::read_dir(folder.join("objects")).unwrap();
    let files = shelves.flat_map(|shelf| std::fs::read_dir(shelf.unwrap().path()).unwrap());
    files
        .map(|file| std::fs::read(file.unwrap().path()).unwrap())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect()
}

/// Saves `text(n)` over and over until told to stop. What was put in the place
/// of each, when it wasn't a save of its own.
fn saves(
    save: Save,
    place: &Path,
    text: fn(u32) -> String,
    stop: &AtomicBool,
) -> Vec<(u32, String)> {
    let (mut over, began) = (Vec::new(), Instant::now());
    for n in 0.. {
        // A test that failed tells nobody to stop.
        if stop.load(Ordering::Relaxed) || began.elapsed() > Duration::from_secs(60) {
            break;
        }
        let own = text(n);
        save(place, &own);
        let until = Instant::now() + Duration::from_micros(u64::from(n % 40) * 100);
        loop {
            let mut now = std::fs::read_to_string(place).unwrap();
            if now != own {
                // One that is refused is there for less than a moment.
                std::thread::sleep(Duration::from_millis(2));
                now = std::fs::read_to_string(place).unwrap();
            }
            if now != own {
                over.push((n, now));
                break;
            }
            if Instant::now() > until {
                break;
            }
        }
    }
    over
}

/// Runs `work` while somebody saves the screen `cart` over and over. What was
/// put in the place of each save.
async fn while_saving(
    folder: &Path,
    save: Save,
    text: fn(u32) -> String,
    work: impl Future<Output = ()>,
) -> Vec<(u32, String)> {
    let place = folder.join("boards/cart.html");
    let stop = Arc::new(AtomicBool::new(false));
    let told = stop.clone();
    let saving = tokio::task::spawn_blocking(move || saves(save, &place, text, &told));
    work.await;
    stop.store(true, Ordering::Relaxed);
    saving.await.unwrap()
}

fn nowhere(folder: &Path, over: &[(u32, String)], text: fn(u32) -> String) -> Vec<u32> {
    let kept = kept(folder);
    let lost = over.iter().filter(|(n, _)| !kept.contains(&text(*n)));
    lost.map(|(n, _)| *n).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_drawn_over_a_save_leaves_it_among_the_versions() {
    for save in [save, save_in_place] {
        drawn_over(save).await;
    }
}

async fn drawn_over(save: Save) {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>first").await;
    let folder = desk.worker.store.folder_of(&canvas);
    let theirs = |n| format!("<p>theirs {n}");
    let over = while_saving(&folder, save, theirs, async {
        for n in 0..100 {
            let draw =
                json!({ "canvas_id": canvas, "board": "cart", "html": format!("<p>ours {n}") });
            desk.call("canvas::board::write", draw).await;
        }
    });
    let over = over.await;
    // Whole, whoever's it is.
    let whole = |(_, now): &(u32, String)| now.starts_with("<p>ours ");
    assert!(over.len() > 20 && over.iter().all(whole), "{over:?}");
    assert_eq!(nowhere(&folder, &over, theirs), [0; 0]);
    // Nothing half is left, on the disk or on the canvas.
    let last = std::fs::read_to_string(folder.join("boards/cart.html")).unwrap();
    assert!(
        last.starts_with("<p>ours ") || last.starts_with("<p>theirs "),
        "{last}"
    );
    let read = json!({ "canvas_id": canvas, "board": "cart" });
    let read = desk.call("canvas::board::read", read).await;
    assert_eq!(read["text"].as_str().unwrap().trim_end(), last);
}

/// An edit is made in what is there, also when that was saved a moment ago.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_never_undoes_a_save() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let theirs = |n| format!("<p>theirs {n}</p><b>price</b>");
    desk.draw(&canvas, "cart", &theirs(0)).await;
    let folder = desk.worker.store.folder_of(&canvas);
    let edits = json!([{ "old": "<b>price</b>", "new": "<b>price</b><i>new</i>" }]);
    let (mut made, mut refused) = (0, 0);
    let over = while_saving(&folder, save, theirs, async {
        for n in 0..100 {
            let mut edit = json!({ "canvas_id": canvas, "board": "cart", "edits": edits });
            // Half of them say which version they were made for.
            if n % 2 == 0 {
                let seen = desk.get(&canvas).await;
                edit["version"] = seen["boards"][0]["version"].clone();
            }
            match desk.try_call("canvas::board::edit", edit).await {
                Ok(_) => made += 1,
                Err(refusal) => {
                    assert_eq!(refusal.code, codes::CHANGED, "{refusal}");
                    refused += 1;
                }
            }
        }
    });
    let over = over.await;
    assert!(
        made > 20 && over.len() > 20,
        "{made} made, {refused} refused"
    );
    for (n, now) in &over {
        assert!(
            now.starts_with(&format!("<p>theirs {n}</p><b>price</b><i>new")),
            "{n}: {now}"
        );
    }
}

/// A round brought back can be undone, with what was saved while it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_round_brought_back_keeps_a_save() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>first").await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", done).await;
    let folder = desk.worker.store.folder_of(&canvas);
    let theirs = |n| format!("<p>theirs {n}");
    let over = while_saving(&folder, save, theirs, async {
        for _ in 0..60 {
            let back = json!({ "canvas_id": canvas, "round": 1 });
            desk.call("canvas::rounds::bring-back", back).await;
        }
    });
    let over = over.await;
    assert!(over.len() > 10, "{over:?}");
    assert_eq!(nowhere(&folder, &over, theirs), [0; 0]);
    // Each is how a round began, and can be brought back from it.
    let rounds = std::fs::read_dir(folder.join("rounds")).unwrap();
    let before: Vec<Value> = rounds
        .map(|round| std::fs::read(round.unwrap().path()).unwrap())
        .map(|round| serde_json::from_slice(&round).unwrap())
        .collect();
    let versions: Vec<&str> = before
        .iter()
        .filter_map(|round: &Value| round["before"]["boards"][0]["version"].as_str())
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
async fn what_was_agreed_is_changed_and_not_replaced() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let folder = desk.worker.store.folder_of(&canvas);
    let place = folder.join("agreed.md");
    let stop = Arc::new(AtomicBool::new(false));
    let told = stop.clone();
    let text = |n| format!("- Theirs {n}\n");
    let saving = tokio::task::spawn_blocking(move || saves(save, &place, text, &told));
    for n in 0..100 {
        let add = json!({ "canvas_id": canvas, "add": [format!("Ours {n}")] });
        if let Err(refusal) = desk.try_call("canvas::agreed::write", add).await {
            assert_eq!(refusal.code, codes::CHANGED, "{refusal}");
        }
    }
    stop.store(true, Ordering::Relaxed);
    let over = saving.await.unwrap();
    assert!(over.len() > 20);
    for (n, now) in over {
        assert!(
            now.starts_with(&format!("- Theirs {n}\n- Ours")),
            "{n}: {now}"
        );
    }
}
