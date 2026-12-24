//! Names of files that one machine can have and another can't.

mod engines;

use engines::lie::*;
use engines::*;
use serde_json::json;

/// Names that are files on this machine, and not on every other.
#[test]
fn names_that_another_machine_cant_have_are_refused() {
    // Windows itself has no file of that name, wherever it is asked for.
    let (screen, file) = match cfg!(windows) {
        true => ("can't be the file of a screen", "is made of nothing"),
        false => ("for a device", "for a device"),
    };
    let lie = Lie::new();
    for device in [
        "CON.html",
        "nul.html",
        "Aux.v2.html",
        "COM1.png",
        "lpt³.html",
    ] {
        let said = lie.canvas(|canvas| canvas["screens"][0]["file"] = json!(device));
        assert!(said.contains(screen), "{device}: {said}");
    }
    let mug = "assets/img/mug one.png";
    for (place, told) in [
        ("assets/NUL.png", file),
        ("assets/con/mug.png", file),
        ("assets/img/lpt1", file),
        ("assets/IMG/MUG one.png", "in one place"),
        ("assets/img/mug one.png/mug.png", "in one place"),
        ("assets/Img/Mug One.png/mug.png", "in one place"),
        ("assets/img", "in one place"),
    ] {
        let said = lie.version("cart", |version| {
            version["assets"][place] = version["assets"][mug].clone();
        });
        assert!(said.contains(told), "{place}: {said}");
    }
    // As a Mac writes an accent, and as everybody else does.
    let said = lie.version("cart", |version| {
        let sha = version["assets"][mug].clone();
        version["assets"]["assets/caf\u{e9}.png"] = sha.clone();
        version["assets"]["assets/cafe\u{301}.png"] = sha;
    });
    assert!(said.contains("in one place"), "{said}");
}

/// A canvas that has such names stays as good as it was, and nobody gives one
/// to anything new. Who would send it is told.
#[cfg(not(windows))]
#[test]
fn a_canvas_with_names_for_devices_opens() {
    use iii_canvas::error::codes;
    use iii_canvas::folder::Canvas;
    use iii_canvas::folder::boards::{Draw, Outline};
    use iii_canvas::share::pack;

    let a = Engine::new();
    let id = a.create("Old");
    a.file(&id, "assets/NUL.png", png(4, 4));
    a.file(&id, "boards/con.html", "<img src=assets/NUL.png><p>1");
    let pack = |a: &Engine| {
        let keys = (&a.key, *Engine::new().key.public());
        let look = |canvas: &mut Canvas| pack(canvas, (keys.0, &keys.1), None, std::io::sink());
        a.store.look(&id, look).map(drop)
    };
    let kept = a.with(&id, |canvas| {
        let version = canvas.board("con")?.version.clone().unwrap();
        Ok((canvas.page("con")?, canvas.version(&version)?.assets.len()))
    });
    assert_eq!(kept, ("<img src=assets/NUL.png><p>1".to_string(), 1));
    a.with(&id, |canvas| canvas.finish(None, None));
    let refused = pack(&a).unwrap_err();
    assert!(
        refused.message.contains("\"NUL.png\" for a device"),
        "{refused}"
    );
    // What is there is drawn on.
    a.draw(&id, "con", "<p>2");
    a.with(&id, |canvas| canvas.finish(None, None));
    a.with(&id, |canvas| canvas.bring_back(1, None, None));
    assert_eq!(a.with(&id, |canvas| canvas.page("con")), kept.0);

    let draw = |id: &str, asset: Option<&str>| Draw {
        id: id.into(),
        bytes: "<p>new".into(),
        assets: asset
            .map(|name| (name.to_string(), png(4, 4)))
            .into_iter()
            .collect(),
        ..Draw::default()
    };
    for new in [
        draw("aux", None),
        draw("cart", Some("com1.png")),
        draw("cart", Some("nul/a.png")),
    ] {
        let refused = a.store.with(&id, |canvas| canvas.draw(new)).unwrap_err();
        assert_eq!(refused.code, codes::BAD_REQUEST);
        assert!(refused.message.contains("for a device"), "{refused}");
    }
    let planned = Outline {
        id: "prn".into(),
        ..Outline::default()
    };
    let refused = a
        .store
        .with(&id, |canvas| canvas.plan(vec![planned]))
        .unwrap_err();
    assert!(refused.message.contains("for a device"), "{refused}");
    // One that comes back and has no file is given another name.
    a.with(&id, |canvas| canvas.remove_boards(&["con".into()]));
    a.with(&id, |canvas| canvas.finish(None, None));
    a.with(&id, |canvas| canvas.bring_back(1, None, None));
    assert!(a.path(&id, "boards/con-screen.html").exists());
}
