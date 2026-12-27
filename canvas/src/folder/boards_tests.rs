use super::super::testing::*;
use super::super::{Event, layout::overlaps};
use super::*;
use crate::page::kind::tests::png;

fn draw(id: &str, bytes: &[u8]) -> Draw {
    Draw {
        id: id.into(),
        bytes: bytes.into(),
        ..Draw::default()
    }
}

#[test]
fn a_picture_of_a_screen_is_as_large_as_the_screen_was() {
    assert_eq!(natural(1_170, 2_532), (390, 844));
    assert_eq!(natural(1_290, 2_796), (430, 932));
    assert_eq!(natural(780, 1_688), (390, 844));
    assert_eq!(natural(2_880, 1_800), (1_440, 900));
    assert_eq!(natural(1_440, 900), (1_440, 900));
    assert_eq!(natural(2_048, 2_732), (1_024, 1_366));
    assert_eq!(natural(9, 9), (40, 40));
    assert_eq!(natural(7_680, 1_000), (3_840, 500));
    assert_eq!(natural(9_000, 9_000), (3_840, 3_840));
    assert_eq!(natural(10, 90_000), (40, 20_000));
}

#[test]
fn a_screen_is_drawn_changed_and_taken_off() {
    let box_ = canvas();
    let page = b"<h1>Cart</h1>";
    let board = box_
        .with(|canvas| {
            canvas.draw(Draw {
                title: Some("Your  cart\n".into()),
                section: Some("Checkout".into()),
                size: (Some(1_440), Some(900)),
                ..draw("cart", page)
            })
        })
        .unwrap();
    assert_eq!(board.title, "Your cart");
    assert_eq!(
        (board.w, board.h, board.section.as_deref()),
        (1_440, 900, Some("checkout"))
    );
    assert_eq!(std::fs::read(box_.path("boards/cart.html")).unwrap(), page);
    assert_eq!(box_.board("cart"), board, "nothing else was there to find");

    let edit = Edit {
        old: "Cart".into(),
        new: "Bag".into(),
        all: false,
    };
    let edited = box_
        .with(|canvas| canvas.edit("cart", &[edit], None))
        .unwrap();
    assert_eq!(edited.0.title, "Your cart", "what wasn't said stays");
    assert_eq!(
        box_.with(|canvas| canvas.page("cart")).unwrap(),
        "<h1>Bag</h1>"
    );

    // A picture in its place.
    box_.with(|canvas| canvas.draw(draw("cart", &png(780, 1_688))))
        .unwrap();
    assert!(!box_.path("boards/cart.html").exists());
    assert!(box_.path("boards/cart.png").exists());
    let refused = box_.with(|canvas| canvas.page("cart")).unwrap_err();
    assert_eq!(refused.code, codes::UNSUPPORTED);

    box_.with(|canvas| canvas.remove_boards(&["cart".into()]))
        .unwrap();
    assert!(box_.boards().is_empty());
    assert!(!box_.path("boards/cart.png").exists());
    box_.with(|canvas| {
        assert!(canvas.file.sections.is_empty(), "nothing is left in it");
        Ok(())
    })
    .unwrap();
}

#[test]
fn what_cant_be_a_screen_is_refused_and_changes_nothing() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    let before = std::fs::read(box_.path("canvas.json")).unwrap();
    box_.heard();
    let large = [b"<p>".to_vec(), vec![b'x'; 8 * 1024 * 1024]].concat();
    for (draw, code) in [
        (draw("../cart", b"<p>x"), codes::BAD_REQUEST),
        (draw("Cart", b"<p>x"), codes::BAD_REQUEST),
        (draw("", b"<p>x"), codes::BAD_REQUEST),
        (draw("cart", b"root:x:0:0"), codes::UNSUPPORTED),
        (draw("cart", b""), codes::UNSUPPORTED),
        (draw("cart", b"<p>\xff\xfe"), codes::UNSUPPORTED),
        (draw("cart", &large), codes::TOO_BIG),
        (
            Draw {
                size: (Some(0), None),
                ..draw("cart", b"<p>x")
            },
            codes::BAD_REQUEST,
        ),
        (
            Draw {
                assets: vec![("../../x.png".into(), vec![])],
                ..draw("cart", b"<p>x")
            },
            codes::BAD_REQUEST,
        ),
        (
            Draw {
                over: Some("old".into()),
                ..draw("cart", b"<p>x")
            },
            codes::CHANGED,
        ),
        (
            Draw {
                over: Some("old".into()),
                ..draw("new", b"<p>x")
            },
            codes::CHANGED,
        ),
    ] {
        let what = format!("{:?} {}", draw.id, draw.bytes.len());
        let refused = box_.with(|canvas| canvas.draw(draw)).unwrap_err();
        assert_eq!(refused.code, code, "{what}: {refused}");
    }
    assert_eq!(std::fs::read(box_.path("canvas.json")).unwrap(), before);
    assert_eq!(box_.heard(), []);
}

#[test]
fn files_come_with_the_screen_that_uses_them() {
    let box_ = canvas();
    let with = |id: &str, w: u32| Draw {
        assets: vec![("img/mug.png".into(), png(w, 4))],
        ..draw(id, b"<img src=assets/img/mug.png>")
    };
    let cart = box_.with(|canvas| canvas.draw(with("cart", 4))).unwrap();
    assert_eq!(cart.uses, ["assets/img/mug.png"]);
    // The next screen brings another picture of that name.
    box_.with(|canvas| canvas.draw(with("pay", 8))).unwrap();
    assert_ne!(box_.board("cart").version, cart.version);
}

#[test]
fn screens_to_come_are_outlined_where_they_will_be() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    let desk = Outline {
        size: (Some(1_440), Some(900)),
        section: Some("Desktop".into()),
        title: Some("The whole checkout".into()),
        ..outline("desk")
    };
    let round = box_
        .with(|canvas| canvas.plan(vec![outline("cart"), desk]))
        .unwrap();
    assert_eq!(round, 1, "it was being drawn already");
    let desk = box_.board("desk");
    assert_eq!((desk.w, desk.version.clone()), (1_440, None));
    assert!(overlaps(&box_.boards()).is_empty());
    box_.draw("desk", "<p>1");
    let drawn = box_.board("desk");
    assert_eq!(
        (drawn.x, drawn.y, drawn.w, &drawn.title),
        (desk.x, desk.y, 1_440, &desk.title)
    );
    assert!(
        box_.board("cart").version.is_some(),
        "it stays until it is drawn again"
    );
    let twice = box_.with(|canvas| canvas.plan(vec![outline("a"), outline("a")]));
    assert_eq!(twice.unwrap_err().code, codes::BAD_REQUEST);
    assert_eq!(box_.boards().len(), 2);
}

#[test]
fn a_person_puts_screens_where_they_like() {
    let box_ = canvas();
    for id in ["a", "b", "c"] {
        box_.draw(id, "<p>1");
    }
    box_.finish();
    box_.heard();
    let grouped = Outline {
        section: Some("States".into()),
        ..outline("c")
    };
    box_.with(|canvas| canvas.place(vec![grouped], false))
        .unwrap();
    assert_eq!(box_.board("c").section.as_deref(), Some("states"));
    box_.with(|canvas| canvas.place_at("a", 9_000, -40))
        .unwrap();
    assert_eq!((box_.board("a").x, box_.board("a").y), (9_000, -40));
    box_.with(|canvas| canvas.rename_section("states", "When it goes wrong"))
        .unwrap();
    assert!(
        box_.with(|canvas| Ok(canvas.drawing().is_none())).unwrap(),
        "no round for that"
    );
    assert!(box_.heard().iter().all(|event| matches!(
        event,
        Event::Changed {
            what: What::Places,
            ..
        }
    )));
    let out = Outline {
        section: Some(String::new()),
        ..outline("c")
    };
    box_.with(|canvas| canvas.place(vec![out], false)).unwrap();
    assert_eq!(box_.board("c").section, None);
    assert!(overlaps(&box_.boards()).is_empty());
    box_.with(|canvas| canvas.place(vec![], true)).unwrap();
    assert_eq!((box_.board("a").x, box_.board("a").y), (0, 0));
    let nobody = box_.with(|canvas| canvas.place(vec![outline("z")], false));
    assert_eq!(nobody.unwrap_err().code, codes::NOT_FOUND);
}

#[test]
fn two_at_once_both_draw() {
    let box_ = std::sync::Arc::new(canvas());
    let threads: Vec<_> = (0..12)
        .map(|n| {
            let box_ = box_.clone();
            std::thread::spawn(move || box_.draw(&format!("s-{n}"), "<p>1"))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(box_.boards().len(), 12);
    assert!(overlaps(&box_.boards()).is_empty());
    assert_eq!(box_.round(1).drawn.len(), 12);
}

#[test]
fn a_crash_after_the_file_was_written_is_told_in_the_round() {
    let box_ = canvas();
    box_.draw("cart", "<p>1");
    box_.finish();
    let before = std::fs::read(box_.path("canvas.json")).unwrap();
    box_.draw("cart", "<p>2");
    std::fs::write(box_.path("canvas.json"), before).unwrap();
    let box_ = box_.again();
    assert_eq!(box_.round(2).drawn, ["cart"]);
    let changed = box_.finish();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        box_.round(2).before.unwrap().boards[0].version,
        box_.round(1).after.unwrap().boards[0].version
    );
}
