//! What a package may say. It is asked of what is about to be sent too: who
//! sends is told of what the other engine would refuse. What it says becomes
//! what the folder keeps only here.

use std::collections::{BTreeMap, BTreeSet};

use super::wire::{Note, Parcel, Round, Scene, Screen, Section, Words, Writer};
use super::{said, wrong};
use crate::error::{Refusal, Res};
use crate::folder::boards::{TALL, WIDE};
use crate::folder::model::{self, Brought, By, Change, Said, Shown, Who};
use crate::folder::names::{Rel, is_device, is_file_name, is_slug, one_file};
use crate::folder::notes::{MOST_NOTES, words};
use crate::folder::objects::is_sha;
use crate::folder::sync::{MOST_BOARDS, is_board_name};
use crate::folder::{line, title_from};
use crate::page::fonts;
use crate::page::version::{Source, Version};

/// How far a screen may stand. Rows of the tallest screens go further than
/// anybody may drag one, and this is far from where numbers end.
const FAR: i32 = 100_000_000;
/// Letters of what was asked for in words, and of what an agent said it did.
const ABOUT: usize = 4_000;
const SUMMARY: usize = 1_000;

fn on(what: impl std::fmt::Display) -> impl FnOnce(Refusal) -> Refusal {
    move |refusal| wrong(format!("{what}: {}", said(&refusal)))
}

fn id(id: &str, what: &str) -> Res<()> {
    let shown: String = id.chars().take(80).collect();
    match is_slug(id) {
        true => Ok(()),
        false => Err(wrong(format!("{shown:?} is no id of {what}"))),
    }
}

fn ids(all: &[String]) -> Res<()> {
    all.iter().try_for_each(|one| id(one, "a screen"))
}

/// The id of a package, and what two engines call a canvas.
pub fn is_name(name: &str) -> bool {
    let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    name.len() == 32 && name.bytes().all(hex)
}

pub fn parcel(parcel: &Parcel) -> Res<()> {
    if !is_name(&parcel.canvas) || !parcel.after.as_deref().is_none_or(is_name) {
        return Err(wrong("it doesn't say which canvas it is of"));
    }
    if parcel.nth == 0 {
        return Err(wrong("packages are counted from 1"));
    }
    title_from(&parcel.title).map_err(on("the canvas"))?;
    if !parcel.sent_before.iter().all(|sha| is_sha(sha)) {
        return Err(wrong("it names files that can't be"));
    }
    let mut files = BTreeSet::new();
    for screen in &parcel.screens {
        if screen.version.is_none() {
            return Err(wrong(format!("the screen {:?} isn't drawn", screen.id)));
        }
        if let Some(file) = &screen.file {
            if !is_file_name(file) || !is_board_name(file) || !files.insert(file.as_str()) {
                let shown: String = file.chars().take(80).collect();
                return Err(wrong(format!("{shown:?} can't be the file of a screen")));
            }
        }
    }
    places(files)?;
    scene(&parcel.sections, &parcel.screens)
}

/// Whether these files can be beside one another on every machine.
pub fn places<'a>(all: impl IntoIterator<Item = &'a str>) -> Res<()> {
    let (mut files, mut folders) = (BTreeMap::new(), BTreeMap::new());
    for place in all.into_iter().collect::<BTreeSet<_>>() {
        if let Some(device) = place.split('/').find(|part| is_device(part)) {
            return Err(wrong(format!(
                "Windows keeps the name {device:?} for a device, so nothing in a canvas that is sent has it"
            )));
        }
        let folder = place.rmatch_indices('/').map(|(at, _)| &place[..at]);
        folders.extend(folder.map(|folder| (one_file(folder), place)));
        if let Some(other) = files.insert(one_file(place), place) {
            return Err(one_place(other, place));
        }
    }
    match files
        .iter()
        .find_map(|(one, place)| Some((place, folders.get(one)?)))
    {
        Some((place, inside)) => Err(one_place(place, inside)),
        None => Ok(()),
    }
}

fn one_place(a: &str, b: &str) -> Refusal {
    wrong(format!(
        "{a:?} and {b:?} would be in one place on Windows or on a Mac: one of them needs another name"
    ))
}

fn scene(sections: &[Section], screens: &[Screen]) -> Res<()> {
    if screens.len() > MOST_BOARDS || sections.len() > MOST_BOARDS {
        return Err(wrong(format!(
            "it has {} screens, and a canvas has {MOST_BOARDS} at most",
            screens.len()
        )));
    }
    let mut known = BTreeSet::new();
    for section in sections {
        id(&section.id, "a section")?;
        line(&section.title, 80, "a section's title").map_err(on(&section.id))?;
        if !known.insert(&section.id) {
            return Err(wrong(format!(
                "the section {:?} is twice in it",
                section.id
            )));
        }
    }
    let mut known = BTreeSet::new();
    for screen in screens {
        id(&screen.id, "a screen")?;
        if !known.insert(&screen.id) {
            return Err(wrong(format!("the screen {:?} is twice in it", screen.id)));
        }
        line(&screen.title, 120, "a screen's title").map_err(on(&screen.id))?;
        if let Some(section) = &screen.section {
            id(section, "a section")?;
        }
        let stands = [screen.x, screen.y]
            .iter()
            .all(|at| (-FAR..=FAR).contains(at));
        // One that was only planned may have no size yet.
        let planned = screen.version.is_none() && (screen.w, screen.h) == (0, 0);
        let sized = WIDE.contains(&screen.w) && TALL.contains(&screen.h);
        if !stands || !(planned || sized) {
            return Err(wrong(format!(
                "the screen {:?} is larger, smaller or further away than one can be",
                screen.id
            )));
        }
        let ink = screen.ink.as_deref();
        let marks = screen.version.as_deref().is_none_or(is_sha)
            && ink.is_none_or(|ink| ink.len() == 16 && is_sha(&ink.repeat(4)));
        if !marks {
            return Err(wrong(format!("the screen {:?} has no version", screen.id)));
        }
    }
    Ok(())
}

/// What a version is made of, when it is one.
pub fn version(bytes: &[u8]) -> Option<Version> {
    let version = Version::read(bytes)?;
    let own = |place: &str| place.starts_with("assets/") && Rel::parse(place).is_some();
    let Version {
        w,
        h,
        source: Source::Page(source) | Source::Picture(source),
        assets,
        fonts: styles,
        missing,
        waiting,
    } = &version;
    let good = WIDE.contains(w)
        && TALL.contains(h)
        && is_sha(source)
        && assets.iter().all(|(place, sha)| own(place) && is_sha(sha))
        && missing.iter().all(|place| own(place))
        // Nothing but what this worker itself would ask Google for.
        && styles.iter().all(|(address, place)| {
            fonts::style(address).as_ref() == Some(address)
                && fonts::style_place(address) == *place
                && assets.contains_key(place)
        })
        && waiting.iter().all(|address| {
            [fonts::style(address), fonts::file(address)].contains(&Some(address.clone()))
        });
    good.then_some(version)
}

/// What came, as this engine keeps it.
pub struct Reader<'a> {
    /// What the person here calls who sent it.
    pub sender: &'a str,
    /// Nothing happened after it.
    pub now: i64,
}

impl Reader<'_> {
    fn time(&self, at: i64) -> i64 {
        at.clamp(0, self.now.max(0))
    }

    /// The name is the one this engine has for the sender. What the package
    /// says of anybody else is not repeated.
    fn by(&self, writer: Writer) -> By {
        let (who, name) = match writer {
            Writer::Sender => (Who::Person, self.sender.to_string()),
            Writer::Agent => (Who::Agent, self.sender.to_string()),
            Writer::Other => (
                Who::Person,
                format!("Somebody else, through {}", self.sender),
            ),
        };
        By {
            who,
            name: Some(name),
        }
    }

    pub fn section(&self, section: &Section) -> Res<model::Section> {
        Ok(model::Section {
            id: section.id.clone(),
            title: line(&section.title, 80, "a section's title")?,
        })
    }

    pub fn scene(&self, sections: &[Section], screens: &[Screen]) -> Res<model::Scene> {
        scene(sections, screens)?;
        let shown = |screen: &Screen| -> Res<Shown> {
            Ok(Shown {
                id: screen.id.clone(),
                title: line(&screen.title, 120, "a screen's title")?,
                section: screen.section.clone(),
                x: screen.x,
                y: screen.y,
                w: screen.w,
                h: screen.h,
                picture: screen.picture,
                version: screen.version.clone(),
                ink: screen.ink.clone(),
            })
        };
        Ok(model::Scene {
            sections: sections
                .iter()
                .map(|section| self.section(section))
                .collect::<Res<_>>()?,
            boards: screens.iter().map(shown).collect::<Res<_>>()?,
        })
    }

    fn said(&self, said: Option<&Words>, what: &str) -> Res<Option<Said>> {
        let said = said.map(|said| {
            Ok(Said {
                text: words(&said.text, what)?,
                at: self.time(said.at),
            })
        });
        said.transpose()
    }

    fn note(&self, note: &Note) -> Res<model::Note> {
        id(&note.id, "a note")?;
        if let Some(screen) = &note.screen {
            id(screen, "a screen")?;
        }
        if let Some(to) = &note.reply_to {
            id(to, "a note")?;
        }
        let on_it = |at: Option<f64>| at.is_none_or(|at| (0.0..=1.0).contains(&at));
        let together = note.x.is_some() == note.y.is_some();
        if !on_it(note.x) || !on_it(note.y) || !together {
            return Err(wrong(format!("the note {:?} points nowhere", note.id)));
        }
        Ok(model::Note {
            id: note.id.clone(),
            board: note.screen.clone(),
            x: note.x,
            y: note.y,
            words: words(&note.words, "a note")?,
            by: self.by(note.by),
            at: self.time(note.at),
            reply_to: note.reply_to.clone(),
            answer: self.said(note.answer.as_ref(), "an answer")?,
            question: self.said(note.question.as_ref(), "a question")?,
        })
    }

    pub fn round(&self, n: u32, round: &Round) -> Res<model::Round> {
        self.whole_round(n, round).map_err(on(format!("round {n}")))
    }

    fn whole_round(&self, n: u32, round: &Round) -> Res<model::Round> {
        if !round.status.is_over() {
            return Err(wrong("it isn't over"));
        }
        if round.notes.len() > MOST_NOTES {
            return Err(wrong(format!("it has {} notes", round.notes.len())));
        }
        ids(&round.plan)?;
        ids(&round.drawn)?;
        let brought = round.brought.as_ref();
        if let Some((from, boards)) = brought {
            ids(boards.as_deref().unwrap_or_default())?;
            if *from >= n {
                return Err(wrong(format!("it brings back round {from}")));
            }
        }
        let change = |(board, what): &(String, model::ChangeKind)| {
            let (board, what) = (board.clone(), *what);
            id(&board, "a screen").map(|()| Change { board, what })
        };
        let scene = |scene: &Option<Scene>| {
            let scene = scene.as_ref();
            let scene = scene.map(|scene| self.scene(&scene.sections, &scene.screens));
            scene.transpose()
        };
        let one = |text: &Option<String>, most: usize, what: &str| {
            let text = text.as_ref().map(|text| line(text, most, what));
            text.transpose()
        };
        let about = round.about.as_deref();
        if about.is_some_and(|about| about.chars().count() > ABOUT) {
            return Err(wrong("what was asked is too long"));
        }
        Ok(model::Round {
            n,
            kind: round.kind,
            status: round.status,
            title: one(&round.title, 120, "the title")?,
            about: about
                .map(|about| words(about, "what was asked"))
                .transpose()?,
            notes: round
                .notes
                .iter()
                .map(|note| self.note(note))
                .collect::<Res<_>>()?,
            plan: round.plan.clone(),
            drawn: round.drawn.clone(),
            by: round.by.map(|by| self.by(by)),
            created_at: self.time(round.created_at),
            started_at: round.started_at.map(|at| self.time(at)),
            done_at: round.done_at.map(|at| self.time(at)),
            summary: one(&round.summary, SUMMARY, "the summary")?,
            brought: round
                .brought
                .clone()
                .map(|(round, boards)| Brought { round, boards }),
            changed: round.changed.iter().map(change).collect::<Res<_>>()?,
            before: scene(&round.before)?,
            after: scene(&round.after)?,
            ..model::Round::default()
        })
    }
}
