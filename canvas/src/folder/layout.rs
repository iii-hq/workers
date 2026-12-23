//! Where the screens stand: in rows by themselves, until somebody puts one
//! somewhere.

use super::Canvas;
use super::model::Board;

/// Between a screen and the next one.
const GAP: i32 = 80;
/// Between two sections in a row.
const SECTION_GAP: i32 = 200;
/// Between rows: the screens' names stand there, and a section's.
const ROW_GAP: i32 = 240;
/// How long a row gets, unless one screen is longer.
const ROW: i32 = 3_700;
/// The `x` of a screen that has no place yet.
pub const NOWHERE: i32 = i32::MIN;
/// How far from the middle anything may stand.
pub const FAR: i32 = 1_000_000;

fn right(board: &Board) -> i32 {
    board.x.saturating_add(board.w)
}

fn bottom(board: &Board) -> i32 {
    board.y.saturating_add(board.h)
}

fn meet(a: &Board, b: &Board) -> bool {
    a.x < right(b) && b.x < right(a) && a.y < bottom(b) && b.y < bottom(a)
}

/// The screens that stand on another one.
pub fn overlaps(boards: &[Board]) -> Vec<String> {
    let on_another = |board: &&Board| {
        boards
            .iter()
            .any(|other| other.id != board.id && meet(board, other))
    };
    let found = boards.iter().filter(on_another);
    found.map(|board| board.id.clone()).collect()
}

/// Puts `boards` in rows: the ones in no section first, then each section in
/// the order of `sections`. A section never shares its rows once it needs more
/// than one, so that its name stands over it alone.
pub fn rows(boards: &mut [Board], sections: &[&str]) {
    let groups = std::iter::once(None).chain(sections.iter().map(|id| Some(*id)));
    let (mut x, mut y, mut tall) = (0, 0, 0);
    for group in groups {
        let mut members: Vec<&mut Board> = boards
            .iter_mut()
            .filter(|board| match board.section.as_deref() {
                Some(section) if sections.contains(&section) => group == Some(section),
                _ => group.is_none(),
            })
            .collect();
        if members.is_empty() {
            continue;
        }
        let wide: i64 = members.iter().map(|board| i64::from(board.w + GAP)).sum();
        let whole = i64::from(x) + wide - i64::from(GAP) <= i64::from(ROW);
        if x > 0 && !whole {
            (x, y, tall) = (0, y + tall + ROW_GAP, 0);
        }
        let first_row = y;
        for board in &mut members {
            if x > 0 && x + board.w > ROW {
                (x, y, tall) = (0, y + tall + ROW_GAP, 0);
            }
            (board.x, board.y) = (x, y);
            x += board.w + GAP;
            tall = tall.max(board.h);
        }
        x += SECTION_GAP - GAP;
        if y > first_row {
            (x, y, tall) = (0, y + tall + ROW_GAP, 0);
        }
    }
}

impl Canvas<'_> {
    /// Gives a place to the screens that have none.
    pub(super) fn arrange(&mut self) {
        if !self.file.placed {
            self.tidy();
            return;
        }
        while let Some(index) = self.file.boards.iter().position(|board| board.x == NOWHERE) {
            let mut board = self.file.boards[index].clone();
            let others = || self.file.boards.iter().filter(|other| other.x != NOWHERE);
            let end = others()
                .filter(|other| other.section == board.section)
                .max_by_key(|other| (bottom(other), right(other)));
            if let Some(end) = end {
                (board.x, board.y) = (right(end) + GAP, end.y);
            }
            if end.is_none() || others().any(|other| meet(other, &board)) {
                board.x = others().map(|other| other.x).min().unwrap_or(0);
                board.y = others()
                    .map(|other| bottom(other) + ROW_GAP)
                    .max()
                    .unwrap_or(0);
            }
            self.file.boards[index] = board;
        }
    }

    /// Everything in rows.
    pub fn tidy(&mut self) {
        let sections: Vec<&str> = self.file.sections.iter().map(|s| s.id.as_str()).collect();
        rows(&mut self.file.boards, &sections);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(id: &str, w: i32, h: i32, section: Option<&str>) -> Board {
        Board {
            id: id.into(),
            w,
            h,
            section: section.map(str::to_string),
            ..Board::default()
        }
    }

    #[test]
    fn rows_are_read_like_a_page() {
        let mut boards: Vec<_> = (0..10)
            .map(|n| board(&format!("phone-{n}"), 390, 844, None))
            .collect();
        boards.push(board("desk", 1_440, 900, Some("desk")));
        boards.push(board("empty", 390, 844, Some("states")));
        boards.push(board("lost", 390, 844, Some("no such section")));
        boards.push(board("wall", 9_000, 500, Some("states")));
        rows(&mut boards, &["desk", "states"]);
        assert!(overlaps(&boards).is_empty());
        let at = |id: &str| {
            let board = boards.iter().find(|board| board.id == id).unwrap();
            (board.x, board.y)
        };
        assert_eq!(at("phone-0"), (0, 0));
        assert_eq!(at("phone-1"), (470, 0));
        assert_eq!(at("phone-7"), (7 * 470, 0), "it ends just before the limit");
        assert_eq!(at("phone-8"), (0, 844 + ROW_GAP));
        assert_eq!(at("lost"), (2 * 470, 844 + ROW_GAP));
        // The first group took two rows, so the next one has its own.
        assert_eq!(at("desk"), (0, 2 * (844 + ROW_GAP)));
        assert_eq!(at("empty").0, 0, "its section doesn't fit beside the other");
        assert_eq!(at("wall").0, 0);
    }

    #[test]
    fn a_new_screen_moves_none_that_somebody_placed() {
        let box_ = super::super::testing::canvas();
        for name in ["a", "b"] {
            box_.file(&format!("boards/{name}.html"), name);
        }
        box_.with(|canvas| canvas.place_at("a", -4_000, 50))
            .unwrap();
        let before = box_.boards();
        box_.file("boards/c.html", "c");
        let after = box_.boards();
        assert_eq!(before[..], after[..2]);
        assert!(overlaps(&after).is_empty());
        assert_ne!(after[2].x, NOWHERE);
        box_.with(|canvas| canvas.place_at("c", 470 + 470, 0))
            .unwrap();
        box_.file("boards/d.html", "d");
        assert!(overlaps(&box_.boards()).is_empty());
    }
}
