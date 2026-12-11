//! Just enough of a bin-v1 reader (the app's `BinV1Skim.swift`; design §5.8) for the VM to see, while a bundle
//! loads, whether it sent `ready`: it walks the entries of one message and looks at each one's code. The app
//! decodes the messages; this one only skips over values, and calls a malformed message "no".

/// The VM→host code of `ready` (design §5.3).
pub const READY: i64 = 23;

/// True when `message` is a bin-v1 array of entries and one of them is an array whose first element is `code`.
pub fn has_entry(message: &[u8], code: i64) -> bool {
    if message.first() != Some(&0xB1) {
        return false;
    }
    let mut r = Reader {
        b: message,
        at: 1,
        failed: false,
    };
    if r.byte() != 0x07 {
        return false;
    }
    let count = r.varint();
    if count > message.len() {
        return false;
    }
    for _ in 0..count {
        if r.failed {
            return false;
        }
        let start = r.at;
        if r.byte() == 0x07 && r.varint() > 0 && r.int() == Some(code) && !r.failed {
            return true;
        }
        r.at = start;
        r.skip(1);
    }
    false
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    failed: bool,
}

impl Reader<'_> {
    fn byte(&mut self) -> i32 {
        match self.b.get(self.at) {
            Some(&x) => {
                self.at += 1;
                x as i32
            }
            None => {
                self.failed = true;
                -1
            }
        }
    }

    /// An unsigned LEB128 count or length; a value that doesn't fit an i32 fails.
    fn varint(&mut self) -> usize {
        let mut v: u64 = 0;
        for k in 0..10 {
            let x = self.byte();
            if x < 0 {
                return 0;
            }
            v |= ((x & 0x7f) as u64) << (7 * k);
            if x & 0x80 == 0 {
                if v > i32::MAX as u64 {
                    self.failed = true;
                }
                return if self.failed { 0 } else { v as usize };
            }
        }
        self.failed = true;
        0
    }

    /// An integer value (0x80..0xFF or 0x03), or None for anything else.
    fn int(&mut self) -> Option<i64> {
        let t = self.byte();
        if t >= 0x80 {
            return Some((t - 0x80) as i64);
        }
        if t != 0x03 {
            return None;
        }
        let mut z: u64 = 0;
        for k in 0..10 {
            let x = self.byte();
            if x < 0 {
                return None;
            }
            z |= ((x & 0x7f) as u64) << (7 * k);
            if x & 0x80 == 0 {
                return Some(((z >> 1) as i64) ^ -((z & 1) as i64));
            }
        }
        self.failed = true;
        None
    }

    /// Skips one value; `depth` guards against a message that nests without end.
    fn skip(&mut self, depth: usize) {
        if depth > 64 {
            self.failed = true;
            return;
        }
        let t = self.byte();
        match t {
            i32::MIN..0 | 0x80.. | 0..=0x02 => {}
            0x03 => self.varint64(),
            0x04 => self.advance(8),
            0x05 => {
                let n = self.varint();
                self.advance(n)
            }
            0x06 => {
                self.varint();
            }
            0x07 | 0x08 => {
                // A claimed count can't be bigger than the bytes left: every value takes one at least.
                let mut n = self.varint() * if t == 0x08 { 2 } else { 1 };
                if n > self.b.len() - self.at.min(self.b.len()) {
                    self.failed = true;
                }
                while n > 0 && !self.failed {
                    n -= 1;
                    self.skip(depth + 1);
                }
            }
            _ => self.failed = true,
        }
    }

    fn varint64(&mut self) {
        for _ in 0..10 {
            let x = self.byte();
            if x < 0 || x & 0x80 == 0 {
                return;
            }
        }
        self.failed = true;
    }

    fn advance(&mut self, n: usize) {
        if n > self.b.len() - self.at.min(self.b.len()) {
            self.failed = true;
        } else {
            self.at += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ready_among_entries() {
        // [[1, "a"], [23, {}]]: array(2) [array(2) int 1, new string "a"], [array(2) int 23, object(0)]
        let msg = [
            0xB1,
            0x07,
            0x02,
            0x07,
            0x02,
            0x81,
            0x05,
            0x01,
            b'a',
            0x07,
            0x02,
            0x80 + 23,
            0x08,
            0x00,
        ];
        assert!(has_entry(&msg, READY));
        assert!(has_entry(&msg, 1));
        assert!(!has_entry(&msg, 2));
    }

    #[test]
    fn refuses_what_is_not_bin_v1() {
        assert!(!has_entry(&[], READY));
        assert!(!has_entry(b"[[23]]", READY));
        assert!(!has_entry(&[0xB1, 0x05], READY));
        // A count bigger than the bytes left.
        assert!(!has_entry(&[0xB1, 0x07, 0x7f, 0x07], READY));
    }
}
