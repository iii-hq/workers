//! The lines of a call that stays open, cut from its bytes as they come. What is
//! held of them is one line, and of one that is too long nothing.

/// Of one line. `data` may come with each of its letters written as `\u00e9`.
const LONGEST: usize = 128 << 10;

/// A line, or that there was one too long to be one.
pub type Line<'a> = Result<&'a [u8], TooLong>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

impl TooLong {
    pub fn why(self) -> String {
        format!("a line has at most {LONGEST} bytes")
    }
}

#[derive(Default)]
pub struct Lines {
    /// The beginning of a line whose end isn't here yet.
    begun: Vec<u8>,
    too_long: bool,
}

impl Lines {
    /// Gives each line that ends in `bytes` to `each`, without its end.
    pub fn cut<E>(
        &mut self,
        mut bytes: &[u8],
        mut each: impl FnMut(Line) -> Result<(), E>,
    ) -> Result<(), E> {
        while let Some(end) = bytes.iter().position(|byte| *byte == b'\n') {
            let (line, rest) = (&bytes[..end], &bytes[end + 1..]);
            bytes = rest;
            if self.begun.is_empty() && !self.too_long && line.len() <= LONGEST {
                each(Ok(line))?;
                continue;
            }
            self.begin(line);
            self.last(&mut each)?;
        }
        self.begin(bytes);
        Ok(())
    }

    /// Gives `each` the last line, which has no end of its own.
    pub fn last<E>(&mut self, each: impl FnOnce(Line) -> Result<(), E>) -> Result<(), E> {
        let line = std::mem::take(&mut self.begun);
        match std::mem::take(&mut self.too_long) {
            true => each(Err(TooLong)),
            false => each(Ok(&line)),
        }
    }

    fn begin(&mut self, bytes: &[u8]) {
        if self.too_long || self.begun.len() + bytes.len() > LONGEST {
            self.too_long = true;
            self.begun = Vec::new();
        } else {
            self.begun.extend_from_slice(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is cut from `bytes` as they come in pieces of `size`.
    fn cut(bytes: &[u8], size: usize) -> Vec<Result<String, TooLong>> {
        let mut lines = Lines::default();
        let mut all = Vec::new();
        let mut each = |line: Line| {
            all.push(line.map(|line| String::from_utf8(line.to_vec()).unwrap()));
            Ok::<_, ()>(())
        };
        for piece in bytes.chunks(size) {
            lines.cut(piece, &mut each).unwrap();
        }
        lines.last(&mut each).unwrap();
        all
    }

    #[test]
    fn lines_are_the_same_however_their_bytes_come() {
        let long = "x".repeat(LONGEST);
        let text = format!("one\n\ntwé\r\n{long}\n{long}x\nthree\nfour");
        let ok = |line: &str| Ok(line.to_string());
        let expected = [
            ok("one"),
            ok(""),
            ok("twé\r"),
            ok(&long),
            Err(TooLong),
            ok("three"),
            ok("four"),
        ];
        for size in [1, 2, 7, 4_096, LONGEST, text.len()] {
            assert_eq!(cut(text.as_bytes(), size), expected, "{size}");
        }
        assert_eq!(cut(b"one\n", 2), [ok("one"), ok("")]);
    }

    /// Prevents: a script that writes without an end taking the memory of the
    /// worker.
    #[test]
    fn of_a_line_without_an_end_nothing_is_held() {
        let mut lines = Lines::default();
        let piece = vec![b'x'; 64 << 10];
        let none = |_: Line| panic!("no line ended");
        for _ in 0..(100 << 20) / piece.len() {
            lines.cut::<()>(&piece, none).unwrap();
            assert!(lines.begun.capacity() <= 2 * LONGEST);
        }
        assert_eq!(lines.begun.capacity(), 0);
        let mut ended = None;
        let all = lines.cut(b"\n", |line| {
            ended = Some(line.is_err());
            Ok::<_, ()>(())
        });
        assert_eq!((all, ended), (Ok(()), Some(true)));
    }
}
