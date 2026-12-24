//! What another engine sent becomes a canvas here, or brings one up to date.

use std::collections::BTreeSet;
use std::io::Read;

use iii_sealed_package::{Header, Incoming, Kind, Opened};
use serde::de::DeserializeOwned;

use super::bundle::{Bundle, Entry};
use super::wire::{Parcel, Round};
use super::{Arrived, Ask, Limits, Why, check, ours, refused, wrong};
use crate::error::{Res, bad, codes, refuse};
use crate::folder::arriving::Staged;
use crate::folder::dir::Dir;
use crate::folder::model::{Came, Scene, Shown};
use crate::folder::names::Rel;
use crate::folder::objects::{self, sha256};
use crate::folder::taken::{Taken, takes, takes_more};
use crate::folder::{MAX_FILE, Store, json, line, rounds};
use crate::page::kind;
use crate::page::version::{Source, Version};
use crate::page::whole::dropped;

/// Takes in a package of a canvas, or of its new rounds. `sender` is what the
/// person here calls who has the key it is from.
///
/// It is refused, or nothing of it changes anything, unless all of it is good:
/// it is unpacked beside the library, drawn there, and compared with what it
/// said. What it changes then is only a canvas that came from the same key
/// under the same name. The notes that wait there to be sent stay, with the
/// project, the tags and the title somebody gave it here. If something was
/// drawn on that one here, it stays as it is, and a whole canvas arrives
/// beside it.
pub fn receive<R: Read>(
    store: &Store,
    incoming: Incoming<R>,
    sender: &str,
    limits: Limits,
) -> Res<Arrived> {
    take_in(store, incoming, sender, limits).map_err(ours)
}

fn take_in<R: Read>(
    store: &Store,
    incoming: Incoming<R>,
    sender: &str,
    limits: Limits,
) -> Res<Arrived> {
    let kind = incoming.kind();
    if !matches!(kind, Kind::Canvas | Kind::Round) {
        return Err(refuse(
            codes::UNSUPPORTED,
            format!("this version of the canvas worker can't take in a package of {kind:?}"),
        ));
    }
    let sender = line(sender, 120, "the sender's name")?;
    if sender.is_empty() {
        return Err(bad("say who has the key this came from"));
    }
    let Header { from, to, .. } = incoming.header();
    if from == to {
        return Err(wrong("it is this engine's own"));
    }
    let (package, key) = (incoming.header().id(), from.to_string());
    let opened = incoming
        .open(limits.package, store.folder())
        .map_err(refused)?;
    let size = opened.header().size;
    let mut bundle = Bundle::read(opened, size)?;
    let parcel: Parcel = read(&mut bundle, &Entry::Canvas)?;
    check::parcel(&parcel)?;
    if (kind == Kind::Round) != parcel.after.is_some()
        || (kind == Kind::Canvas && !parcel.sent_before.is_empty())
    {
        return Err(wrong("it isn't what it says it is"));
    }

    let alone = store.alone();
    let mut here = store.came_from(&key, &parcel.canvas)?;
    if let Some((id, _)) = &here
        && store.is_arriving(id)
    {
        // Whoever opens the canvas ends what the last package began.
        store.with(id, |_| Ok(()))?;
        here = store.came_from(&key, &parcel.canvas)?;
    }
    let taken = store.taken(&key, &parcel.canvas)?;
    if let Some(done) = settled(&parcel, &package, here.as_ref(), taken.as_ref()) {
        // It says so only once it is remembered.
        if let Some((_, came)) = &here {
            store.remember(&alone, came)?;
        }
        return Ok(done);
    }
    if taken.is_none() {
        store.may_take_another(&key)?;
    }
    let ask = |why| {
        Ok(Arrived::Ask(Ask {
            canvas: parcel.canvas.clone(),
            have: here.as_ref().map(|(_, came)| came.nth),
            why,
        }))
    };
    // A whole canvas brings all it needs, whatever is here.
    let base = here.as_ref().filter(|_| kind == Kind::Round);
    let base = base.and_then(|(id, _)| store.files_of(id));
    if let Some(base) = &base {
        for sha in &parcel.sent_before {
            if !objects::has(base, sha)? {
                return ask(Why::Dropped);
            }
        }
    }
    let staged = unpack(store, &mut bundle, &parcel, base.as_ref(), &sender)?;
    let mut staged = match staged {
        Some(staged) => staged,
        None => return ask(Why::Dropped),
    };
    let canvas = &mut staged.canvas;
    let numbers = canvas.round_numbers()?;
    let without_look = canvas.without_look(numbers.iter().copied())?;
    let rounds = numbers.into_iter().map(|n| Ok((n, canvas.round_sha(n)?)));
    let came = Came {
        key,
        name: sender,
        canvas: parcel.canvas.clone(),
        nth: parcel.nth,
        packages: vec![package],
        rounds: rounds.collect::<Res<_>>()?,
        without_look,
        title: canvas.file.title.clone(),
        agreed: sha256(canvas.agreed()?.as_bytes()),
    };
    canvas.file.came = Some(came.clone());

    if let Some((id, _)) = &here {
        let brought = store.with(id, |canvas| match canvas.went_its_own_way()? {
            true => Ok(None),
            false => {
                let more = takes_more(&canvas.dir, &staged.canvas.dir);
                store.has_room(&came.key, more, limits.sender)?;
                canvas.follow(&mut staged).map(Some)
            }
        })?;
        match brought {
            Some(rounds) => {
                store.remember(&alone, &came)?;
                let canvas_id = id.clone();
                return Ok(Arrived::Newer { canvas_id, rounds });
            }
            None if kind == Kind::Round => return ask(Why::Changed),
            None => {}
        }
    }
    store.has_room(&came.key, takes(&staged.canvas.dir), limits.sender)?;
    let canvas_id = store.move_in(staged)?;
    store.remember(&alone, &came)?;
    Ok(Arrived::New { canvas_id })
}

/// What becomes of a package that doesn't go on what is here. `None`: it does.
fn settled(
    parcel: &Parcel,
    package: &str,
    here: Option<&(String, Came)>,
    taken: Option<&Taken>,
) -> Option<Arrived> {
    let have = here.map(|(_, came)| came.nth);
    let have = have.max(taken.map(|taken| taken.nth));
    // What the last one made may be gone, and an older copy that somebody drew
    // on still here.
    let here = here.filter(|(_, came)| Some(came.nth) == have);
    let canvas_id = here.map(|(id, _)| id.clone());
    let lists = [
        here.map(|(_, came)| &came.packages),
        taken.map(|taken| &taken.packages),
    ];
    let mut known = lists.into_iter().flatten().flatten();
    if known.any(|known| known == package) {
        return Some(Arrived::Already { canvas_id });
    }
    if let Some(have) = have.filter(|have| parcel.nth <= *have) {
        return Some(Arrived::Older { canvas_id, have });
    }
    let after = parcel.after.as_ref()?;
    let (have, why) = match here {
        Some((_, came)) if came.packages.last() == Some(after) => return None,
        Some((_, came)) => (Some(came.nth), Why::Missing),
        None => (None, Why::Gone),
    };
    let canvas = parcel.canvas.clone();
    Some(Arrived::Ask(Ask { canvas, have, why }))
}

fn read<T: DeserializeOwned>(bundle: &mut Bundle<Opened>, entry: &Entry) -> Res<T> {
    let bytes = bundle.bytes(entry)?.unwrap_or_default();
    serde_json::from_slice(&bytes)
        .map_err(|error| wrong(format!("something in it can't be read ({error})")))
}

/// The canvas it makes, beside the library. `None` when a file it goes without
/// isn't in `base`, the canvas that is here.
fn unpack<'a>(
    store: &'a Store,
    bundle: &mut Bundle<Opened>,
    parcel: &Parcel,
    base: Option<&Dir>,
    sender: &str,
) -> Res<Option<Staged<'a>>> {
    let mut staged = store.stage()?;
    let canvas = &mut staged.canvas;
    let reader = check::Reader {
        sender,
        now: canvas.now,
    };
    let entries = bundle.files();
    let mut files = Files::default();
    for entry in &entries {
        if let Entry::Object(sha) = entry {
            let bytes = bundle.bytes(entry)?.unwrap_or_default();
            if objects::put(&canvas.dir, &bytes)? != *sha {
                return Err(wrong(format!("{sha} isn't the sha256 of its file")));
            }
            if kind::picture(&bytes).is_some() {
                files.pictures.insert(sha.clone());
            }
            files.brought.insert(sha.clone());
        }
    }
    for entry in &entries {
        if let Entry::Round(n) = entry {
            let round = reader.round(*n, &read::<Round>(bundle, entry)?)?;
            for scene in [&round.before, &round.after].into_iter().flatten() {
                files.used_in(&canvas.dir, scene)?;
            }
            canvas.dir.write(&rounds::place(*n), &json(&round))?;
            canvas.file.last_round = *n;
        }
    }

    let scene = reader.scene(&parcel.sections, &parcel.screens)?;
    files.used_in(&canvas.dir, &scene)?;
    if let Some(sha) = files.brought.difference(&files.used).next() {
        return Err(wrong(format!("nothing in it needs the file {sha}")));
    }
    let mut places = Vec::new();
    for shown in &scene.boards {
        let id = shown.version.as_deref().unwrap_or_default();
        if !fetch(&canvas.dir, base, id)? {
            return missing(parcel);
        }
        let version = objects::get(&canvas.dir, id)?.ok_or_else(dropped)?;
        let version = check::version(&version).ok_or_else(|| no_version(shown))?;
        for sha in version.shas() {
            if !fetch(&canvas.dir, base, sha)? {
                return missing(parcel);
            }
        }
        places.extend(version.assets.into_keys());
    }
    check::places(places.iter().map(String::as_str))?;

    canvas.file.title = line(&parcel.title, 120, "the title")?;
    let names: Vec<_> = parcel.screens.iter().map(|one| one.file.clone()).collect();
    canvas.put_on(&scene, &names)?;
    is_drawn(&staged, &scene)?;
    let agreed = bundle.bytes(&Entry::Agreed)?.unwrap_or_default();
    let agreed = String::from_utf8(agreed).map_err(|_| wrong("what was agreed isn't text"))?;
    if !agreed.trim().is_empty() {
        staged.canvas.agree("", &agreed)?;
    }
    Ok(Some(staged))
}

/// A whole canvas has to have what it needs in it. New rounds may lean on what
/// isn't here any more.
fn missing<T>(parcel: &Parcel) -> Res<Option<T>> {
    match parcel.after {
        Some(_) => Ok(None),
        None => Err(wrong("a file that one of its screens needs isn't in it")),
    }
}

fn no_version(shown: &Shown) -> crate::error::Refusal {
    wrong(format!("the screen {:?} is made of nothing", shown.id))
}

/// Whether a file is in the folder now: it came, or it is taken from `base`.
fn fetch(dir: &Dir, base: Option<&Dir>, sha: &str) -> Res<bool> {
    if objects::has(dir, sha)? {
        return Ok(true);
    }
    let found = base.map(|base| objects::get(base, sha)).transpose()?;
    match found.flatten() {
        Some(bytes) => objects::put(dir, &bytes).map(|_| true),
        None => Ok(false),
    }
}

#[derive(Default)]
struct Files {
    brought: BTreeSet<String>,
    pictures: BTreeSet<String>,
    /// The ones that some screen needs.
    used: BTreeSet<String>,
}

impl Files {
    /// Checks the versions of a scene that came with it. The others were
    /// dropped before it was sent, or were sent before.
    fn used_in(&mut self, dir: &Dir, scene: &Scene) -> Res<()> {
        for shown in &scene.boards {
            let Some(id) = shown.version.as_ref() else {
                continue;
            };
            if !self.brought.contains(id) || !self.used.insert(id.clone()) {
                continue;
            }
            let bytes = objects::get(dir, id)?.ok_or_else(dropped)?;
            let version = check::version(&bytes).ok_or_else(|| no_version(shown))?;
            self.is_what_it_says(&version, shown)?;
            self.used.extend(version.shas().map(str::to_string));
        }
        Ok(())
    }

    /// A page isn't a picture, whatever a version calls it.
    fn is_what_it_says(&self, version: &Version, shown: &Shown) -> Res<()> {
        let sha = version.source.sha();
        let says = matches!(version.source, Source::Picture(_));
        match self.brought.contains(sha) && self.pictures.contains(sha) != says {
            true => Err(wrong(format!(
                "the screen {:?} isn't the kind of file it says",
                shown.id
            ))),
            false => Ok(()),
        }
    }
}

/// Whether the screens that were drawn beside the library are the ones it said:
/// each file in its place with the bytes of its version. Two that want one
/// place aren't, nor are two names that this disk takes for one.
fn is_drawn(staged: &Staged, scene: &Scene) -> Res<()> {
    let canvas = &staged.canvas;
    let bytes = |place: &Rel| -> Res<Option<String>> {
        let read = canvas.dir.read(place, MAX_FILE)?;
        Ok(read.map(|(bytes, _)| sha256(&bytes)))
    };
    for shown in &scene.boards {
        let board = canvas.board(&shown.id)?;
        let version = canvas.version(shown.version.as_deref().unwrap_or_default())?;
        let source = canvas.place_of(board).map(|place| bytes(&place));
        let mut same = board.version.is_some()
            && source.transpose()?.flatten().as_deref() == Some(version.source.sha());
        for (place, sha) in &version.assets {
            let there = Rel::parse(place).map(|place| bytes(&place)).transpose()?;
            same &= there.flatten().as_ref() == Some(sha);
        }
        if !same {
            return Err(wrong(format!(
                "the screen {:?} can't be drawn as it says",
                shown.id
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "landing_tests.rs"]
mod tests;
