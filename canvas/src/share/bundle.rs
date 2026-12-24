//! What a package has in it: a list of files with their sizes, and then their
//! bytes, one after the other. There is no name in it but the few that a
//! canvas needs, nothing is compressed, and nothing can be a link.

use std::io::{Read, Seek, SeekFrom};

use serde::{Deserialize, Serialize};

use super::wrong;
use crate::error::{Res, disk};
use crate::folder::objects::is_sha;
use crate::folder::{MAX_AGREED, MAX_FILE, MAX_JSON, rounds};

/// What is written now. A later one isn't read.
const FORMAT: u32 = 1;
/// Rounds of one canvas, far past what any has.
const MOST_ROUNDS: u32 = 100_000;

/// A file of a package, in the order they come in it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    /// `canvas.json`: what the canvas is now.
    Canvas,
    /// `agreed.md`.
    Agreed,
    /// `rounds/004.json`.
    Round(u32),
    /// `objects/<sha256>`: a page, a picture, or a version of a screen.
    Object(String),
}

impl Entry {
    pub fn name(&self) -> String {
        match self {
            Self::Canvas => "canvas.json".to_string(),
            Self::Agreed => "agreed.md".to_string(),
            Self::Round(n) => rounds::place(*n).to_string(),
            Self::Object(sha) => format!("objects/{sha}"),
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "canvas.json" => Some(Self::Canvas),
            "agreed.md" => Some(Self::Agreed),
            name => match name.split_once('/')? {
                ("rounds", name) => rounds::number(name)
                    .filter(|n| (1..=MOST_ROUNDS).contains(n))
                    .map(Self::Round),
                ("objects", sha) => is_sha(sha).then(|| Self::Object(sha.to_string())),
                _ => None,
            },
        }
    }

    /// Bytes it may have.
    pub fn most(&self) -> u64 {
        match self {
            Self::Canvas | Self::Round(_) => MAX_JSON,
            Self::Agreed => MAX_AGREED,
            Self::Object(_) => MAX_FILE,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    format: u32,
    files: Vec<(String, u64)>,
}

/// The beginning of a package: how long the list is, and the list.
pub fn index(files: &[(Entry, u64)]) -> Vec<u8> {
    let files = files.iter().map(|(entry, size)| (entry.name(), *size));
    let index = Index {
        format: FORMAT,
        files: files.collect(),
    };
    let index = serde_json::to_vec(&index).expect("names and numbers");
    let size = u32::try_from(index.len()).unwrap_or(u32::MAX);
    [&size.to_be_bytes()[..], &index].concat()
}

/// The files of a package that was opened.
pub struct Bundle<R> {
    from: R,
    /// Each with where it begins and how long it is.
    files: Vec<(Entry, u64, u64)>,
}

impl<R: Read + Seek> Bundle<R> {
    /// The list, checked against the `size` of all there is.
    pub fn read(mut from: R, size: u64) -> Res<Self> {
        let short = |_| wrong("its list of files is cut");
        let mut long = [0; 4];
        from.read_exact(&mut long).map_err(short)?;
        let long = u64::from(u32::from_be_bytes(long));
        if long > MAX_JSON || long + 4 > size {
            return Err(wrong("its list of files is longer than it can be"));
        }
        let mut list = vec![0; long as usize];
        from.read_exact(&mut list).map_err(short)?;

        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let unread = |error| wrong(format!("its list of files can't be read ({error})"));
        let Format { format } = serde_json::from_slice(&list).map_err(unread)?;
        if format != FORMAT {
            return Err(wrong(format!(
                "it was made by a later version of the canvas worker (format {format}). Update this one"
            )));
        }
        let index: Index = serde_json::from_slice(&list).map_err(unread)?;
        let mut at = 4 + long;
        let mut files: Vec<(Entry, u64, u64)> = Vec::with_capacity(index.files.len());
        for (name, long) in index.files {
            let shown: String = name.chars().take(80).collect();
            let entry = Entry::parse(&name)
                .ok_or_else(|| wrong(format!("{shown:?} is no file of a canvas")))?;
            if files.last().is_some_and(|(last, ..)| *last >= entry) {
                return Err(wrong(format!("{shown:?} is twice in it, or out of order")));
            }
            if long > entry.most() {
                return Err(wrong(format!("{shown:?} is over {} bytes", entry.most())));
            }
            files.push((entry, at, long));
            at += long;
        }
        if at != size {
            return Err(wrong("its files don't have the sizes it says"));
        }
        if !matches!(files.first(), Some((Entry::Canvas, ..))) {
            return Err(wrong("there is no canvas in it"));
        }
        Ok(Self { from, files })
    }

    pub fn files(&self) -> Vec<Entry> {
        let files = self.files.iter();
        files.map(|(entry, ..)| entry.clone()).collect()
    }

    /// The bytes of one. `None` when it has none of that name.
    pub fn bytes(&mut self, entry: &Entry) -> Res<Option<Vec<u8>>> {
        let found = self.files.binary_search_by(|(other, ..)| other.cmp(entry));
        let Ok(index) = found else { return Ok(None) };
        let (_, at, long) = self.files[index];
        let mut bytes = vec![0; long as usize];
        let read = self.from.seek(SeekFrom::Start(at));
        let read = read.and_then(|_| self.from.read_exact(&mut bytes));
        read.map_err(disk("what arrived"))?;
        Ok(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn bundle(list: &str, content: &str) -> Res<Bundle<Cursor<Vec<u8>>>> {
        let size = (list.len() as u32).to_be_bytes();
        let bytes = [&size[..], list.as_bytes(), content.as_bytes()].concat();
        let size = bytes.len() as u64;
        Bundle::read(Cursor::new(bytes), size)
    }

    fn why(files: &str, content: &str) -> String {
        let list = format!(r#"{{"format":1,"files":[{files}]}}"#);
        match bundle(&list, content) {
            Ok(_) => "taken".to_string(),
            Err(refusal) => refusal.message,
        }
    }

    #[test]
    fn what_is_written_is_what_is_read() {
        let sha = "a".repeat(64);
        let files = [
            (Entry::Canvas, 2),
            (Entry::Agreed, 3),
            (Entry::Round(7), 0),
            (Entry::Round(1_000), 1),
            (Entry::Object(sha.clone()), 4),
        ];
        let bytes = [&index(&files)[..], b"{}abcxPage"].concat();
        let size = bytes.len() as u64;
        let mut read = Bundle::read(Cursor::new(bytes), size).unwrap();
        assert_eq!(read.files(), files.map(|(entry, _)| entry));
        let mut of = |entry| read.bytes(&entry).unwrap().map(String::from_utf8);
        assert_eq!(of(Entry::Object(sha)).unwrap().unwrap(), "Page");
        assert_eq!(of(Entry::Canvas).unwrap().unwrap(), "{}");
        assert_eq!(of(Entry::Round(7)).unwrap().unwrap(), "");
        assert_eq!(of(Entry::Agreed).unwrap().unwrap(), "abc");
        assert!(of(Entry::Round(8)).is_none());
    }

    #[test]
    fn a_name_that_is_no_file_of_a_canvas_is_refused() {
        let sha = "a".repeat(64);
        assert_eq!(why(r#"["canvas.json",2]"#, "{}"), "taken");
        for name in [
            "../canvas.json",
            "/etc/passwd",
            "./agreed.md",
            "agreed.md/",
            "boards/cart.html",
            "assets/mug.png",
            "rounds/../../x.json",
            "rounds/4.json",
            "rounds/000.json",
            "rounds/0004.json",
            "rounds/100001.json",
            "rounds/4294967295.json",
            "rounds/-04.json",
            "rounds\\\\004.json",
            "objects/../../../etc/passwd",
            "objects/",
            &format!("objects/{}", &sha[1..]),
            &format!("objects/{}", sha.to_uppercase()),
            &format!("objects/{}/{}", &sha[..2], &sha[2..]),
            &format!("shots/{sha}-320.png"),
            "canvas.json\\u0000",
            "CANVAS.JSON",
            "",
        ] {
            let said = why(&format!(r#"["canvas.json",2],["{name}",0]"#), "{}");
            assert!(said.contains("is no file of a canvas"), "{name}: {said}");
        }
    }

    #[test]
    fn a_list_that_lies_is_refused() {
        let canvas = r#"["canvas.json",2]"#;
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let twice = format!(r#"{canvas},["objects/{a}",1],["objects/{a}",1]"#);
        assert!(why(&twice, "{}xx").contains("twice"));
        let order = format!(r#"{canvas},["objects/{b}",1],["objects/{a}",1]"#);
        assert!(why(&order, "{}xx").contains("out of order"));
        assert!(why(&format!(r#"{canvas},["rounds/001.json",9]"#), "{}xx").contains("sizes"));
        assert!(why(canvas, "{}xx").contains("sizes"));
        assert!(why("", "").contains("no canvas"));
        assert!(why(r#"["agreed.md",0]"#, "").contains("no canvas"));
        let huge = format!(r#"{canvas},["objects/{a}",{}]"#, u64::MAX);
        assert!(why(&huge, "{}").contains("is over 8388608 bytes"));
        let many = format!(r#"{canvas},["agreed.md",20001]"#);
        assert!(why(&many, "{}").contains("is over 20000 bytes"));
        assert!(why(r#"["canvas.json",-1]"#, "").contains("can't be read"));
        // How long the list itself is.
        let cut = |bytes: &[u8]| {
            let size = bytes.len() as u64;
            let read = Bundle::read(Cursor::new(bytes.to_vec()), size);
            read.err().unwrap().message
        };
        assert!(cut(b"").contains("cut"));
        assert!(cut(b"\0\0\0").contains("cut"));
        assert!(cut(b"\0\0\0\x09{}").contains("longer than it can be"));
        assert!(cut(b"\xff\xff\xff\xff{}").contains("longer than it can be"));
    }

    #[test]
    fn a_later_format_says_so() {
        let later = bundle(r#"{"format":2,"files":{"new":"shape"}}"#, "");
        let said = later.err().unwrap().message;
        assert!(said.contains("Update this one"), "{said}");
        assert!(bundle("[]", "").is_err());
    }
}
