//! A canvas, or its new rounds, sealed for one engine.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};

use iii_sealed_package::{Kind, NotSealed, PublicKey, SecretKey, seal};
use serde::Serialize;

use super::bundle::{Entry, index};
use super::wire::{Parcel, Round, Scene, now};
use super::{Packed, Sent, check, located, said};
use crate::error::{Refusal, Res, bad, codes, disk, refuse};
use crate::folder::model::{Round as StoredRound, Scene as StoredScene, Status};
use crate::folder::objects::sha256;
use crate::folder::{Canvas, objects};
use crate::page::version::{Source, Version};

/// Bytes one more file takes, at most, besides its own: its line in the list,
/// or its name among those that went before.
const LISTED: u64 = 100;

/// Seals all of a canvas from one engine to another: its screens, the rounds
/// that are over, and what was agreed. `sent`: what is remembered of it, when
/// that engine had it before; it is the same canvas there then, and becomes
/// what this one is.
///
/// While a round is drawn, the screens are as that round found them. When all
/// of it is over `most` bytes ([`super::MOST`]), how the oldest rounds looked stays: see
/// [`Packed::without_look`].
pub fn pack(
    canvas: &Canvas,
    keys: (&SecretKey, &PublicKey),
    sent: Option<&Sent>,
    most: u64,
    package: impl Write,
) -> Res<Packed> {
    let sent = sent.cloned().unwrap_or_else(|| Sent {
        canvas: uuid::Uuid::new_v4().simple().to_string(),
        nth: 0,
        package: String::new(),
        rounds: BTreeMap::new(),
        objects: BTreeSet::new(),
    });
    // Whatever that engine had of it may be gone.
    let sent = Sent {
        rounds: BTreeMap::new(),
        objects: BTreeSet::new(),
        ..sent
    };
    send(canvas, keys, Kind::Canvas, sent, most, package)
}

/// Seals the rounds that ended since `sent`, or that say something else since,
/// with the files the other engine hasn't. `None`, and nothing written, when
/// there is none.
pub fn pack_rounds(
    canvas: &Canvas,
    keys: (&SecretKey, &PublicKey),
    sent: &Sent,
    most: u64,
    package: impl Write,
) -> Res<Option<Packed>> {
    for n in canvas.round_numbers()? {
        if news(canvas, n, sent)?.is_some() {
            return send(canvas, keys, Kind::Round, sent.clone(), most, package).map(Some);
        }
    }
    Ok(None)
}

/// A round that is over, as it goes, unless it went like this already.
fn news(canvas: &Canvas, n: u32, sent: &Sent) -> Res<Option<(Round, Vec<u8>)>> {
    let round = canvas.read_round(n)?;
    if !round.status.is_over() {
        return Ok(None);
    }
    let round = Round::from(&round);
    let bytes = json(&round);
    let went = sent.rounds.get(&n) == Some(&sha256(&bytes));
    Ok((!went).then_some((round, bytes)))
}

fn send(
    canvas: &Canvas,
    keys: (&SecretKey, &PublicKey),
    kind: Kind,
    sent: Sent,
    most: u64,
    package: impl Write,
) -> Res<Packed> {
    if keys.0.public() == keys.1 {
        return Err(bad(
            "this is this engine's own key: a canvas is sent to another one",
        ));
    }
    let reader = check::Reader {
        sender: "",
        now: i64::MAX,
    };
    let mut files = Vec::new();
    let mut looks = Vec::new();
    let mut rounds = sent.rounds.clone();
    for n in canvas.round_numbers()? {
        let Some((round, bytes)) = news(canvas, n, &sent)? else {
            continue;
        };
        reader.round(n, &round).map_err(unsendable)?;
        files.push((Entry::Round(n), bytes.len() as u64));
        // How one that went before looked went with it, or stays for good.
        if rounds.insert(n, sha256(&bytes)).is_none() {
            looks.push(round);
        }
    }

    let (title, scene) = settled(canvas)?;
    let mut needs = Needs::default();
    needs.now(canvas, &scene)?;
    let mut parcel = Parcel {
        canvas: sent.canvas.clone(),
        nth: sent.nth + 1,
        after: (kind == Kind::Round).then(|| sent.package.clone()),
        title,
        sections: scene.sections,
        screens: scene.screens,
        sent_before: BTreeSet::new(),
    };
    let agreed = canvas.agreed()?;
    let words = files.iter().map(|(_, size)| LISTED + size).sum::<u64>();
    let words = words + (json(&parcel).len() + agreed.len()) as u64 + 3 * LISTED;
    let always = words + needs.take(&sent.objects);
    let room = most.saturating_sub(always);
    let without_look = needs.looks(canvas, &looks, &sent.objects, room)?;

    let had = |sha: &String| sent.objects.contains(sha);
    parcel.sent_before = needs.files.keys().filter(|sha| had(sha)).cloned().collect();
    check::parcel(&parcel).map_err(unsendable)?;
    let parcel = json(&parcel);
    files.push((Entry::Canvas, parcel.len() as u64));
    if !agreed.trim().is_empty() {
        files.push((Entry::Agreed, agreed.len() as u64));
    }
    let news = needs.files.iter().filter(|(sha, _)| !had(sha));
    files.extend(news.map(|(sha, size)| (Entry::Object(sha.clone()), *size)));
    files.sort_unstable();
    if let Some((entry, _)) = files.iter().find(|(entry, size)| *size > entry.most()) {
        let (name, most) = (entry.name(), entry.most());
        return Err(refuse(
            codes::TOO_BIG,
            format!("this canvas can't be sent: {name} is over {most} bytes"),
        ));
    }
    let index = index(&files);
    let size = index.len() as u64 + files.iter().map(|(_, size)| size).sum::<u64>();
    if size > most {
        return Err(refuse(
            codes::TOO_BIG,
            format!(
                "this canvas takes {} MB without how its earlier rounds looked, and a package takes {} MB at most",
                size.div_ceil(1_000_000),
                most / 1_000_000
            ),
        ));
    }

    let mut contents = Contents {
        canvas,
        files: files.into_iter(),
        parcel,
        agreed,
        names: &needs.names,
        now: io::Cursor::new(index),
        located: BTreeSet::new(),
    };
    let header = seal(kind, keys, size, &mut contents, package).map_err(not_sealed)?;
    let located = contents.located.into_iter().collect();
    Ok(Packed {
        sent: Sent {
            canvas: sent.canvas,
            nth: sent.nth + 1,
            package: header.id(),
            rounds,
            objects: sent
                .objects
                .into_iter()
                .chain(needs.files.into_keys())
                .collect(),
        },
        header,
        located,
        without_look,
    })
}

/// The screens nobody is at: a round that is being drawn goes when it is over.
fn settled(canvas: &Canvas) -> Res<(String, Scene)> {
    let (title, now) = now(&canvas.file);
    let drawing = canvas.drawing();
    let drawing = drawing.filter(|round| round.status == Status::Drawing);
    let Some(before) = drawing.and_then(|round| round.before.as_ref()) else {
        return Ok((title, now));
    };
    let mut before = Scene::from(before);
    before.screens.retain(|screen| screen.version.is_some());
    for screen in &mut before.screens {
        let same = now.screens.iter().find(|now| now.id == screen.id);
        screen.file = same.and_then(|now| now.file.clone());
    }
    Ok((title, before))
}

/// The files that screens are made of.
#[derive(Default)]
struct Needs {
    /// By their sha256, with their sizes.
    files: BTreeMap<String, u64>,
    /// What people call the pages and pictures among them.
    names: BTreeMap<String, String>,
}

impl Needs {
    /// All of a screen as it is now, or nothing goes.
    fn now(&mut self, canvas: &Canvas, scene: &Scene) -> Res<()> {
        let mut places = Vec::new();
        for screen in &scene.screens {
            let id = screen.version.as_deref().unwrap_or_default();
            let Some(version) = self.version(canvas, id, &screen.id)? else {
                return Err(damaged_now(None, id, &screen.id));
            };
            if let Some(sha) = version.shas().find(|sha| !self.files.contains_key(*sha)) {
                return Err(damaged_now(Some(&version), sha, &screen.id));
            }
            places.extend(version.assets.into_keys());
        }
        check::places(places.iter().map(String::as_str)).map_err(unsendable)
    }

    /// How rounds looked, as far as it is still kept: the newest first, while
    /// there is `room`. How many of the oldest go without.
    fn looks(
        &mut self,
        canvas: &Canvas,
        rounds: &[Round],
        had: &BTreeSet<String>,
        mut room: u64,
    ) -> Res<usize> {
        let mut without = 0;
        for round in rounds.iter().rev() {
            let mut look = Self::default();
            let scenes = [&round.before, &round.after].into_iter().flatten();
            for screen in scenes.flat_map(|scene| &scene.screens) {
                if let Some(id) = &screen.version
                    && !self.files.contains_key(id)
                    && !look.files.contains_key(id)
                {
                    look.version(canvas, id, &screen.id)?;
                }
            }
            look.files.retain(|sha, _| !self.files.contains_key(sha));
            // What newer rounds show too is there already.
            if look.files.is_empty() {
                continue;
            }
            match room.checked_sub(look.take(had)) {
                Some(left) if without == 0 => {
                    room = left;
                    self.files.append(&mut look.files);
                    look.names.append(&mut self.names);
                    self.names = look.names;
                }
                _ => without += 1,
            }
        }
        Ok(without)
    }

    /// Bytes they take in a package for who `had` some of them, at most.
    fn take(&self, had: &BTreeSet<String>) -> u64 {
        let bytes = |(sha, size): (&String, &u64)| match had.contains(sha) {
            true => LISTED,
            false => LISTED + size,
        };
        self.files.iter().map(bytes).sum()
    }

    fn version(&mut self, canvas: &Canvas, id: &str, screen: &str) -> Res<Option<Version>> {
        let Some(bytes) = objects::get(&canvas.dir, id)? else {
            return Ok(None);
        };
        let Some(version) = check::version(&bytes) else {
            return Ok(None);
        };
        self.files.insert(id.to_string(), bytes.len() as u64);
        for sha in version.shas() {
            if let Some(size) = objects::size(&canvas.dir, sha)? {
                self.files.insert(sha.to_string(), size);
            }
        }
        let names = version
            .assets
            .iter()
            .map(|(place, sha)| (sha, place.clone()));
        let picture = match &version.source {
            Source::Picture(sha) => Some((sha, screen.to_string())),
            Source::Page(_) => None,
        };
        for (sha, name) in names.chain(picture) {
            self.names.entry(sha.clone()).or_insert(name);
        }
        Ok(Some(version))
    }
}

/// What is sealed, read from the folder one file at a time.
struct Contents<'a> {
    canvas: &'a Canvas<'a>,
    files: std::vec::IntoIter<(Entry, u64)>,
    parcel: Vec<u8>,
    agreed: String,
    names: &'a BTreeMap<String, String>,
    now: io::Cursor<Vec<u8>>,
    located: BTreeSet<String>,
}

impl Contents<'_> {
    fn bytes(&mut self, entry: &Entry) -> Res<Vec<u8>> {
        Ok(match entry {
            Entry::Canvas => std::mem::take(&mut self.parcel),
            Entry::Agreed => std::mem::take(&mut self.agreed).into_bytes(),
            Entry::Round(n) => json(&Round::from(&self.canvas.read_round(*n)?)),
            Entry::Object(sha) => {
                let bytes = objects::get(&self.canvas.dir, sha)?;
                let bytes = bytes.map_or_else(|| Err(damaged(self.canvas, sha)), Ok)?;
                if let Some(name) = self.names.get(sha)
                    && located::says_where(&bytes)
                {
                    self.located.insert(name.clone());
                }
                bytes
            }
        })
    }
}

impl Read for Contents<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            let read = self.now.read(into)?;
            if read > 0 || into.is_empty() {
                return Ok(read);
            }
            let Some((entry, size)) = self.files.next() else {
                return Ok(0);
            };
            let bytes = self.bytes(&entry).map_err(io::Error::other)?;
            if bytes.len() as u64 != size {
                return Err(io::Error::other(changed()));
            }
            self.now = io::Cursor::new(bytes);
        }
    }
}

fn json<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("what goes is plain JSON")
}

/// What a person calls a file of a screen.
fn part_of(version: Option<&Version>, sha: &str, screen: &str) -> String {
    let mut assets = version.into_iter().flat_map(|version| &version.assets);
    match assets.find(|(_, known)| *known == sha) {
        Some((place, _)) => format!("{place:?} of the screen {screen:?}"),
        None => format!("the screen {screen:?}"),
    }
}

/// A file that isn't what it was, found while it was being sent: reading it
/// took it away.
fn damaged(canvas: &Canvas, sha: &str) -> Refusal {
    // The version that has it, where it isn't one itself.
    let has = |id: &str| {
        let version = objects::get(&canvas.dir, id).ok()?;
        let version = version.as_deref().and_then(check::version);
        let its = version.iter().flat_map(Version::shas).any(|its| its == sha);
        (its || id == sha).then_some(version)
    };
    for board in &canvas.file.boards {
        if let Some(version) = board.version.as_deref().and_then(has) {
            return damaged_now(version.as_ref(), sha, &board.id);
        }
    }
    let numbers = canvas.round_numbers().unwrap_or_default();
    let last = |of: fn(&StoredRound) -> &Option<StoredScene>| {
        numbers.iter().rev().find_map(|n| {
            let round = canvas.read_round(*n).ok()?;
            let part = of(&round).iter().flat_map(|scene| &scene.boards);
            let part = part.into_iter().find_map(|shown| {
                let version = shown.version.as_deref().and_then(has)?;
                Some(part_of(version.as_ref(), sha, &shown.id))
            });
            Some(format!("{} in round {n}", part?))
        })
    };
    // The last round that ended with it, or began with it when none did.
    let what = last(|round| &round.after).or_else(|| last(|round| &round.before));
    let what = what.unwrap_or_else(|| "a file of an old round".into());
    refuse(
        codes::BROKEN,
        format!(
            "{what} was damaged on the disk, and can't be brought back. Send the canvas again: it goes without it"
        ),
    )
}

/// The same of a screen there is now. Its version is made when it is drawn, and
/// the rest is kept once more when its file is saved.
fn damaged_now(version: Option<&Version>, sha: &str, screen: &str) -> Refusal {
    let what = part_of(version, sha, screen);
    let how = if version.is_some() { "Save" } else { "Draw" };
    refuse(
        codes::BROKEN,
        format!(
            "{what} was damaged where the canvas keeps its versions. {how} it again, then send the canvas"
        ),
    )
}

fn changed() -> Refusal {
    refuse(
        codes::CHANGED,
        "the canvas changed while it was being packed: try again",
    )
}

/// Something in this canvas that the other engine would refuse.
fn unsendable(refusal: Refusal) -> Refusal {
    refuse(
        refusal.code,
        format!("this canvas can't be sent: {}", said(&refusal)),
    )
}

fn not_sealed(error: NotSealed) -> Refusal {
    match error {
        NotSealed::Io(error) => match error.downcast::<Refusal>() {
            Ok(refusal) => refusal,
            Err(error) => disk("the package")(error),
        },
        NotSealed::Size { .. } => changed(),
        NotSealed::Key => refuse(codes::BAD_REQUEST, "the other engine's key is no key"),
    }
}
