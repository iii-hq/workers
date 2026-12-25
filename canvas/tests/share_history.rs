//! A history that is longer than a package: what goes of it, what stays, and
//! what each side is told.

mod engines;

use engines::*;
use iii_canvas::error::{Res, codes};
use iii_canvas::folder::{Canvas, objects};
use iii_canvas::share::{Arrived, MOST, Packed, Sent, pack, pack_rounds};

/// A page with these pictures, and no other like it.
fn page(words: &str, pictures: std::ops::RangeInclusive<u32>) -> String {
    let uses = pictures.map(|n| format!("<img src=assets/{n}.png>"));
    format!("<p>{words}{}", uses.collect::<String>())
}

/// Packs with these pictures as large as a picture can be.
fn packs(
    a: &Engine,
    (id, b): (&str, &Engine),
    large: std::ops::RangeInclusive<u32>,
    sent: Option<&Sent>,
) -> Res<(Vec<u8>, Packed)> {
    let mut package = Vec::new();
    let keys = (&a.key, b.key.public());
    let packed = a.store.look(id, |canvas: &mut Canvas| {
        large.for_each(|n| grow(canvas, &png(n, 1)));
        match sent {
            None => pack(canvas, keys, None, MOST, &mut package),
            Some(sent) => Ok(pack_rounds(canvas, keys, sent, MOST, &mut package)?.unwrap()),
        }
    })?;
    Ok((package, packed))
}

fn with_pictures(a: &Engine) -> String {
    let id = a.create("Large");
    for n in 1..=26 {
        a.file(&id, &format!("assets/{n}.png"), png(n, 1));
    }
    id
}

/// Four rounds. How the second one looked takes 208 MB by itself.
#[test]
fn the_oldest_rounds_go_without_how_they_looked() {
    // All of it at once, and as new rounds of a canvas that went before.
    for whole in [true, false] {
        let (a, b) = (Engine::new(), Engine::new());
        let there = with_pictures(&a);
        let first = (!whole).then(|| {
            a.round(&there, "Before", &[("other", "<p>Other")]);
            let (package, packed) = a.pack(&there, &b, None);
            (b.takes(&package), packed.sent)
        });
        a.round(&there, "One", &[("cart", "<p>one")]);
        a.round(&there, "Two", &[("cart", &page("two", 1..=26))]);
        a.round(&there, "Three", &[("cart", "<p>three")]);
        a.round(&there, "Four", &[("cart", "<p>four")]);
        let sent = first.as_ref().map(|(_, sent)| sent);
        let (package, packed) = packs(&a, (&there, &b), 1..=26, sent).unwrap();
        // The third one began as the second had ended. The first one would
        // fit, and it is older.
        assert_eq!(packed.without_look, 3, "whole: {whole}");
        assert!(package.len() < 20_000, "{}", package.len());

        let here = match (&first, b.receive(&package).unwrap()) {
            (None, Arrived::New { canvas_id }) => canvas_id,
            (Some((here, _)), Arrived::Newer { rounds, .. }) if rounds == [2, 3, 4, 5] => {
                here.clone()
            }
            (_, other) => panic!("{other:?}"),
        };
        let one = if whole { 1 } else { 2 };
        let said = b.with(&here, |canvas| {
            let said = |n: u32| Ok(canvas.round(n)?.summary.clone().unwrap());
            (one..one + 4).map(said).collect::<Res<Vec<_>>>()
        });
        assert_eq!(
            said,
            [
                "One is done",
                "Two is done",
                "Three is done",
                "Four is done"
            ]
        );
        let looks = b.with(&here, |canvas| {
            let kept = |n: u32| {
                let after = canvas.scene_after(n)?.boards;
                let cart = after.iter().find(|shown| shown.id == "cart").unwrap();
                Ok(canvas.is_kept(cart.version.as_deref().unwrap()))
            };
            (one..one + 4).map(kept).collect::<Res<Vec<_>>>()
        });
        assert_eq!(looks, [false, false, true, true]);
        let back = |n| {
            let back = |canvas: &mut Canvas| canvas.bring_back(n, None, None);
            b.store.with(&here, back)
        };
        assert_eq!(back(one + 1).unwrap_err().code, codes::DROPPED);
        let without = || {
            let came = b.with(&here, |canvas| Ok(canvas.file.came.clone()));
            Vec::from_iter(came.unwrap().without_look)
        };
        assert_eq!(without(), [one, one + 1]);

        // What stayed isn't taken for something the other engine has.
        a.with(&there, |canvas| canvas.bring_back(one, None, None));
        let (next, packed) = a.pack_rounds(&there, &b, &packed.sent).unwrap();
        assert_eq!(packed.without_look, 0);
        assert!(matches!(b.receive(&next).unwrap(), Arrived::Newer { .. }));
        assert_eq!(b.with(&here, |canvas| canvas.page("cart")), "<p>one");
        // It has it now, and the older round shows it again.
        assert!(back(one).is_ok());
        assert_eq!(without(), [one + 1]);
    }
}

/// Rounds of 192 MB and of 8 MB, each of which fits alone: the older stays.
#[test]
fn as_much_of_the_history_goes_as_there_is_room_for() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = with_pictures(&a);
    let mut picture = png(25, 1);
    picture.resize(8_000_000, 0);
    a.file(&there, "assets/25.png", &picture);
    a.round(&there, "Words", &[("cart", "<p>words")]);
    a.round(&there, "One", &[("cart", &page("one", 1..=24))]);
    a.round(&there, "Again", &[("cart", "<p>words")]);
    a.round(&there, "Two", &[("cart", &page("two", 25..=25))]);
    a.round(&there, "Now", &[("cart", "<p>words")]);
    let (package, packed) = packs(&a, (&there, &b), 1..=24, None).unwrap();
    // The first one, of words alone, shows what the last one does.
    assert_eq!((packed.without_look, packed.sent.rounds.len()), (2, 5));
    let went = |bytes: &[u8]| packed.sent.objects.contains(&objects::sha256(bytes));
    assert!(went(&picture) && !went(&png(1, 1)));
    let here = b.takes(&package);
    b.with(&here, |canvas| canvas.bring_back(4, None, None));
    let there = std::fs::read(b.path(&here, "assets/25.png")).unwrap();
    assert!(there == picture);
}

/// The bytes themselves, all the way, between engines whose packages take 2 MB.
#[test]
fn the_first_rounds_of_a_long_history_go_as_they_were_told() {
    let (mut a, mut b) = (Engine::new(), Engine::new());
    let there = long_history(&a, 80_000);
    a.limits.package = 2_000_000;
    let (package, packed) = a.pack(&there, &b, None);
    assert!(
        (1_900_000..=2_000_000).contains(&packed.header.size),
        "{}",
        packed.header.size
    );
    // Who takes less says so before anything is opened.
    b.limits.package = packed.header.size - 1;
    let refused = b.receive(&package).unwrap_err();
    assert_eq!(refused.code, codes::TOO_BIG, "{refused}");
    b.limits.package += 1;
    is_long_history(&b, &b.takes(&package), &packed);
}

/// What always goes has to fit.
#[test]
fn the_screens_there_are_now_dont_stay() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = with_pictures(&a);
    a.round(&there, "One", &[("cart", "<p>one")]);
    a.round(&there, "Two", &[("cart", &page("two", 1..=26))]);
    let refused = packs(&a, (&there, &b), 1..=26, None).unwrap_err();
    assert_eq!(refused.code, codes::TOO_BIG);
    let told = "this canvas takes 209 MB without how its earlier rounds looked, and a package takes 200 MB at most";
    assert_eq!(refused.message, told);
}

/// Somebody or something wrote over what the canvas keeps: who sends is told
/// which file it was, and what to do.
#[test]
fn a_damaged_file_is_named() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = a.create("Damaged");
    a.file(&there, "assets/old mug.png", png(4, 4));
    let page = "<p>one<img src='assets/old%20mug.png'>";
    a.round(&there, "One", &[("cart", page), ("sign", "<p>Open")]);
    a.file(&there, "assets/new.png", png(5, 5));
    a.round(&there, "Two", &[("cart", "<p>two<img src=assets/new.png>")]);
    let harm = |bytes: &[u8]| {
        let sha = objects::sha256(bytes);
        let place = a.path(&there, &format!("objects/{}/{}", &sha[..2], &sha[2..]));
        std::fs::write(place, vec![7; bytes.len()]).unwrap();
    };
    let sends = || {
        let mut package = Vec::new();
        let keys = (&a.key, b.key.public());
        let look = |canvas: &mut Canvas| pack(canvas, keys, None, MOST, &mut package);
        a.store.look(&there, look).map(|_| package)
    };
    let told = |words: &str, how: &str| {
        let refused = sends().map(drop).unwrap_err();
        assert_eq!(refused.code, codes::BROKEN);
        assert!(refused.message.starts_with(words), "{refused}");
        assert!(refused.message.contains(how), "{refused}");
    };

    // The files were there for a while: nothing reads them once more unless
    // somebody saves them.
    let hour = std::time::Duration::from_secs(3_600);
    for place in ["assets/new.png", "boards/sign.html"] {
        let file = std::fs::File::options()
            .write(true)
            .open(a.path(&there, place))
            .unwrap();
        file.set_modified(std::time::SystemTime::now() - hour)
            .unwrap();
    }
    assert!(sends().is_ok());

    // What there is now goes whole or not at all, and can be kept again.
    let save = |place: &str| {
        let place = a.path(&there, place);
        let bytes = std::fs::read(&place).unwrap();
        std::fs::write(place, bytes).unwrap();
    };
    harm(&png(5, 5));
    for _ in 0..2 {
        told(
            "\"assets/new.png\" of the screen \"cart\" was damaged",
            "Save it",
        );
    }
    save("assets/new.png");
    assert!(sends().is_ok());
    harm(b"<p>Open");
    for _ in 0..2 {
        told("the screen \"sign\" was damaged", "Save it");
    }
    save("boards/sign.html");
    assert!(sends().is_ok());
    let look = |canvas: &mut Canvas| {
        let version = canvas.board("sign")?.version.clone().unwrap();
        Ok(objects::get(&canvas.dir, &version)?.unwrap())
    };
    harm(&a.with(&there, look));
    for _ in 0..2 {
        told("the screen \"sign\" was damaged", "Draw it");
    }
    a.draw(&there, "sign", "<p>Open");
    a.with(&there, |canvas| canvas.finish(None, None));
    assert!(sends().is_ok());

    // An old round can go without it, once whoever sends knows.
    harm(&png(4, 4));
    told(
        "\"assets/old mug.png\" of the screen \"cart\" in round 1 was damaged",
        "Send the canvas again",
    );
    let package = sends().unwrap();
    let here = b.takes(&package);
    let said = b.with(&here, |canvas| Ok(canvas.round(1)?.summary.clone()));
    assert_eq!(said.as_deref(), Some("One is done"));
    let back = b
        .store
        .with(&here, |canvas| canvas.bring_back(1, None, None));
    assert_eq!(back.unwrap_err().code, codes::DROPPED);
    assert_eq!(
        b.with(&here, |canvas| canvas.page("cart")),
        "<p>two<img src=assets/new.png>"
    );
}
