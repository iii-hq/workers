//! Drawing screens, changing them and arranging them.

use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::view::short;
use crate::caller::Caller;
use crate::error::{Refusal, Res, bad, codes, not_found, refuse};
use crate::folder::boards::{Draw, Outline};
use crate::folder::model::Board;
use crate::folder::{Canvas, MAX_FILE, layout};
use crate::page::MAX_CHARS;
use crate::page::edit::Edit;
use crate::worker::Worker;

/// Lines of a page in one answer, and letters.
const LINES: usize = 400;
const LETTERS: usize = 60_000;

/// A screen to come.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardPlan {
    /// Its id, and its file's name: "payment" is `boards/payment.html`.
    /// Small letters, digits and hyphens.
    pub board: String,
    /// What a person calls it. Missing: made from the id.
    #[serde(default)]
    pub title: Option<String>,
    /// Points. Missing: a phone, 390 by 844.
    #[serde(default)]
    pub w: Option<i32>,
    #[serde(default)]
    pub h: Option<i32>,
    /// The title of its group: "When it goes wrong". Made when there is none.
    #[serde(default)]
    pub section: Option<String>,
}

impl From<BoardPlan> for Outline {
    fn from(plan: BoardPlan) -> Self {
        Self {
            id: plan.board,
            title: plan.title,
            section: plan.section,
            at: (None, None),
            size: (plan.w, plan.h),
        }
    }
}

// ---- plan ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest {
    pub canvas_id: String,
    /// The screens you will draw or change now, in the order you will.
    pub boards: Vec<BoardPlan>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PlanResponse {
    pub round: u32,
    pub boards: Vec<Placed>,
}

/// Where a screen stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Placed {
    pub board: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub drawn: bool,
}

impl From<&Board> for Placed {
    fn from(board: &Board) -> Self {
        Self {
            board: board.id.clone(),
            title: board.title.clone(),
            section: board.section.clone(),
            x: board.x,
            y: board.y,
            w: board.w,
            h: board.h,
            drawn: board.version.is_some(),
        }
    }
}

async fn plan(worker: Arc<Worker>, ask: PlanRequest) -> Res<PlanResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    let outlines: Vec<Outline> = ask.boards.into_iter().map(Into::into).collect();
    let show = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let ids: Vec<String> = outlines.iter().map(|outline| outline.id.clone()).collect();
        let round = canvas.plan(outlines)?;
        let boards = ids.iter().filter_map(|id| canvas.board(id).ok());
        Ok(PlanResponse {
            round,
            boards: boards.map(Placed::from).collect(),
        })
    };
    worker.on(&ask.canvas_id, show).await
}

// ---- write ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteRequest {
    pub canvas_id: String,
    /// The screen's id: a new one, or one to draw again from the start.
    pub board: String,
    /// The whole page, one of `html`, `image` and `path`. What it uses is in
    /// it, under `assets/`, or a Google font; nothing else is fetched.
    #[serde(default)]
    pub html: Option<String>,
    /// A picture in its place, in base64: PNG, JPEG, WebP or GIF.
    #[serde(default)]
    pub image: Option<String>,
    /// A page or a picture on the engine's machine, by its full path. It is
    /// copied.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    /// Points. Missing: what was planned, what the page's viewport says, or
    /// a phone.
    #[serde(default)]
    pub w: Option<i32>,
    #[serde(default)]
    pub h: Option<i32>,
    /// Files the page uses, by `assets/<name>`. The other screens can use them too.
    #[serde(default)]
    pub assets: Vec<Asset>,
    /// The version you read. Refused with `changed_meanwhile` if somebody
    /// changed the screen since.
    #[serde(default)]
    pub version: Option<String>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// "mug.png" is `assets/mug.png`.
    pub name: String,
    /// Its bytes in base64, or `path`.
    #[serde(default)]
    pub data: Option<String>,
    /// A picture on the engine's machine, by its full path.
    #[serde(default)]
    pub path: Option<String>,
}

/// A screen as it was just drawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Written {
    pub board: String,
    pub title: String,
    pub version: String,
    /// The round it was drawn in.
    pub round: u32,
    pub w: i32,
    pub h: i32,
    /// Where it is on the engine's machine: other tools can edit it too.
    pub file: String,
    /// Places changed, by canvas::board::edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<usize>,
    /// What the page asks for and won't get.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wont_load: Vec<WontLoad>,
    /// The page has more letters than can be shown, and what weighs the most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub too_heavy: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WontLoad {
    pub address: String,
    pub why: String,
}

fn from_base64(data: &str, what: &str) -> Res<Vec<u8>> {
    // A `data:` address is what many tools have at hand.
    let data = match data.split_once(";base64,") {
        Some((start, data)) if start.starts_with("data:") => data,
        _ => data,
    };
    if data.len() as u64 > MAX_FILE.div_ceil(3) * 4 + 4 {
        return Err(refuse(codes::TOO_BIG, format!("{what} is over 8 MB")));
    }
    STANDARD
        .decode(data.trim())
        .map_err(|_| bad(format!("{what} isn't base64")))
}

/// A file somebody named on this machine. It becomes part of the canvas, which
/// anybody who opens it can read: only pages and pictures are taken.
pub fn from_path(path: &str, picture_only: bool) -> Res<Vec<u8>> {
    let cant = |why: &str| -> Refusal {
        let path: String = path.chars().take(200).collect();
        refuse(codes::UNSUPPORTED, format!("{path}: {why}"))
    };
    let place = Path::new(path);
    if !place.is_absolute() {
        return Err(bad("`path` is a full path, from the root of the disk"));
    }
    let meta = std::fs::metadata(place).map_err(|error| {
        not_found(format!(
            "{}: {error}",
            path.chars().take(200).collect::<String>()
        ))
    })?;
    if !meta.is_file() {
        return Err(cant("this is no file"));
    }
    if meta.len() > MAX_FILE {
        return Err(refuse(codes::TOO_BIG, "a file has at most 8 MB"));
    }
    let bytes = std::fs::read(place).map_err(|error| cant(&error.to_string()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(refuse(codes::TOO_BIG, "a file has at most 8 MB"));
    }
    let page =
        || !picture_only && std::str::from_utf8(&bytes).is_ok_and(crate::page::kind::is_page);
    if crate::page::kind::picture(&bytes).is_none() && !page() {
        return Err(cant(match picture_only {
            true => "this is no PNG, JPEG, WebP or GIF: send the bytes of anything else in `data`",
            false => "this is no HTML page, PNG, JPEG, WebP or GIF",
        }));
    }
    Ok(bytes)
}

async fn write(worker: Arc<Worker>, ask: WriteRequest) -> Res<Written> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    let canvas_id = ask.canvas_id.clone();
    let draw = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let bytes = match (ask.html, ask.image, ask.path) {
            (Some(html), None, None) => html.into_bytes(),
            (None, Some(image), None) => from_base64(&image, "`image`")?,
            (None, None, Some(path)) => from_path(&path, false)?,
            _ => return Err(bad("give one of `html`, `image` and `path`")),
        };
        let assets = ask.assets.into_iter().map(|asset| {
            let bytes = match (&asset.data, &asset.path) {
                (Some(data), None) => from_base64(data, &asset.name)?,
                (None, Some(path)) => from_path(path, true)?,
                _ => return Err(bad(format!("give `data` or `path` for {}", asset.name))),
            };
            Ok((asset.name, bytes))
        });
        let board = canvas.draw(Draw {
            assets: assets.collect::<Res<_>>()?,
            id: ask.board,
            bytes,
            title: ask.title,
            section: ask.section,
            size: (ask.w, ask.h),
            over: ask.version,
        })?;
        written(canvas, &board, None)
    };
    let written = worker.on(&canvas_id, draw).await?;
    worker.bring_fonts(&canvas_id);
    Ok(written)
}

/// What to say of a screen right after it was drawn: also what can be seen to
/// be wrong with it without drawing it.
fn written(canvas: &Canvas, board: &Board, changed: Option<usize>) -> Res<Written> {
    let id = board.version.as_deref().unwrap_or_default();
    let version = canvas.version(id)?;
    let (mut wont_load, mut too_heavy) = (Vec::new(), None);
    if !board.is_picture() {
        let whole = canvas.whole(&version)?;
        let waits = |address: &str| crate::page::fonts::style(address).is_some();
        // A font may still be on its way.
        wont_load = whole
            .wont_load
            .iter()
            .filter(|wont| !waits(&wont.address))
            .map(|wont| WontLoad {
                address: wont.address.clone(),
                why: wont.why.to_string(),
            })
            .collect();
        too_heavy = heavy(&whole);
    }
    let file = board.file.as_deref().unwrap_or_default();
    Ok(Written {
        board: board.id.clone(),
        title: board.title.clone(),
        version: short(id),
        round: canvas
            .drawing()
            .map_or(canvas.file.last_round, |round| round.n),
        w: board.w,
        h: board.h,
        file: canvas
            .dir
            .root()
            .join("boards")
            .join(file)
            .display()
            .to_string(),
        changed,
        wont_load,
        too_heavy,
    })
}

pub fn heavy(whole: &crate::page::whole::Whole) -> Option<String> {
    if whole.chars <= MAX_CHARS {
        return None;
    }
    let weights = whole.weights.iter().take(3).map(|weight| {
        let times = if weight.times > 1 {
            format!(", {} times", weight.times)
        } else {
            String::new()
        };
        format!(
            "{} ({:.1} million{times})",
            weight.place,
            weight.chars as f64 / 1e6
        )
    });
    Some(format!(
        "with its files in it the page has {:.1} million letters, and {:.0} million is the most that can be shown. \
         The heaviest: {}",
        whole.chars as f64 / 1e6,
        MAX_CHARS as f64 / 1e6,
        weights.collect::<Vec<_>>().join(", ")
    ))
}

// ---- edit ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditRequest {
    pub canvas_id: String,
    pub board: String,
    /// All of them happen, one after the other, or none.
    pub edits: Vec<EditOne>,
    /// The version you read. Refused with `changed_meanwhile` if somebody
    /// changed the screen since.
    #[serde(default)]
    pub version: Option<String>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditOne {
    /// The piece exactly as it is in the page, white space too. It has to be
    /// there once.
    pub old: String,
    pub new: String,
    /// Every place where it is.
    #[serde(default)]
    pub all: bool,
}

async fn edit(worker: Arc<Worker>, ask: EditRequest) -> Res<Written> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    if ask.edits.is_empty() || ask.edits.len() > 200 {
        return Err(bad("give from 1 to 200 `edits`"));
    }
    let canvas_id = ask.canvas_id.clone();
    let change = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let edits = ask.edits.into_iter().map(|edit| Edit {
            old: edit.old,
            new: edit.new,
            all: edit.all,
        });
        let edits: Vec<Edit> = edits.collect();
        let (board, changed) = canvas.edit(&ask.board, &edits, ask.version)?;
        written(canvas, &board, Some(changed))
    };
    let written = worker.on(&canvas_id, change).await?;
    worker.bring_fonts(&canvas_id);
    Ok(written)
}

// ---- read ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub canvas_id: String,
    pub board: String,
    /// The first line: 1.
    #[serde(default)]
    pub from: Option<usize>,
    /// How many: 400 at most.
    #[serde(default)]
    pub lines: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ReadResponse {
    pub board: String,
    /// For `version` of canvas::board::edit.
    pub version: String,
    pub from: usize,
    pub to: usize,
    /// Lines in the whole page.
    pub total: usize,
    /// The page as it is, with no line numbers in it.
    pub text: String,
    /// There are lines after `to`.
    pub more: bool,
    /// A line was too long, and this is only its beginning.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// Whole lines from `from` on, until there are enough.
fn part(page: &str, from: usize, most: usize) -> Res<(String, usize, usize, bool)> {
    let lines: Vec<&str> = page.split_inclusive('\n').collect();
    let total = lines.len();
    if from == 0 || from > total.max(1) {
        return Err(bad(format!("this page has {total} lines")));
    }
    let mut text = String::new();
    let mut to = from - 1;
    for line in lines.iter().skip(from - 1).take(most) {
        if text.is_empty() && line.len() > LETTERS {
            return Ok((line.chars().take(LETTERS).collect(), from, total, true));
        }
        if text.len() + line.len() > LETTERS {
            break;
        }
        text.push_str(line);
        to += 1;
    }
    Ok((text, to, total, false))
}

async fn read(worker: Arc<Worker>, ask: ReadRequest) -> Res<ReadResponse> {
    let from = ask.from.unwrap_or(1);
    let most = ask.lines.unwrap_or(LINES).clamp(1, LINES);
    let look = move |canvas: &mut Canvas| {
        let page = canvas.page(&ask.board)?;
        let (text, to, total, cut) = part(&page, from, most)?;
        let version = canvas.board(&ask.board)?.version.as_deref();
        Ok(ReadResponse {
            version: short(version.unwrap_or_default()),
            board: ask.board,
            from,
            to,
            total,
            text,
            more: to < total,
            cut,
        })
    };
    worker.on(&ask.canvas_id, look).await
}

// ---- place ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceRequest {
    pub canvas_id: String,
    #[serde(default)]
    pub boards: Vec<PlaceOne>,
    /// Sections to call something else.
    #[serde(default)]
    pub sections: Vec<SectionTitle>,
    /// Puts every screen in rows, section by section. New ones go there by
    /// themselves until somebody chooses a place.
    #[serde(default)]
    pub tidy: bool,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceOne {
    pub board: String,
    /// Its left and its top, in points: 80 between two screens is usual.
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub w: Option<i32>,
    #[serde(default)]
    pub h: Option<i32>,
    #[serde(default)]
    pub title: Option<String>,
    /// The title of its section, made when there is none. "" takes it out.
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionTitle {
    pub section: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PlaceResponse {
    pub boards: Vec<Placed>,
    /// Screens that stand on another one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overlaps: Vec<String>,
}

async fn place(worker: Arc<Worker>, ask: PlaceRequest) -> Res<PlaceResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    if ask.boards.is_empty() && ask.sections.is_empty() && !ask.tidy {
        return Err(bad("say in `boards` what goes where, or `tidy: true`"));
    }
    let outlines = ask.boards.into_iter().map(|one| Outline {
        id: one.board,
        title: one.title,
        section: one.section,
        at: (one.x, one.y),
        size: (one.w, one.h),
    });
    let outlines: Vec<Outline> = outlines.collect();
    let arrange = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        for named in &ask.sections {
            canvas.rename_section(&named.section, &named.title)?;
        }
        canvas.place(outlines, ask.tidy)?;
        Ok(PlaceResponse {
            boards: canvas.file.boards.iter().map(Placed::from).collect(),
            overlaps: layout::overlaps(&canvas.file.boards),
        })
    };
    worker.on(&ask.canvas_id, arrange).await
}

// ---- remove ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRequest {
    pub canvas_id: String,
    pub boards: Vec<String>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveResponse {
    pub removed: Vec<String>,
    /// The round it is told in. Missing: only outlines went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
}

async fn remove(worker: Arc<Worker>, ask: RemoveRequest) -> Res<RemoveResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    if ask.boards.is_empty() {
        return Err(bad("name in `boards` the screens to take off"));
    }
    let take_off = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        canvas.remove_boards(&ask.boards)?;
        Ok(RemoveResponse {
            removed: ask.boards,
            round: canvas.drawing().map(|round| round.n),
        })
    };
    worker.on(&ask.canvas_id, take_off).await
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::plan",
        "Show which screens are coming",
        "Puts the outlines of the screens you are about to draw on the canvas, at their size and in their section, so \
         the person sees what is coming and how far you are. Call it before the first screen of a round.",
        plan,
    );
    book.function(
        "canvas::board::write",
        "Draw a screen",
        "Draws a whole screen: a page of HTML that needs nothing from the network, or a picture. Use `assets/<name>` for \
         pictures and Google Fonts for type; other addresses won't load. The person sees it at once. Then look at it \
         with canvas::look. For a small change there is canvas::board::edit.",
        write,
    );
    book.function(
        "canvas::board::edit",
        "Change part of a screen",
        "Replaces exact pieces of a screen's HTML. A piece that isn't there once is refused with the nearest lines, and \
         then nothing changes. On the engine's machine you may as well edit the file itself.",
        edit,
    );
    book.function(
        "canvas::board::read",
        "Read a screen's HTML",
        "A screen's page by lines, 400 at a time, exactly as it is.",
        read,
    );
    book.function(
        "canvas::board::place",
        "Arrange the screens",
        "Moves, sizes, titles and groups several screens at once, or puts them all in rows with `tidy`. Screens go into \
         rows by themselves until somebody chooses a place.",
        place,
    );
    book.function(
        "canvas::board::remove",
        "Take screens off a canvas",
        "Takes screens off the canvas. The rounds before still have them, and canvas::rounds::bring-back brings them back.",
        remove,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::kind::tests::png;

    #[test]
    fn a_page_is_read_by_whole_lines() {
        let page = "one\r\ntwo\n\nfour";
        let all = part(page, 1, 9).unwrap();
        assert_eq!(all, (page.to_string(), 4, 4, false));
        assert_eq!(part(page, 2, 2).unwrap(), ("two\n\n".into(), 3, 4, false));
        assert!(part(page, 5, 1).is_err());
        assert!(part(page, 0, 1).is_err());
        assert_eq!(part("", 1, 5).unwrap(), (String::new(), 0, 0, false));
        // Pages as they come out of a bundler.
        let long = format!("a\n{}\nb", "é".repeat(LETTERS));
        assert_eq!(
            part(&long, 1, 9).unwrap().1,
            1,
            "it stops before the long one"
        );
        let (text, to, _, cut) = part(&long, 2, 9).unwrap();
        assert_eq!((text.chars().count(), to, cut), (LETTERS, 2, true));
        assert_eq!(part(&long, 3, 9).unwrap().0, "b");
    }

    #[test]
    fn only_pages_and_pictures_come_from_the_disk() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path.display().to_string()
        };
        assert!(from_path(&file("a.html", b"<p>x"), false).is_ok());
        assert!(from_path(&file("a", &png(4, 4)), true).is_ok());
        let code = |path: &str, picture| from_path(path, picture).unwrap_err().code;
        assert_eq!(code(&file("a.html", b"<p>x"), true), codes::UNSUPPORTED);
        assert_eq!(
            code(&file("id.html", b"-----BEGIN KEY-----"), false),
            codes::UNSUPPORTED
        );
        assert_eq!(code("a.html", false), codes::BAD_REQUEST);
        assert_eq!(code("/no/such/file", false), codes::NOT_FOUND);
        assert_eq!(code("/dev/zero", false), codes::UNSUPPORTED);
        assert_eq!(
            code(&folder.path().display().to_string(), false),
            codes::UNSUPPORTED
        );
    }

    #[test]
    fn base64_comes_as_people_have_it() {
        assert_eq!(from_base64("aGk=\n", "x").unwrap(), b"hi");
        assert_eq!(
            from_base64("data:image/png;base64,aGk=", "x").unwrap(),
            b"hi"
        );
        assert_eq!(from_base64("?", "x").unwrap_err().code, codes::BAD_REQUEST);
        assert_eq!(
            from_base64(&"A".repeat(12_000_000), "x").unwrap_err().code,
            codes::TOO_BIG
        );
    }
}
