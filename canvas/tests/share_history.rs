//! A history that is longer than a package: what goes of it, what stays, and
//! what each side is told.

mod engines;

use engines::*;
use iii_canvas::error::{Res, codes};
use iii_canvas::folder::{Canvas, objects};
use iii_canvas::share::{Arrived, Packed, Sent, pack, pack_rounds};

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
            None => pack(canvas, keys, None, &mut package),
            Some(sent) => Ok(pack_rounds(canvas, keys, sent, &mut package)?.unwrap()),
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

        // What stayed isn't taken for something the other engine has.
        a.with(&there, |canvas| canvas.bring_back(one, None, None));
        let (next, packed) = a.pack_rounds(&there, &b, &packed.sent).unwrap();
        assert_eq!(packed.without_look, 0);
        assert!(matches!(b.receive(&next).unwrap(), Arrived::Newer { .. }));
        assert_eq!(b.with(&here, |canvas| canvas.page("cart")), "<p>one");
        // It has it now, and the older round shows it again.
        assert!(back(one).is_ok());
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
