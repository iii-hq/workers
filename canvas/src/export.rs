//! Screens as files of their own: in a folder a person chose, such as a
//! repository, or in one archive.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Res, bad, codes, disk, refuse};
use crate::folder::objects::sha256;
use crate::folder::{Canvas, MAX_FILE, rel};
use crate::held::{Held, missing};
use crate::page::walk::{Turn, Use, walk};
use crate::page::{asset, fonts};

/// What an export wrote, so that the next one knows its own files from a
/// person's.
const MARK: &str = ".canvas-export.json";
/// Everything in one archive.
const MOST: usize = 64 * 1024 * 1024;

/// A file to write: its place under the folder, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Mark {
    canvas_id: String,
    /// The sha256 of each file as it was written.
    files: BTreeMap<String, String>,
}

/// The folder of the settings: a person chose it, and it may be behind a link.
pub fn chosen(folder: &str) -> PathBuf {
    let folder = iii_worker_paths::resolve_path(folder.trim());
    // What isn't there yet is made in what is.
    let there = folder
        .ancestors()
        .find_map(|there| Some((there.canonicalize().ok()?, folder.strip_prefix(there).ok()?)));
    match there {
        Some((real, rest)) => real.join(rest),
        None => folder,
    }
}

/// The folder somebody named in a call. `~/` is the home of who runs the
/// engine. A link on the way is refused: who says yes to an export reads where
/// it goes.
pub fn folder(to: &str) -> Res<PathBuf> {
    let to = to.trim();
    let to = match to.strip_prefix("~/") {
        Some(rest) => chosen("~/").join(rest),
        None => PathBuf::from(to),
    };
    if !to.is_absolute() {
        return Err(bad("`to` is a full path, such as /home/ana/shop/screens"));
    }
    if to.components().any(|part| part == Component::ParentDir) {
        return Err(bad("`to` can't have .. in it"));
    }
    let to: PathBuf = to.components().collect();
    let above: Vec<&Path> = to.ancestors().collect();
    let link = above
        .into_iter()
        .rev()
        .find(|path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink()));
    if let Some(link) = link {
        let leads = link.canonicalize().map_or_else(
            |_| "nowhere".to_string(),
            |real| format!("to {}", real.display()),
        );
        return Err(refuse(
            codes::FORBIDDEN,
            format!(
                "{} is a link that leads {leads}, and an export follows none: say the real place",
                link.display()
            ),
        ));
    }
    Ok(to)
}

/// Writes the files. One that is there and isn't as an export left it stops
/// everything before it begins, unless `replace`. `to` has no link in it, and
/// none that is put there meanwhile is followed.
pub fn write_out(
    to: &Path,
    canvases: &Path,
    canvas_id: &str,
    items: &[Item],
    replace: bool,
) -> Res<()> {
    if to.starts_with(canvases) {
        return Err(refuse(
            codes::FORBIDDEN,
            "the canvases are there: choose another folder",
        ));
    }
    let place = |name: &str| to.join(name).display().to_string();
    let mut old = Mark::default();
    let mut theirs = Vec::new();
    if let Some(there) = Held::walk(to, false)? {
        if let Some((file, _)) = there.file(MARK).map_err(disk(MARK))? {
            let kept = serde_json::from_reader(file.take(2 * MAX_FILE));
            old = kept.unwrap_or_default();
        }
        for item in items {
            let (folder, name) = apart(&item.name);
            let Some(there) = there.down(folder, false)? else {
                continue;
            };
            match there.look(name) {
                Err(error) if missing(&error) => continue,
                Err(error) => return Err(disk(&item.name)(error)),
                Ok(_) => {}
            }
            let mut bytes = Vec::new();
            if let Some((file, _)) = there.file(name).map_err(disk(&item.name))? {
                file.take(2 * MAX_FILE)
                    .read_to_end(&mut bytes)
                    .map_err(disk(&item.name))?;
            }
            let sha = sha256(&bytes);
            if old.files.get(&item.name) != Some(&sha) && sha != sha256(&item.bytes) {
                theirs.push(item.name.as_str());
            }
        }
    }
    if !theirs.is_empty() && !replace {
        let more = if theirs.len() > 5 { ", …" } else { "" };
        theirs.truncate(5);
        return Err(refuse(
            codes::CHANGED,
            format!(
                "{}: somebody wrote or changed {}{more} there. `replace: true` writes over them",
                to.display(),
                theirs.join(", ")
            ),
        ));
    }
    let mut files = match old.canvas_id == canvas_id {
        true => old.files,
        false => BTreeMap::new(),
    };
    let gone = || refuse(codes::DISK, format!("{} went away", to.display()));
    let there = Held::walk(to, true)?.ok_or_else(gone)?;
    for item in items {
        let (folder, name) = apart(&item.name);
        let folder = there.down(folder, true)?.ok_or_else(gone)?;
        folder
            .put(name, &item.bytes, false)
            .map_err(disk(&place(&item.name)))?;
        files.insert(item.name.clone(), sha256(&item.bytes));
    }
    let new = Mark {
        canvas_id: canvas_id.to_string(),
        files,
    };
    let json = serde_json::to_vec_pretty(&new).expect("a list of files is plain JSON");
    there.put(MARK, &json, false).map_err(disk(MARK))?;
    Ok(())
}

/// A file's folder and its name.
fn apart(name: &str) -> (&str, &str) {
    name.rsplit_once('/').unwrap_or(("", name))
}

pub fn zip(items: &[Item]) -> Res<Vec<u8>> {
    let whole: usize = items.iter().map(|item| item.bytes.len()).sum();
    if whole > MOST {
        return Err(refuse(
            codes::TOO_BIG,
            "these screens are over 64 MB: export fewer at once",
        ));
    }
    let broken = |error: zip::result::ZipError| refuse(codes::DISK, error.to_string());
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    // No date: the same screens are the same archive.
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for item in items {
        archive.start_file(&item.name, options).map_err(broken)?;
        archive
            .write_all(&item.bytes)
            .map_err(disk("the archive"))?;
    }
    Ok(archive.finish().map_err(broken)?.into_inner())
}

impl Canvas<'_> {
    /// A screen as it is in the canvas: its page beside the files it uses.
    pub fn as_files(&self, id: &str) -> Res<Vec<Item>> {
        let board = self.board(id)?;
        let version = self.version(board.version.as_deref().unwrap_or_default())?;
        let bytes = self.bytes(version.source.sha())?;
        if board.is_picture() {
            let file = board.file.as_deref().unwrap_or(id);
            let name = format!("boards/{file}");
            return Ok(vec![Item { name, bytes }]);
        }
        let page = String::from_utf8_lossy(&bytes).into_owned();
        // The page is one folder down from the files it uses.
        let (page, _) = walk(&page, &mut |_: Use, address| {
            let inside = address.trim_start_matches("./").trim_start_matches('/');
            match asset("", address) {
                Some(_) if !address.starts_with("../") => Turn::Address(format!("../{inside}")),
                _ => Turn::Keep,
            }
        })?;
        let mut items = vec![Item {
            name: format!("boards/{id}.html"),
            bytes: page.into_bytes(),
        }];
        for (place, sha) in &version.assets {
            // Google still serves its own.
            if !place.starts_with(fonts::FOLDER) {
                items.push(Item {
                    name: place.clone(),
                    bytes: self.bytes(sha)?,
                });
            }
        }
        Ok(items)
    }

    /// A screen as one file that needs no other.
    pub fn as_one_file(&self, id: &str) -> Res<Item> {
        let board = self.board(id)?;
        let version = self.version(board.version.as_deref().unwrap_or_default())?;
        if board.is_picture() {
            let ext = board.file.as_deref().and_then(|file| file.rsplit_once('.'));
            return Ok(Item {
                name: format!("{id}.{}", ext.map_or("png", |(_, ext)| ext)),
                bytes: self.bytes(version.source.sha())?,
            });
        }
        Ok(Item {
            name: format!("{id}.html"),
            bytes: self.whole(&version)?.html.into_bytes(),
        })
    }

    /// Keeps an archive for the iii app to fetch. Its name is its content.
    pub fn keep_export(&self, bytes: &[u8]) -> Res<String> {
        let name = format!("{}.zip", &sha256(bytes)[..16]);
        self.dir.write(&rel(&format!("exports/{name}")), bytes)?;
        Ok(name)
    }

    pub fn exported(&self, name: &str) -> Res<Vec<u8>> {
        let gone = || crate::error::not_found("this export isn't kept any more: export it again");
        let stem = name.strip_suffix(".zip").ok_or_else(gone)?;
        if stem.len() != 16 || !stem.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(gone());
        }
        let read = self
            .dir
            .read(&rel(&format!("exports/{name}")), MOST as u64)?;
        read.map(|(bytes, _)| bytes).ok_or_else(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::testing::canvas;
    use crate::page::kind::tests::png;

    fn item(name: &str, bytes: &str) -> Item {
        Item {
            name: name.into(),
            bytes: bytes.into(),
        }
    }

    #[test]
    fn a_folder_gets_the_screens_with_what_they_use() {
        let box_ = canvas();
        box_.file("assets/mug.png", png(4, 4));
        box_.file("assets/unused.png", png(8, 8));
        box_.draw("cart", "<img src=assets/mug.png><img src='../assets/mug.png'><img src=./assets/mug.png><a href=pay.html>");
        box_.file("boards/poster.png", png(9, 9));
        let items =
            box_.with(|canvas| Ok([canvas.as_files("cart")?, canvas.as_files("poster")?].concat()));
        let items = items.unwrap();
        let names: Vec<_> = items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(
            names,
            ["boards/cart.html", "assets/mug.png", "boards/poster.png"]
        );
        let page = String::from_utf8_lossy(&items[0].bytes);
        assert_eq!(page.matches("\"../assets/mug.png\"").count(), 2, "{page}");
        assert!(
            page.contains("'../assets/mug.png'") && page.contains("href=pay.html"),
            "{page}"
        );
        let one = box_.with(|canvas| canvas.as_one_file("cart")).unwrap();
        assert!(!String::from_utf8_lossy(&one.bytes).contains("assets/"));
    }

    #[test]
    fn nothing_a_person_wrote_is_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let (to, away) = (folder.join("new/screens"), folder.join("canvas"));
        let read = |name: &str| std::fs::read_to_string(to.join(name)).unwrap();
        write_out(
            &to,
            &away,
            "c",
            &[item("boards/a.html", "1"), item("b.md", "1")],
            false,
        )
        .unwrap();
        write_out(&to, &away, "c", &[item("boards/a.html", "2")], false).unwrap();
        assert_eq!(read("boards/a.html"), "2", "its own files it changes");
        write_out(&to, &away, "c", &[item("b.md", "2")], false).unwrap();
        std::fs::write(to.join("boards/a.html"), "mine").unwrap();
        std::fs::write(to.join("c.md"), "mine").unwrap();
        let both = [
            item("b.md", "3"),
            item("boards/a.html", "3"),
            item("c.md", "3"),
        ];
        let refused = write_out(&to, &away, "c", &both, false).unwrap_err();
        assert_eq!(refused.code, codes::CHANGED);
        assert!(refused.message.contains("boards/a.html, c.md"), "{refused}");
        assert_eq!(read("b.md"), "2", "none was");
        write_out(&to, &away, "c", &both, true).unwrap();
        assert_eq!(read("c.md"), "3");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_way_is_never_followed() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let (to, away) = (root.join("to"), root.join("canvas"));
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir(&to).unwrap();
        let secret = root.join("home/a.html");
        std::fs::write(&secret, "keep").unwrap();
        // The file itself: it is somebody's, and with a yes the link goes.
        symlink(&secret, to.join("a.html")).unwrap();
        let page = [item("a.html", "x")];
        let refused = write_out(&to, &away, "c", &page, false).unwrap_err();
        assert_eq!(refused.code, codes::CHANGED);
        write_out(&to, &away, "c", &page, true).unwrap();
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(to.join("a.html")).unwrap(), "x");
        // A folder in it, whoever said yes.
        symlink(root.join("home"), to.join("boards")).unwrap();
        let deep = [item("boards/b.html", "x")];
        for replace in [false, true] {
            let refused = write_out(&to, &away, "c", &deep, replace).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        assert!(!root.join("home/b.html").exists());
        // The folder, or one above it, that became a link since it was looked at.
        symlink(root.join("home"), root.join("later")).unwrap();
        for late in ["later", "later/screens"] {
            let refused = write_out(&root.join(late), &away, "c", &page, true).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        assert!(!root.join("home/screens").exists());
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "keep");
    }

    #[test]
    fn a_folder_is_a_full_path_away_from_the_canvases() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let canvases = root.join("canvas");
        std::fs::create_dir(&canvases).unwrap();
        let of = |to: &str| folder(to).map_err(|refusal| refusal.code);
        assert_eq!(of("screens"), Err(codes::BAD_REQUEST));
        assert_eq!(of("/tmp/../etc"), Err(codes::BAD_REQUEST));
        let new = root.join("new/x");
        assert_eq!(of(&format!("{}/", new.display())), Ok(new));
        for inside in [canvases.clone(), canvases.join("x/y")] {
            let refused = write_out(&inside, &canvases, "c", &[item("a", "x")], true).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&canvases, root.join("link")).unwrap();
            let refused = folder(&format!("{}/link/x", root.display())).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
            let real = format!("leads to {}", canvases.display());
            assert!(refused.message.contains(&real), "{refused}");
            // The settings are a person's: theirs may be behind one.
            let chosen = chosen(&format!("{}/link/new/x", root.display()));
            assert_eq!(chosen, canvases.join("new/x"));
        }
    }

    #[test]
    fn an_archive_is_its_content() {
        let items = [item("a.html", "<p>1"), item("agreed.md", "- x")];
        let bytes = zip(&items).unwrap();
        assert_eq!(bytes, zip(&items).unwrap());
        assert!(bytes.starts_with(b"PK"));
        let box_ = canvas();
        let name = box_.with(|canvas| canvas.keep_export(&bytes)).unwrap();
        assert_eq!(box_.with(|canvas| canvas.exported(&name)).unwrap(), bytes);
        for no in [
            "",
            "../canvas.json",
            "x.zip",
            "0000000000000000.zip",
            "canvas.json",
        ] {
            let refused = box_.with(|canvas| canvas.exported(no)).unwrap_err();
            assert_eq!(refused.code, codes::NOT_FOUND, "{no}");
        }
    }
}
