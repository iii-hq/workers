//! Pages and pictures that are on this machine already.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::error::{Refusal, Res, bad, codes, not_found, refuse};
use crate::folder::MAX_FILE;
use crate::held::{Held, Kind};
use crate::page::kind;

/// A file somebody named on this machine. It becomes part of the canvas, which
/// anybody who opens it can read: only pages and pictures are taken, and an
/// agent that is held to folders (`within`) gets nothing from outside of any.
pub fn from_path(path: &str, picture_only: bool, within: &[PathBuf]) -> Res<Vec<u8>> {
    let short: String = path.chars().take(200).collect();
    let cant = |why: &str| -> Refusal { refuse(codes::UNSUPPORTED, format!("{short}: {why}")) };
    let place = Path::new(path);
    if !place.is_absolute() {
        return Err(bad("`path` is a full path, from the root of the disk"));
    }
    let climbs = place.components().any(|part| part == Component::ParentDir);
    // Where it really is, once every link is followed.
    let real = place.canonicalize();
    for folder in within {
        let inside = match &real {
            Ok(real) => folder
                .canonicalize()
                .is_ok_and(|folder| real.starts_with(folder)),
            // Outside, what isn't there says the same as what is.
            Err(_) => place.starts_with(folder) && !climbs,
        };
        if !inside {
            return Err(outside(
                &short,
                folder,
                "use a file in it, or send the bytes",
            ));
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
    let page = || !picture_only && std::str::from_utf8(&bytes).is_ok_and(kind::is_page);
    if kind::picture(&bytes).is_none() && !page() {
        return Err(cant(match picture_only {
            true => "this is no PNG, JPEG, WebP or GIF: send the bytes of anything else in `data`",
            false => "this is no HTML page, PNG, JPEG, WebP or GIF",
        }));
    }
    Ok(bytes)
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
        let from_path = |path: &str, picture| from_path(path, picture, &[]);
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
    fn an_agent_held_to_a_folder_reads_nothing_outside() {
        let disk = tempfile::tempdir().unwrap();
        let shop = disk.path().join("shop");
        let inside = file(&shop, "img/mug.png", &png(4, 4));
        let outside = file(disk.path(), "shop-2/plan.png", &png(4, 4));
        let read = |path: &str| {
            from_path(path, true, std::slice::from_ref(&shop)).map_err(|refusal| refusal.code)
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
        // The folder itself can be named through a link, as /tmp is on a Mac.
        #[cfg(unix)]
        {
            let link = disk.path().join("here");
            std::os::unix::fs::symlink(&shop, &link).unwrap();
            assert!(from_path(&inside, true, &[link]).is_ok());
        }
        // A folder that is gone holds nothing.
        let gone = disk.path().join("gone");
        assert_eq!(
            from_path(&inside, true, &[gone]).unwrap_err().code,
            codes::FORBIDDEN
        );
    }

    #[test]
    fn who_is_held_twice_reads_what_both_allow() {
        let disk = tempfile::tempdir().unwrap();
        let shop = disk.path().join("shop");
        let part = shop.join("cart");
        let deep = file(&part, "mug.png", &png(4, 4));
        let high = file(&shop, "plan.png", &png(4, 4));
        for both in [[part.clone(), shop.clone()], [shop.clone(), part.clone()]] {
            assert!(from_path(&deep, true, &both).is_ok());
            let refused = from_path(&high, true, &both).unwrap_err();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        // A folder chosen outside of the first one gives nothing at all.
        let far = disk.path().join("far");
        let other = file(&far, "mug.png", &png(4, 4));
        let refused = from_path(&other, true, &[far, shop]).unwrap_err();
        assert_eq!(refused.code, codes::FORBIDDEN);
    }
}
