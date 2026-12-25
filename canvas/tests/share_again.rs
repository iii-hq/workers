//! A package that comes again once its canvas isn't here any more.

mod engines;

use engines::*;
use iii_canvas::error::codes;
use iii_canvas::share::{Arrived, Ask, MOST, Why, pack};
use iii_sealed_package::Kind;
use serde_json::{Value, json};

fn older(have: u32) -> Arrived {
    let canvas_id = None;
    Arrived::Older { canvas_id, have }
}

const ALREADY: Arrived = Arrived::Already { canvas_id: None };

#[test]
fn what_was_deleted_here_stays_deleted() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let (whole, first) = a.pack(&there, &b, None);
    let here = b.takes(&whole);
    a.round(&there, "Third", &[("cart", "<p>3")]);
    let (third, second) = a.pack_rounds(&there, &b, &first.sent).unwrap();
    assert!(matches!(b.receive(&third).unwrap(), Arrived::Newer { .. }));
    // One that B never had: it was made before the next one, and got lost.
    let (lost, _) = a.pack(&there, &b, Some(&first.sent));
    b.store.delete(&here).unwrap();

    let nothing = b.disk();
    for _ in 0..2 {
        assert_eq!(b.receive(&whole).unwrap(), ALREADY);
        assert_eq!(b.receive(&third).unwrap(), ALREADY);
        assert_eq!(b.receive(&lost).unwrap(), older(2));
    }
    // Nor do its new rounds begin it again.
    a.round(&there, "Fourth", &[("cart", "<p>4")]);
    let (fourth, last) = a.pack_rounds(&there, &b, &second.sent).unwrap();
    let ask = Arrived::Ask(Ask {
        canvas: first.sent.canvas.clone(),
        have: None,
        why: Why::Gone,
    });
    assert_eq!(b.receive(&fourth).unwrap(), ask);
    assert!(b.disk() == nothing, "nothing changed");
    // Another worker on the same disk knows it too.
    let b = Engine {
        store: iii_canvas::folder::Store::new(b.store.folder().to_path_buf(), |_| {}).unwrap(),
        ..b
    };
    assert_eq!(b.receive(&whole).unwrap(), ALREADY);

    // A person on A sends it once more.
    let (again, _) = a.pack(&there, &b, Some(&last.sent));
    let new = b.takes(&again);
    assert_eq!(b.with(&new, |canvas| canvas.page("cart")), "<p>4");
    b.store.delete(&new).unwrap();
    assert_eq!(b.receive(&again).unwrap(), ALREADY);
    assert_eq!(b.receive(&whole).unwrap(), ALREADY);
    assert_eq!(b.receive(&lost).unwrap(), older(4));
}

/// Somebody drew on the first copy, so the canvas came again beside it: that
/// one was deleted, and the first one isn't it.
#[test]
fn an_older_copy_doesnt_bring_back_the_one_that_was_deleted() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let (package, first) = a.pack(&there, &b, None);
    let mine = b.takes(&package);
    b.round(&mine, "Mine", &[("cart", "<p>mine")]);
    let (whole, second) = a.pack(&there, &b, Some(&first.sent));
    let beside = b.takes(&whole);
    b.store.delete(&beside).unwrap();
    assert_eq!(b.receive(&whole).unwrap(), ALREADY);
    assert_eq!(b.receive(&package).unwrap(), ALREADY);
    a.round(&there, "Third", &[("cart", "<p>3")]);
    let (next, _) = a.pack_rounds(&there, &b, &second.sent).unwrap();
    let Arrived::Ask(ask) = b.receive(&next).unwrap() else {
        panic!("it went on something");
    };
    assert_eq!(ask.why, Why::Gone);
    assert_eq!(b.ids(), [mine.as_str()]);
    assert_eq!(b.with(&mine, |canvas| canvas.page("cart")), "<p>mine");
}

/// By somebody who took its folder away, or broke it first.
#[test]
fn it_is_remembered_however_the_canvas_went() {
    for breaks in [true, false] {
        let (a, b) = (Engine::new(), Engine::new());
        let (package, _) = a.pack(&checkout(&a), &b, None);
        let here = b.takes(&package);
        match breaks {
            true => {
                b.file(&here, "canvas.json", "{ \"half\": ");
                b.store.delete(&here).unwrap();
            }
            false => std::fs::remove_dir_all(b.store.folder_of(&here)).unwrap(),
        }
        assert_eq!(b.receive(&package).unwrap(), ALREADY);
    }
}

/// Whoever sends can't make it forget: neither what others sent nor its own.
#[test]
fn nothing_is_forgotten_to_make_room() {
    let (a, b, c) = (Engine::new(), Engine::new(), Engine::new());
    let of = |a: &Engine| {
        let (package, _) = a.pack(&checkout(a), &b, None);
        b.store.delete(&b.takes(&package)).unwrap();
        package
    };
    let (theirs, first) = (of(&c), of(&a));
    // As many more of A's canvases as are remembered.
    let folder = b.store.folder().join("taken_in");
    let folders = std::fs::read_dir(&folder).unwrap();
    let mut folders = folders.map(|folder| folder.unwrap().path());
    let of_a = folders.find(|folder| {
        let file = std::fs::read_dir(folder).unwrap().next().unwrap().unwrap();
        let said = std::fs::read_to_string(file.path()).unwrap();
        said.contains(&a.key.public().to_string())
    });
    let of_a = of_a.unwrap();
    for n in 1..5_000 {
        std::fs::write(of_a.join(format!("{n}.json")), "{}").unwrap();
    }
    let (next, _) = a.pack(&checkout(&a), &b, None);
    let refused = b.receive(&next).unwrap_err();
    assert_eq!(refused.code, codes::TOO_BIG, "{refused}");
    assert!(b.ids().is_empty());
    for known in [&first, &theirs] {
        assert_eq!(b.receive(known).unwrap(), ALREADY);
    }
    // One it knows goes on, and so does everybody else.
    let mut more = files(&first, &b);
    let mut canvas: Value = serde_json::from_slice(&more[0].1).unwrap();
    canvas["nth"] = json!(2);
    more[0].1 = canvas.to_string().into_bytes();
    b.takes(&sealed(Kind::Canvas, &more, &a, &b));
    let (other, _) = c.pack(&checkout(&c), &b, None);
    b.takes(&other);

    // Nor does a file that nobody can read any more let one in.
    let first = std::fs::read_dir(&of_a).unwrap();
    for file in first {
        std::fs::write(file.unwrap().path(), "{ \"half\": ").unwrap();
    }
    let refused = b.receive(&sealed(Kind::Canvas, &more, &a, &b)).unwrap_err();
    assert_eq!(refused.code, codes::BROKEN);
}

/// An engine that sends to itself would have the canvas twice, and each new
/// round would find its own.
#[test]
fn a_canvas_goes_to_another_engine() {
    let a = Engine::new();
    let there = checkout(&a);
    let mut package = Vec::new();
    let keys = (&a.key, a.key.public());
    let look =
        |canvas: &mut iii_canvas::folder::Canvas| pack(canvas, keys, None, MOST, &mut package);
    let refused = a.store.look(&there, look).unwrap_err();
    assert_eq!(refused.code, codes::BAD_REQUEST);
    assert!(package.is_empty());
    // Nor is one that was sealed all the same.
    let b = Engine::new();
    let files = files(&a.pack(&there, &b, None).0, &b);
    let before = a.disk();
    let refused = a
        .receive(&sealed(Kind::Canvas, &files, &a, &a))
        .unwrap_err();
    assert_eq!(refused.code, codes::PACKAGE);
    assert!(
        refused.message.ends_with("it is this engine's own"),
        "{refused}"
    );
    assert!(a.disk() == before);
}
