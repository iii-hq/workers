//! Pages and pictures that are on this machine already.

use std::path::{Component, Path};

use crate::error::{Refusal, Res, bad, codes, not_found, refuse};
use crate::folder::MAX_FILE;
use crate::page::kind;

/// A file somebody named on this machine. It becomes part of the canvas, which
/// anybody who opens it can read: only pages and pictures are taken, and an
/// agent that is held to a folder (`within`) gets nothing from outside of it.
pub fn from_path(path: &str, picture_only: bool, within: Option<&Path>) -> Res<Vec<u8>> {
    let short: String = path.chars().take(200).collect();
    let cant = |why: &str| -> Refusal { refuse(codes::UNSUPPORTED, format!("{short}: {why}")) };
    let gone = |error: std::io::Error| not_found(format!("{short}: {error}"));
    let place = Path::new(path);
    if !place.is_absolute() {
        return Err(bad("`path` is a full path, from the root of the disk"));
    }
    let outside = |folder: &Path| {
        refuse(
            codes::FORBIDDEN,
            format!(
                "{short} is outside {}, the folder this conversation is held to: use a file in it, or send the bytes",
                folder.display()
            ),
        )
    };
    let real = match within {
        None => place.to_path_buf(),
        Some(folder) => {
            // Where it really is, once every link is followed. Outside, what
            // isn't there says the same as what is.
            let real = place.canonicalize();
            let climbs = place.components().any(|part| part == Component::ParentDir);
            let inside = |real: &Path| {
                folder
                    .canonicalize()
                    .is_ok_and(|folder| real.starts_with(folder))
            };
            match real {
                Ok(real) if inside(&real) => real,
                Err(error) if place.starts_with(folder) && !climbs => return Err(gone(error)),
                _ => return Err(outside(folder)),
            }
        }
    };
    let meta = std::fs::metadata(&real).map_err(gone)?;
    if !meta.is_file() {
        return Err(cant("this is no file"));
    }
    if meta.len() > MAX_FILE {
        return Err(refuse(codes::TOO_BIG, "a file has at most 8 MB"));
    }
    let bytes = std::fs::read(&real).map_err(|error| cant(&error.to_string()))?;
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
        let from_path = |path: &str, picture| from_path(path, picture, None);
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
        let read = |path: &str| from_path(path, true, Some(&shop)).map_err(|refusal| refusal.code);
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
            assert!(from_path(&inside, true, Some(&link)).is_ok());
        }
        // A folder that is gone holds nothing.
        let gone = disk.path().join("gone");
        assert_eq!(
            from_path(&inside, true, Some(&gone)).unwrap_err().code,
            codes::FORBIDDEN
        );
    }
}
