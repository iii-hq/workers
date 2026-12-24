//! A canvas from one engine to another: what arrives, what stays, and what
//! never goes.

mod engines;

use engines::*;
use iii_canvas::error::{Refusal, Res, codes};
use iii_canvas::folder::model::{Agent, By, Status, Who};
use iii_canvas::folder::once::Answered;
use iii_canvas::folder::{Store, What, objects};
use iii_canvas::share::{Arrived, Ask, Why, pack};
use iii_sealed_package::Kind;
use serde_json::{Value, json};

#[test]
fn a_canvas_arrives_as_it_was() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let (package, packed) = a.pack(&there, &b, None);
    assert_eq!(packed.header.from, *a.key.public());
    assert_eq!((packed.sent.nth, packed.sent.rounds.len()), (1, 3));
    let here = b.takes(&package);
    assert!(
        here.starts_with("checkout-in-one-page-") && here != there,
        "{here}"
    );

    let look = |engine: &Engine, id: &str| {
        engine.with(id, |canvas| Ok((canvas.scene(), canvas.file.clone())))
    };
    let ((was, file), (is, mine)) = (look(&a, &there), look(&b, &here));
    assert_eq!(is, was, "each screen where it stood, and drawn the same");
    assert_eq!(is.boards.len(), 4);
    assert_eq!(mine.title, file.title);
    let names = |file: &iii_canvas::folder::model::CanvasFile| -> Vec<_> {
        file.boards
            .iter()
            .map(|board| board.file.clone().unwrap())
            .collect()
    };
    assert_eq!(names(&mine), names(&file), "a link leads where it led");
    for place in [
        "boards/Pay.html",
        "boards/poster.png",
        "assets/pay.css",
        "assets/img/mug one.png",
        "agreed.md",
    ] {
        let read = |engine: &Engine, id: &str| std::fs::read(engine.path(id, place)).unwrap();
        assert_eq!(read(&b, &here), read(&a, &there), "{place}");
    }
    // It came from somebody, and is nobody's conversation.
    let came = mine.came.clone().unwrap();
    assert_eq!(
        (came.key, came.name.as_str()),
        (a.key.public().to_string(), "Ana")
    );
    assert_eq!((mine.agent, mine.seen_round, mine.last_round), (None, 0, 3));

    let rounds = |engine: &Engine, id: &str| {
        engine.with(id, |canvas| {
            (1..=3)
                .map(|n| canvas.round(n).cloned())
                .collect::<Res<Vec<_>>>()
        })
    };
    for (was, is) in rounds(&a, &there).into_iter().zip(rounds(&b, &here)) {
        assert_eq!((is.n, is.kind, is.status), (was.n, was.kind, Status::Done));
        assert_eq!(
            (&is.title, &is.about, &is.summary),
            (&was.title, &was.about, &was.summary)
        );
        assert_eq!(
            (&is.before, &is.after, &is.changed),
            (&was.before, &was.after, &was.changed)
        );
        assert_eq!(
            (is.created_at, is.done_at, &is.drawn),
            (was.created_at, was.done_at, &was.drawn)
        );
        for (was, is) in was.notes.iter().zip(&is.notes) {
            assert_eq!(
                (&is.id, &is.words, &is.answer),
                (&was.id, &was.words, &was.answer)
            );
            assert_eq!(was.by.name, None);
            assert_eq!(
                is.by.name.as_deref(),
                Some("Ana"),
                "here it isn't one's own"
            );
        }
    }
    // What the earlier rounds looked like is here too.
    b.with(&here, |canvas| canvas.bring_back(1, None, None));
    let boards = b.with(&here, |canvas| Ok(canvas.scene().boards));
    assert_eq!(boards.len(), 2);
}

#[test]
fn nothing_that_is_only_this_engines_goes() {
    let (a, b) = (Engine::new(), Engine::new());
    let id = checkout(&a);
    a.note(&id, "cart", "PRIVATE-unsent");
    a.with(&id, |canvas| {
        let private = |what: &str| Some(format!("PRIVATE-{what}"));
        let file = &mut canvas.file;
        file.project = private("project");
        file.tags = vec!["PRIVATE-tag".into()];
        file.agent = Some(Agent {
            session_id: "PRIVATE-session".into(),
            harness: private("harness"),
            harness_name: private("harness-name"),
            title: private("conversation"),
            observer_id: private("observer"),
        });
        file.former = vec!["PRIVATE-former".into()];
        file.answered = vec![Answered {
            request: "PRIVATE-request".into(),
            of: "PRIVATE-function".into(),
            at: 1,
            asked: private("asked"),
            answer: json!("PRIVATE-answer"),
        }];
        file.more
            .insert("PRIVATE-key".into(), json!("PRIVATE-value"));
        file.boards[0].looked = private("looked");
        canvas.changed(What::Canvas);
        Ok(())
    });
    // As somebody else's notes and an agent's hand leave it on the disk.
    for n in 1..=3 {
        let path = a.path(&id, &format!("rounds/{n:03}.json"));
        let mut round: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        round["session"] = json!("PRIVATE-session");
        round["requests"] = json!(["PRIVATE-request"]);
        round["by"] = json!({ "who": "agent", "name": "PRIVATE-conversation" });
        round["later"] = json!("PRIVATE-later");
        let notes = round.get_mut("notes").and_then(Value::as_array_mut);
        for note in notes.into_iter().flatten() {
            note["by"]["name"] = json!("PRIVATE-person");
        }
        std::fs::write(&path, round.to_string()).unwrap();
    }
    let (package, packed) = a.pack(&id, &b, None);
    let bytes = opened(&package, &b);
    let has = |words: &str| {
        bytes
            .windows(words.len())
            .any(|there| there == words.as_bytes())
    };
    assert!(has("Pay with Pix") && has("Is there Pix?") && has("Pix comes first"));
    let folder = a.folder.path().file_name().unwrap().to_str().unwrap();
    for private in [
        "PRIVATE",
        folder,
        &id,
        "/tmp",
        "\"session",
        "\"project",
        "canvas.html",
    ] {
        assert!(!has(private), "{private}");
    }
    let (own, theirs) = (a.key.public().to_string(), b.key.public().to_string());
    assert!(!has(&own) && !has(&theirs) && !has(&a.key.to_text()));
    assert!(!format!("{packed:?}").contains("PRIVATE"));

    // Nor is anybody's name taken for true there.
    let here = b.takes(&package);
    let by = b.with(&here, |canvas| {
        let round = canvas.round(3)?;
        Ok((round.by.clone().unwrap(), round.notes[0].by.clone()))
    });
    let named = |who, name: &str| By {
        who,
        name: Some(name.into()),
    };
    assert_eq!(by.0, named(Who::Agent, "Ana"));
    assert_eq!(by.1, named(Who::Person, "Somebody else, through Ana"));
    let disk = b.disk();
    assert!(
        disk.values()
            .all(|bytes| !String::from_utf8_lossy(bytes).contains("PRIVATE"))
    );
}

#[test]
fn a_round_goes_when_it_is_over_and_a_note_when_it_is_sent() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    a.with(&there, |canvas| {
        canvas.start_round("Bigger words", None, None)
    });
    a.draw(&there, "cart", "<h1>HALF DONE</h1>");
    a.note(&there, "cart", "NOT READ YET");
    a.with(&there, |canvas| canvas.send_notes(None, None));
    a.note(&there, "cart", "NOT SENT YET");
    let (package, packed) = a.pack(&there, &b, None);
    let bytes = opened(&package, &b);
    for early in ["HALF DONE", "NOT READ YET", "NOT SENT YET", "Bigger words"] {
        assert!(!String::from_utf8_lossy(&bytes).contains(early), "{early}");
    }
    assert_eq!(packed.sent.rounds.len(), 3);
    let here = b.takes(&package);
    let cart = b.with(&here, |canvas| canvas.page("cart"));
    assert!(cart.contains("<h1>Cart</h1>"), "as that round found it");
    let pay = b.with(&here, |canvas| Ok(canvas.board("pay")?.file.clone()));
    assert_eq!(pay.as_deref(), Some("Pay.html"), "where the cart leads");
    assert!(
        a.pack_rounds(&there, &b, &packed.sent).is_none(),
        "nothing ended"
    );

    a.with(&there, |canvas| canvas.finish(None, None));
    let (package, _) = a.pack_rounds(&there, &b, &packed.sent).unwrap();
    let arrived = b.receive(&package).unwrap();
    let Arrived::Newer { canvas_id, rounds } = arrived else {
        panic!("{arrived:?}");
    };
    assert_eq!((canvas_id, rounds), (here.clone(), vec![4]));
    let cart = b.with(&here, |canvas| canvas.page("cart"));
    assert_eq!(cart, "<h1>HALF DONE</h1>");
}

/// A round that arrived may be given its summary, or an answer, after it.
#[test]
fn a_round_that_says_more_goes_again() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = a.create("Cart");
    a.draw(&there, "cart", "<p>1");
    a.with(&there, |canvas| {
        let n = canvas.drawing().unwrap().n;
        let round = canvas.round(n)?;
        assert_eq!(round.title(), "First drawing");
        canvas.stop_round()
    });
    a.round(&there, "Second", &[("cart", "<p>2")]);
    let (package, packed) = a.pack(&there, &b, None);
    let here = b.takes(&package);
    let path = a.path(&there, "rounds/002.json");
    let mut round: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    round["summary"] = json!("Now it says why");
    std::fs::write(&path, round.to_string()).unwrap();
    let (package, _) = a.pack_rounds(&there, &b, &packed.sent).unwrap();
    let names: Vec<_> = files(&package, &b)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        ["canvas.json", "rounds/002.json"],
        "and none of its files"
    );
    b.receive(&package).unwrap();
    let round = b.with(&here, |canvas| canvas.round(2).cloned());
    assert_eq!(round.summary.as_deref(), Some("Now it says why"));
}

#[test]
fn new_rounds_carry_only_what_the_other_side_lacks() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let (package, first) = a.pack(&there, &b, None);
    let here = b.takes(&package);
    // What is only this engine's.
    b.with(&here, |canvas| {
        canvas.file.project = Some("Studio".into());
        canvas.file.seen_round = 3;
        canvas.changed(What::Canvas);
        Ok(())
    });
    let note = b.note(&here, "cart", "Larger, please");

    a.round(
        &there,
        "Third",
        &[("cart", "<h1>Your cart</h1>"), ("done", "<p>Thanks")],
    );
    a.with(&there, |canvas| {
        canvas.agree("- Pix comes first\n", "- Pix alone\n")
    });
    let (package, second) = a.pack_rounds(&there, &b, &first.sent).unwrap();
    assert_eq!(
        (second.sent.nth, second.header.id()),
        (2, second.sent.package.clone())
    );
    let sent: Vec<_> = files(&package, &b)
        .into_iter()
        .filter(|(name, _)| name.starts_with("objects/"))
        .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
        .collect();
    // Two pages and their versions, and one between them: a page is drawn before the next.
    let pages = sent.iter().filter(|text| text.starts_with('<')).count();
    assert_eq!((pages, sent.len()), (2, 4), "{sent:?}");

    let arrived = b.receive(&package).unwrap();
    let rounds = vec![4];
    let canvas_id = here.clone();
    assert_eq!(arrived, Arrived::Newer { canvas_id, rounds });
    let scene = |engine: &Engine, id: &str| engine.with(id, |canvas| Ok(canvas.scene()));
    assert_eq!(scene(&b, &here), scene(&a, &there));
    let file = b.with(&here, |canvas| Ok(canvas.file.clone()));
    assert_eq!(file.notes, [note], "it still waits to be sent");
    assert_eq!(
        (file.project.as_deref(), file.seen_round),
        (Some("Studio"), 3)
    );
    let came = file.came.unwrap();
    assert_eq!(
        (came.nth, came.rounds.len(), came.packages.len()),
        (2, 4, 2)
    );
    let agreed = std::fs::read_to_string(b.path(&here, "agreed.md")).unwrap();
    assert_eq!(agreed, "- Pix alone\n");
    // Read again from the disk, it is as it was left.
    let again = Store::new(b.store.folder().to_path_buf(), |_| {}).unwrap();
    let rounds = again.with(&here, |canvas| Ok(canvas.file.open_rounds.clone()));
    assert_eq!(
        rounds.unwrap(),
        Vec::<u32>::new(),
        "nobody drew anything here"
    );
}

#[test]
fn what_arrives_twice_late_or_after_a_gap_is_told_apart() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let mut packages = vec![a.pack(&there, &b, None)];
    for n in 0..4 {
        a.round(
            &there,
            &format!("More {n}"),
            &[("cart", &format!("<p>{n}"))],
        );
        let sent = &packages.last().unwrap().1.sent;
        let next = a.pack_rounds(&there, &b, sent).unwrap();
        packages.push(next);
    }
    let ask = |have, why| {
        Arrived::Ask(Ask {
            canvas: packages[0].1.sent.canvas.clone(),
            have,
            why,
        })
    };
    let receive = |nth: usize| b.receive(&packages[nth].0).unwrap();
    // Its canvas isn't here.
    assert_eq!(receive(1), ask(None, Why::Gone));
    let here = b.takes(&packages[0].0);
    let note = b.note(&here, "cart", "Larger, please");
    assert!(matches!(receive(1), Arrived::Newer { .. }));
    let before = b.disk();
    let canvas_id = here.clone();
    let already = Arrived::Already { canvas_id };
    assert_eq!((receive(1), receive(0)), (already.clone(), already));
    // The third one was lost.
    assert_eq!(receive(3), ask(Some(2), Why::Missing));
    assert_eq!(receive(4), ask(Some(2), Why::Missing));
    assert!(b.disk() == before, "nothing changed");

    // The way out: the whole of it, on what is here.
    let sent = &packages[4].1.sent;
    let (whole, last) = a.pack(&there, &b, Some(sent));
    assert_eq!((last.sent.nth, &last.sent.canvas), (6, &sent.canvas));
    let arrived = b.receive(&whole).unwrap();
    let canvas_id = here.clone();
    let rounds = vec![5, 6, 7];
    assert_eq!(arrived, Arrived::Newer { canvas_id, rounds });
    let (page, notes) = b.with(&here, |canvas| {
        Ok((canvas.page("cart")?, canvas.file.notes.clone()))
    });
    assert_eq!((page.as_str(), notes), ("<p>3", vec![note]));
    assert_eq!(b.ids(), [here.as_str()]);
    // What was lost turns up.
    let canvas_id = here.clone();
    let older = Arrived::Older { canvas_id, have: 6 };
    assert_eq!((receive(2), receive(3)), (older.clone(), older));
    // And it goes on.
    a.round(&there, "The last", &[("cart", "<p>last")]);
    let (next, _) = a.pack_rounds(&there, &b, &last.sent).unwrap();
    assert!(matches!(b.receive(&next).unwrap(), Arrived::Newer { .. }));

    // Deleted here, it is asked for again.
    b.store.delete(&here).unwrap();
    a.round(&there, "After it", &[("cart", "<p>after")]);
    let (next, _) = a.pack_rounds(&there, &b, &last.sent).unwrap();
    assert_eq!(b.receive(&next).unwrap(), ask(None, Why::Gone));
}

#[test]
fn a_canvas_somebody_drew_on_stays_theirs() {
    let drew = |what: fn(&Engine, &str)| {
        let (a, b) = (Engine::new(), Engine::new());
        let there = checkout(&a);
        let (package, first) = a.pack(&there, &b, None);
        let here = b.takes(&package);
        what(&b, &here);
        let mine = |b: &Engine| {
            b.with(&here, |canvas| {
                Ok((canvas.scene(), canvas.agreed()?, canvas.file.notes.clone()))
            })
        };
        let before = mine(&b);
        a.round(&there, "Third", &[("cart", "<p>theirs")]);
        let (round, second) = a.pack_rounds(&there, &b, &first.sent).unwrap();
        let Arrived::Ask(ask) = b.receive(&round).unwrap() else {
            panic!("it went over what was drawn here");
        };
        assert_eq!((ask.why, ask.have), (Why::Changed, Some(1)));
        let (whole, last) = a.pack(&there, &b, Some(&second.sent));
        let beside = b.takes(&whole);
        assert_ne!(beside, here);
        assert_eq!(mine(&b), before, "not a word of it changed");
        assert_eq!(b.with(&beside, |canvas| canvas.page("cart")), "<p>theirs");
        // The next round goes on the one that came last.
        a.round(&there, "Fourth", &[("cart", "<p>again")]);
        let (next, _) = a.pack_rounds(&there, &b, &last.sent).unwrap();
        let canvas_id = beside.clone();
        let rounds = vec![5];
        assert_eq!(
            b.receive(&next).unwrap(),
            Arrived::Newer { canvas_id, rounds }
        );
        assert_eq!(mine(&b), before);
    };
    drew(|b, id| b.round(id, "Mine", &[("cart", "<p>mine")]));
    drew(|b, id| b.file(id, "boards/cart.html", "<p>by hand"));
    drew(|b, id| {
        b.with(id, |canvas| {
            canvas.agree("- Pix comes first\n", "- Card first\n")
        })
    });
    // Notes sent to an agent of this engine are a round of its own.
    drew(|b, id| {
        b.note(id, "cart", "Larger");
        b.with(id, |canvas| canvas.send_notes(None, None));
    });
    // As are the words of an agent on a round that came.
    drew(|b, id| {
        let note = b.with(id, |canvas| Ok(canvas.round(3)?.notes[0].id.clone()));
        b.with(id, |canvas| canvas.answer(&note, Some("No"), None));
    });
}

#[test]
fn a_canvas_is_only_of_the_key_it_came_from() {
    let (a, b, c) = (Engine::new(), Engine::new(), Engine::new());
    let there = checkout(&a);
    let (package, _) = a.pack(&there, &b, None);
    let here = b.takes(&package);
    // Somebody else, who knows what the two call it.
    let mut same = files(&package, &b);
    let mut parcel: Value = serde_json::from_slice(&same[0].1).unwrap();
    parcel["nth"] = json!(9);
    parcel["title"] = json!("Another");
    same[0].1 = parcel.to_string().into_bytes();
    let other = b.takes(&sealed(Kind::Canvas, &same, &c, &b));
    assert_ne!(other, here);
    let title = b.with(&here, |canvas| Ok(canvas.file.title.clone()));
    assert_eq!(title, "Checkout in one page");
    // A title given here stays, and one that wasn't follows.
    parcel["title"] = json!("Checkout, again");
    same[0].1 = parcel.to_string().into_bytes();
    b.receive(&sealed(Kind::Canvas, &same, &a, &b)).unwrap();
    let title = |b: &Engine| b.with(&here, |canvas| Ok(canvas.file.title.clone()));
    assert_eq!(title(&b), "Checkout, again");
    b.with(&here, |canvas| {
        canvas.file.title = "Ana’s checkout".into();
        canvas.changed(What::Canvas);
        Ok(())
    });
    parcel["nth"] = json!(10);
    parcel["title"] = json!("A third");
    same[0].1 = parcel.to_string().into_bytes();
    b.receive(&sealed(Kind::Canvas, &same, &a, &b)).unwrap();
    assert_eq!(title(&b), "Ana’s checkout");
}

#[test]
fn files_that_were_dropped_are_missing_and_no_more() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = a.create("Cart");
    for n in 1..=3 {
        a.round(
            &there,
            &format!("Round {n}"),
            &[("cart", &format!("<p>{n}"))],
        );
    }
    let drop = |engine: &Engine, id: &str, words: &str| {
        engine.with(id, |canvas| {
            objects::remove(&canvas.dir, &objects::sha256(words.as_bytes()))
        })
    };
    assert!(drop(&a, &there, "<p>1"));
    let (package, first) = a.pack(&there, &b, None);
    let here = b.takes(&package);
    let back = |n| {
        b.store
            .with(&here, |canvas| canvas.bring_back(n, None, None))
    };
    assert_eq!(back(1).unwrap_err().code, codes::DROPPED);

    // One the next package goes without, because it went before.
    a.with(&there, |canvas| canvas.bring_back(2, None, None));
    let (next, second) = a.pack_rounds(&there, &b, &first.sent).unwrap();
    assert!(drop(&b, &here, "<p>2"));
    let before = b.disk();
    let Arrived::Ask(ask) = b.receive(&next).unwrap() else {
        panic!("it was taken in");
    };
    assert_eq!(ask.why, Why::Dropped);
    assert!(b.disk() == before);
    let (whole, _) = a.pack(&there, &b, Some(&second.sent));
    assert!(matches!(b.receive(&whole).unwrap(), Arrived::Newer { .. }));
    assert_eq!(b.with(&here, |canvas| canvas.page("cart")), "<p>2");

    // One that a screen needs now.
    let keys = (&a.key, b.key.public());
    let refused = a.store.look(&there, |canvas| {
        objects::remove(&canvas.dir, &objects::sha256(b"<p>2"))?;
        pack(canvas, keys, None, std::io::sink())
    });
    assert_eq!(refused.unwrap_err().code, codes::DROPPED);
}

#[test]
fn a_photograph_that_says_where_it_was_taken_is_told() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = a.create("Trip");
    let photo = photo();
    a.file(&there, "assets/beach.jpg", &photo);
    a.file(&there, "assets/mug.png", png(4, 4));
    a.draw(
        &there,
        "trip",
        "<img src=assets/beach.jpg><img src=assets/mug.png>",
    );
    let mut other = photo.clone();
    other.push(0);
    a.draw(&there, "whole", &other);
    a.with(&there, |canvas| canvas.finish(None, None));
    let (package, packed) = a.pack(&there, &b, None);
    assert_eq!(packed.located, ["assets/beach.jpg", "whole"]);
    // And goes as it is.
    let here = b.takes(&package);
    assert_eq!(
        std::fs::read(b.path(&here, "assets/beach.jpg")).unwrap(),
        photo
    );
}

/// Who sends is told, and not only who receives.
#[test]
fn what_the_other_engine_would_refuse_isnt_packed() {
    let a = Engine::new();
    let there = checkout(&a);
    let refused = || {
        let mut package = Vec::new();
        let keys = (&a.key, a.key.public());
        let refused = a
            .store
            .look(&there, |canvas| pack(canvas, keys, None, &mut package));
        assert!(package.is_empty());
        let refused = refused.unwrap_err();
        assert!(
            refused.message.starts_with("this canvas can't be sent: "),
            "{refused}"
        );
        refused.message
    };
    // As a person may leave them, with an editor.
    let agreed = std::fs::read(a.path(&there, "agreed.md")).unwrap();
    a.file(&there, "agreed.md", "x".repeat(20_001));
    assert!(refused().contains("agreed.md is over 20000 bytes"));
    a.file(&there, "agreed.md", agreed);
    let round = std::fs::read_to_string(a.path(&there, "rounds/003.json")).unwrap();
    let long = round.replace("Is there Pix?", &"x".repeat(4_001));
    a.file(&there, "rounds/003.json", long);
    assert!(refused().contains("round 3: a note has more than 4000 letters"));
}

#[test]
fn a_canvas_over_the_limit_isnt_packed() {
    let a = Engine::new();
    let there = a.create("Large");
    let uses: String = (1..=26)
        .map(|n| format!("<img src=assets/{n}.png>"))
        .collect();
    for n in 1..=26 {
        a.file(&there, &format!("assets/{n}.png"), png(n, 1));
    }
    a.draw(&there, "cart", uses);
    a.with(&there, |canvas| canvas.finish(None, None));
    let keys = (&a.key, a.key.public());
    let mut package = Vec::new();
    // In one go: whoever opens it next would put them right.
    let refused = a.store.look(&there, |canvas| {
        for n in 1..=26 {
            let sha = objects::sha256(&png(n, 1));
            let path = canvas
                .dir
                .root()
                .join("objects")
                .join(&sha[..2])
                .join(&sha[2..]);
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_len(8_000_000).unwrap();
        }
        pack(canvas, keys, None, &mut package)
    });
    let refused: Refusal = refused.unwrap_err();
    assert_eq!(refused.code, codes::TOO_BIG);
    assert!(
        refused.message.contains("209 MB") && refused.message.contains("200 MB at most"),
        "{refused}"
    );
    assert!(package.is_empty());
}
