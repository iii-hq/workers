//! Packages that are well sealed, by an engine that lies: nothing of them
//! stays on the disk, and nothing of the library changes.

mod engines;

use std::io::Read;

use engines::*;
use iii_canvas::error::codes;
use iii_canvas::folder::objects::sha256;
use iii_canvas::share::{Arrived, receive};
use iii_sealed_package::{Kind, seal, unseal};
use serde_json::{Value, json};

struct Lie {
    a: Engine,
    b: Engine,
    /// A good package's files, to be changed.
    files: Files,
}

impl Lie {
    fn new() -> Self {
        let (a, b) = (Engine::new(), Engine::new());
        let id = checkout(&a);
        let (package, _) = a.pack(&id, &b, None);
        let files = files(&package, &b);
        Self { a, b, files }
    }

    /// What it is told, after the JSON of one file was changed. The disk of
    /// the other engine is what it was.
    fn told(&self, name: &str, change: impl FnOnce(&mut Value)) -> String {
        let mut files = self.files.clone();
        let file = files.iter_mut().find(|(known, _)| known == name).unwrap();
        let mut value = serde_json::from_slice(&file.1).unwrap();
        change(&mut value);
        file.1 = value.to_string().into_bytes();
        self.refused(files)
    }

    fn canvas(&self, change: impl FnOnce(&mut Value)) -> String {
        self.told("canvas.json", change)
    }

    fn refused(&self, files: Files) -> String {
        let before = self.b.disk();
        let package = sealed(Kind::Canvas, &files, &self.a, &self.b);
        let refused = match self.b.receive(&package) {
            Err(refused) => refused,
            Ok(taken) => panic!("it was taken in: {taken:?}"),
        };
        assert!(self.b.disk() == before, "something of it stayed");
        assert_ne!(refused.code, codes::DISK, "{refused}");
        refused.message
    }

    /// The version of a screen changed, and everything that cites it with it.
    fn version(&self, screen: &str, change: impl FnOnce(&mut Value)) -> String {
        let mut files = self.files.clone();
        let canvas: Value = serde_json::from_slice(&files[0].1).unwrap();
        let screens = canvas["screens"].as_array().unwrap();
        let screen = screens.iter().find(|one| one["id"] == screen).unwrap();
        let was = screen["version"].as_str().unwrap().to_string();
        let at = files
            .iter()
            .position(|(name, _)| *name == format!("objects/{was}"));
        let (_, bytes) = files.remove(at.unwrap());
        let mut version = serde_json::from_slice(&bytes).unwrap();
        change(&mut version);
        self.refused(swapped(files, &was, version.to_string().into_bytes()))
    }
}

/// These files with another object in the place of `was`, for whoever cites it.
fn swapped(mut files: Files, was: &str, bytes: Vec<u8>) -> Files {
    let sha = sha256(&bytes);
    for (_, bytes) in files.iter_mut().filter(|(name, _)| name.ends_with(".json")) {
        let text = String::from_utf8(std::mem::take(bytes)).unwrap();
        *bytes = text.replace(was, &sha).into_bytes();
    }
    files.push((format!("objects/{sha}"), bytes));
    sort(&mut files);
    files
}

fn sort(files: &mut Files) {
    let rank = |name: &str| match name {
        "canvas.json" => 0,
        "agreed.md" => 1,
        name if name.starts_with("rounds/") => 2,
        _ => 3,
    };
    files.sort_by_key(|(name, _)| (rank(name), name.clone()));
}

#[test]
fn a_canvas_that_cant_be_is_refused() {
    let lie = Lie::new();
    let screens = |canvas: &mut Value, count: usize| {
        let one = canvas["screens"][0].clone();
        let many = (0..count).map(|n| {
            let mut one = one.clone();
            one["id"] = json!(format!("s{n}"));
            one["file"] = Value::Null;
            one
        });
        canvas["screens"] = many.collect();
    };
    let said = lie.canvas(|canvas| screens(canvas, 301));
    assert!(
        said.contains("301 screens") && said.contains("300 at most"),
        "{said}"
    );
    assert_eq!(said.matches("this package can't").count(), 1, "{said}");
    let one = |field: &'static str, value: Value| {
        lie.canvas(move |canvas| canvas["screens"][0][field] = value)
    };
    for id in ["../x", "a/b", "", "Cart", ".half-1", "pay"] {
        one("id", json!(id));
    }
    for file in [
        "../../x.html",
        "/etc/cart.html",
        ".cart.html",
        "cart.sh",
        "a/b.html",
        "a\\b.html",
        "canvas.json",
        "pay.html",
        "",
    ] {
        let said = one("file", json!(file));
        assert!(
            said.contains("can't be the file of a screen"),
            "{file}: {said}"
        );
    }
    for (field, value) in [
        ("w", 0),
        ("w", 3_841),
        ("h", -1),
        ("h", 20_001),
        ("x", i64::from(i32::MIN)),
        ("y", 100_000_001),
        ("y", 1 << 40),
    ] {
        one(field, json!(value));
    }
    one("version", Value::Null);
    one("version", json!("../../../etc/passwd"));
    one("version", json!("a".repeat(64)));
    one("ink", json!("x"));
    one("title", json!("x".repeat(121)));
    one("section", json!("../x"));
    for (field, value) in [
        ("canvas", json!("../x")),
        ("canvas", json!("A".repeat(32))),
        ("nth", json!(0)),
        ("nth", json!(-1)),
        ("after", json!("0".repeat(32))),
        ("title", json!("")),
        ("title", json!("x".repeat(121))),
        ("title", json!(7)),
        ("sent_before", json!(["a".repeat(64)])),
        ("sent_before", json!(["x"])),
        ("sections", json!([{ "id": "a", "title": "x".repeat(81) }])),
        (
            "sections",
            json!([{ "id": "a", "title": "A" }, { "id": "a", "title": "B" }]),
        ),
        ("sections", json!([{ "id": "../a", "title": "A" }])),
        ("screens", json!({})),
    ] {
        lie.canvas(|canvas| canvas[field] = value);
    }
}

#[test]
fn a_round_that_cant_be_is_refused() {
    let lie = Lie::new();
    let round = |field: &'static str, value: Value| {
        lie.told("rounds/003.json", move |round| round[field] = value)
    };
    for (field, value) in [
        ("status", json!("drawing")),
        ("status", json!("sent")),
        ("status", json!("won")),
        ("kind", json!("ransom")),
        ("title", json!("x".repeat(121))),
        ("about", json!("x".repeat(4_001))),
        ("summary", json!("x".repeat(1_001))),
        ("plan", json!(["../x"])),
        ("drawn", json!(["../x"])),
        ("changed", json!([["../x", "new"]])),
        ("brought", json!([3, null])),
        ("brought", json!([1, ["../x"]])),
        ("by", json!("ana")),
        ("created_at", json!("today")),
        (
            "after",
            json!({ "screens": [{ "id": "a", "title": "A", "x": 0, "y": 0, "w": 9, "h": 9 }] }),
        ),
    ] {
        let said = round(field, value);
        assert_eq!(said.matches("this package can't").count(), 1, "{said}");
    }
    let note = |field: &'static str, value: Value| {
        lie.told("rounds/003.json", move |round| {
            round["notes"][0][field] = value
        })
    };
    for (field, value) in [
        ("id", json!("../x")),
        ("screen", json!("../x")),
        ("reply_to", json!("../x")),
        ("words", json!("")),
        ("words", json!("x".repeat(4_001))),
        ("answer", json!({ "text": "x".repeat(4_001), "at": 1 })),
        ("x", json!(0.5)),
        ("x", json!(1.5)),
        ("by", json!({ "who": "person", "name": "Ana" })),
    ] {
        note(field, value);
    }
    let many = lie.told("rounds/003.json", |round| {
        let one = round["notes"][0].clone();
        round["notes"] = vec![one; 501].into();
    });
    assert!(many.contains("501 notes"), "{many}");
}

#[test]
fn a_version_that_leads_elsewhere_is_refused() {
    let lie = Lie::new();
    let sha = |version: &Value| version["assets"]["assets/pay.css"].clone();
    for place in [
        "../../../../etc/cron.d/x",
        "/etc/passwd",
        "assets/../boards/cart.html",
        "boards/cart.html",
        "canvas.json",
        "assets/.hidden",
        "assets",
        "rounds/001.json",
        "assets/a/b/c/d/e/f/g/h",
    ] {
        lie.version("pay", |version| {
            let sha = sha(version);
            version["assets"][place] = sha;
        });
        lie.version("pay", |version| version["missing"] = json!([place]));
    }
    for address in [
        "http://100.64.0.1/x",
        "https://fonts.googleapis.com.evil.example/css2?family=Inter",
        "file:///etc/passwd",
        "https://fonts.googleapis.com/css2?family=Inter#x",
        "",
    ] {
        lie.version("pay", |version| version["waiting"] = json!([address]));
        lie.version("pay", |version| {
            version["fonts"] = json!({ address: "assets/pay.css" });
        });
    }
    lie.version("pay", |version| version["w"] = json!(0));
    lie.version("pay", |version| version["h"] = json!(1 << 30));
    lie.version("pay", |version| {
        version["source"] = json!({ "page": "../x" })
    });
    // The picture of a screen that is a page, and the other way round.
    lie.version("pay", |version| {
        let page = version["source"]["page"].take();
        version["source"] = json!({ "picture": page });
    });
    lie.version("poster", |version| {
        let picture = version["source"]["picture"].take();
        version["source"] = json!({ "page": picture });
    });
    lie.version("pay", |version| *version = json!("nothing"));
}

#[test]
fn files_that_arent_what_they_say_are_refused() {
    let lie = Lie::new();
    let object = |files: &Files| {
        let found = files
            .iter()
            .rposition(|(name, _)| name.starts_with("objects/"));
        found.unwrap()
    };
    let mut files = lie.files.clone();
    let at = object(&files);
    files[at].1.push(b'!');
    assert!(lie.refused(files).contains("isn't the sha256"));

    let mut files = lie.files.clone();
    files.push((
        format!("objects/{}", sha256(b"smuggled")),
        b"smuggled".to_vec(),
    ));
    sort(&mut files);
    assert!(lie.refused(files).contains("nothing in it needs"));

    // Any that a screen needs now, one at a time.
    let canvas: Value = serde_json::from_slice(&lie.files[0].1).unwrap();
    let versions = canvas["screens"].as_array().unwrap().iter();
    let mut needed: Vec<String> = Vec::new();
    for id in versions.map(|screen| screen["version"].as_str().unwrap()) {
        let name = format!("objects/{id}");
        let (_, bytes) = lie.files.iter().find(|(known, _)| *known == name).unwrap();
        let version: Value = serde_json::from_slice(bytes).unwrap();
        let assets = version["assets"].as_object();
        let assets = assets.into_iter().flat_map(|assets| assets.values());
        let source = version["source"].as_object().unwrap().values();
        needed.extend(
            assets
                .chain(source)
                .map(|sha| format!("objects/{}", sha.as_str().unwrap())),
        );
        needed.push(name);
    }
    needed.sort();
    needed.dedup();
    assert!(needed.len() >= 10, "{needed:?}");
    for gone in &needed {
        let mut files = lie.files.clone();
        files.retain(|(name, _)| name != gone);
        lie.refused(files);
    }

    let mut files = lie.files.clone();
    files[1].1 = b"\xff\xfe".to_vec();
    assert_eq!(files[1].0, "agreed.md");
    assert!(lie.refused(files).contains("isn't text"));
    let mut files = lie.files.clone();
    files[0].1 = b"{".to_vec();
    assert!(lie.refused(files).contains("can't be read"));
}

/// Nor is the canvas that came before asked for what a whole one lacks.
#[test]
fn a_whole_canvas_leans_on_nothing() {
    let lie = Lie::new();
    let of = |files: &Files| sealed(Kind::Canvas, files, &lie.a, &lie.b);
    lie.b.takes(&of(&lie.files));
    let mut files = lie.files.clone();
    let mut canvas: Value = serde_json::from_slice(&files[0].1).unwrap();
    canvas["nth"] = json!(2);
    files[0].1 = canvas.to_string().into_bytes();
    let css = files
        .iter()
        .position(|(_, bytes)| bytes.starts_with(b"p{background"));
    let css = files.remove(css.unwrap());
    assert!(lie.refused(files.clone()).contains("isn't in it"));
    files.push(css);
    sort(&mut files);
    let taken = lie.b.receive(&of(&files));
    assert!(matches!(taken, Ok(Arrived::Newer { .. })), "{taken:?}");
}

/// Two screens that need another file each in the same place: one of them
/// would show what the other one brought.
#[test]
fn two_screens_cant_want_one_place() {
    let lie = Lie::new();
    let mut files = lie.files.clone();
    let canvas: Value = serde_json::from_slice(&files[0].1).unwrap();
    let cart = canvas["screens"].as_array().unwrap();
    let cart = cart.iter().find(|screen| screen["id"] == "cart").unwrap();
    let was = cart["version"].as_str().unwrap().to_string();
    let at = files
        .iter()
        .position(|(name, _)| *name == format!("objects/{was}"))
        .unwrap();
    let (_, bytes) = files.remove(at);
    let mut version: Value = serde_json::from_slice(&bytes).unwrap();
    let other = png(9, 9);
    version["assets"]["assets/img/mug one.png"] = json!(sha256(&other));
    files.push((format!("objects/{}", sha256(&other)), other));
    let files = swapped(files, &was, version.to_string().into_bytes());
    assert!(lie.refused(files).contains("can't be drawn as it says"));
}

#[test]
fn a_package_of_something_else_is_refused() {
    let lie = Lie::new();
    for kind in [Kind::Notes, Kind::Receipt, Kind::TakeBack, Kind::Round] {
        let package = sealed(kind, &lie.files, &lie.a, &lie.b);
        let before = lie.b.disk();
        assert!(lie.b.receive(&package).is_err(), "{kind}");
        assert!(lie.b.disk() == before);
    }
    // Nor without a name for who sent it.
    let package = sealed(Kind::Canvas, &lie.files, &lie.a, &lie.b);
    let incoming = unseal(&package[..], &lie.b.key, lie.a.key.public()).unwrap();
    let refused = receive(&lie.b.store, incoming, " \n").unwrap_err();
    assert_eq!(refused.code, codes::BAD_REQUEST);
}

/// It says how large it is before anything of it is read.
#[test]
fn a_package_that_opens_into_something_huge_is_refused_at_once() {
    let (a, b) = (Engine::new(), Engine::new());
    // As much as a disk has, and a sender who stops after a block of it.
    let mut package = Vec::new();
    let keys = (&a.key, b.key.public());
    let made = seal(
        Kind::Canvas,
        keys,
        1 << 50,
        std::io::repeat(0).take(70_000),
        &mut package,
    );
    assert!(made.is_err());
    let before = b.disk();
    let refused = b.receive(&package).unwrap_err();
    assert_eq!(refused.code, codes::TOO_BIG, "{refused}");
    assert!(b.disk() == before);
}

/// Times and places somebody made up do no harm.
#[test]
fn what_can_be_is_put_right() {
    let lie = Lie::new();
    let mut files = lie.files.clone();
    let at = files
        .iter()
        .position(|(name, _)| name == "rounds/003.json")
        .unwrap();
    let mut round: Value = serde_json::from_slice(&files[at].1).unwrap();
    round["created_at"] = json!(i64::MIN);
    round["done_at"] = json!(i64::MAX);
    round["notes"][0]["words"] = json!("Is\u{1b}[2J there\nPix?");
    round["later"] = json!("what a later version says");
    files[at].1 = round.to_string().into_bytes();
    let package = sealed(Kind::Canvas, &files, &lie.a, &lie.b);
    let here = lie.b.takes(&package);
    let round = lie.b.with(&here, |canvas| canvas.round(3).cloned());
    assert_eq!(round.created_at, 0);
    let now = lie.b.store.now();
    assert!(round.done_at.unwrap() <= now && now - round.done_at.unwrap() < 60_000);
    assert_eq!(round.notes[0].words, "Is[2J there\nPix?");
    lie.b.store.sweep(0).unwrap();
}

/// A folder of the canvas that is here became a link since.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    let (a, b) = (Engine::new(), Engine::new());
    let there = checkout(&a);
    let (package, first) = a.pack(&there, &b, None);
    let here = b.takes(&package);
    let outside = tempfile::tempdir().unwrap();
    for folder in ["assets", "boards", "objects", "rounds"] {
        let name = format!("canvas {folder}");
        std::fs::create_dir(outside.path().join(&name)).unwrap();
    }
    a.file(&there, "assets/new.png", png(5, 5));
    a.round(&there, "Third", &[("cart", "<img src=assets/new.png>")]);
    let (next, _) = a.pack_rounds(&there, &b, &first.sent).unwrap();
    for folder in ["assets", "boards", "objects", "rounds"] {
        let (path, aside) = (b.path(&here, folder), b.path(&here, "aside"));
        let to = outside.path().join(format!("canvas {folder}"));
        std::fs::rename(&path, &aside).unwrap();
        std::os::unix::fs::symlink(&to, &path).unwrap();
        let taken = b.receive(&next);
        assert!(
            !matches!(taken, Ok(Arrived::Newer { .. })),
            "{folder}: {taken:?}"
        );
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0, "{folder}");
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&aside, &path).unwrap();
    }
}

/// The sender itself changes any byte: it is refused, or it is a canvas that
/// opens. Nothing else happens, and nothing is left beside the library.
#[test]
fn any_byte_changed_by_its_own_sender_breaks_nothing() {
    let lie = Lie::new();
    let whole: Vec<u8> = {
        let package = sealed(Kind::Canvas, &lie.files, &lie.a, &lie.b);
        opened(&package, &lie.b)
    };
    let mut taken = 0;
    for at in (0..whole.len()).step_by(61) {
        let mut bytes = whole.clone();
        bytes[at] ^= [0x01, 0x10, 0x20, 0x80][at % 4];
        let mut package = Vec::new();
        let keys = (&lie.a.key, lie.b.key.public());
        seal(
            Kind::Canvas,
            keys,
            bytes.len() as u64,
            &bytes[..],
            &mut package,
        )
        .unwrap();
        match lie.b.receive(&package) {
            Ok(Arrived::New { canvas_id }) => {
                lie.b.with(&canvas_id, |canvas| {
                    canvas.bring_back(1, None, None).map(drop).or(Ok(()))
                });
                lie.b.store.delete(&canvas_id).unwrap();
                taken += 1;
            }
            Ok(other) => panic!("byte {at}: {other:?}"),
            Err(refused) => assert_ne!(refused.code, codes::DISK, "byte {at}: {refused}"),
        }
        assert_eq!(
            std::fs::read_dir(lie.b.store.folder()).unwrap().count(),
            0,
            "byte {at}"
        );
    }
    assert!(taken > 0, "a word of a note may be any word");
}

#[cfg(unix)]
#[test]
fn a_disk_that_says_no_keeps_what_was() {
    use std::os::unix::fs::PermissionsExt;
    let lie = Lie::new();
    let package = sealed(Kind::Canvas, &lie.files, &lie.a, &lie.b);
    let mode = |mode| {
        let folder = lie.b.store.folder();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o555);
    let refused = lie.b.receive(&package).unwrap_err();
    mode(0o755);
    assert_eq!(refused.code, codes::DISK);
    assert!(lie.b.ids().is_empty());
    lie.b.takes(&package);
}
