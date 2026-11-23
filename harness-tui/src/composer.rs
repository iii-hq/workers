//! The message editor: a multi-line buffer and a cursor, edited with the
//! keys a shell line editor uses.

use unicode_width::UnicodeWidthChar;

#[derive(Debug, Default, Clone)]
pub struct Composer {
    chars: Vec<char>,
    cursor: usize,
}

impl Composer {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    #[cfg(test)]
    fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Pasted text: carriage returns become newlines, tabs four spaces.
    pub fn insert_str(&mut self, text: &str) {
        let normalized = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    ");
        for c in normalized.chars() {
            self.insert(c);
        }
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

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    fn line_start(&self, at: usize) -> usize {
        self.chars[..at]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.chars[at..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(self.chars.len(), |i| at + i)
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

    pub fn word_left(&mut self) {
        while self.cursor > 0 && self.chars[self.cursor - 1].is_whitespace() {
            self.cursor -= 1;
        }
        while self.cursor > 0 && !self.chars[self.cursor - 1].is_whitespace() {
            self.cursor -= 1;
        }
    }

    pub fn word_right(&mut self) {
        let len = self.chars.len();
        while self.cursor < len && self.chars[self.cursor].is_whitespace() {
            self.cursor += 1;
        }
        while self.cursor < len && !self.chars[self.cursor].is_whitespace() {
            self.cursor += 1;
        }
    }

    pub fn delete_word_back(&mut self) {
        let end = self.cursor;
        self.word_left();
        self.chars.drain(self.cursor..end);
    }

    pub fn delete_to_line_start(&mut self) {
        let start = self.line_start(self.cursor);
        self.chars.drain(start..self.cursor);
        self.cursor = start;
    }

    pub fn delete_to_line_end(&mut self) {
        let end = self.line_end(self.cursor);
        self.chars.drain(self.cursor..end);
    }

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
        self.cursor = start;
        for c in with.chars() {
            self.insert(c);
        }
    }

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
        (lines, cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_and_down_keep_the_column() {
        let mut composer = Composer::default();
        composer.set("abcdef\nxy\n12345");
        composer.up();
        composer.up();
        // Moving up through the short middle line clamps the column to it.
        assert_eq!(composer.cursor(), 2);
    }

    #[test]
    fn token_finds_a_trigger_after_whitespace_only() {
        let mut composer = Composer::default();
        composer.set("see @src/ma");
        assert_eq!(composer.token('@'), Some((4, "src/ma".to_string())));
        composer.set("mail@host");
        assert_eq!(composer.token('@'), None);
    }

    #[test]
    fn layout_wraps_and_places_the_cursor() {
        let mut composer = Composer::default();
        composer.set("abcdefgh");
        let (lines, cursor) = composer.layout(5);
        assert_eq!(
            (lines, cursor),
            (vec!["abcde".to_string(), "fgh".to_string()], (1, 3))
        );
    }

    #[test]
    fn delete_word_back_removes_the_previous_word() {
        let mut composer = Composer::default();
        composer.set("hello big world");
        composer.delete_word_back();
        assert_eq!(composer.text(), "hello big ");
    }
}
