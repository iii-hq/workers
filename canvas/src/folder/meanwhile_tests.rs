//! Somebody saves a file at the very moment this worker writes it, each time in
//! the order the test says.

use std::cell::Cell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use super::boards::Draw;
use super::moments::{Moment, beside};
use super::testing::*;
use super::*;
use crate::error::Refusal;
use crate::page::edit::Edit;

const PAGE: &str = "boards/cart.html";
const DAY: i64 = 24 * 60 * 60 * 1_000;

/// Saves a file as editors do: whole, and then in its place.
fn save(place: &Path, text: &str) {
    let half = place.with_file_name(".saving");
    fs::write(&half, text).unwrap();
    fs::rename(&half, place).unwrap();
}

fn theirs(n: u32) -> String {
    format!("<p>theirs {n}</p><b>price</b>")
}

/// Saves `text(1)`, `text(2)`… at the moments of these numbers, counted from 1.
/// How many there were.
fn saver(
    place: PathBuf,
    text: fn(u32) -> String,
    at: impl Fn(Moment, u32) -> bool + 'static,
) -> (impl FnMut(Moment) + 'static, Rc<Cell<u32>>) {
    let saved = Rc::new(Cell::new(0));
    let (count, mut before, mut after) = (saved.clone(), 0, 0);
    let somebody = move |moment| {
        let nth = match moment {
            Moment::Before => &mut before,
            Moment::After => &mut after,
            Moment::Waited => return,
        };
        *nth += 1;
        if at(moment, *nth) {
            saved.set(saved.get() + 1);
            save(&place, &text(saved.get()));
        }
    };
    (somebody, count)
}

fn once(moment: Moment, nth: u32) -> bool {
    (moment, nth) == (Moment::Before, 1)
}

/// The second one as the first is about to be given back.
fn twice(moment: Moment, _: u32) -> bool {
    moment == Moment::Before
}

fn is_kept(box_: &Box_, bytes: impl AsRef<[u8]>) -> bool {
    let sha = objects::sha256(bytes.as_ref());
    box_.path(&format!("objects/{}/{}", &sha[..2], &sha[2..]))
        .exists()
}

fn text(box_: &Box_, place: &str) -> String {
    fs::read_to_string(box_.path(place)).unwrap()
}

/// The names in a folder that no canvas shows.
fn others(box_: &Box_, folder: &str) -> Vec<String> {
    let names = fs::read_dir(box_.path(folder)).unwrap();
    let names = names.map(|name| name.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names
        .filter(|name| name.starts_with('.') || name.contains(".found-"))
        .collect();
    names.sort();
    names
}

fn edit(box_: &Box_, over: Option<String>) -> Res<String> {
    let new = Edit {
        old: "<b>price</b>".into(),
        new: "<b>price</b><i>new</i>".into(),
        all: false,
    };
    box_.with(|canvas| canvas.edit("cart", &[new], over))?;
    Ok(text(box_, PAGE))
}

fn refused<T>(done: Res<T>) -> Refusal {
    let refusal = done.err().expect("it was done");
    assert_eq!(refusal.code, codes::CHANGED, "{refusal}");
    refusal
}

#[test]
fn a_screen_drawn_over_a_save_leaves_it_among_the_versions() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    let (somebody, _) = saver(box_.path(PAGE), theirs, once);
    beside(somebody, || box_.draw("cart", "<p>ours"));
    assert_eq!(text(&box_, PAGE), "<p>ours");
    assert!(is_kept(&box_, theirs(1)));
    assert_eq!(others(&box_, "boards"), [""; 0]);
    assert_eq!(box_.with(|canvas| canvas.page("cart")).unwrap(), "<p>ours");
}

/// As simpler programs save: over what is there, in two goes.
#[test]
fn who_is_in_the_middle_of_writing_is_waited_for() {
    // The first go before the worker looks at what it has in hand, or after.
    for first in [Moment::Before, Moment::Waited] {
        let box_ = canvas();
        box_.draw("cart", "<p>first");
        let place = box_.path(PAGE);
        let mut parts = ["<p>theirs, all", " of it"].into_iter();
        let mut file = None;
        let somebody = move |moment| {
            if moment == Moment::Before {
                let opened = fs::File::options().write(true).open(&place).unwrap();
                // It is being written, whatever the hour.
                let soon = SystemTime::now() + Duration::from_secs(3_600);
                opened.set_modified(soon).unwrap();
                file = Some(opened);
            }
            if (moment == first || moment == Moment::Waited)
                && let (Some(file), Some(part)) = (&mut file, parts.next())
            {
                if part.starts_with('<') {
                    file.set_len(0).unwrap();
                }
                file.write_all(part.as_bytes()).unwrap();
            }
        };
        beside(somebody, || box_.draw("cart", "<p>ours"));
        assert_eq!(text(&box_, PAGE), "<p>ours");
        assert!(is_kept(&box_, "<p>theirs, all of it"), "{first:?}");
    }
}

#[test]
fn an_edit_is_made_again_on_what_was_saved() {
    let box_ = canvas();
    box_.draw("cart", &theirs(0));
    let (somebody, _) = saver(box_.path(PAGE), theirs, once);
    let now = beside(somebody, || edit(&box_, None)).unwrap();
    assert_eq!(now, format!("{}<i>new</i>", theirs(1)));

    // One made for a version is not: they read that one.
    let version = box_.board("cart").version;
    let (somebody, _) = saver(box_.path(PAGE), theirs, once);
    refused(beside(somebody, || edit(&box_, version)));
    assert_eq!(text(&box_, PAGE), theirs(1));
}

#[test]
fn an_edit_gives_up_on_who_never_rests() {
    let box_ = canvas();
    box_.draw("cart", &theirs(0));
    let (somebody, saved) = saver(box_.path(PAGE), theirs, |_, _| true);
    let refusal = refused(beside(somebody, || edit(&box_, None)));
    assert!(refusal.message.contains("again and again"), "{refusal}");
    assert!((10..200).contains(&saved.get()), "{}", saved.get());
    let last = text(&box_, PAGE);
    for n in 1..=saved.get() {
        assert!(last == theirs(n) || is_kept(&box_, theirs(n)), "{n}");
    }
    assert!(!last.contains("new"), "{last}");
    assert_eq!(others(&box_, "boards"), [""; 0]);
}

/// They save again before they get their place back.
#[test]
fn what_was_saved_last_stays_and_the_one_before_is_kept() {
    let after: fn(Moment, u32) -> bool = |moment, nth| {
        let saves = [(Moment::Before, 1), (Moment::After, 1)];
        saves.contains(&(moment, nth))
    };
    for at in [after, twice] {
        let box_ = canvas();
        let version = box_.draw("cart", &theirs(0)).version;
        let (somebody, saved) = saver(box_.path(PAGE), theirs, at);
        refused(beside(somebody, || edit(&box_, version)));
        let last = saved.get();
        assert!(last > 1);
        let now = text(&box_, PAGE);
        for n in 1..=last {
            assert!(now == theirs(n) || is_kept(&box_, theirs(n)), "{n}");
        }
        assert_eq!(others(&box_, "boards"), [""; 0]);
    }

    // What was agreed is no version of anything, and is kept all the same.
    let agreed = |n: u32| format!("- Theirs {n}\n");
    let box_ = canvas();
    box_.file("agreed.md", agreed(0));
    let (somebody, saved) = saver(box_.path("agreed.md"), agreed, after);
    let was = agreed(0);
    let add = || box_.with(|canvas| canvas.agree(&was, &format!("{was}- Ours")));
    refused(beside(somebody, add));
    assert_eq!((text(&box_, "agreed.md"), saved.get()), (agreed(2), 2));
    assert!(is_kept(&box_, agreed(1)));
    assert_eq!(others(&box_, ""), [""; 0]);
}

#[test]
fn what_was_agreed_is_not_emptied_over_a_save() {
    let agreed = |n: u32| format!("- Theirs {n}\n");
    let box_ = canvas();
    box_.file("agreed.md", agreed(0));
    for new in ["", "- Ours"] {
        let was = text(&box_, "agreed.md");
        let (somebody, _) = saver(box_.path("agreed.md"), agreed, once);
        refused(beside(somebody, || {
            box_.with(|canvas| canvas.agree(&was, new))
        }));
        assert_eq!(text(&box_, "agreed.md"), agreed(1));
        // The same again, now that they rest.
        box_.file("agreed.md", agreed(0));
    }
    box_.with(|canvas| canvas.agree(&agreed(0), "")).unwrap();
    assert!(!box_.path("agreed.md").exists());
}

/// A round brought back can be undone, with what was saved while it was.
#[test]
fn a_round_brought_back_keeps_a_save() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    box_.finish();
    let (somebody, _) = saver(box_.path(PAGE), theirs, once);
    let back = beside(somebody, || {
        box_.with(|canvas| canvas.bring_back(1, None, None))
    });
    assert_eq!(text(&box_, PAGE), "<p>first");
    let before = back.unwrap().before.unwrap();
    let version = before.boards[0].version.clone().unwrap();
    let shown = box_.with(|canvas| canvas.version(&version)).unwrap();
    assert_eq!(shown.source.sha(), objects::sha256(theirs(1).as_bytes()));
}

/// The worker is killed with somebody's save in hand, and starts again.
#[test]
fn a_crash_with_a_save_in_hand_loses_nothing() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    for (place, was, theirs) in [
        (PAGE, "<p>first", "<p>theirs"),
        ("agreed.md", "", "- Theirs"),
        ("assets/ui.css", "", "p { color: red }"),
    ] {
        let crash = |canvas: &mut Canvas| {
            let half = canvas.dir.half(&rel(place), b"<p>ours")?;
            // They save it now, a file they wrote long before.
            box_.file(place, theirs);
            let old = SystemTime::now() - Duration::from_secs(3_600);
            let file = fs::File::options().write(true).open(box_.path(place));
            file.unwrap().set_modified(old).unwrap();
            let in_hand = half.over(Some(&objects::sha256(was.as_bytes())))?;
            std::mem::forget(in_hand.expect("it was saved meanwhile"));
            Ok(())
        };
        box_.with(crash).unwrap();
        assert!(!is_kept(&box_, theirs), "{place}: only in hand");
    }
    assert_eq!(others(&box_, "boards").len(), 1);

    let box_ = box_.again();
    assert_eq!(box_.store.sweep_halves().unwrap(), 3);
    for folder in ["", "boards", "assets"] {
        assert_eq!(others(&box_, folder), [""; 0], "{folder}");
    }
    let all = ["<p>theirs", "- Theirs", "p { color: red }"];
    let kept = |box_: &Box_| all.iter().all(|bytes| is_kept(box_, bytes));
    assert!(kept(&box_));
    assert_eq!(box_.with(|canvas| canvas.page("cart")).unwrap(), "<p>ours");
    // As long as any other version nobody shows.
    box_.store.sweep(90).unwrap();
    assert!(kept(&box_));
    box_.store.pass(2 * DAY);
    box_.boards();
    box_.store.pass(2 * DAY);
    box_.store.sweep(90).unwrap();
    assert!(!is_kept(&box_, "<p>theirs"));
}

/// What can't be kept with the versions gets a name a person finds.
#[test]
fn a_folder_and_a_large_file_are_found_after_a_crash() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    box_.file("boards/.half-0123456789-cart.html/notes.txt", "mine");
    box_.file("assets/.half-0123456789-film.gif", "");
    let film = fs::File::create(box_.path("assets/.half-0123456789-film.gif"));
    film.unwrap().set_len(MAX_FILE + 1).unwrap();
    box_.file(".half-0123456789-canvas.json", "{ \"half\": ");
    #[cfg(unix)]
    {
        box_.file("elsewhere", "stays");
        let link = box_.path("boards/.half-0123456789-link.html");
        std::os::unix::fs::symlink(box_.path("elsewhere"), link).unwrap();
    }
    let long_ago = |canvas: &mut Canvas| {
        let mut gone = 0;
        for folder in ["", "boards", "assets"] {
            gone += canvas.rescue(folder, i64::MAX)?;
        }
        Ok(gone)
    };
    let links = usize::from(cfg!(unix));
    assert_eq!(box_.with(long_ago).unwrap(), 1 + links);
    assert_eq!(others(&box_, "boards"), ["cart.html.found-01234567"]);
    assert_eq!(
        text(&box_, "boards/cart.html.found-01234567/notes.txt"),
        "mine"
    );
    assert_eq!(others(&box_, "assets"), ["film.gif.found-01234567"]);
    assert_eq!(others(&box_, ""), [""; 0]);
    assert!(!is_kept(&box_, "{ \"half\": "), "it is this worker's own");
    #[cfg(unix)]
    assert_eq!(text(&box_, "elsewhere"), "stays");
    assert_eq!(box_.boards().len(), 1, "they are no screens");
}

/// The name it would get is somebody's already: it gets the next one.
#[test]
fn what_is_found_takes_nobodys_name() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    box_.file("boards/.half-0123456789-cart.html/notes.txt", "mine");
    box_.file("boards/cart.html.found-01234567", "theirs");
    box_.file("assets/.half-0123456789-film.gif", "");
    let film = fs::File::create(box_.path("assets/.half-0123456789-film.gif"));
    film.unwrap().set_len(MAX_FILE + 1).unwrap();
    box_.file("assets/film.gif.found-01234567", "theirs");
    box_.file("assets/film.gif.found-01234567-2/notes.txt", "theirs");
    for folder in ["boards", "assets"] {
        let gone = box_.with(|canvas| canvas.rescue(folder, i64::MAX));
        assert_eq!(gone.unwrap(), 0, "{folder}: all of it is there");
    }
    let found = "boards/cart.html.found-01234567";
    assert_eq!(text(&box_, found), "theirs");
    assert_eq!(text(&box_, &format!("{found}-2/notes.txt")), "mine");
    let found = "assets/film.gif.found-01234567";
    assert_eq!(text(&box_, found), "theirs");
    assert_eq!(text(&box_, &format!("{found}-2/notes.txt")), "theirs");
    let film = fs::metadata(box_.path(&format!("{found}-3"))).unwrap();
    assert_eq!(film.len(), MAX_FILE + 1);
}

/// One thing that can't be rescued holds up nothing else.
#[cfg(unix)]
#[test]
fn a_sweep_goes_on_past_what_it_cant_rescue() {
    use std::os::unix::fs::PermissionsExt;
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    let nobodys = box_.with(|canvas| objects::put(&canvas.dir, b"nobody's"));
    nobodys.unwrap();
    let old = SystemTime::now() - Duration::from_secs(3_600);
    let left = |place: &str, bytes: &[u8]| {
        box_.file(place, bytes);
        let file = fs::File::options().write(true).open(box_.path(place));
        file.unwrap().set_modified(old).unwrap();
    };
    let large = vec![b'x'; MAX_FILE as usize + 1];
    left("boards/.half-0123456789-cart.html", &large);
    left("assets/.half-0123456789-ui.css", b"p { color: red }");
    let may = |mode: u32| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(box_.path("boards"), mode).unwrap();
    };
    may(0o555);
    assert_eq!(box_.store.sweep_halves().unwrap(), 1);
    assert!(is_kept(&box_, "p { color: red }"));
    assert_eq!(others(&box_, "assets"), [""; 0]);
    assert_eq!(others(&box_, "boards"), [".half-0123456789-cart.html"]);
    // Nor does one beside it, when all the names it could get are taken.
    let stuck = "assets/.half-0000000000-film.gif";
    left(stuck, &large);
    let taken = "assets/film.gif.found-00000000";
    box_.file(taken, "theirs");
    for n in 2..=100 {
        box_.file(&format!("{taken}-{n}"), "theirs");
    }
    left("assets/.half-1111111111-ui.css", b"p { color: pink }");
    assert_eq!(box_.store.sweep_halves().unwrap(), 1);
    assert!(is_kept(&box_, "p { color: pink }"));
    assert!(box_.path(stuck).exists());
    // Nor does a folder it can't look in.
    left("assets/.half-9876543210-ui.css", b"p { color: blue }");
    may(0o000);
    assert_eq!(box_.store.sweep_halves().unwrap(), 1);
    assert!(is_kept(&box_, "p { color: blue }"));
    may(0o555);
    // Nor what the daily one is for.
    box_.store.pass(2 * DAY);
    box_.boards();
    box_.store.pass(2 * DAY);
    assert!(box_.store.sweep(90).unwrap() > 0);
    assert!(!is_kept(&box_, "nobody's"));
    // Once it can be, it is.
    may(0o755);
    box_.store.sweep_halves().unwrap();
    assert_eq!(others(&box_, "boards"), ["cart.html.found-01234567"]);
}

/// Somebody puts something in the place that is no screen.
#[test]
fn a_folder_keeps_its_place_and_a_large_file_is_left_beside() {
    let box_ = canvas();
    box_.draw("cart", "<p>first");
    let place = box_.path(PAGE);
    let mut first = true;
    let somebody = move |moment| {
        if moment == Moment::Before && std::mem::take(&mut first) {
            fs::remove_file(&place).unwrap();
            fs::create_dir(&place).unwrap();
            fs::write(place.join("notes.txt"), "mine").unwrap();
        }
    };
    let draw = |page: &str| Draw {
        id: "cart".into(),
        bytes: page.into(),
        ..Draw::default()
    };
    let drawn = beside(somebody, || {
        box_.with(|canvas| canvas.draw(draw("<p>ours")))
    });
    assert_eq!(drawn.unwrap_err().code, codes::DISK);
    assert_eq!(text(&box_, "boards/cart.html/notes.txt"), "mine");
    assert_eq!(others(&box_, "boards"), [""; 0]);

    let box_ = canvas();
    box_.draw("cart", "<p>first");
    let place = box_.path(PAGE);
    let somebody = move |moment| {
        if moment == Moment::Before {
            let large = fs::File::create(&place).unwrap();
            large.set_len(MAX_FILE + 1).unwrap();
        }
    };
    beside(somebody, || box_.draw("cart", "<p>ours"));
    assert_eq!(text(&box_, PAGE), "<p>ours");
    let [large] = &others(&box_, "boards")[..] else {
        panic!("it is nowhere");
    };
    assert!(large.starts_with("cart.html.found-"), "{large}");
    let size = fs::metadata(box_.path(&format!("boards/{large}"))).unwrap();
    assert_eq!(size.len(), MAX_FILE + 1);
}
