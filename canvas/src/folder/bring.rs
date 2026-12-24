//! An earlier round, brought back as a new one: nothing that came after it is
//! lost, and bringing back can itself be undone.

use std::collections::{BTreeMap, BTreeSet};

use super::boards::PHONE;
use super::dir::Half;
use super::model::{Board, Brought, By, Change, Kind, Round, Scene, Shown, Status, compare};
use super::names::{Rel, is_device};
use super::sync::board_place;
use super::{Canvas, MAX_FILE, What, objects};
use crate::error::{Res, codes, not_found, refuse};
use crate::page::css::{self, Place};
use crate::page::version::{Source, Version};
use crate::page::walk::{Turn, walk};
use crate::page::whole::dropped;
use crate::page::{asset, kind};

/// Files that have only to take their places, each with its sha256.
type Halves = BTreeMap<Rel, (Half, String)>;

impl Canvas<'_> {
    /// The screens as they were after round `n`; before the first one for 0.
    pub fn scene_after(&mut self, n: u32) -> Res<Scene> {
        let (n, before) = match n {
            0 => (self.round_numbers()?.first().copied().unwrap_or(1), true),
            n => (n, false),
        };
        let round = self.round(n)?;
        match if before { &round.before } else { &round.after } {
            Some(scene) => Ok(scene.clone()),
            None => Err(refuse(
                codes::ROUND_OPEN,
                format!(
                    "round {n} isn't over yet: it is what the canvas shows now. canvas::rounds::finish ends it"
                ),
            )),
        }
    }

    /// The screens of round `n`, and what is different in them: so far, while
    /// it isn't over.
    pub fn shown_in(&mut self, n: u32) -> Res<(Scene, Vec<Change>)> {
        if n == 0 {
            return Ok((self.scene_after(0)?, Vec::new()));
        }
        let round = self.round(n)?.clone();
        Ok(match (round.after, &round.before) {
            (Some(after), _) => (after, round.changed),
            (None, before) => {
                let now = self.scene();
                let changed = before.as_ref().map(|before| compare(before, &now));
                (now, changed.unwrap_or_default())
            }
        })
    }

    /// The version a short name means.
    pub fn full_version(&self, id: &str) -> Res<String> {
        match objects::find(&self.dir, id)? {
            Some(id) => Ok(id),
            None => Err(dropped()),
        }
    }

    pub fn bytes(&self, sha: &str) -> Res<Vec<u8>> {
        objects::get(&self.dir, sha)?.ok_or_else(dropped)
    }

    pub fn version(&self, id: &str) -> Res<Version> {
        let bytes = objects::get(&self.dir, id)?.ok_or_else(dropped)?;
        Version::read(&bytes).ok_or_else(dropped)
    }

    /// Makes a round equal to an old one, or takes only some screens from it.
    pub fn bring_back(&mut self, n: u32, only: Option<Vec<String>>, by: Option<By>) -> Res<Round> {
        let scene = self.scene_after(n)?;
        self.end_quiet_round()?;
        let mut chosen: Vec<&Shown> = scene
            .boards
            .iter()
            .filter(|b| b.version.is_some())
            .collect();
        if let Some(only) = &only {
            for id in only {
                if !chosen.iter().any(|shown| shown.id == *id) {
                    let there: Vec<_> = chosen.iter().map(|shown| shown.id.as_str()).collect();
                    let there = match there.is_empty() {
                        true => "It had none yet".to_string(),
                        false => format!("It has {}", there.join(", ")),
                    };
                    return Err(not_found(format!(
                        "round {n} has no screen {id:?}. {there}"
                    )));
                }
            }
            chosen.retain(|shown| only.contains(&shown.id));
        }
        let versions = self.versions_of(chosen)?;
        let was = self.show(&scene, &versions, only.is_none())?;
        let (now, after) = (self.now, self.scene());
        let n = self.add_round(Round {
            kind: Kind::Brought,
            status: Status::Done,
            created_at: now,
            started_at: Some(now),
            done_at: Some(now),
            brought: Some(Brought {
                round: n,
                boards: only,
            }),
            by,
            changed: compare(&was, &after),
            before: Some(was),
            after: Some(after),
            ..Round::default()
        });
        self.save_rest()?;
        self.round(n).cloned()
    }

    /// Everything these screens need, before anything changes.
    pub(super) fn versions_of<'s>(
        &self,
        chosen: impl IntoIterator<Item = &'s Shown>,
    ) -> Res<Vec<(Shown, Version)>> {
        let mut versions = Vec::new();
        for shown in chosen {
            let version = self.version(shown.version.as_deref().unwrap_or_default())?;
            for sha in version.shas() {
                if !objects::has(&self.dir, sha)? {
                    return Err(dropped());
                }
            }
            versions.push((shown.clone(), version));
        }
        Ok(versions)
    }

    /// Draws screens of `scene` as they were. With `whole` they are all there
    /// is after it, where they stood then. How the screens were before, with
    /// what somebody saved meanwhile.
    pub(super) fn show(
        &mut self,
        scene: &Scene,
        versions: &[(Shown, Version)],
        whole: bool,
    ) -> Res<Scene> {
        let (mut was, before) = (self.scene(), self.before());
        let ids: BTreeSet<&str> = versions
            .iter()
            .map(|(shown, _)| shown.id.as_str())
            .collect();

        let mut leaving: Vec<Rel> = Vec::new();
        if whole {
            let boards = std::mem::take(&mut self.file.boards);
            let stays = |b: &Board| b.version.is_none() || ids.contains(b.id.as_str());
            let (here, gone): (Vec<_>, Vec<_>) = boards.into_iter().partition(stays);
            self.file.boards = here;
            let gone = gone.iter().filter_map(|board| board.file.as_deref());
            leaving.extend(gone.filter_map(board_place));
            self.file.sections = scene.sections.clone();
        }
        // Files the screens that stay as they are use: they aren't touched.
        let kept: BTreeSet<String> = self
            .file
            .boards
            .iter()
            .filter(|board| !ids.contains(board.id.as_str()))
            .flat_map(|board| board.uses.iter().cloned())
            .collect();
        // All of them are on the disk before any takes its place.
        let mut halves = Halves::new();
        for (shown, version) in versions {
            leaving.extend(self.restore(shown, version, &kept, whole, scene, &mut halves)?);
        }
        self.room()?;
        leaving.retain(|place| !halves.contains_key(place));
        for (place, (half, ours)) in halves {
            if let Some(theirs) = half.over(before.sha(&place))? {
                let theirs = self.keep(theirs, &ours)?;
                self.was_saved(&mut was, &before, &place, &theirs)?;
            }
        }
        self.files_are_in();
        for place in leaving {
            let gone = match self.clear(&place, before.sha(&place)) {
                Ok(Some(theirs)) => self.was_saved(&mut was, &before, &place, &theirs),
                gone => gone.map(drop),
            };
            self.go_on(gone)?;
        }
        if whole {
            let order: BTreeMap<&str, usize> = scene
                .boards
                .iter()
                .enumerate()
                .map(|(at, shown)| (shown.id.as_str(), at))
                .collect();
            let last = order.len();
            self.file
                .boards
                .sort_by_key(|board| order.get(board.id.as_str()).copied().unwrap_or(last));
            // Places somebody chose then are theirs now too.
            let places = |canvas: &Self| -> Vec<(i32, i32)> {
                canvas.file.boards.iter().map(|b| (b.x, b.y)).collect()
            };
            let then = self.file.boards.clone();
            let chosen = places(self);
            self.tidy();
            if places(self) != chosen {
                self.file.placed = true;
                self.file.boards = then;
            }
        }
        for index in 0..self.file.boards.len() {
            let seen = self.look_again(index);
            self.go_on(seen)?;
        }
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        Ok(was)
    }

    /// Puts a screen back as it was. Its files wait in `halves`; the one it
    /// has now, if it is another, is to go.
    fn restore(
        &mut self,
        shown: &Shown,
        version: &Version,
        kept: &BTreeSet<String>,
        whole: bool,
        scene: &Scene,
        halves: &mut Halves,
    ) -> Res<Option<Rel>> {
        let bytes = |sha: &str| objects::get(&self.dir, sha)?.ok_or_else(dropped);
        let mut source = bytes(version.source.sha())?;
        let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut moved: BTreeMap<String, String> = BTreeMap::new();
        for (place, sha) in &version.assets {
            let Some(at) = Rel::parse(place) else {
                continue;
            };
            let there = self.dir.read(&at, MAX_FILE).ok().flatten();
            let there = there.map(|(bytes, _)| objects::sha256(&bytes));
            if there.as_ref() == Some(sha) {
                continue;
            }
            assets.insert(place.clone(), bytes(sha)?);
            if there.is_some() && kept.contains(place) {
                moved.insert(place.clone(), beside(&at, sha));
            }
        }
        // A style that names a file with another name now is another file too.
        loop {
            let mut more = Vec::new();
            for (place, sha) in &version.assets {
                let Some(at) = Rel::parse(place) else {
                    continue;
                };
                if at.stem_and_ext().1 != "css" || moved.contains_key(place) {
                    continue;
                }
                let style = String::from_utf8_lossy(&bytes(sha)?).into_owned();
                if point_at(&style, at.folder(), &moved).1 {
                    more.push((place.clone(), beside(&at, sha), style.into_bytes()));
                }
            }
            if more.is_empty() {
                break;
            }
            for (place, beside, style) in more {
                assets.insert(place.clone(), style);
                moved.insert(place, beside);
            }
        }
        for (place, mut bytes) in assets {
            let Some(at) = Rel::parse(moved.get(&place).unwrap_or(&place)) else {
                continue;
            };
            if at.stem_and_ext().1 == "css" && !moved.is_empty() {
                let style = String::from_utf8_lossy(&bytes);
                bytes = point_at(&style, at.folder(), &moved).0.into_bytes();
            }
            if !halves.contains_key(&at) {
                let half = self.dir.half(&at, &bytes)?;
                halves.insert(at.clone(), (half, objects::sha256(&bytes)));
            }
        }
        if !moved.is_empty() && matches!(version.source, Source::Page(_)) {
            let page = String::from_utf8_lossy(&source).into_owned();
            let (page, _) = walk(&page, &mut |_, address| {
                renamed("", address, &moved).map_or(Turn::Keep, Turn::Address)
            })?;
            source = page.into_bytes();
        }

        let known = self
            .file
            .boards
            .iter()
            .position(|board| board.id == shown.id);
        let mut board = match known {
            Some(index) => self.file.boards[index].clone(),
            None => Board::from(shown),
        };
        if whole || known.is_none() {
            board.title = shown.title.clone();
            board.section = shown.section.clone();
            (board.x, board.y) = (shown.x, shown.y);
        }
        (board.w, board.h) = if shown.w > 0 {
            (shown.w, shown.h)
        } else {
            PHONE
        };
        // A page that says another size by now would take it.
        board.sized = true;
        if let Some(id) = &board.section
            && !self.file.sections.iter().any(|section| section.id == *id)
        {
            match scene.sections.iter().find(|section| section.id == *id) {
                Some(section) => self.file.sections.push(section.clone()),
                None => board.section = None,
            }
        }
        let ext = kind::picture(&source).map_or("html", |picture| picture.ext);
        let old = board.file.take();
        let keeps = old.as_ref().filter(|old| old.ends_with(&format!(".{ext}")));
        let file = keeps.cloned().unwrap_or_else(|| {
            let screen = if is_device(&shown.id) { "-screen" } else { "" };
            format!("{}{screen}.{ext}", shown.id)
        });
        if let Some(place) = board_place(&file) {
            let half = self.dir.half(&place, &source)?;
            halves.insert(place, (half, objects::sha256(&source)));
        }
        let old = old.filter(|old| *old != file);
        let old = old.as_deref().and_then(board_place);
        board.file = Some(file);
        self.file.away.retain(|away| away.id != shown.id);
        match known {
            Some(index) => self.file.boards[index] = board,
            None => self.file.boards.push(board),
        }
        Ok(old)
    }
}

/// Another name for a file, in the same folder: the one it had is taken.
fn beside(at: &Rel, sha: &str) -> String {
    let (stem, ext) = at.stem_and_ext();
    let stem: String = stem.chars().take(80).collect();
    let folder = at.folder();
    format!("{folder}/{stem}-{}.{ext}", &sha[..8])
        .trim_end_matches('.')
        .to_string()
}

/// `address` with the file's new name. The folder is the same, so only the
/// last part of it changes.
fn renamed(base: &str, address: &str, moved: &BTreeMap<String, String>) -> Option<String> {
    let place = asset(base, address)?;
    let name = moved.get(place.as_str())?.rsplit('/').next()?;
    let end = address.find(['?', '#']).unwrap_or(address.len());
    let folder = address[..end].rfind('/').map_or(0, |at| at + 1);
    let name = name
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    Some(format!("{}{name}{}", &address[..folder], &address[end..]))
}

fn point_at(style: &str, folder: &str, moved: &BTreeMap<String, String>) -> (String, bool) {
    let mut changed = false;
    let style = css::rewrite(
        style,
        &mut |_: Place, address| match renamed(folder, address, moved) {
            Some(address) => {
                changed = true;
                css::Turn::Address(address)
            }
            None => css::Turn::Keep,
        },
    );
    (style, changed)
}

impl From<&Shown> for Board {
    fn from(shown: &Shown) -> Self {
        Self {
            id: shown.id.clone(),
            title: shown.title.clone(),
            section: shown.section.clone(),
            x: shown.x,
            y: shown.y,
            w: shown.w,
            h: shown.h,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::boards::Draw;
    use super::super::model::ChangeKind;
    use super::super::testing::*;
    use super::*;
    use crate::page::kind::tests::png;

    fn back(box_: &Box_, n: u32, only: Option<&[&str]>) -> Res<Round> {
        let only = only.map(|ids| ids.iter().map(|id| id.to_string()).collect());
        box_.with(|canvas| canvas.bring_back(n, only, None))
    }

    fn page(box_: &Box_, id: &str) -> String {
        box_.with(|canvas| canvas.page(id)).unwrap()
    }

    #[test]
    fn a_round_comes_back_whole_as_a_new_one() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.draw("old", "<p>old");
        box_.with(|canvas| canvas.place_at("old", 3_000, 9))
            .unwrap();
        box_.finish();
        let first = box_.boards();
        box_.draw("cart", "<p>2");
        box_.draw("new", "<p>new");
        box_.with(|canvas| canvas.remove_boards(&["old".into()]))
            .unwrap();
        box_.finish();

        let round = back(&box_, 1, None).unwrap();
        assert_eq!((round.n, round.title().as_str()), (3, "Back to round 1"));
        let told: Vec<_> = round
            .changed
            .iter()
            .map(|c| (c.board.as_str(), c.what))
            .collect();
        use ChangeKind::*;
        assert_eq!(told, [("cart", Changed), ("old", New), ("new", Gone)]);
        for was in &first {
            let is = box_.board(&was.id);
            assert_eq!((is.x, is.y, &is.version), (was.x, was.y, &was.version));
        }
        assert_eq!(box_.boards().len(), 2);

        // Undone: the one before it comes back.
        back(&box_, 2, None).unwrap();
        assert_eq!(page(&box_, "cart"), "<p>2");
        assert_eq!(box_.boards().len(), 2);
        // Before anything was drawn.
        back(&box_, 0, None).unwrap();
        assert!(box_.boards().is_empty());
        assert_eq!(box_.round(5).title(), "Back to the start");
        assert_eq!(back(&box_, 9, None).unwrap_err().code, codes::NOT_FOUND);
    }

    #[test]
    fn one_screen_comes_back_and_the_others_stay_as_they_are() {
        let box_ = canvas();
        let draw = |id: &str, html: &str, mug: u32| {
            let draw = Draw {
                id: id.into(),
                bytes: html.into(),
                assets: vec![
                    ("mug one.png".into(), png(mug, 4)),
                    (
                        "site.css".into(),
                        b"b{background:url('mug%20one.png?v=1')}".into(),
                    ),
                ],
                ..Draw::default()
            };
            box_.with(|canvas| canvas.draw(draw)).unwrap()
        };
        let html = "<link rel=stylesheet href='../assets/site.css'><img src='assets/mug one.png'>";
        draw("cart", html, 4);
        draw("pay", html, 4);
        box_.finish();
        let pay = draw("pay", &format!("{html}<p>2"), 8);
        let cart = box_.board("cart");
        box_.with(|canvas| canvas.place_at("cart", 7_000, 0))
            .unwrap();
        box_.finish();

        back(&box_, 1, Some(&["cart"])).unwrap();
        assert_eq!(
            box_.board("pay").version,
            pay.version,
            "its mug is still the new one"
        );
        let is = box_.board("cart");
        assert_ne!(is.version, cart.version);
        assert_eq!(is.x, 7_000, "it stays where somebody put it");
        let html = page(&box_, "cart");
        assert!(
            html.contains("../assets/site-") && html.contains("assets/mug%20one-"),
            "{html}"
        );
        // And the old picture is what it draws, also through the style.
        let whole = box_
            .with(|canvas| {
                let version = canvas.version(is.version.as_deref().unwrap())?;
                canvas.whole(&version)
            })
            .unwrap();
        let data = |w| {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(png(w, 4))
        };
        assert_eq!(whole.html.matches(&data(4)).count(), 2, "{}", whole.html);
        assert_eq!(whole.html.matches(&data(8)).count(), 0);
        assert_eq!(whole.wont_load, []);

        let nobody = back(&box_, 1, Some(&["nobody"])).unwrap_err();
        assert_eq!(nobody.code, codes::NOT_FOUND);
    }

    #[test]
    fn nothing_comes_back_in_the_middle_of_a_round_nor_without_its_bytes() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        box_.with(|canvas| canvas.start_round("More", None, None))
            .unwrap();
        assert_eq!(back(&box_, 1, None).unwrap_err().code, codes::ROUND_OPEN);
        assert_eq!(back(&box_, 2, None).unwrap_err().code, codes::ROUND_OPEN);
        box_.draw("cart", "<p>2");
        box_.finish();
        std::fs::remove_dir_all(box_.path("objects")).unwrap();
        assert_eq!(back(&box_, 1, None).unwrap_err().code, codes::DROPPED);
        assert_eq!(
            std::fs::read(box_.path("boards/cart.html")).unwrap(),
            b"<p>2"
        );
    }
}
