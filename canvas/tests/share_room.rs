//! What others send takes only so much of the disk here, and says nothing of
//! where that is.

mod engines;

use std::io::Write;
use std::sync::{Arc, Mutex};

use engines::*;
use iii_canvas::error::{Refusal, codes};
use iii_canvas::share::{Arrived, Limits, Why};

const PICTURE: usize = 300_000;

/// A canvas with one picture, and its first package.
fn with_picture(a: &Engine, b: &Engine, n: usize) -> (String, Vec<u8>, iii_canvas::share::Sent) {
    let id = a.create(&format!("Pictures {n}"));
    a.file(&id, "assets/photo.bin", bytes(n, PICTURE));
    let page = format!("<p>{n}<img src=assets/photo.bin>");
    a.round(&id, "One", &[("cart", &page)]);
    let (package, packed) = a.pack(&id, b, None);
    (id, package, packed.sent)
}

/// Bytes of the files of a canvas.
fn size(of: &Engine, id: &str) -> u64 {
    let folder = of.folder.path().join("canvas").join(id);
    let disk = of.disk().into_iter();
    let files = disk.filter(|(path, _)| path.starts_with(&folder));
    files.map(|(_, bytes)| bytes.len() as u64).sum()
}

fn no_room(refused: Result<Arrived, Refusal>) {
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, codes::NO_ROOM, "{refused}");
    assert!(refused.message.contains("Deleting one of them makes room"));
}

#[test]
fn one_sender_takes_so_much_of_the_disk() {
    assert_eq!(Limits::default().sender, 5_000_000_000);
    let (a, c, mut b) = (Engine::new(), Engine::new(), Engine::new());
    let [one, two, three] = [1, 2, 3].map(|n| with_picture(&a, &b, n));
    let first = b.takes(&one.1);
    // The picture is there twice: as it is now, and as the round found it.
    let each = size(&b, &first);
    assert!(each > 2 * PICTURE as u64, "{each}");
    b.limits.sender = 2 * each + each / 2;
    let second = b.takes(&two.1);

    // However often it comes, and nothing of it stays.
    let before = b.disk();
    for _ in 0..2 {
        no_room(b.receive(&three.1));
    }
    assert!(b.disk() == before);
    // One that is known is answered as always, and nobody else is held.
    let known = b.receive(&two.1).unwrap();
    assert!(matches!(known, Arrived::Already { canvas_id: Some(_) }));
    b.takes(&with_picture(&c, &b, 4).1);

    // What is deleted makes room, and is still remembered.
    b.store.delete(&first).unwrap();
    b.takes(&three.1);
    let gone = Arrived::Already { canvas_id: None };
    assert_eq!(b.receive(&one.1).unwrap(), gone);

    // What was drawn on them here takes room too.
    b.file(&second, "assets/mine.bin", bytes(5, PICTURE * 2));
    let four = with_picture(&a, &b, 6);
    b.limits.sender = 3 * each + each / 2;
    no_room(b.receive(&four.1));
}

/// Of a canvas that is here, only what is new takes more.
#[test]
fn a_canvas_goes_on_as_far_as_there_is_room() {
    let (a, mut b) = (Engine::new(), Engine::new());
    let (there, package, sent) = with_picture(&a, &b, 1);
    let here = b.takes(&package);
    let each = size(&b, &here);
    b.limits.sender = each + each / 2;
    // All of it once more, with a few words.
    a.round(&there, "Two", &[("sign", "<p>Open")]);
    let (whole, packed) = a.pack(&there, &b, Some(&sent));
    let newer = b.receive(&whole).unwrap();
    assert!(matches!(newer, Arrived::Newer { ref rounds, .. } if rounds == &[2]));

    // A new picture, and room for it later. It is kept twice once more.
    a.file(&there, "assets/new.bin", bytes(2, PICTURE));
    a.round(&there, "Three", &[("sign", "<img src=assets/new.bin>")]);
    let (next, last) = a.pack_rounds(&there, &b, &packed.sent).unwrap();
    let before = b.disk();
    no_room(b.receive(&next));
    // Only the canvas's own file says that somebody looked.
    let same = |disk: &std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>| {
        let files = disk
            .iter()
            .filter(|(path, _)| !path.ends_with("canvas.json"));
        files
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect::<Vec<_>>()
    };
    assert!(same(&b.disk()) == same(&before));
    b.limits.sender = 2 * each + each / 2;
    let newer = b.receive(&next).unwrap();
    assert!(matches!(newer, Arrived::Newer { ref rounds, .. } if rounds == &[3]));

    // Less room than what is there takes: what adds nothing still goes in, and
    // who has to send all of it is told that first.
    b.limits.sender = 1;
    a.with(&there, |canvas| canvas.remove_boards(&["sign".into()]));
    let (less, last) = a.pack(&there, &b, Some(&last.sent));
    assert!(matches!(b.receive(&less).unwrap(), Arrived::Newer { .. }));
    b.draw(&here, "cart", "<p>mine");
    a.round(&there, "Four", &[("cart", "<p>4")]);
    let (next, last) = a.pack_rounds(&there, &b, &last.sent).unwrap();
    let Arrived::Ask(ask) = b.receive(&next).unwrap() else {
        panic!("it was drawn on here");
    };
    assert_eq!(ask.why, Why::Changed);
    no_room(b.receive(&a.pack(&there, &b, Some(&last.sent)).0));
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The refusal may go back to who sent it. What to mend, and where, is for who
/// has this engine.
#[test]
fn what_is_damaged_here_is_told_here() {
    let (a, b) = (Engine::new(), Engine::new());
    let (there, package, sent) = with_picture(&a, &b, 1);
    let here = b.takes(&package);
    a.file(&there, "assets/new.bin", bytes(2, 3_000_000));
    a.round(&there, "Two", &[("cart", "<img src=assets/new.bin>")]);
    let (next, _) = a.pack_rounds(&there, &b, &sent).unwrap();

    let log = Log::default();
    let refused = |code: &str, logged: [&str; 2]| {
        let to = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || to.clone())
            .finish();
        let refused = tracing::subscriber::with_default(subscriber, || b.receive(&next));
        let refused = refused.unwrap_err();
        assert_eq!(refused.code, code, "{refused}");
        for ours in ["PRIVATE", "taken_in", "Pictures", &here, "Studio"] {
            assert!(!refused.message.contains(ours), "{refused}");
        }
        let log = String::from_utf8(std::mem::take(&mut *log.0.lock().unwrap())).unwrap();
        assert!(logged.iter().all(|said| log.contains(said)), "{log}");
        refused
    };

    // What was taken in of it.
    let record = b.disk().into_keys();
    let mut record = record.filter(|path| path.extension().is_some_and(|ext| ext == "json"));
    let record = record.find(|path| path.components().any(|part| part.as_os_str() == "taken_in"));
    let record = record.unwrap();
    let good = std::fs::read(&record).unwrap();
    std::fs::write(&record, "{ \"half\": ").unwrap();
    let told = refused(codes::BROKEN, ["taken_in", "PRIVATE"]).message;
    assert!(
        told.contains("The log of the canvas worker there"),
        "{told}"
    );
    std::fs::write(&record, good).unwrap();

    // The canvas itself, where somebody wrote something else by hand.
    let file = b.path(&here, "canvas.json");
    let good = std::fs::read(&file).unwrap();
    let mut wrong: serde_json::Value = serde_json::from_slice(&good).unwrap();
    wrong["boards"] = "Studio".into();
    std::fs::write(&file, wrong.to_string()).unwrap();
    refused(codes::BROKEN, ["canvas.json", "PRIVATE"]);
    std::fs::write(&file, good).unwrap();

    // And a library that isn't there for a moment.
    let away = b.folder.path().join("away");
    std::fs::rename(b.store.folder(), &away).unwrap();
    refused(codes::DISK, ["couldn't be opened", "os error"]);
    std::fs::rename(&away, b.store.folder()).unwrap();
    assert!(matches!(b.receive(&next).unwrap(), Arrived::Newer { .. }));
}
