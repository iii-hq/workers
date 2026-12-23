//! Drawing, moving and taking off screens.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use super::layout::{FAR, NOWHERE};
use super::model::{Board, Section, is_page_name};
use super::names::{Rel, fold, is_slug, slug, title_of};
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
        let section = section.ok_or_else(|| not_found(format!("there is no section {id:?}")))?;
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
            .map(|(name, bytes)| Ok((asset_place(name)?, bytes)))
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

        // From here on nothing is refused.
        let was = self.scene();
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
            None => format!("{id}.{ext}"),
        };
        let place =
            board_place(&file).ok_or_else(|| bad("this screen's name can't be a file's"))?;
        board.file = Some(file.clone());
        self.file.boards[index] = board;

        // The bytes first, then the round with what was there, then the file:
        // a crash at any point leaves either screen whole.
        objects::put(&self.dir, &draw.bytes)?;
        self.drew(was, std::slice::from_ref(&id));
        self.save_rounds()?;
        for (place, bytes) in assets {
            self.dir.write(&place, bytes)?;
        }
        self.dir.write(&place, &draw.bytes)?;
        if let Some(old) = old
            .filter(|old| *old != file)
            .and_then(|old| board_place(&old))
        {
            self.dir.remove(&old)?;
        }
        self.look_again(index)?;
        self.read_who_uses(&draw.assets, index)?;
        self.drop_empty_sections();
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        Ok(self.file.boards[index].clone())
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
            None => return Err(not_found(format!("{id} isn't drawn yet"))),
        };
        Ok(String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned())
    }

    /// Changes pieces of a page, all of them or none.
    pub fn edit(&mut self, id: &str, edits: &[Edit], over: Option<String>) -> Res<(Board, usize)> {
        let (page, changed) = apply(&self.page(id)?, edits)?;
        let draw = Draw {
            id: id.to_string(),
            bytes: page.into_bytes(),
            over,
            ..Draw::default()
        };
        Ok((self.draw(draw)?, changed))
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
        if !drawn.is_empty() {
            self.drew(was, &drawn);
            self.save_rounds()?;
        }
        for board in self.file.boards.iter().filter(|board| leaves(board)) {
            if let Some(place) = board.file.as_deref().and_then(board_place) {
                self.dir.remove(&place)?;
            }
        }
        self.file.boards.retain(|board| !leaves(board));
        self.drop_empty_sections();
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        Ok(())
    }

    /// Shows which screens are coming, in the order they will be drawn.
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
        let round = self.round_mut(n)?;
        round.plan = ids;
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
        bad(format!(
            "{name:?} can't be the name of a file under assets/"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{Event, layout::overlaps};
    use super::*;
    use crate::page::kind::tests::png;

    fn draw(id: &str, bytes: &[u8]) -> Draw {
        Draw {
            id: id.into(),
            bytes: bytes.into(),
            ..Draw::default()
        }
    }

    #[test]
    fn a_picture_of_a_screen_is_as_large_as_the_screen_was() {
        assert_eq!(natural(1_170, 2_532), (390, 844));
        assert_eq!(natural(1_290, 2_796), (430, 932));
        assert_eq!(natural(780, 1_688), (390, 844));
        assert_eq!(natural(2_880, 1_800), (1_440, 900));
        assert_eq!(natural(1_440, 900), (1_440, 900));
        assert_eq!(natural(2_048, 2_732), (1_024, 1_366));
        assert_eq!(natural(9, 9), (40, 40));
        assert_eq!(natural(7_680, 1_000), (3_840, 500));
        assert_eq!(natural(9_000, 9_000), (3_840, 3_840));
        assert_eq!(natural(10, 90_000), (40, 20_000));
    }

    #[test]
    fn a_screen_is_drawn_changed_and_taken_off() {
        let box_ = canvas();
        let page = b"<h1>Cart</h1>";
        let board = box_
            .with(|canvas| {
                canvas.draw(Draw {
                    title: Some("Your  cart\n".into()),
                    section: Some("Checkout".into()),
                    size: (Some(1_440), Some(900)),
                    ..draw("cart", page)
                })
            })
            .unwrap();
        assert_eq!(board.title, "Your cart");
        assert_eq!(
            (board.w, board.h, board.section.as_deref()),
            (1_440, 900, Some("checkout"))
        );
        assert_eq!(std::fs::read(box_.path("boards/cart.html")).unwrap(), page);
        assert_eq!(box_.board("cart"), board, "nothing else was there to find");

        let edit = Edit {
            old: "Cart".into(),
            new: "Bag".into(),
            all: false,
        };
        let edited = box_
            .with(|canvas| canvas.edit("cart", &[edit], None))
            .unwrap();
        assert_eq!(edited.0.title, "Your cart", "what wasn't said stays");
        assert_eq!(
            box_.with(|canvas| canvas.page("cart")).unwrap(),
            "<h1>Bag</h1>"
        );

        // A picture in its place.
        box_.with(|canvas| canvas.draw(draw("cart", &png(780, 1_688))))
            .unwrap();
        assert!(!box_.path("boards/cart.html").exists());
        assert!(box_.path("boards/cart.png").exists());
        let refused = box_.with(|canvas| canvas.page("cart")).unwrap_err();
        assert_eq!(refused.code, codes::UNSUPPORTED);

        box_.with(|canvas| canvas.remove_boards(&["cart".into()]))
            .unwrap();
        assert!(box_.boards().is_empty());
        assert!(!box_.path("boards/cart.png").exists());
        box_.with(|canvas| {
            assert!(canvas.file.sections.is_empty(), "nothing is left in it");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn what_cant_be_a_screen_is_refused_and_changes_nothing() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let before = std::fs::read(box_.path("canvas.json")).unwrap();
        box_.heard();
        let large = [b"<p>".to_vec(), vec![b'x'; 8 * 1024 * 1024]].concat();
        for (draw, code) in [
            (draw("../cart", b"<p>x"), codes::BAD_REQUEST),
            (draw("Cart", b"<p>x"), codes::BAD_REQUEST),
            (draw("", b"<p>x"), codes::BAD_REQUEST),
            (draw("cart", b"root:x:0:0"), codes::UNSUPPORTED),
            (draw("cart", b""), codes::UNSUPPORTED),
            (draw("cart", b"<p>\xff\xfe"), codes::UNSUPPORTED),
            (draw("cart", &large), codes::TOO_BIG),
            (
                Draw {
                    size: (Some(0), None),
                    ..draw("cart", b"<p>x")
                },
                codes::BAD_REQUEST,
            ),
            (
                Draw {
                    assets: vec![("../../x.png".into(), vec![])],
                    ..draw("cart", b"<p>x")
                },
                codes::BAD_REQUEST,
            ),
            (
                Draw {
                    over: Some("old".into()),
                    ..draw("cart", b"<p>x")
                },
                codes::CHANGED,
            ),
            (
                Draw {
                    over: Some("old".into()),
                    ..draw("new", b"<p>x")
                },
                codes::CHANGED,
            ),
        ] {
            let what = format!("{:?} {}", draw.id, draw.bytes.len());
            let refused = box_.with(|canvas| canvas.draw(draw)).unwrap_err();
            assert_eq!(refused.code, code, "{what}: {refused}");
        }
        assert_eq!(std::fs::read(box_.path("canvas.json")).unwrap(), before);
        assert_eq!(box_.heard(), []);
    }

    #[test]
    fn files_come_with_the_screen_that_uses_them() {
        let box_ = canvas();
        let with = |id: &str, w: u32| Draw {
            assets: vec![("img/mug.png".into(), png(w, 4))],
            ..draw(id, b"<img src=assets/img/mug.png>")
        };
        let cart = box_.with(|canvas| canvas.draw(with("cart", 4))).unwrap();
        assert_eq!(cart.uses, ["assets/img/mug.png"]);
        // The next screen brings another picture of that name.
        box_.with(|canvas| canvas.draw(with("pay", 8))).unwrap();
        assert_ne!(box_.board("cart").version, cart.version);
    }

    #[test]
    fn screens_to_come_are_outlined_where_they_will_be() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let desk = Outline {
            size: (Some(1_440), Some(900)),
            section: Some("Desktop".into()),
            title: Some("The whole checkout".into()),
            ..outline("desk")
        };
        let round = box_
            .with(|canvas| canvas.plan(vec![outline("cart"), desk]))
            .unwrap();
        assert_eq!(round, 1, "it was being drawn already");
        let desk = box_.board("desk");
        assert_eq!((desk.w, desk.version.clone()), (1_440, None));
        assert!(overlaps(&box_.boards()).is_empty());
        box_.draw("desk", "<p>1");
        let drawn = box_.board("desk");
        assert_eq!(
            (drawn.x, drawn.y, drawn.w, &drawn.title),
            (desk.x, desk.y, 1_440, &desk.title)
        );
        assert!(
            box_.board("cart").version.is_some(),
            "it stays until it is drawn again"
        );
        let twice = box_.with(|canvas| canvas.plan(vec![outline("a"), outline("a")]));
        assert_eq!(twice.unwrap_err().code, codes::BAD_REQUEST);
        assert_eq!(box_.boards().len(), 2);
    }

    #[test]
    fn a_person_puts_screens_where_they_like() {
        let box_ = canvas();
        for id in ["a", "b", "c"] {
            box_.draw(id, "<p>1");
        }
        box_.finish();
        box_.heard();
        let grouped = Outline {
            section: Some("States".into()),
            ..outline("c")
        };
        box_.with(|canvas| canvas.place(vec![grouped], false))
            .unwrap();
        assert_eq!(box_.board("c").section.as_deref(), Some("states"));
        box_.with(|canvas| canvas.place_at("a", 9_000, -40))
            .unwrap();
        assert_eq!((box_.board("a").x, box_.board("a").y), (9_000, -40));
        box_.with(|canvas| canvas.rename_section("states", "When it goes wrong"))
            .unwrap();
        assert!(
            box_.with(|canvas| Ok(canvas.drawing().is_none())).unwrap(),
            "no round for that"
        );
        assert!(box_.heard().iter().all(|event| matches!(
            event,
            Event::Changed {
                what: What::Places,
                ..
            }
        )));
        let out = Outline {
            section: Some(String::new()),
            ..outline("c")
        };
        box_.with(|canvas| canvas.place(vec![out], false)).unwrap();
        assert_eq!(box_.board("c").section, None);
        assert!(overlaps(&box_.boards()).is_empty());
        box_.with(|canvas| canvas.place(vec![], true)).unwrap();
        assert_eq!((box_.board("a").x, box_.board("a").y), (0, 0));
        let nobody = box_.with(|canvas| canvas.place(vec![outline("z")], false));
        assert_eq!(nobody.unwrap_err().code, codes::NOT_FOUND);
    }

    #[test]
    fn two_at_once_both_draw() {
        let box_ = std::sync::Arc::new(canvas());
        let threads: Vec<_> = (0..12)
            .map(|n| {
                let box_ = box_.clone();
                std::thread::spawn(move || box_.draw(&format!("s-{n}"), "<p>1"))
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(box_.boards().len(), 12);
        assert!(overlaps(&box_.boards()).is_empty());
        assert_eq!(box_.round(1).drawn.len(), 12);
    }

    #[test]
    fn a_crash_after_the_file_was_written_is_told_in_the_round() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        let before = std::fs::read(box_.path("canvas.json")).unwrap();
        box_.draw("cart", "<p>2");
        std::fs::write(box_.path("canvas.json"), before).unwrap();
        let box_ = box_.again();
        assert_eq!(box_.round(2).drawn, ["cart"]);
        let changed = box_.finish();
        assert_eq!(changed.len(), 1);
        assert_eq!(
            box_.round(2).before.unwrap().boards[0].version,
            box_.round(1).after.unwrap().boards[0].version
        );
    }
}
