//! Two engines, each with a folder and a key of its own, and nothing between
//! them but bytes.
#![allow(dead_code)]

pub mod lie;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use iii_canvas::error::{Res, codes};
use iii_canvas::folder::boards::{Draw, Outline};
use iii_canvas::folder::model::Note;
use iii_canvas::folder::{Canvas, Store, objects};
use iii_canvas::share::{Arrived, Limits, MOST, Packed, Sent, pack, pack_rounds, receive};
use iii_sealed_package::{Header, Kind, SecretKey, seal, unseal};
use serde_json::{Value, json};

/// One engine: its canvases, its key, and how much it sends and takes in.
pub struct Engine {
    pub store: Store,
    pub key: SecretKey,
    pub limits: Limits,
    pub folder: tempfile::TempDir,
}

impl Engine {
    pub fn new() -> Self {
        let folder = tempfile::Builder::new()
            .prefix("PRIVATE-folder-")
            .tempdir()
            .unwrap();
        let store = Store::new(folder.path().join("canvas"), |_| {}).unwrap();
        Self {
            store,
            key: SecretKey::generate(),
            limits: Limits::default(),
            folder,
        }
    }

    pub fn create(&self, title: &str) -> String {
        self.store.create(title, |_| Ok(())).unwrap().0
    }

    pub fn with<T>(&self, id: &str, work: impl FnOnce(&mut Canvas) -> Res<T>) -> T {
        self.store.with(id, work).unwrap()
    }

    pub fn draw(&self, id: &str, board: &str, bytes: impl AsRef<[u8]>) {
        let draw = Draw {
            id: board.into(),
            bytes: bytes.as_ref().to_vec(),
            ..Draw::default()
        };
        self.with(id, |canvas| canvas.draw(draw));
    }

    /// One round, drawn and over.
    pub fn round(&self, id: &str, title: &str, boards: &[(&str, &str)]) {
        self.with(id, |canvas| {
            canvas.start_round(&format!("Draw {title}"), Some(title.into()), None)
        });
        for (board, page) in boards {
            self.draw(id, board, page);
        }
        let done = format!("{title} is done");
        self.with(id, |canvas| canvas.finish(None, Some(done)));
    }

    pub fn note(&self, id: &str, board: &str, words: &str) -> Note {
        let note = Note {
            board: Some(board.into()),
            words: words.into(),
            ..Note::default()
        };
        self.with(id, |canvas| canvas.add_note(note))
    }

    pub fn path(&self, id: &str, rel: &str) -> PathBuf {
        self.store.folder_of(id).join(rel)
    }

    pub fn file(&self, id: &str, rel: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(id, rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    pub fn pack(&self, id: &str, to: &Self, sent: Option<&Sent>) -> (Vec<u8>, Packed) {
        let mut package = Vec::new();
        let (keys, most) = ((&self.key, to.key.public()), self.limits.package);
        let look = |canvas: &mut Canvas| pack(canvas, keys, sent, most, &mut package);
        let packed = self.store.look(id, look).unwrap();
        (package, packed)
    }

    pub fn pack_rounds(&self, id: &str, to: &Self, sent: &Sent) -> Option<(Vec<u8>, Packed)> {
        let mut package = Vec::new();
        let (keys, most) = ((&self.key, to.key.public()), self.limits.package);
        let look = |canvas: &mut Canvas| pack_rounds(canvas, keys, sent, most, &mut package);
        let packed = self.store.look(id, look).unwrap();
        packed.map(|packed| (package, packed))
    }

    pub fn receive(&self, package: &[u8]) -> Res<Arrived> {
        let from = Header::read(&mut &*package).unwrap().from;
        let incoming = unseal(package, &self.key, &from).unwrap();
        receive(&self.store, incoming, "Ana", self.limits)
    }

    pub fn takes(&self, package: &[u8]) -> String {
        match self.receive(package) {
            Ok(Arrived::New { canvas_id }) => canvas_id,
            other => panic!("{other:?}"),
        }
    }

    /// Everything on its disk, by its place.
    pub fn disk(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn add(folder: PathBuf, all: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                match std::fs::symlink_metadata(&path).unwrap().is_dir() {
                    true => {
                        all.insert(path.clone(), Vec::new());
                        add(path, all);
                    }
                    false => {
                        drop(all.insert(path.clone(), std::fs::read(&path).unwrap_or_default()))
                    }
                }
            }
        }
        let mut all = BTreeMap::new();
        add(self.folder.path().to_path_buf(), &mut all);
        all
    }

    pub fn ids(&self) -> Vec<String> {
        let each = self.store.each(|canvas| Ok(canvas.id.clone()));
        each.unwrap().0
    }
}

/// The files inside a package that was opened, by their names.
pub type Files = Vec<(String, Vec<u8>)>;

pub fn opened(package: &[u8], of: &Engine) -> Vec<u8> {
    let from = Header::read(&mut &*package).unwrap().from;
    let incoming = unseal(package, &of.key, &from).unwrap();
    let mut bytes = Vec::new();
    let mut opened = incoming.open(MOST, of.folder.path()).unwrap();
    opened.read_to_end(&mut bytes).unwrap();
    bytes
}

pub fn files(package: &[u8], of: &Engine) -> Files {
    let bytes = opened(package, of);
    let long = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    let index: Value = serde_json::from_slice(&bytes[4..4 + long]).unwrap();
    let mut at = 4 + long;
    let files = index["files"].as_array().unwrap().iter().map(|file| {
        let size = file[1].as_u64().unwrap() as usize;
        at += size;
        let name = file[0].as_str().unwrap().to_string();
        (name, bytes[at - size..at].to_vec())
    });
    files.collect()
}

/// These files, sealed by `from` as if they were a package of its own.
pub fn sealed(kind: Kind, files: &Files, from: &Engine, to: &Engine) -> Vec<u8> {
    let list: Vec<_> = files
        .iter()
        .map(|(name, bytes)| json!([name, bytes.len()]))
        .collect();
    let index = serde_json::to_vec(&json!({ "format": 1, "files": list })).unwrap();
    let mut content = (index.len() as u32).to_be_bytes().to_vec();
    content.extend(index);
    content.extend(files.iter().flat_map(|(_, bytes)| bytes));
    let mut package = Vec::new();
    let keys = (&from.key, to.key.public());
    seal(kind, keys, content.len() as u64, &content[..], &mut package).unwrap();
    package
}

pub fn png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let plain = image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, w as u8]));
    plain.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// Makes a file of an open canvas one of 8 MB, on a disk that has no such room.
/// It is so until the canvas is opened again, and its name is wrong.
pub fn grow(canvas: &Canvas, bytes: &[u8]) {
    let sha = objects::sha256(bytes);
    let (shelf, rest) = sha.split_at(2);
    let path = canvas.dir.root().join("objects").join(shelf).join(rest);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_len(8_000_000).unwrap();
}

/// A photograph that says where it was taken, as a phone writes it: a list with
/// one tag, which leads to a list with a latitude.
pub fn photo() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let plain = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 90]));
    plain
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    let bytes = bytes.into_inner();
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
    exif.extend(b"\x01\0\x25\x88\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0");
    exif.extend(b"\x01\0\x02\0\x05\0\x03\0\0\0\x2c\0\0\0\0\0\0\0");
    let long = (exif.len() as u16 + 2).to_be_bytes();
    [&bytes[..2], &[0xff, 0xe1], &long, &exif, &bytes[2..]].concat()
}

/// A canvas with something of everything: two rounds, a picture of its own, one
/// that two pages use, sections, links, notes answered, and what was agreed.
pub fn checkout(a: &Engine) -> String {
    let id = a.create("Checkout in one page");
    a.file(&id, "assets/img/mug one.png", png(4, 4));
    a.round(
        &id,
        "First screens",
        &[
            (
                "cart",
                "<h1>Cart</h1><img src='assets/img/mug%20one.png'><a href='Pay.html'>Pay</a>",
            ),
            ("empty", "<h1>Nothing here</h1><img src='assets/gone.png'>"),
        ],
    );
    a.file(
        &id,
        "boards/Pay.html",
        "<style>@import 'assets/pay.css';</style><p>Pay",
    );
    a.file(
        &id,
        "assets/pay.css",
        "p{background:url(img/mug%20one.png)}",
    );
    a.file(&id, "boards/poster.png", png(390, 844));
    a.with(&id, |canvas| {
        let of = |id: &str, section: &str| Outline {
            id: id.into(),
            title: Some(format!("The {id}")),
            section: Some(section.into()),
            at: (Some(500), Some(-300)),
            ..Outline::default()
        };
        canvas.place(vec![of("pay", "The end"), of("poster", "Pictures")], false)?;
        canvas.finish(Some("Paying".into()), Some("Pix first".into()))?;
        canvas.agree("", "- Pix comes first\n")
    });
    let asked = a.note(&id, "pay", "Is there Pix?");
    a.with(&id, |canvas| canvas.send_notes(None, None));
    a.with(&id, |canvas| {
        canvas.read_notes(None, None)?;
        canvas.answer(&asked.id, Some("There is"), None)
    });
    a.draw(
        &id,
        "pay",
        "<style>@import 'assets/pay.css';</style><p>Pay with Pix",
    );
    a.with(&id, |canvas| canvas.finish(None, None));
    id
}

/// Bytes that no other file has.
pub fn bytes(file: usize, size: usize) -> Vec<u8> {
    let (mut bytes, mut n) = (Vec::with_capacity(size + 8), file as u64 + 1);
    while bytes.len() < size {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        bytes.extend((n >> 7).to_le_bytes());
    }
    bytes.truncate(size);
    bytes
}

/// Thirty rounds with a new picture of `size` bytes each.
pub fn long_history(a: &Engine, size: usize) -> String {
    let id = a.create("Long");
    for n in 1..=30 {
        let page = format!("<p>{n}<img src=assets/photo.bin>");
        a.with(&id, |canvas| canvas.start_round("Draw", None, None));
        let draw = Draw {
            id: "cart".into(),
            bytes: page.into(),
            assets: vec![("photo.bin".into(), bytes(10_000 + n, size))],
            ..Draw::default()
        };
        a.with(&id, |canvas| canvas.draw(draw));
        let done = format!("Round {n} is done");
        a.with(&id, |canvas| canvas.finish(None, Some(done)));
    }
    id
}

/// What became of it in a package with room for twenty-four of the pictures:
/// the round that began with the first of them has only how it ended.
pub fn is_long_history(b: &Engine, here: &str, packed: &Packed) {
    assert_eq!(packed.without_look, 7);
    let back = |n| {
        b.store
            .with(here, |canvas| canvas.bring_back(n, None, None))
    };
    assert_eq!(back(6).unwrap_err().code, codes::DROPPED);
    assert!(back(7).is_ok());
    let said = b.with(here, |canvas| Ok(canvas.round(1)?.summary.clone()));
    assert_eq!(said.as_deref(), Some("Round 1 is done"));
}
