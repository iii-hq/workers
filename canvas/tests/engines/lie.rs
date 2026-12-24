//! An engine that seals what no engine would send.

use iii_canvas::error::codes;
use iii_canvas::folder::objects::sha256;
use iii_sealed_package::Kind;
use serde_json::Value;

use super::{Engine, Files, checkout, files, sealed};

pub struct Lie {
    pub a: Engine,
    pub b: Engine,
    /// A good package's files, to be changed.
    pub files: Files,
}

impl Lie {
    pub fn new() -> Self {
        let (a, b) = (Engine::new(), Engine::new());
        let id = checkout(&a);
        let (package, _) = a.pack(&id, &b, None);
        let files = files(&package, &b);
        Self { a, b, files }
    }

    /// What it is told, after the JSON of one file was changed. The disk of
    /// the other engine is what it was.
    pub fn told(&self, name: &str, change: impl FnOnce(&mut Value)) -> String {
        let mut files = self.files.clone();
        let file = files.iter_mut().find(|(known, _)| known == name).unwrap();
        let mut value = serde_json::from_slice(&file.1).unwrap();
        change(&mut value);
        file.1 = value.to_string().into_bytes();
        self.refused(files)
    }

    pub fn canvas(&self, change: impl FnOnce(&mut Value)) -> String {
        self.told("canvas.json", change)
    }

    pub fn refused(&self, files: Files) -> String {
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
    pub fn version(&self, screen: &str, change: impl FnOnce(&mut Value)) -> String {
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
pub fn swapped(mut files: Files, was: &str, bytes: Vec<u8>) -> Files {
    let sha = sha256(&bytes);
    for (_, bytes) in files.iter_mut().filter(|(name, _)| name.ends_with(".json")) {
        let text = String::from_utf8(std::mem::take(bytes)).unwrap();
        *bytes = text.replace(was, &sha).into_bytes();
    }
    files.push((format!("objects/{sha}"), bytes));
    sort(&mut files);
    files
}

pub fn sort(files: &mut Files) {
    let rank = |name: &str| match name {
        "canvas.json" => 0,
        "agreed.md" => 1,
        name if name.starts_with("rounds/") => 2,
        _ => 3,
    };
    files.sort_by_key(|(name, _)| (rank(name), name.clone()));
}
