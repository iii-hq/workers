//! What was saved: `<data_dir>/media/<device>/screenshot-<ms>.png`, and
//! recordings beside it as `recording-<ms>.webm`.

use std::io::SeekFrom;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_device_control::now_ms;
use schemars::JsonSchema;
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::avd;

/// Largest slice `media::read` returns: base64 stays inside one message.
pub const MAX_READ_CHUNK: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Screenshot,
    Recording,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot",
            Self::Recording => "recording",
        }
    }

    fn ending(self) -> &'static str {
        match self {
            Self::Screenshot => "png",
            Self::Recording => "webm",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Screenshot => "image/png",
            Self::Recording => "video/webm",
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MediaInfo {
    /// `<udid>/<file>`: pass it to `media::read` / `media::delete`.
    pub name: String,
    pub udid: String,
    pub kind: Kind,
    pub mime: String,
    pub bytes: u64,
    pub created_ms: i64,
}

pub struct Media {
    pub root: PathBuf,
}

impl Media {
    /// Where something made now goes: its media name and path, the folder made.
    pub async fn place(
        &self,
        udid: &str,
        kind: Kind,
        created_ms: i64,
    ) -> Result<(String, PathBuf), String> {
        let name = format!("{udid}/{}-{created_ms}.{}", kind.as_str(), kind.ending());
        let path = self.path(&name)?;
        let folder = path.parent().ok_or("invalid media name")?;
        tokio::fs::create_dir_all(folder)
            .await
            .map_err(|e| format!("create media folder: {e}"))?;
        Ok((name, path))
    }

    pub async fn save(&self, udid: &str, png: &[u8]) -> Result<MediaInfo, String> {
        let (name, path) = self.place(udid, Kind::Screenshot, now_ms()).await?;
        tokio::fs::write(&path, png)
            .await
            .map_err(|e| format!("save the screenshot: {e}"))?;
        self.info(&name)
            .ok_or_else(|| "the screenshot was not saved".into())
    }

    /// A media name's path, refusing anything that is not exactly one of this
    /// worker's screenshots or recordings.
    pub fn path(&self, name: &str) -> Result<PathBuf, String> {
        let known = name
            .split_once('/')
            .filter(|(udid, file)| avd::valid_id(udid) && made(file).is_some());
        match known {
            Some((udid, file)) => Ok(self.root.join(udid).join(file)),
            None => Err("invalid media name: see android::media::list".into()),
        }
    }

    /// What is known of a media file; `None` when there is no such file.
    pub fn info(&self, name: &str) -> Option<MediaInfo> {
        let (udid, file) = name.split_once('/')?;
        let (kind, created_ms) = made(file)?;
        let meta = std::fs::metadata(self.path(name).ok()?).ok()?;
        Some(MediaInfo {
            name: name.to_string(),
            udid: udid.to_string(),
            kind,
            mime: kind.mime().into(),
            bytes: meta.len(),
            created_ms,
        })
    }

    pub fn list(&self, udid: Option<&str>) -> Vec<MediaInfo> {
        let mut out = Vec::new();
        let folders = std::fs::read_dir(&self.root).into_iter().flatten();
        for folder in folders.flatten() {
            let device = folder.file_name().to_string_lossy().into_owned();
            if udid.is_some_and(|u| u != device) {
                continue;
            }
            let files = std::fs::read_dir(folder.path()).into_iter().flatten();
            out.extend(files.flatten().filter_map(|file| {
                self.info(&format!("{device}/{}", file.file_name().to_string_lossy()))
            }));
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.created_ms));
        out
    }

    /// One slice of a media file, base64: (data, bytes read, bytes in all).
    pub async fn read(
        &self,
        name: &str,
        offset: u64,
        length: u64,
    ) -> Result<(String, u64, u64), String> {
        // Only the slice: a film can be gigabytes long.
        let mut file = tokio::fs::File::open(self.path(name)?)
            .await
            .map_err(|_| "no such media".to_string())?;
        let read = async {
            let total = file.metadata().await?.len();
            let from = offset.min(total);
            let length = length.clamp(1, MAX_READ_CHUNK).min(total - from);
            let mut slice = vec![0; length as usize];
            file.seek(SeekFrom::Start(from)).await?;
            file.read_exact(&mut slice).await?;
            Ok::<_, std::io::Error>((BASE64.encode(slice), length, total))
        };
        read.await.map_err(|e| format!("read the media: {e}"))
    }

    pub async fn delete(&self, name: &str) -> Result<bool, String> {
        Ok(tokio::fs::remove_file(self.path(name)?).await.is_ok())
    }
}

/// `screenshot-<ms>.png` → what it is and when it was made.
fn made(file: &str) -> Option<(Kind, i64)> {
    [Kind::Screenshot, Kind::Recording]
        .into_iter()
        .find_map(|kind| {
            let ms = file
                .strip_prefix(kind.as_str())?
                .strip_prefix('-')?
                .strip_suffix(kind.ending())?
                .strip_suffix('.')?;
            let digits = !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit());
            digits
                .then(|| ms.parse().ok())
                .flatten()
                .map(|ms| (kind, ms))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_file_names_are_read() {
        assert_eq!(
            made("screenshot-1790532937493.png"),
            Some((Kind::Screenshot, 1790532937493))
        );
        assert_eq!(made("recording-7.webm"), Some((Kind::Recording, 7)));
        for bad in [
            "screenshot-.png",
            "screenshot-1.png/../x",
            "screenshot-+1.png",
            "a.png",
            "screenshot-1.webm",
            "recording-1.png",
            "recording-1webm",
        ] {
            assert_eq!(made(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_picture_is_saved_listed_read_in_slices_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let media = Media {
            root: dir.path().join("media"),
        };
        assert!(media.list(None).is_empty());
        let saved = media.save("Pixel_7", b"0123456789").await.unwrap();
        assert_eq!(media.list(Some("Pixel_7"))[0].name, saved.name);
        assert!(media.list(Some("Other")).is_empty());
        let slice = media.read(&saved.name, 8, 5).await.unwrap();
        assert_eq!(slice, (BASE64.encode("89"), 2, 10));
        assert_eq!(media.read(&saved.name, 99, 5).await.unwrap().1, 0);
        assert!(
            media
                .read("../secrets/screenshot-1.png", 0, 5)
                .await
                .is_err()
        );
        assert!(media.delete(&saved.name).await.unwrap());
        assert!(!media.delete(&saved.name).await.unwrap());
    }
}
