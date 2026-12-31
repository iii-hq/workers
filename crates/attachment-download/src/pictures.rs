//! A picture that a message has twice: the original, which session-manager
//! stores, and the copy an app sends to show it. The copy may be smaller, or
//! converted from a type that agents don't open (a phone's HEIC, a TIFF).

use std::borrow::Cow;
use std::io::Read;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::{NotSaved, Saved, blocking, save};

/// The extensions of pictures, those that agents don't open too.
const PICTURES: [&str; 16] = [
    "png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "heic", "heif", "hif", "avif", "bmp",
    "dib", "tif", "tiff", "jxl",
];

/// The extension of a picture that agents open, by its first bytes.
fn opens(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        _ => None,
    }
}

fn split(name: &str) -> (&str, Option<String>) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension.to_ascii_lowercase())),
        _ => (name, None),
    }
}

/// Whether a file that a message shows as a picture is one, as far as its name
/// and its types say: none of them may know.
fn is_picture(name: Option<&str>, types: &[Option<&str>]) -> bool {
    let mut types = types.iter().flatten().map(|mime| mime.to_ascii_lowercase());
    if types.clone().any(|mime| mime.starts_with("image/")) {
        return true;
    }
    match name.and_then(|name| split(name).1) {
        Some(extension) => PICTURES.contains(&extension.as_str()),
        None => types.all(|mime| mime.is_empty() || mime == "application/octet-stream"),
    }
}

/// What to keep of a file that the message carries as a picture too (`copy`,
/// in base64): its `original`, unless it can't be had, or is a picture that
/// agents don't open while they open the copy. `name` and `mime` are the
/// original's in the message, and `temp` a new file for the copy.
/// [`Saved::name_for`] has the name to keep either by.
pub async fn original_or_copy(
    mut original: Result<Saved, NotSaved>,
    name: Option<&str>,
    mime: Option<&str>,
    copy: &str,
    temp: impl FnOnce() -> Result<PathBuf, NotSaved>,
) -> Result<Saved, NotSaved> {
    let Some(copy) = STANDARD.decode(copy).ok().filter(|copy| !copy.is_empty()) else {
        return original;
    };
    let stored = |key: &str| original.as_ref().ok()?.attachment[key].as_str();
    let name = name.filter(|name| !name.trim().is_empty());
    let picture = is_picture(name.or(stored("name")), &[mime, stored("mime")]);
    let copied = opens(&copy).filter(|_| picture);
    if let Ok(saved) = &mut original {
        let path = saved.path().to_path_buf();
        let start = blocking(move || {
            let mut start = Vec::new();
            std::fs::File::open(path)?
                .take(12)
                .read_to_end(&mut start)?;
            Ok(start)
        });
        saved.holds = opens(&start.await.unwrap_or_default()).filter(|_| picture);
        if saved.holds.is_some() || copied.is_none() {
            return original;
        }
    }
    let saved = match temp() {
        Ok(temp) => save(temp, copy).await,
        Err(why) => Err(why),
    };
    match (saved, original) {
        (Ok(mut saved), original) => {
            if let Ok(mut original) = original {
                saved.attachment = original.attachment.take();
            }
            saved.holds = copied;
            Ok(saved)
        }
        (Err(_), Ok(original)) => Ok(original),
        (Err(why), Err(_)) => Err(why),
    }
}

impl Saved {
    /// The name to keep it by: `name`, with the extension of the picture it
    /// holds, by which an agent tells one from other files.
    pub fn name_for<'a>(&self, name: &'a str) -> Cow<'a, str> {
        let Some(holds) = self.holds else {
            return name.into();
        };
        match split(name) {
            (_, Some(known)) if known == holds || (holds, &*known) == ("jpg", "jpeg") => {
                name.into()
            }
            (stem, Some(known)) if PICTURES.contains(&&*known) => format!("{stem}.{holds}").into(),
            _ => format!("{name}.{holds}").into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const HEIC: &[u8] = b"\0\0\0\x18ftypheic\0\0\0\0";
    const TIFF: &[u8] = b"II*\0\x08\0\0\0";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe original";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0the copy";

    struct Picked {
        bytes: Vec<u8>,
        /// What the picked file is called on the disk.
        name: String,
        attachment: serde_json::Value,
    }

    /// What is kept of `original` (its bytes, and its type for
    /// session-manager; none: it can't be fetched), sent as `name` and `mime`.
    async fn pick(
        original: Option<(&[u8], Option<&str>)>,
        name: &str,
        mime: Option<&str>,
        copy: &[u8],
    ) -> Result<Picked, NotSaved> {
        let dir = tempfile::tempdir().unwrap();
        let stored = match original {
            Some((bytes, mime)) => {
                let saved = save(dir.path().join("original"), bytes.to_vec()).await;
                saved.map(|mut saved| {
                    saved.attachment = json!({ "name": name, "mime": mime });
                    saved
                })
            }
            None => Err(NotSaved::Failed("too large".into())),
        };
        let temp = || Ok(dir.path().join("copy"));
        let copy = STANDARD.encode(copy);
        let picked = original_or_copy(stored, Some(name), mime, &copy, temp).await?;
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 1, "only the picked file stays");
        Ok(Picked {
            bytes: std::fs::read(picked.path()).unwrap(),
            name: picked.name_for(name).into_owned(),
            attachment: picked.attachment.clone(),
        })
    }

    // Prevents: a picture that no agent opens given to one that could have had
    // the copy, or the copy under an extension that hides what it is.
    #[tokio::test]
    async fn a_picture_that_agents_do_not_open_is_its_copy() {
        let unknown = Some("application/octet-stream");
        for (original, stored, name, mime, saved_as) in [
            (HEIC, None, "IMG_1.HEIC", Some("image/heic"), "IMG_1.jpg"),
            // No type, or none that says a thing, as a browser has it.
            (HEIC, None, "IMG_1.HEIC", None, "IMG_1.jpg"),
            (HEIC, None, "IMG_1.heif", unknown, "IMG_1.jpg"),
            (HEIC, Some("image/heic"), "IMG 1", unknown, "IMG 1.jpg"),
            (HEIC, None, "IMG 1", None, "IMG 1.jpg"),
            // The wrong type, or the wrong extension.
            (HEIC, None, "IMG_1.HEIC", Some("image/png"), "IMG_1.jpg"),
            (HEIC, None, "IMG_1.HEIC", Some("text/plain"), "IMG_1.jpg"),
            (HEIC, None, "IMG_1.jpeg", Some("image/jpeg"), "IMG_1.jpeg"),
            (HEIC, None, "IMG_1.png", Some("image/png"), "IMG_1.jpg"),
            (TIFF, None, "scan.v2.TIFF", None, "scan.v2.jpg"),
            (b"BM\x36", None, "shot.bmp", Some("image/bmp"), "shot.jpg"),
            (
                HEIC,
                None,
                "v1.2 beach",
                Some("image/heic"),
                "v1.2 beach.jpg",
            ),
            (
                HEIC,
                Some("image/heic"),
                "v1.2 beach",
                unknown,
                "v1.2 beach.jpg",
            ),
            (HEIC, None, ".heic", None, ".heic.jpg"),
        ] {
            let picked = pick(Some((original, stored)), name, mime, JPEG).await;
            let picked = picked.unwrap();
            assert_eq!(picked.bytes, JPEG, "{name} {mime:?}");
            assert_eq!(picked.name, saved_as);
            assert_eq!(picked.attachment["name"], name, "session-manager's");
        }
        for (copy, extension) in [
            (PNG, "png"),
            (b"GIF89a.", "gif"),
            (b"RIFF\x04\0\0\0WEBPVP8 ", "webp"),
        ] {
            let picked = pick(Some((HEIC, None)), "a.heic", None, copy).await;
            assert_eq!(picked.unwrap().name, format!("a.{extension}"));
        }
    }

    // Prevents: the smaller copy in the place of a picture that agents open.
    #[tokio::test]
    async fn a_picture_that_agents_open_is_the_original() {
        for (name, mime, saved_as) in [
            ("shot.png", Some("image/png"), "shot.png"),
            ("shot.PNG", None, "shot.PNG"),
            // The wrong type, and an extension by which no agent opens it.
            ("shot.png", Some("image/heic"), "shot.png"),
            ("shot.heic", Some("image/heic"), "shot.png"),
        ] {
            let picked = pick(Some((PNG, None)), name, mime, JPEG).await.unwrap();
            assert_eq!(picked.bytes, PNG, "{name} {mime:?}");
            assert_eq!(picked.name, saved_as);
        }
    }

    // Prevents: a document changed for a picture of it, or an original lost to
    // a copy that no agent opens either.
    #[tokio::test]
    async fn any_other_file_is_the_original() {
        for (original, name, mime, copy) in [
            (
                &b"%PDF-1.7"[..],
                "report.pdf",
                Some("application/pdf"),
                JPEG,
            ),
            (b"%PDF-1.7", "report.pdf", None, JPEG),
            (b"# Plan", "plan", Some("text/markdown"), JPEG),
            (HEIC, "IMG_1.HEIC", Some("image/heic"), HEIC),
            (HEIC, "IMG_1.HEIC", Some("image/heic"), b""),
        ] {
            let picked = pick(Some((original, None)), name, mime, copy)
                .await
                .unwrap();
            assert_eq!(picked.bytes, original, "{name}");
            assert_eq!(picked.name, name);
        }
    }

    // Prevents: no picture where the original is too large to fetch.
    #[tokio::test]
    async fn an_original_that_cannot_be_had_is_its_copy() {
        for (name, mime, copy, saved_as) in [
            ("IMG_1.HEIC", Some("image/heic"), JPEG, "IMG_1.jpg"),
            ("shot.png", Some("image/png"), JPEG, "shot.jpg"),
            ("shot.png", Some("image/png"), PNG, "shot.png"),
            // What it holds is not known: its name stays.
            ("shot.png", Some("image/png"), HEIC, "shot.png"),
            ("report.pdf", Some("application/pdf"), JPEG, "report.pdf"),
        ] {
            let picked = pick(None, name, mime, copy).await.unwrap();
            assert_eq!(picked.bytes, copy, "{name}");
            assert_eq!(picked.name, saved_as);
        }
        let picked = pick(None, "a.heic", None, b"").await;
        assert_eq!(picked.err(), Some(NotSaved::Failed("too large".into())));
    }

    // Prevents: an original that is on the disk lost because its copy does
    // not fit there.
    #[tokio::test]
    async fn an_original_stays_when_its_copy_cannot_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        let original = save(dir.path().join("original"), HEIC.to_vec()).await;
        let full = || Err(NotSaved::NoSpace);
        let copy = STANDARD.encode(JPEG);
        let picked = original_or_copy(original, Some("a.heic"), None, &copy, full).await;
        let picked = picked.unwrap();
        assert_eq!(std::fs::read(picked.path()).unwrap(), HEIC);
        assert_eq!(picked.name_for("a.heic"), "a.heic");
    }
}
