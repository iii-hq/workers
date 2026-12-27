//! Pages and pictures that are on this machine already.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::error::{Refusal, Res, bad, codes, not_found, refuse};
use crate::folder::MAX_FILE;
use crate::held::{Held, Kind};
use crate::page::kind;

/// What a file somebody named is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// A screen: a page or a picture.
    Screen,
    /// What a page uses.
    Asset,
}

/// From where on this machine a caller may take files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// The person, who can read all of it anyway.
    All,
    /// A conversation that is held to folders: what is in every one of them.
    Held(Vec<PathBuf>),
    /// A conversation that is held to none, or that nobody knows: only the
    /// canvas's own folder. The whole disk would be too much to give to who
    /// can't be told apart.
    Canvas(PathBuf),
}

impl Reach {
    fn folders(&self) -> &[PathBuf] {
        match self {
            Self::All => &[],
            Self::Held(folders) => folders,
            Self::Canvas(folder) => std::slice::from_ref(folder),
        }
    }

    fn refuses(&self, place: &str, folder: &Path) -> Refusal {
        match self {
            Self::Canvas(root) => refuse(
                codes::FORBIDDEN,
                format!(
                    "{place} is outside the canvas's folder, and this conversation is held to no folder of its own. \
                     Send the bytes (`html`, `image`, or `data` of an asset), or put the file in {}, in `boards/` or \
                     `assets/`: the canvas takes in by itself what is there",
                    root.display()
                ),
            ),
            _ => outside(place, folder, "use a file in it, or send the bytes"),
        }
    }
}

/// A file somebody named on this machine. It becomes part of the canvas, which
/// anybody who opens it can read: only what a screen is made of is taken, and
/// an agent gets nothing from outside of its reach.
pub fn from_path(path: &str, what: For, reach: &Reach) -> Res<Vec<u8>> {
    let short: String = path.chars().take(200).collect();
    let cant = |why: &str| -> Refusal { refuse(codes::UNSUPPORTED, format!("{short}: {why}")) };
    let place = Path::new(path);
    if !place.is_absolute() {
        return Err(bad("`path` is a full path, from the root of the disk"));
    }
    let climbs = place.components().any(|part| part == Component::ParentDir);
    // Where it really is, once every link is followed.
    let real = place.canonicalize();
    for folder in reach.folders() {
        let inside = match &real {
            Ok(real) => folder
                .canonicalize()
                .is_ok_and(|folder| real.starts_with(folder)),
            // Outside, what isn't there says the same as what is, also at the
            // end of a link.
            Err(_) => place.starts_with(folder) && !climbs && !has_link(folder, place),
        };
        if !inside {
            return Err(reach.refuses(&short, folder));
        }
    }
    let real = real.map_err(|error| not_found(format!("{short}: {error}")))?;
    let (Some(folder), Some(name)) = (real.parent(), real.file_name()) else {
        return Err(cant("this is no file"));
    };
    // That place has no link in it, and none that is put there from now on is
    // followed: what is opened is what was judged.
    let gone = || cant("it was moved while it was being read");
    let folder = Held::walk(folder, false)?.ok_or_else(gone)?;
    let (file, look) = folder
        .open(name)
        .map_err(|error| cant(&error.to_string()))?;
    if look.kind != Kind::File {
        return Err(cant("this is no file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| cant(&error.to_string()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(refuse(codes::TOO_BIG, "a file has at most 8 MB"));
    }
    let taken = kind::picture(&bytes).is_some()
        || match what {
            For::Screen => std::str::from_utf8(&bytes).is_ok_and(kind::is_page),
            For::Asset => is_of_pages(&real, &bytes),
        };
    if !taken {
        return Err(cant(match what {
            For::Screen => "this is no HTML page, PNG, JPEG, WebP or GIF",
            For::Asset => {
                "from the disk come CSS, JavaScript, JSON, SVG, WOFF2, WOFF, TTF, OTF, PNG, JPEG, WebP and GIF, \
                 and no JSON of a hidden folder: send the bytes of anything else in `data`"
            }
        }));
    }
    Ok(bytes)
}

/// Whether there is a link on the way from `folder` to `place`.
fn has_link(folder: &Path, place: &Path) -> bool {
    let is_link = |part: &Path| part.symlink_metadata().is_ok_and(|meta| meta.is_symlink());
    let on_the_way = place.ancestors().take_while(|part| *part != folder);
    on_the_way.into_iter().any(is_link)
}

/// Whether a file is one of those a page is made with: its own name says so,
/// and so do its bytes. A name can't make a key of a file.
fn is_of_pages(real: &Path, bytes: &[u8]) -> bool {
    let ext = real.extension().and_then(|ext| ext.to_str());
    let ext = ext.unwrap_or_default().to_ascii_lowercase();
    let starts = |marks: &[&[u8]]| marks.iter().any(|mark| bytes.starts_with(mark));
    let text = || {
        std::str::from_utf8(bytes)
            .ok()
            .filter(|text| !text.contains('\0'))
    };
    // Programs keep their settings, and what opens doors, in those.
    let hidden = || {
        let mut names = real.components().map(|part| part.as_os_str());
        names.any(|name| name.as_encoded_bytes().starts_with(b"."))
    };
    match ext.as_str() {
        "css" | "js" | "mjs" => text().is_some(),
        "svg" => text().is_some_and(|text| text.contains("<svg")),
        "json" => !hidden() && serde_json::from_slice::<serde_json::Value>(bytes).is_ok(),
        "woff2" => starts(&[b"wOF2"]),
        "woff" => starts(&[b"wOFF"]),
        "ttf" | "otf" => starts(&[b"\0\x01\0\0", b"OTTO", b"true"]),
        _ => false,
    }
}

/// An agent asked for a place it may not reach.
pub fn outside(place: &str, folder: &Path, instead: &str) -> Refusal {
    refuse(
        codes::FORBIDDEN,
        format!(
            "{place} is outside {}, the folder this conversation is held to: {instead}",
            folder.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::kind::tests::png;

    fn file(folder: &Path, name: &str, bytes: &[u8]) -> String {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path.display().to_string()
    }

    #[test]
    fn only_pages_and_pictures_come_from_the_disk() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| file(folder.path(), name, bytes);
        let take = |path: &str, what| from_path(path, what, &Reach::All);
        assert!(take(&file("a.html", b"<p>x"), For::Screen).is_ok());
        assert!(take(&file("a", &png(4, 4)), For::Asset).is_ok());
        let code = |path: &str, what| take(path, what).unwrap_err().code;
        for (path, what) in [
            (file("a.html", b"<p>x"), For::Asset),
            (file("id.html", b"-----BEGIN KEY-----"), For::Screen),
            (file("a.css", b"p{}"), For::Screen),
            ("/dev/zero".to_string(), For::Asset),
            (folder.path().display().to_string(), For::Screen),
        ] {
            assert_eq!(code(&path, what), codes::UNSUPPORTED, "{path}");
        }
        assert_eq!(code("a.html", For::Screen), codes::BAD_REQUEST);
        assert_eq!(code("/no/such/file", For::Screen), codes::NOT_FOUND);
    }

    #[test]
    fn what_a_page_uses_is_told_by_its_name_and_its_bytes() {
        let folder = tempfile::Builder::new().prefix("canvas").tempdir().unwrap();
        let code = |name: &str, bytes: &[u8]| {
            let path = file(folder.path(), name, bytes);
            from_path(&path, For::Asset, &Reach::All).map_err(|refusal| refusal.code)
        };
        for (name, bytes) in [
            ("ui.css", &b"p { color: red }"[..]),
            ("Tide.JS", b"let a = 1"),
            ("tides.json", b"[1, 2]"),
            ("logo.svg", b"<?xml version='1.0'?><svg/>"),
            ("a.woff2", b"wOF2..."),
            ("a.woff", b"wOFF..."),
            ("a.ttf", b"\0\x01\0\0..."),
            ("a.otf", b"OTTO..."),
        ] {
            assert!(code(name, bytes).is_ok(), "{name}");
        }
        for (name, bytes) in [
            ("id_rsa", &b"-----BEGIN KEY-----"[..]),
            ("ui.css.bak", b"p {}"),
            ("b.css", b"\0\0"),
            ("b.json", b"KEY=1"),
            ("b.svg", b"<key>1</key>"),
            ("b.woff2", b"KEY=1"),
            (".env", b"KEY=1"),
            (".claude.json", b"{}"),
            (".config/shop/keys.json", b"{}"),
        ] {
            assert_eq!(code(name, bytes), Err(codes::UNSUPPORTED), "{name}");
        }
        // It is the file's own name that counts, not the one of a link to it.
        #[cfg(unix)]
        {
            let link = folder.path().join("nice.json");
            std::os::unix::fs::symlink(folder.path().join(".claude.json"), &link).unwrap();
            let refused = from_path(&link.display().to_string(), For::Asset, &Reach::All);
            assert_eq!(refused.unwrap_err().code, codes::UNSUPPORTED);
        }
    }

    #[test]
    fn an_agent_held_to_a_folder_reads_nothing_outside() {
        let disk = tempfile::tempdir().unwrap();
        let shop = disk.path().join("shop");
        let inside = file(&shop, "img/mug.png", &png(4, 4));
        let outside = file(disk.path(), "shop-2/plan.png", &png(4, 4));
        let read = |path: &str| {
            from_path(path, For::Asset, &Reach::Held(vec![shop.clone()]))
                .map_err(|refusal| refusal.code)
        };
        assert!(read(&inside).is_ok());
        assert_eq!(read(&outside), Err(codes::FORBIDDEN));
        let climbs = shop.join("img/../../shop-2/plan.png");
        assert_eq!(read(&climbs.display().to_string()), Err(codes::FORBIDDEN));
        // What isn't there says the same as what is.
        let nothing = disk.path().join("shop-2/none.png");
        assert_eq!(read(&nothing.display().to_string()), Err(codes::FORBIDDEN));
        let typo = shop.join("img/none.png");
        assert_eq!(read(&typo.display().to_string()), Err(codes::NOT_FOUND));
        let climbs = shop.join("../shop-2/none.png");
        assert_eq!(read(&climbs.display().to_string()), Err(codes::FORBIDDEN));
        #[cfg(unix)]
        {
            let link = shop.join("img/link.png");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert_eq!(read(&link.display().to_string()), Err(codes::FORBIDDEN));
        }
        // Whether the end of a link is there is nobody's to know: the words are
        // the same too, of a file and through a folder.
        #[cfg(unix)]
        for reach in [Reach::Held(vec![shop.clone()]), Reach::Canvas(shop.clone())] {
            let link = shop.join("img/there.png");
            let folder = shop.join("other");
            let refused = |path: &Path| {
                let path = path.display().to_string();
                let refusal = from_path(&path, For::Asset, &reach).unwrap_err();
                (refusal.code, refusal.message)
            };
            let mut said = Vec::new();
            for to in ["plan.png", "none.png"] {
                let _ = (std::fs::remove_file(&link), std::fs::remove_file(&folder));
                std::os::unix::fs::symlink(disk.path().join("shop-2").join(to), &link).unwrap();
                std::os::unix::fs::symlink(disk.path().join("shop-2"), &folder).unwrap();
                let through = refused(&folder.join(to));
                said.push((refused(&link), through.0, through.1.replace(to, "")));
            }
            assert_eq!(said[0], said[1]);
            assert_eq!(said[0].0.0, codes::FORBIDDEN);
        }
        // The folder itself can be named through a link, as /tmp is on a Mac.
        #[cfg(unix)]
        {
            let link = disk.path().join("here");
            std::os::unix::fs::symlink(&shop, &link).unwrap();
            assert!(from_path(&inside, For::Asset, &Reach::Held(vec![link])).is_ok());
        }
        // A folder that is gone holds nothing.
        let gone = disk.path().join("gone");
        assert_eq!(
            from_path(&inside, For::Asset, &Reach::Held(vec![gone]))
                .unwrap_err()
                .code,
            codes::FORBIDDEN
        );
    }

    #[test]
    fn who_is_held_to_nothing_reads_the_canvas_and_no_more() {
        let disk = tempfile::tempdir().unwrap();
        let canvas = disk.path().join("canvas/checkout-1");
        let own = file(&canvas, "assets/mug.png", &png(4, 4));
        let page = file(disk.path(), "shop/plan.html", b"<p>Plan");
        let reach = Reach::Canvas(canvas.clone());
        assert!(from_path(&own, For::Asset, &reach).is_ok());
        let other = file(disk.path(), "canvas/checkout-2/a.png", &png(4, 4));
        let climbs = canvas.join("../../shop/plan.html").display().to_string();
        let nothing = disk.path().join("none.html").display().to_string();
        for path in [&page, &other, &climbs, &nothing] {
            let refused = from_path(path, For::Screen, &reach).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN, "{path}");
            // The two ways on.
            for way in ["Send the bytes", "checkout-1, in `boards/` or `assets/`"] {
                assert!(refused.message.contains(way), "{refused}");
            }
        }
        #[cfg(unix)]
        {
            let link = canvas.join("boards");
            std::os::unix::fs::symlink(disk.path().join("shop"), &link).unwrap();
            let link = link.join("plan.html").display().to_string();
            let refused = from_path(&link, For::Screen, &reach).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
    }

    #[test]
    fn who_is_held_twice_reads_what_both_allow() {
        let disk = tempfile::tempdir().unwrap();
        let shop = disk.path().join("shop");
        let part = shop.join("cart");
        let deep = file(&part, "mug.png", &png(4, 4));
        let high = file(&shop, "plan.png", &png(4, 4));
        for both in [[part.clone(), shop.clone()], [shop.clone(), part.clone()]] {
            let both = Reach::Held(both.to_vec());
            assert!(from_path(&deep, For::Asset, &both).is_ok());
            let refused = from_path(&high, For::Asset, &both).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        // A folder chosen outside of the first one gives nothing at all.
        let far = disk.path().join("far");
        let other = file(&far, "mug.png", &png(4, 4));
        let refused = from_path(&other, For::Asset, &Reach::Held(vec![far, shop])).unwrap_err();
        assert_eq!(refused.code, codes::FORBIDDEN);
    }
}
