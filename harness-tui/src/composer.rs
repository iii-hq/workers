//! The message editor: a multi-line buffer and a cursor, with the motions
//! and edits the vim bindings build on, and an undo history.

use unicode_width::UnicodeWidthChar;

use crate::images::{PLACEHOLDER_MAX_CHARS, parse_placeholder};

type Snapshot = (Vec<char>, usize);

const UNDO_DEPTH: usize = 200;

#[derive(Debug, Default, Clone)]
pub struct Composer {
    chars: Vec<char>,
    cursor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

/// Vim's character classes: blanks, word characters, punctuation. A WORD
/// motion only tells blanks from everything else.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

impl Composer {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn has_text(&self, text: &str) -> bool {
        self.chars.iter().copied().eq(text.chars())
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_cursor(&mut self, at: usize) {
        self.cursor = at.min(self.chars.len());
    }

    pub fn set(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    // ------------------------------------------------------------- undo

    /// Record the current text as an undo point.
    pub fn snapshot(&mut self) {
        let state = (self.chars.clone(), self.cursor);
        if self.undo.last().is_some_and(|(chars, _)| *chars == state.0) {
            return;
        }
        self.undo.push(state);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(state) = self.undo.pop() else {
            return false;
        };
        self.redo.push((self.chars.clone(), self.cursor));
        (self.chars, self.cursor) = state;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(state) = self.redo.pop() else {
            return false;
        };
        self.undo.push((self.chars.clone(), self.cursor));
        (self.chars, self.cursor) = state;
        true
    }

    // ------------------------------------------------------------ edits

    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Pasted text at the cursor: carriage returns become newlines, tabs
    /// four spaces.
    pub fn insert_str(&mut self, text: &str) {
        let normalized = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    ");
        self.insert_at(self.cursor, &normalized);
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    /// Insert an image's placeholder at the cursor, after a space when the
    /// cursor follows a non-blank character, so it never glues onto a word.
    pub fn insert_placeholder(&mut self, placeholder: &str) {
        let glued = self
            .cursor
            .checked_sub(1)
            .and_then(|i| self.chars.get(i))
            .is_some_and(|c| !c.is_whitespace());
        if glued {
            self.insert_at(self.cursor, " ");
        }
        self.insert_at(self.cursor, placeholder);
    }

    /// Backspace in the message field. An `[Image #N]` placeholder right
    /// before the cursor goes whole: half of one names no image, and what is
    /// left would reach the model as plain text.
    pub fn erase_back(&mut self) {
        match self.placeholder_ending_at(self.cursor) {
            Some(start) => {
                self.delete_range(start, self.cursor);
            }
            None => self.backspace(),
        }
    }

    /// Delete in the message field, taking a whole placeholder right after
    /// the cursor, as `erase_back` does before it.
    pub fn erase_forward(&mut self) {
        match self.placeholder_starting_at(self.cursor) {
            Some(end) => {
                self.delete_range(self.cursor, end);
            }
            None => self.delete(),
        }
    }

    /// The start of the placeholder that ends right before `at`.
    fn placeholder_ending_at(&self, at: usize) -> Option<usize> {
        let at = at.min(self.chars.len());
        let from = at.saturating_sub(PLACEHOLDER_MAX_CHARS);
        let start = from + self.chars[from..at].iter().rposition(|&c| c == '[')?;
        let token: String = self.chars[start..at].iter().collect();
        parse_placeholder(&token).map(|_| start)
    }

    /// The end (exclusive) of the placeholder that starts at `at`.
    fn placeholder_starting_at(&self, at: usize) -> Option<usize> {
        if self.chars.get(at) != Some(&'[') {
            return None;
        }
        let end = (at + PLACEHOLDER_MAX_CHARS).min(self.chars.len());
        let close = at + self.chars[at..end].iter().position(|&c| c == ']')?;
        let token: String = self.chars[at..=close].iter().collect();
        parse_placeholder(&token).map(|_| close + 1)
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        let end = end.min(self.chars.len());
        self.chars[start.min(end)..end].iter().collect()
    }

    /// Remove `start..end` and return it; the cursor lands on `start`.
    pub fn delete_range(&mut self, start: usize, end: usize) -> String {
        let end = end.min(self.chars.len());
        let start = start.min(end);
        let removed: String = self.chars.drain(start..end).collect();
        self.cursor = start;
        removed
    }

    /// Insert `text` exactly as given at `at`, in one splice (a long paste
    /// does not shift the tail once per character); the cursor lands after
    /// it.
    pub fn insert_at(&mut self, at: usize, text: &str) {
        let at = at.min(self.chars.len());
        let before = self.chars.len();
        self.chars.splice(at..at, text.chars());
        self.cursor = at + (self.chars.len() - before);
    }

    pub fn replace_char(&mut self, c: char) {
        if let Some(slot) = self.chars.get_mut(self.cursor)
            && *slot != '\n'
        {
            *slot = c;
        }
    }

    pub fn delete_word_back(&mut self) {
        let end = self.cursor;
        let start = self.prev_word_start(end, false);
        self.chars.drain(start..end);
        self.cursor = start;
    }

    pub fn delete_to_line_start(&mut self) {
        let start = self.line_start(self.cursor);
        self.chars.drain(start..self.cursor);
        self.cursor = start;
    }

    // ---------------------------------------------------------- motions

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn line_start(&self, at: usize) -> usize {
        self.chars[..at.min(self.chars.len())]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1)
    }

    /// The index of the line's newline, or the text length on the last line.
    pub fn line_end(&self, at: usize) -> usize {
        let at = at.min(self.chars.len());
        self.chars[at..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(self.chars.len(), |i| at + i)
    }

    pub fn first_non_blank(&self, at: usize) -> usize {
        let start = self.line_start(at);
        let end = self.line_end(at);
        (start..end)
            .find(|&i| !self.chars[i].is_whitespace())
            .unwrap_or(end)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start(self.cursor);
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end(self.cursor);
    }

    pub fn on_first_line(&self) -> bool {
        self.line_start(self.cursor) == 0
    }

    pub fn on_last_line(&self) -> bool {
        self.line_end(self.cursor) == self.chars.len()
    }

    /// Normal mode never rests past the last character of a line.
    pub fn clamp_normal(&mut self) {
        let start = self.line_start(self.cursor);
        let end = self.line_end(self.cursor);
        if self.cursor >= end && end > start {
            self.cursor = end - 1;
        }
    }

    /// Move to the previous source line, keeping the column when it fits.
    pub fn up(&mut self) {
        let start = self.line_start(self.cursor);
        if start == 0 {
            return;
        }
        let column = self.cursor - start;
        let previous = self.line_start(start - 1);
        self.cursor = (previous + column).min(start - 1);
    }

    pub fn down(&mut self) {
        let end = self.line_end(self.cursor);
        if end == self.chars.len() {
            return;
        }
        let column = self.cursor - self.line_start(self.cursor);
        let next_end = self.line_end(end + 1);
        self.cursor = (end + 1 + column).min(next_end);
    }

    /// Vim `w` / `W`: the start of the next word.
    pub fn next_word_start(&self, from: usize, big: bool) -> usize {
        let n = self.chars.len();
        let mut i = from;
        if i >= n {
            return n;
        }
        let kind = class(self.chars[i], big);
        if kind != 0 {
            while i < n && class(self.chars[i], big) == kind {
                i += 1;
            }
        }
        while i < n && class(self.chars[i], big) == 0 {
            i += 1;
        }
        i
    }

    /// Vim `b` / `B`: the start of this or the previous word.
    pub fn prev_word_start(&self, from: usize, big: bool) -> usize {
        if from == 0 {
            return 0;
        }
        let mut i = from.min(self.chars.len()) - 1;
        while i > 0 && class(self.chars[i], big) == 0 {
            i -= 1;
        }
        let kind = class(self.chars[i], big);
        while i > 0 && kind != 0 && class(self.chars[i - 1], big) == kind {
            i -= 1;
        }
        i
    }

    /// Vim `e` / `E`: the last character of this or the next word.
    pub fn word_end(&self, from: usize, big: bool) -> usize {
        let n = self.chars.len();
        if n == 0 {
            return 0;
        }
        let mut i = from + 1;
        while i < n && class(self.chars[i], big) == 0 {
            i += 1;
        }
        if i >= n {
            return n - 1;
        }
        let kind = class(self.chars[i], big);
        while i + 1 < n && class(self.chars[i + 1], big) == kind {
            i += 1;
        }
        i
    }

    /// Whether `at` is the last character of its word.
    pub fn at_word_end(&self, at: usize, big: bool) -> bool {
        match (self.chars.get(at), self.chars.get(at + 1)) {
            (Some(&c), Some(&next)) => class(c, big) != class(next, big),
            (Some(_), None) => true,
            _ => false,
        }
    }

    pub fn char_at(&self, at: usize) -> Option<char> {
        self.chars.get(at).copied()
    }

    // ------------------------------------------------------ completion

    /// The word ending at the cursor when it starts with `trigger` right
    /// after a line start, whitespace or `(`: its start index and text
    /// without the trigger.
    pub fn token(&self, trigger: char) -> Option<(usize, String)> {
        let start = self.chars[..self.cursor]
            .iter()
            .rposition(|c| c.is_whitespace() || *c == '(')
            .map_or(0, |i| i + 1);
        if self.chars.get(start) != Some(&trigger) || start >= self.cursor {
            return None;
        }
        Some((start, self.chars[start + 1..self.cursor].iter().collect()))
    }

    /// Replace `start..cursor` with `with`.
    pub fn replace_token(&mut self, start: usize, with: &str) {
        self.chars.drain(start..self.cursor);
        self.insert_at(start, with);
    }

    // ---------------------------------------------------------- layout

    /// Visual lines at `width` columns, and the cursor's `(row, column)`.
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(2);
        let mut lines = vec![String::new()];
        let mut column = 0;
        let mut cursor = (0, 0);
        for (i, &c) in self.chars.iter().enumerate() {
            if i == self.cursor {
                cursor = (lines.len() - 1, column);
            }
            if c == '\n' {
                lines.push(String::new());
                column = 0;
                continue;
            }
            let w = c.width().unwrap_or(0);
            if column + w > width {
                lines.push(String::new());
                column = 0;
                if i == self.cursor {
                    cursor = (lines.len() - 1, 0);
                }
            }
            if let Some(line) = lines.last_mut() {
                line.push(c);
            }
            column += w;
        }
        if self.cursor == self.chars.len() {
            if column >= width {
                lines.push(String::new());
                column = 0;
            }
            cursor = (lines.len() - 1, column);
        }
        // On an exactly full row (before a newline, or on a zero-width
        // character that did not wrap) the column would be the box's width:
        // the drawn cursor stays inside it.
        cursor.1 = cursor.1.min(width - 1);
        (lines, cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, cursor: usize) -> Composer {
        let mut composer = Composer::default();
        composer.set(text);
        composer.set_cursor(cursor);
        composer
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut composer = at("abcdef\nxy\n12345", 15);
        composer.up();
        composer.up();
        // Moving up through the short middle line clamps the column to it.
        assert_eq!(composer.cursor(), 2);
    }

    #[test]
    fn w_stops_at_punctuation_and_words() {
        let composer = at("foo.bar baz", 0);
        let stops: Vec<usize> = [0, 3, 4, 8]
            .iter()
            .map(|&i| composer.next_word_start(i, false))
            .collect();
        assert_eq!(stops, vec![3, 4, 8, 11]);
    }

    #[test]
    fn big_word_motions_skip_punctuation() {
        let composer = at("foo.bar baz", 0);
        assert_eq!(
            (
                composer.next_word_start(0, true),
                composer.word_end(0, true),
                composer.prev_word_start(10, true)
            ),
            (8, 6, 8)
        );
    }

    #[test]
    fn b_and_e_find_word_edges() {
        let composer = at("hello big world", 0);
        assert_eq!(
            (
                composer.prev_word_start(12, false),
                composer.word_end(6, false)
            ),
            (10, 8)
        );
    }

    #[test]
    fn undo_and_redo_restore_snapshots() {
        let mut composer = at("one", 3);
        composer.snapshot();
        composer.insert_str(" two");
        composer.undo();
        let undone = composer.text();
        composer.redo();
        assert_eq!(
            (undone.as_str(), composer.text().as_str()),
            ("one", "one two")
        );
    }

    #[test]
    fn clamp_normal_keeps_the_cursor_on_a_character() {
        let mut composer = at("abc", 3);
        composer.clamp_normal();
        assert_eq!(composer.cursor(), 2);
    }

    #[test]
    fn token_finds_a_trigger_after_whitespace_only() {
        let mut composer = at("see @src/ma", 11);
        assert_eq!(composer.token('@'), Some((4, "src/ma".to_string())));
        composer.set("mail@host");
        assert_eq!(composer.token('@'), None);
    }

    #[test]
    fn layout_wraps_and_places_the_cursor() {
        let composer = at("abcdefgh", 8);
        let (lines, cursor) = composer.layout(5);
        assert_eq!(
            (lines, cursor),
            (vec!["abcde".to_string(), "fgh".to_string()], (1, 3))
        );
    }

    #[test]
    fn a_cursor_before_a_newline_stays_inside_a_full_row() {
        let composer = at("abcde\nx", 5);
        assert_eq!(composer.layout(5).1, (0, 4));
    }

    #[test]
    fn a_cursor_on_a_zero_width_character_stays_inside_a_full_row() {
        // A combining accent after a full row does not wrap.
        let composer = at("abcde\u{301}\u{301}", 6);
        assert_eq!(composer.layout(5).1, (0, 4));
    }

    #[test]
    fn insert_str_splices_at_the_cursor() {
        let mut composer = at("ad", 1);
        composer.insert_str("b\r\nc");
        assert_eq!(
            (composer.text(), composer.cursor()),
            ("ab\ncd".to_string(), 4)
        );
    }

    #[test]
    fn a_placeholder_after_a_word_gets_a_space() {
        let mut composer = at("look", 4);
        composer.insert_placeholder("[Image #1]");
        assert_eq!(
            (composer.text(), composer.cursor()),
            ("look [Image #1]".to_string(), 15)
        );
    }

    #[test]
    fn a_placeholder_after_a_blank_or_at_the_start_gets_none() {
        let mut composer = at("a ", 2);
        composer.insert_placeholder("[Image #1]");
        let mut empty = Composer::default();
        empty.insert_placeholder("[Image #2]");
        assert_eq!(
            (composer.text(), empty.text()),
            ("a [Image #1]".to_string(), "[Image #2]".to_string())
        );
    }

    #[test]
    fn erase_back_after_a_placeholder_removes_it_whole() {
        let mut composer = at("see [Image #12]", 15);
        composer.erase_back();
        assert_eq!(
            (composer.text(), composer.cursor()),
            ("see ".to_string(), 4)
        );
    }

    #[test]
    fn erase_forward_before_a_placeholder_removes_it_whole() {
        let mut composer = at("a [Image #3] b", 2);
        composer.erase_forward();
        assert_eq!(
            (composer.text(), composer.cursor()),
            ("a  b".to_string(), 2)
        );
    }

    #[test]
    fn erase_back_after_other_brackets_removes_one_character() {
        let mut composer = at("[Image #x]", 10);
        composer.erase_back();
        assert_eq!(composer.text(), "[Image #x");
    }

    #[test]
    fn erase_forward_inside_a_placeholder_removes_one_character() {
        let mut composer = at("[Image #3]", 1);
        composer.erase_forward();
        assert_eq!(composer.text(), "[mage #3]");
    }

    #[test]
    fn delete_word_back_removes_the_previous_word() {
        let mut composer = at("hello big world", 15);
        composer.delete_word_back();
        assert_eq!(composer.text(), "hello big ");
    }
}
