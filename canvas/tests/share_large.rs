//! A canvas of almost 200 MB, once with few large files and once with many
//! small ones: how long it takes, and that neither engine has it in memory.
//! Alone in its file, because it counts the memory of the whole process.
//!
//! `cargo test --release --test share_large -- --ignored --nocapture`

mod engines;

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Seek;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use engines::*;
use iii_canvas::folder::Canvas;
use iii_canvas::share::{Arrived, Sent, pack, receive};
use iii_sealed_package::unseal;

struct Counts;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counts {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, there: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(there, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counts = Counts;

/// Runs `work`, and says how long it took and how much memory at most.
fn timed<T>(what: &str, work: impl FnOnce() -> T) -> (T, usize) {
    let before = NOW.load(Ordering::Relaxed);
    MOST.store(before, Ordering::Relaxed);
    let began = Instant::now();
    let done = work();
    let took = began.elapsed();
    let most = MOST.load(Ordering::Relaxed).saturating_sub(before);
    println!("  {what}: {took:.2?}, {} MB of memory", most / 1_000_000);
    (done, most)
}

fn goes(files: usize, size: usize) {
    let (a, b) = (Engine::new(), Engine::new());
    let there = a.create("Large");
    let screens = files.div_ceil(100).max(5);
    for file in 0..files {
        let place = format!("assets/{file}.bin");
        a.file(&there, &place, bytes(file, size));
    }
    for screen in 0..screens {
        let mine = (0..files).filter(|file| file % screens == screen);
        let page: String = mine
            .map(|file| format!("<img src=assets/{file}.bin>"))
            .collect();
        a.draw(&there, &format!("screen-{screen}"), page);
    }
    a.with(&there, |canvas| canvas.finish(None, None));
    println!("{files} files of {size} bytes, on {screens} screens:");
    let whole = |sent: Option<&Sent>| {
        let mut package = tempfile::tempfile().unwrap();
        let keys = (&a.key, b.key.public());
        let look = |canvas: &mut Canvas| pack(canvas, keys, sent, a.limits.package, &mut package);
        let packed = a.store.look(&there, look).unwrap();
        println!("    {} bytes", package.metadata().unwrap().len());
        package.rewind().unwrap();
        (package, packed.sent)
    };
    let take = |package: &mut std::fs::File| {
        let incoming = unseal(package, &b.key, a.key.public()).unwrap();
        receive(&b.store, incoming, "Ana", b.limits).unwrap()
    };
    let ((mut package, first), packing) = timed("packed", || whole(None));
    let (arrived, taking) = timed("taken in", || take(&mut package));
    let Arrived::New { canvas_id: here } = arrived else {
        panic!("{arrived:?}");
    };
    a.round(&there, "Next", &[("screen-0", "<p>Smaller")]);
    let (next, _) = timed("a round packed", || {
        a.pack_rounds(&there, &b, &first).unwrap()
    });
    println!("    {} bytes", next.0.len());
    timed("a round taken in", || b.receive(&next.0)).0.unwrap();
    let (mut package, last) = whole(Some(&next.1.sent));
    assert_eq!(last.nth, 3);
    let (_, again) = timed("the whole on what is there", || take(&mut package));
    assert_eq!(
        b.with(&here, |canvas| canvas.page("screen-0")),
        "<p>Smaller"
    );
    for memory in [packing, taking, again] {
        assert!(memory < 60_000_000, "{memory}");
    }
}

/// As `the_first_rounds_of_a_long_history_go_as_they_were_told`, as large as it
/// gets.
fn a_history_goes() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = long_history(&a, 8_000_000);
    println!("30 rounds of 8 MB:");
    let ((package, packed), packing) = timed("packed", || a.pack(&there, &b, None));
    println!(
        "    {} bytes, {} rounds without how they looked",
        package.len(),
        packed.without_look
    );
    let (here, _) = timed("taken in", || b.takes(&package));
    is_long_history(&b, &here, &packed);
    // The package itself is in memory here.
    assert!(packing < 460_000_000, "{packing}");
}

#[test]
#[ignore = "writes two gigabytes"]
fn two_hundred_megabytes_go_and_come() {
    goes(24, 8_000_000);
    goes(1_900, 100_000);
    a_history_goes();
}
