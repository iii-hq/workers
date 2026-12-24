//! What is on disk against what `canvas.json` says of it. An agent on this
//! machine edits `boards/cart.html` with its own tools, and that is as good
//! as `canvas::board::write`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::dir::{Dir, Stat};
use super::model::{Board, Seen, is_page_name};
use super::names::{Rel, slug, title_of};
use super::{Canvas, MAX_FILE, What, objects};
use crate::error::{Res, codes};
use crate::page::kind;
use crate::page::version::{Files, Version};

/// Screens in one canvas.
pub const MOST_BOARDS: usize = 300;
/// What a page asks for that is remembered of it.
const MOST_USES: usize = 500;

/// The files of a canvas by their place, as they are on disk now.
struct Shelf<'a> {
    dir: &'a Dir,
    files: &'a mut BTreeMap<String, Seen>,
    /// Places already looked at.
    fresh: &'a mut HashMap<String, Option<String>>,
}

impl Files for Shelf<'_> {
    fn sha(&mut self, place: &Rel) -> Res<Option<String>> {
        if let Some(known) = self.fresh.get(place.as_str()) {
            return Ok(known.clone());
        }
        let seen = self.files.get(place.as_str());
        let now = look(self.dir, place, seen)?;
        let sha = now.as_ref().map(|seen| seen.sha.clone());
        match now {
            Some(seen) => self.files.insert(place.to_string(), seen),
            None => self.files.remove(place.as_str()),
        };
        self.fresh.insert(place.to_string(), sha.clone());
        Ok(sha)
    }

    fn bytes(&mut self, sha: &str) -> Res<Option<Vec<u8>>> {
        objects::get(self.dir, sha)
    }
}

/// How a file is now. Its bytes are read, and kept, only if they may not be
/// the ones already seen. `None` when it isn't there, or can't be used.
fn look(dir: &Dir, place: &Rel, seen: Option<&Seen>) -> Res<Option<Seen>> {
    let stat = match dir.stat(place) {
        Ok(Some(stat)) => stat,
        Ok(None) => return Ok(None),
        // A folder on the way is a link: the file isn't the canvas's.
        Err(refusal) if refusal.code == codes::FORBIDDEN => return Ok(None),
        Err(refusal) => return Err(refusal),
    };
    if let Some(seen) = seen.filter(|seen| seen.is_still(stat)) {
        return Ok(Some(seen.clone()));
    }
    let read = nanoseconds();
    let (bytes, stat) = match dir.read(place, MAX_FILE) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(None),
        Err(refusal) if refusal.code == codes::TOO_BIG => return Ok(None),
        Err(refusal) => return Err(refusal),
    };
    let now = Seen::new(stat, read, objects::put(dir, &bytes)?);
    // Too soon to be sure of it still, and there is nothing new to say.
    let again = seen.filter(|seen| {
        Seen {
            read,
            ..(*seen).clone()
        } == now
            && !now.is_still(stat)
    });
    Ok(Some(again.cloned().unwrap_or(now)))
}

/// The disk's own clock, whatever the store's says.
fn nanoseconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_nanos()).ok())
        .unwrap_or_default()
}

/// A file a screen can be.
pub(crate) fn is_board_name(name: &str) -> bool {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    is_page_name(name)
        || matches!(
            ext.as_deref(),
            Some("png" | "jpg" | "jpeg" | "webp" | "gif")
        )
}

pub fn board_place(file: &str) -> Option<Rel> {
    Rel::parse(&format!("boards/{file}"))
}

impl Canvas<'_> {
    /// Takes in what changed on disk since the canvas was last open.
    pub fn sync(&mut self) -> Res<()> {
        let was = self.scene();
        let on_disk: BTreeMap<String, Stat> = self
            .dir
            .files("boards")?
            .into_iter()
            .filter(|(name, _)| is_board_name(name))
            .collect();
        self.send_away(&on_disk);
        self.take_in(&on_disk);

        let mut fresh = HashMap::new();
        let used: BTreeSet<String> = self
            .file
            .boards
            .iter()
            .flat_map(|board| board.uses.iter().cloned())
            .collect();
        let moved: BTreeSet<String> = {
            let known = self.file.files.clone();
            let mut shelf = self.shelf(&mut fresh);
            let mut moved = BTreeSet::new();
            for place in used {
                let Some(at) = Rel::parse(&place) else {
                    continue;
                };
                if shelf.sha(&at)?.as_ref() != known.get(&place).map(|seen| &seen.sha) {
                    moved.insert(place);
                }
            }
            if known != self.file.files {
                self.touched();
            }
            moved
        };
        for index in 0..self.file.boards.len() {
            let stale = {
                let board = &self.file.boards[index];
                board.version.is_none() || board.uses.iter().any(|place| moved.contains(place))
            };
            self.read_board(index, stale, &mut fresh)?;
        }

        let is = self.scene();
        if was.boards == is.boards {
            return Ok(());
        }
        let drawn = super::rounds::differ(&was, &is);
        self.arrange();
        self.prune_files();
        self.changed(What::Boards);
        if !drawn.is_empty() {
            self.drew(was, &drawn);
        }
        Ok(())
    }

    fn shelf<'a>(&'a mut self, fresh: &'a mut HashMap<String, Option<String>>) -> Shelf<'a> {
        Shelf {
            dir: &self.dir,
            files: &mut self.file.files,
            fresh,
        }
    }

    /// Screens whose file isn't there. Their places are remembered: many
    /// tools save a file by deleting it first.
    fn send_away(&mut self, on_disk: &BTreeMap<String, Stat>) {
        let boards = std::mem::take(&mut self.file.boards);
        let (here, gone): (Vec<_>, Vec<_>) = boards.into_iter().partition(|board| {
            board
                .file
                .as_ref()
                .is_none_or(|file| on_disk.contains_key(file))
        });
        self.file.boards = here;
        for mut board in gone {
            board.file = None;
            board.seen = None;
            board.version = None;
            board.ink = None;
            board.trouble = None;
            board.uses.clear();
            self.file.away.retain(|away| away.id != board.id);
            self.file.away.push(board);
        }
        let many = self.file.away.len().saturating_sub(MOST_BOARDS);
        self.file.away.drain(..many);
    }

    /// Files no screen has yet.
    fn take_in(&mut self, on_disk: &BTreeMap<String, Stat>) {
        for name in on_disk.keys() {
            let known = |board: &Board| board.file.as_ref() == Some(name);
            if self.file.boards.iter().any(known) || self.file.boards.len() >= MOST_BOARDS {
                continue;
            }
            let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
            let id = slug(stem, "screen", super::names::MAX_SLUG);
            // One that was planned, or that was here before.
            let planned = self.file.boards.iter_mut().find(|board| board.id == id);
            if let Some(board) = planned {
                if board.file.is_none() {
                    board.file = Some(name.clone());
                    continue;
                }
            } else if let Some(at) = self.file.away.iter().position(|board| board.id == id) {
                let mut board = self.file.away.remove(at);
                board.file = Some(name.clone());
                self.file.boards.push(board);
                continue;
            }
            let id = self.free_id(&id, ext);
            self.file.boards.push(Board {
                title: title_of(stem),
                id,
                x: super::layout::NOWHERE,
                file: Some(name.clone()),
                ..Board::default()
            });
        }
    }

    /// `id`, or the nearest to it that no screen has.
    pub fn free_id(&self, id: &str, ext: &str) -> String {
        let taken = |id: &str| self.file.boards.iter().any(|board| board.id == id);
        if !taken(id) {
            return id.to_string();
        }
        let short: String = id.chars().take(super::names::MAX_SLUG - 12).collect();
        let short = short.trim_end_matches('-');
        let ext = ext.to_ascii_lowercase();
        std::iter::once(format!("{short}-{ext}"))
            .chain((2..).map(|n| format!("{short}-{n}")))
            .find(|id| !taken(id))
            .expect("numbers don't end")
    }

    /// The version of a screen, from what is on disk.
    pub(super) fn read_board(
        &mut self,
        index: usize,
        stale: bool,
        fresh: &mut HashMap<String, Option<String>>,
    ) -> Res<()> {
        let mut board = self.file.boards[index].clone();
        let Some(place) = board.file.as_deref().and_then(board_place) else {
            return Ok(());
        };
        let seen = look(&self.dir, &place, board.seen.as_ref())?;
        let same = |seen: &Seen| board.seen.as_ref().is_some_and(|was| was.sha == seen.sha);
        let Some(seen) = seen else {
            board.trouble = Some("this file is over 8 MB, or can't be read".to_string());
            return self.put_board(index, board);
        };
        if same(&seen) && !stale {
            board.seen = Some(seen);
            return self.put_board(index, board);
        }
        let sha = seen.sha.clone();
        board.seen = Some(seen);
        let drawn = match board.is_picture() {
            true => self.read_picture(&mut board, &sha),
            false => self.read_page(&mut board, &sha, fresh),
        };
        match drawn {
            Ok(version) => {
                let ink = version.ink();
                if board.ink.as_ref() != Some(&ink) {
                    board.drawn_at = self.now;
                }
                board.ink = Some(ink);
                board.version = Some(objects::put(&self.dir, &version.json())?);
                board.trouble = None;
            }
            Err(refusal) if refusal.code == codes::UNSUPPORTED => {
                board.trouble = Some(refusal.message);
                board.ink = None;
                board.version = None;
                board.uses.clear();
            }
            Err(refusal) => return Err(refusal),
        }
        self.put_board(index, board)
    }

    fn put_board(&mut self, index: usize, mut board: Board) -> Res<()> {
        if board.w <= 0 || board.h <= 0 {
            (board.w, board.h) = super::boards::PHONE;
        }
        if self.file.boards[index] != board {
            self.file.boards[index] = board;
            self.touched();
        }
        Ok(())
    }

    pub(super) fn read_picture(&self, board: &mut Board, sha: &str) -> Res<Version> {
        let bytes = objects::get(&self.dir, sha)?.unwrap_or_default();
        let picture = kind::picture(&bytes).ok_or_else(|| {
            crate::error::refuse(
                codes::UNSUPPORTED,
                "this file isn't a PNG, JPEG, WebP or GIF",
            )
        })?;
        if !board.sized {
            (board.w, board.h) = super::boards::natural(picture.width, picture.height);
        }
        board.uses.clear();
        Ok(Version::of_picture(sha.to_string(), board.w, board.h))
    }

    pub(super) fn read_page(
        &mut self,
        board: &mut Board,
        sha: &str,
        fresh: &mut HashMap<String, Option<String>>,
    ) -> Res<Version> {
        let dir = self.dir.clone();
        let facts = self.facts.of(sha, || {
            let bytes = objects::get(&dir, sha)?.unwrap_or_default();
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        })?;
        if !board.sized {
            if let Some(w) = facts.said.width.filter(|w| super::boards::WIDE.contains(w)) {
                board.w = w;
            }
            if let Some(h) = facts
                .said
                .height
                .filter(|h| super::boards::TALL.contains(h))
            {
                board.h = h;
            }
            if board.w <= 0 || board.h <= 0 {
                (board.w, board.h) = super::boards::PHONE;
            }
        }
        let mut shelf = self.shelf(fresh);
        let version = Version::of_page(sha.to_string(), &facts, board.w, board.h, &mut shelf)?;
        board.uses = version.places().into_iter().take(MOST_USES).collect();
        Ok(version)
    }

    /// Forgets the files no screen uses any more.
    pub(super) fn prune_files(&mut self) {
        let used: BTreeSet<&String> = self.file.boards.iter().flat_map(|b| &b.uses).collect();
        self.file.files.retain(|place, _| used.contains(place));
    }

    /// Looks again at every file, after some were written.
    pub(super) fn look_again(&mut self, index: usize) -> Res<()> {
        self.read_board(index, true, &mut HashMap::new())
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::ChangeKind;
    use super::super::testing::*;
    use super::*;

    #[test]
    fn a_file_somebody_put_there_is_a_screen() {
        let box_ = canvas();
        box_.file("boards/My Cart.html", "<h1>Cart</h1>");
        box_.file("boards/cart.html", "<h1>Other</h1>");
        box_.file("boards/poster.png", kind::tests::png(1170, 2532));
        box_.file("boards/notes.txt", "no");
        box_.file("boards/.cart.html.swp", "no");
        box_.file("boards/cart.png", kind::tests::png(10, 10));
        let boards = box_.boards();
        let told: Vec<_> = boards
            .iter()
            .map(|board| (board.id.as_str(), board.title.as_str(), (board.w, board.h)))
            .collect();
        assert_eq!(
            told,
            [
                ("my-cart", "My Cart", (390, 844)),
                ("cart", "Cart", (390, 844)),
                ("cart-png", "Cart", (40, 40)),
                ("poster", "Poster", (390, 844)),
            ]
        );
        assert!(boards.iter().all(|board| board.version.is_some()));
        // None is on another.
        assert!(super::super::layout::overlaps(&boards).is_empty());
    }

    #[test]
    fn a_change_on_disk_is_a_new_version_and_opens_a_round() {
        let box_ = canvas();
        box_.file("boards/cart.html", "<h1>Cart</h1>");
        let first = box_.board("cart").version;
        assert_eq!(
            box_.board("cart").version,
            first,
            "read again, it is the same"
        );
        box_.file("boards/cart.html", "<h1>Bag!</h1>");
        let second = box_.board("cart").version;
        assert_ne!(second, first);
        // Written over within the same tick, with the same size.
        box_.file("boards/cart.html", "<h1>Bay!</h1>");
        assert_ne!(box_.board("cart").version, second);

        let round = box_
            .with(|canvas| Ok(canvas.drawing().cloned()))
            .unwrap()
            .unwrap();
        assert_eq!(round.drawn, ["cart"]);
        assert_eq!(round.before.unwrap().boards.len(), 0);
    }

    #[test]
    fn a_picture_that_changes_changes_the_screens_that_use_it() {
        let box_ = canvas();
        box_.file("boards/cart.html", "<img src=assets/mug.png>");
        box_.file("boards/pay.html", "<p>Pay</p>");
        let (cart, pay) = (box_.board("cart"), box_.board("pay"));
        assert_eq!(
            cart.uses,
            ["assets/mug.png"],
            "it isn't there, and may come"
        );
        box_.file("assets/mug.png", kind::tests::png(4, 4));
        let come = box_.board("cart");
        assert_ne!(come.version, cart.version);
        assert_ne!(come.ink, cart.ink);
        assert_eq!(box_.board("pay").version, pay.version);
        box_.file("assets/mug.png", kind::tests::png(8, 8));
        assert_ne!(box_.board("cart").version, come.version);
        std::fs::remove_file(box_.path("assets/mug.png")).unwrap();
        assert_eq!(
            box_.board("cart").version,
            cart.version,
            "a version is its content"
        );
    }

    #[test]
    fn a_file_that_goes_away_and_comes_back_is_where_it_was() {
        let box_ = canvas();
        for name in ["a", "b", "c"] {
            box_.file(&format!("boards/{name}.html"), name);
        }
        box_.with(|canvas| canvas.place_at("b", 5_000, 700))
            .unwrap();
        std::fs::remove_file(box_.path("boards/b.html")).unwrap();
        assert_eq!(box_.boards().len(), 2);
        box_.file("boards/b.html", "new");
        let back = box_.board("b");
        assert_eq!((back.x, back.y), (5_000, 700));
        let changed = box_.finish();
        assert!(
            changed.iter().all(|change| change.what == ChangeKind::New),
            "{changed:?}"
        );
    }

    #[test]
    fn what_a_page_says_of_its_size_is_its_size() {
        let box_ = canvas();
        let page = |w: i32| format!("<meta name=viewport content='width={w}, height=900'><p>x");
        box_.file("boards/home.html", page(1_440));
        assert_eq!((box_.board("home").w, box_.board("home").h), (1_440, 900));
        box_.file("boards/home.html", page(1_280));
        assert_eq!(box_.board("home").w, 1_280);
        box_.file("boards/home.html", page(9_999_999));
        assert_eq!(box_.board("home").w, 1_280, "nonsense says nothing");
        box_.with(|canvas| canvas.resize("home", 800, 600)).unwrap();
        box_.file("boards/home.html", page(1_440));
        assert_eq!(box_.board("home").w, 800, "somebody said it");
    }

    #[test]
    fn what_isnt_what_its_name_says_is_told_and_breaks_nothing() {
        let box_ = canvas();
        box_.file("boards/bad.png", "<h1>no</h1>");
        box_.file("boards/huge.html", vec![b'x'; 8 * 1024 * 1024 + 1]);
        box_.file("boards/empty.html", "");
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", box_.path("boards/link.html")).unwrap();
        let boards = box_.boards();
        let trouble = |id: &str| {
            let board = boards.iter().find(|board| board.id == id);
            board.unwrap().trouble.clone()
        };
        assert!(trouble("bad").unwrap().contains("PNG"));
        assert!(trouble("huge").unwrap().contains("8 MB"));
        assert_eq!(trouble("empty"), None);
        assert_eq!(boards.len(), 3, "a link is nobody's screen");
        box_.file("boards/bad.png", kind::tests::png(4, 4));
        assert_eq!(box_.board("bad").trouble, None);
    }

    #[test]
    fn nobody_reads_through_a_link_among_the_pictures() {
        let box_ = canvas();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("key.png"), "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), box_.path("assets")).unwrap();
        box_.file("boards/cart.html", "<img src=assets/key.png>");
        assert!(box_.board("cart").version.is_some());
        box_.with(|canvas| {
            assert!(canvas.file.files.is_empty(), "{:?}", canvas.file.files);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn more_files_than_a_canvas_holds_are_left_out() {
        let box_ = canvas();
        for n in 0..MOST_BOARDS + 5 {
            box_.file(&format!("boards/{n:03}.html"), "<p>x");
        }
        assert_eq!(box_.boards().len(), MOST_BOARDS);
    }
}
