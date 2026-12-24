//! Drawing, moving and taking off screens.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use super::layout::{FAR, NOWHERE};
use super::model::{Board, Section, is_page_name};
use super::names::{Rel, fold, is_device, is_slug, slug, title_of};
use super::sync::{MOST_BOARDS, board_place};
use super::{Canvas, MAX_FILE, What, line, objects};
use crate::error::{Res, bad, codes, not_found, refuse};
use crate::page::edit::{Edit, apply};
use crate::page::kind;

/// A screen nobody gave a size.
pub const PHONE: (i32, i32) = (390, 844);
/// What a screen may be: as wide as the browser opens a window, and as tall as
/// a page somebody scrolls.
pub const WIDE: RangeInclusive<i32> = 40..=3_840;
pub const TALL: RangeInclusive<i32> = 40..=20_000;

/// The size a picture of a screen had on the device it was taken on: phones
/// take three or two points for each of theirs, and computers two.
pub fn natural(width: u32, height: u32) -> (i32, i32) {
    let tall = height > width;
    let points = match width {
        1_080..=1_320 if tall => 3.0,
        640.. if tall => 2.0,
        2_048.. => 2.0,
        _ => 1.0,
    };
    let (w, h) = (f64::from(width) / points, f64::from(height) / points);
    // As it is, unless no screen can be that large, or that small.
    let most = |side: f64, most: &RangeInclusive<i32>| f64::from(*most.end()) / side;
    let least = |side: f64, least: &RangeInclusive<i32>| f64::from(*least.start()) / side;
    let fits = 1.0_f64
        .max(least(w, &WIDE).max(least(h, &TALL)))
        .min(most(w, &WIDE).min(most(h, &TALL)));
    let side = |side: f64, may: &RangeInclusive<i32>| {
        ((side * fits - 0.001).ceil() as i32).clamp(*may.start(), *may.end())
    };
    (side(w, &WIDE), side(h, &TALL))
}

/// A whole screen to draw.
#[derive(Debug, Clone, Default)]
pub struct Draw {
    pub id: String,
    pub bytes: Vec<u8>,
    pub title: Option<String>,
    pub section: Option<String>,
    pub size: (Option<i32>, Option<i32>),
    /// Files its page uses: names under `assets/`, and their bytes.
    pub assets: Vec<(String, Vec<u8>)>,
    /// The version it is drawn over. Refused if it is another one by now.
    pub over: Option<String>,
}

/// A screen to come, or what to change of where one stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    pub id: String,
    pub title: Option<String>,
    /// By its title or its id. An empty one takes the screen out of its own.
    pub section: Option<String>,
    pub at: (Option<i32>, Option<i32>),
    pub size: (Option<i32>, Option<i32>),
}

pub fn board_id(id: &str) -> Res<&str> {
    if is_slug(id) {
        return Ok(id);
    }
    let better = slug(id, "cart", super::names::MAX_SLUG);
    Err(bad(format!(
        "a screen's id is small letters, digits and hyphens, such as {better:?}"
    )))
}

/// Whether a file of this name can be made: one that is there stays, and the
/// canvas may go to another machine.
fn free(name: &str, what: &str) -> Res<()> {
    match name.split('/').find(|part| is_device(part)) {
        Some(device) => Err(bad(format!(
            "Windows keeps the name {device:?} for a device, and a canvas may be copied there: give {what} another name"
        ))),
        None => Ok(()),
    }
}

type Size = (Option<i32>, Option<i32>);

fn checked(size: Size) -> Res<Size> {
    for (side, may, what) in [(size.0, WIDE, "width"), (size.1, TALL, "height")] {
        if side.is_some_and(|side| !may.contains(&side)) {
            let (least, most) = may.into_inner();
            return Err(bad(format!(
                "the {what} of a screen goes from {least} to {most}"
            )));
        }
    }
    Ok(size)
}

/// How often a change is made again on a page that others keep saving.
const TRIES: usize = 5;

impl Canvas<'_> {
    pub fn board(&self, id: &str) -> Res<&Board> {
        self.index(id).map(|index| &self.file.boards[index])
    }

    fn index(&self, id: &str) -> Res<usize> {
        let found = self.file.boards.iter().position(|board| board.id == id);
        found.ok_or_else(|| {
            let mut ids: Vec<&str> = self.file.boards.iter().map(|b| b.id.as_str()).collect();
            let more = if ids.len() > 30 { ", …" } else { "" };
            ids.truncate(30);
            let id: String = id.chars().take(80).collect();
            not_found(match ids.is_empty() {
                true => format!("there is no screen {id:?}, nor any other yet"),
                false => format!(
                    "there is no screen {id:?}. There are {}{more}",
                    ids.join(", ")
                ),
            })
        })
    }

    /// Somebody looked at the pictures of these screens, each as it was then.
    pub fn looked_at(&mut self, seen: &[(String, String)]) {
        for (id, ink) in seen {
            let board = self.file.boards.iter_mut().find(|board| board.id == *id);
            if let Some(board) = board {
                board.looked = Some(ink.clone());
                self.touched();
            }
        }
    }

    /// The section somebody named, made if there is none like it.
    fn section(&mut self, named: &str) -> Res<Option<String>> {
        let title = line(named, 80, "a section's title")?;
        if title.is_empty() {
            return Ok(None);
        }
        let known = self
            .file
            .sections
            .iter()
            .find(|section| section.id == title || fold(&section.title) == fold(&title));
        if let Some(section) = known {
            return Ok(Some(section.id.clone()));
        }
        let base = slug(&title, "section", 48);
        let taken = |id: &str| self.file.sections.iter().any(|section| section.id == id);
        let id = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|id| !taken(id))
            .expect("numbers don't end");
        self.file.sections.push(Section {
            id: id.clone(),
            title,
        });
        Ok(Some(id))
    }

    fn drop_empty_sections(&mut self) {
        let boards = &self.file.boards;
        self.file.sections.retain(|section| {
            boards
                .iter()
                .any(|board| board.section.as_ref() == Some(&section.id))
        });
    }

    pub fn rename_section(&mut self, id: &str, title: &str) -> Res<()> {
        let title = line(title, 80, "a section's title")?;
        let section = self
            .file
            .sections
            .iter_mut()
            .find(|section| section.id == id);
        let section = section.ok_or_else(|| {
            not_found(format!(
                "there is no section {id:?}. canvas::get has them all"
            ))
        })?;
        if title.is_empty() {
            return Err(bad("a section needs a title"));
        }
        section.title = title;
        self.changed(What::Places);
        Ok(())
    }

    /// Draws a whole screen, new or in place of what it was.
    pub fn draw(&mut self, draw: Draw) -> Res<Board> {
        let id = board_id(&draw.id)?.to_string();
        let known = self.index(&id).ok();
        if let Some(over) = &draw.over {
            let now = known.and_then(|index| self.file.boards[index].version.as_ref());
            if !now.is_some_and(|now| over.len() >= 8 && now.starts_with(over.as_str())) {
                return Err(self.changed_meanwhile(&id));
            }
        }
        if known.is_none() && self.file.boards.len() >= MOST_BOARDS {
            return Err(refuse(
                codes::TOO_BIG,
                format!("a canvas has at most {MOST_BOARDS} screens"),
            ));
        }
        if draw.bytes.len() as u64 > MAX_FILE {
            return Err(refuse(codes::TOO_BIG, "a screen has at most 8 MB"));
        }
        let ext = match kind::picture(&draw.bytes) {
            Some(picture) => picture.ext,
            None if std::str::from_utf8(&draw.bytes).is_ok_and(kind::is_page) => "html",
            None => {
                return Err(refuse(
                    codes::UNSUPPORTED,
                    "a screen is an HTML page, or a PNG, JPEG, WebP or GIF",
                ));
            }
        };
        let assets: Vec<(Rel, &Vec<u8>)> = draw
            .assets
            .iter()
            .map(|(name, bytes)| {
                let place = asset_place(name)?;
                if self.dir.stat(&place)?.is_none() {
                    free(place.as_str(), "the file")?;
                }
                Ok((place, bytes))
            })
            .collect::<Res<_>>()?;
        if assets
            .iter()
            .any(|(_, bytes)| bytes.len() as u64 > MAX_FILE)
        {
            return Err(refuse(
                codes::TOO_BIG,
                "a file under assets/ has at most 8 MB",
            ));
        }
        let size = checked(draw.size)?;
        let title = draw
            .title
            .map(|title| line(&title, 120, "the title"))
            .transpose()?;
        let section = draw.section.map(|named| self.section(&named)).transpose()?;

        // From here on nothing is refused, unless somebody saves the screen in
        // this very moment.
        let (was, before) = (self.scene(), self.before());
        let index = known.unwrap_or_else(|| {
            let away = self.file.away.iter().position(|board| board.id == id);
            let board = match away {
                Some(at) => self.file.away.remove(at),
                None => Board {
                    title: title_of(&id),
                    id: id.clone(),
                    x: NOWHERE,
                    ..Board::default()
                },
            };
            self.file.boards.push(board);
            self.file.boards.len() - 1
        });
        let mut board = self.file.boards[index].clone();
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            board.title = title;
        }
        if let Some(section) = section {
            board.section = section;
        }
        if size.0.is_some() || size.1.is_some() {
            board.w = size
                .0
                .unwrap_or(if board.w > 0 { board.w } else { PHONE.0 });
            board.h = size
                .1
                .unwrap_or(if board.h > 0 { board.h } else { PHONE.1 });
            board.sized = true;
        }
        let old = board.file.clone();
        let same_kind = old.as_deref().filter(|old| match ext {
            "html" => is_page_name(old),
            ext => old.rsplit_once('.').is_some_and(|(_, old)| {
                let old = old.to_ascii_lowercase();
                old == ext || (old == "jpeg" && ext == "jpg")
            }),
        });
        let file = match same_kind {
            Some(old) => old.to_string(),
            None => {
                free(&id, "the screen")?;
                format!("{id}.{ext}")
            }
        };
        let place =
            board_place(&file).ok_or_else(|| bad("this screen's name can't be a file's"))?;
        board.file = Some(file.clone());
        self.file.boards[index] = board;

        // The bytes first, then the round with what was there, then the files:
        // a crash at any point leaves either screen whole, and a disk with no
        // room says so before anything changed.
        let ours = objects::put(&self.dir, &draw.bytes)?;
        let mut halves = Vec::new();
        for (place, bytes) in assets {
            let sha = objects::put(&self.dir, bytes)?;
            halves.push((self.dir.half(&place, bytes)?, sha, before.sha(&place)));
        }
        let page = self.dir.half(&place, &draw.bytes)?;
        self.room()?;
        if draw.over.is_some() && self.is_saved(&place, &before)? {
            return Err(self.changed_meanwhile(&id));
        }
        self.drew(was, std::slice::from_ref(&id));
        self.save_rounds()?;
        for (half, sha, seen) in halves {
            if let Some(theirs) = half.over(seen)? {
                self.keep(theirs, &sha)?;
            }
        }
        if let Some(theirs) = page.over(before.sha(&place))? {
            if draw.over.is_some() {
                // This one was made for what was there before.
                self.give_back(theirs, &ours)?;
                return Err(self.changed_meanwhile(&id));
            }
            self.keep(theirs, &ours)?;
        }
        self.files_are_in();
        let old = old.filter(|old| *old != file);
        let seen = self.after_drawing(index, old.as_deref(), &draw.assets);
        self.go_on(seen)?;
        self.drop_empty_sections();
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        self.save_rest()?;
        Ok(self.file.boards[index].clone())
    }

    /// Reads the screen that was just written, and goes over what it was.
    fn after_drawing(
        &mut self,
        index: usize,
        old: Option<&str>,
        assets: &[(String, Vec<u8>)],
    ) -> Res<()> {
        if let Some(old) = old.and_then(board_place) {
            let seen = self.file.boards[index].seen.as_ref();
            self.clear(&old, seen.map(|seen| seen.sha.as_str()))?;
        }
        self.look_again(index)?;
        self.read_who_uses(assets, index)
    }

    /// Other screens may use the files that came with one.
    fn read_who_uses(&mut self, assets: &[(String, Vec<u8>)], but: usize) -> Res<()> {
        let places: BTreeSet<String> = assets
            .iter()
            .filter_map(|(name, _)| asset_place(name).ok())
            .map(|place| place.to_string())
            .collect();
        let using = |board: &Board| board.uses.iter().any(|place| places.contains(place));
        let users: Vec<usize> = (0..self.file.boards.len())
            .filter(|index| *index != but && using(&self.file.boards[*index]))
            .collect();
        users
            .into_iter()
            .try_for_each(|index| self.look_again(index))
    }

    fn changed_meanwhile(&self, id: &str) -> crate::error::Refusal {
        refuse(
            codes::CHANGED,
            format!("{id} was changed since you read it: read it again, then change it"),
        )
    }

    /// A page's text.
    pub fn page(&self, id: &str) -> Res<String> {
        let board = self.board(id)?;
        if board.is_picture() {
            return Err(refuse(
                codes::UNSUPPORTED,
                format!("{id} is a picture: canvas::look shows it, and it has no text"),
            ));
        }
        let bytes = match &board.seen {
            Some(seen) => objects::get(&self.dir, &seen.sha)?,
            None => {
                return Err(not_found(format!(
                    "{id} isn't drawn yet: canvas::board::write draws it"
                )));
            }
        };
        Ok(String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned())
    }

    /// Changes pieces of a page, all of them or none.
    pub fn edit(&mut self, id: &str, edits: &[Edit], over: Option<String>) -> Res<(Board, usize)> {
        for _ in 0..TRIES {
            let now = self.board(id)?.version.clone();
            let (page, changed) = apply(&self.page(id)?, edits)?;
            let draw = Draw {
                id: id.to_string(),
                bytes: page.into_bytes(),
                over: over.clone().or(now),
                ..Draw::default()
            };
            match self.draw(draw) {
                // Somebody saved the page in this very moment: the same is
                // changed in what they saved.
                Err(refusal) if refusal.code == codes::CHANGED && over.is_none() => self.sync()?,
                done => return Ok((done?, changed)),
            }
        }
        Err(refuse(
            codes::CHANGED,
            format!(
                "somebody saves {id} again and again, and nothing of this edit was written: try it again when they stop"
            ),
        ))
    }

    /// Takes screens off. Earlier rounds still have them.
    pub fn remove_boards(&mut self, ids: &[String]) -> Res<()> {
        for id in ids {
            self.index(id)?;
        }
        let was = self.scene();
        let leaves = |board: &Board| ids.contains(&board.id);
        let drawn: Vec<String> = self
            .file
            .boards
            .iter()
            .filter(|board| leaves(board) && board.version.is_some())
            .map(|board| board.id.clone())
            .collect();
        self.room()?;
        if !drawn.is_empty() {
            self.drew(was, &drawn);
            self.save_rounds()?;
        }
        self.files_are_in();
        for board in self.file.boards.iter().filter(|board| leaves(board)) {
            if let Some(place) = board.file.as_deref().and_then(board_place) {
                let seen = board.seen.as_ref().map(|seen| seen.sha.as_str());
                self.clear(&place, seen)?;
            }
        }
        self.file.boards.retain(|board| !leaves(board));
        // An outline that goes is no step any more; a screen that goes is one.
        if let Some(n) = self.drawing().map(|round| round.n) {
            let gone = |id: &String| ids.contains(id) && !drawn.contains(id);
            self.round_mut(n)?.plan.retain(|id| !gone(id));
        }
        self.drop_empty_sections();
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        Ok(())
    }

    /// Shows which screens are coming or are to change, in the order they will
    /// be drawn. What was planned in this round before and isn't named comes
    /// after them.
    pub fn plan(&mut self, outlines: Vec<Outline>) -> Res<u32> {
        if outlines.is_empty() {
            return Err(bad("name at least one screen"));
        }
        let new = outlines
            .iter()
            .filter(|outline| self.index(&outline.id).is_err());
        if new.count() + self.file.boards.len() > MOST_BOARDS {
            return Err(refuse(
                codes::TOO_BIG,
                format!("a canvas has at most {MOST_BOARDS} screens"),
            ));
        }
        let mut ids: Vec<String> = Vec::new();
        for outline in &outlines {
            let id = board_id(&outline.id)?.to_string();
            if ids.contains(&id) {
                return Err(bad(format!("{id} is there twice")));
            }
            if self.index(&id).is_err() {
                free(&id, "the screen")?;
            }
            ids.push(id);
        }
        let was = self.scene();
        for mut outline in outlines {
            if self.index(&outline.id).is_err() {
                self.file.boards.push(Board {
                    id: outline.id.clone(),
                    title: title_of(&outline.id),
                    x: NOWHERE,
                    w: checked(outline.size)?.0.unwrap_or(PHONE.0),
                    h: outline.size.1.unwrap_or(PHONE.1),
                    ..Board::default()
                });
            } else if self.board(&outline.id)?.version.is_some() {
                // It is only going to change: it stays as it is until then.
                outline.size = (None, None);
            }
            outline.at = (None, None);
            self.shape(outline)?;
        }
        let n = match self.drawing().map(|round| round.n) {
            Some(n) => n,
            None => self.begin(was, None),
        };
        let now = self.now;
        let here: Vec<String> = self.file.boards.iter().map(|b| b.id.clone()).collect();
        let round = self.round_mut(n)?;
        let mut rest = std::mem::take(&mut round.plan);
        rest.retain(|id| !ids.contains(id) && here.contains(id));
        let (done, ahead): (Vec<_>, Vec<_>) =
            rest.into_iter().partition(|id| round.drawn.contains(id));
        round.plan = [done, ids, ahead].concat();
        round.wrote_at = Some(now);
        self.drop_empty_sections();
        self.arrange();
        self.changed(What::Places);
        Ok(n)
    }

    /// Moves, sizes, names and groups screens.
    pub fn place(&mut self, outlines: Vec<Outline>, tidy: bool) -> Res<()> {
        for outline in &outlines {
            self.index(&outline.id)?;
        }
        for outline in outlines {
            self.shape(outline)?;
        }
        self.drop_empty_sections();
        if tidy {
            self.file.placed = false;
        }
        self.arrange();
        self.changed(What::Places);
        Ok(())
    }

    fn shape(&mut self, outline: Outline) -> Res<()> {
        let index = self.index(&outline.id)?;
        let size = checked(outline.size)?;
        let title = outline
            .title
            .map(|title| line(&title, 120, "the title"))
            .transpose()?;
        let far = |at: Option<i32>| at.is_some_and(|at| !(-FAR..=FAR).contains(&at));
        if far(outline.at.0) || far(outline.at.1) {
            return Err(bad(format!("a place is at most {FAR} from the middle")));
        }
        let section = outline
            .section
            .map(|named| self.section(&named))
            .transpose()?;
        let board = &mut self.file.boards[index];
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            board.title = title;
        }
        let regrouped = section.is_some_and(|section| {
            std::mem::replace(&mut board.section, section.clone()) != section
        });
        let sized = size.0.is_some() || size.1.is_some();
        if sized {
            (board.w, board.h) = (size.0.unwrap_or(board.w), size.1.unwrap_or(board.h));
            board.sized = true;
        }
        if outline.at.0.is_some() || outline.at.1.is_some() {
            board.x = outline.at.0.unwrap_or(board.x);
            board.y = outline.at.1.unwrap_or(board.y);
            self.file.placed = true;
        } else if regrouped && self.file.placed {
            board.x = NOWHERE;
        }
        if sized && self.file.boards[index].version.is_some() {
            self.look_again(index)?;
        }
        Ok(())
    }
}

/// Where a file that came with a screen goes: `mug.png`, `img/mug.png` or
/// `assets/mug.png`.
fn asset_place(name: &str) -> Res<Rel> {
    let inside = name.trim_start_matches("./");
    let inside = inside.strip_prefix("assets/").unwrap_or(inside);
    let place = Rel::parse(&format!("assets/{inside}"));
    place.ok_or_else(|| {
        let device = free(inside, "the file").err();
        device.unwrap_or_else(|| {
            bad(format!(
                "{name:?} can't be the name of a file under assets/"
            ))
        })
    })
}

#[cfg(test)]
#[path = "boards_tests.rs"]
mod tests;
