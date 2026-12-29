//! The thumbnails kept on disk.
//!
//! One file each, named by what it is a thumbnail of: its first line says
//! what it holds and its digest, the rest is the picture. A file is written
//! beside its place and renamed into it, so a reader finds all of it or
//! nothing, and one that a power cut left wrong fails its digest and is made
//! again. That is also all that two workers on one folder need.

use super::Thumbnail;
use super::picture::Small;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The most the folder holds.
pub const MAX_BYTES: u64 = 256 * 1000 * 1000;
/// The most files it holds, however small.
const MAX_FILES: usize = 20_000;
/// A file still being written after this long was abandoned.
const ABANDONED: Duration = Duration::from_secs(60 * 60);

const ENDING: &str = "thumb";
const WRITING: &str = "writing";

pub struct Cache {
    folder: PathBuf,
    max_bytes: u64,
}

/// The first line of a file.
#[derive(Serialize, Deserialize)]
struct Head {
    content_type: String,
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    etag: String,
    /// The SHA-256 of the picture.
    sha256: String,
}

impl Cache {
    pub fn new(folder: PathBuf, max_bytes: u64) -> Self {
        Self { folder, max_bytes }
    }

    /// The name of the thumbnail made of these: everything that tells one
    /// version of an object from another.
    pub fn name(parts: &[&str]) -> String {
        let mut digest = Sha256::new();
        for part in parts {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part.as_bytes());
        }
        hex::encode(digest.finalize())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.{ENDING}"))
    }

    /// The thumbnail kept as `name`; it becomes the last used.
    pub fn get(&self, name: &str) -> Option<Thumbnail> {
        let path = self.path(name);
        let bytes = std::fs::read(&path).ok()?;
        let Some(thumbnail) = parse(&bytes) else {
            tracing::debug!(path = %path.display(), "a kept thumbnail is not whole; making it again");
            let _ = std::fs::remove_file(&path);
            return None;
        };
        // Best effort: without it the file leaves a little earlier.
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(thumbnail)
    }

    /// Keep `small` as `name`, then make room: the ones used longest ago go.
    pub fn put(&self, name: &str, small: &Small, etag: &str) -> std::io::Result<()> {
        create(&self.folder)?;
        let head = Head {
            content_type: small.content_type.to_string(),
            width: small.width,
            height: small.height,
            source_width: small.source_width,
            source_height: small.source_height,
            etag: etag.to_string(),
            sha256: hex::encode(Sha256::digest(&small.bytes)),
        };
        let mut bytes = serde_json::to_vec(&head)?;
        bytes.push(b'\n');
        bytes.extend_from_slice(&small.bytes);
        let writing = self
            .folder
            .join(format!("{name}-{:016x}.{WRITING}", rand::random::<u64>()));
        let written = std::fs::File::create_new(&writing)
            .and_then(|mut file| file.write_all(&bytes))
            .and_then(|()| std::fs::rename(&writing, self.path(name)));
        if written.is_err() {
            let _ = std::fs::remove_file(&writing);
        }
        written?;
        self.make_room();
        Ok(())
    }

    /// Another worker may be doing the same: a file that is already gone is
    /// what was wanted.
    fn make_room(&self) {
        let Ok(files) = std::fs::read_dir(&self.folder) else {
            return;
        };
        let mut kept = Vec::new();
        for file in files.flatten() {
            let path = file.path();
            let (Ok(meta), Some(ending)) = (file.metadata(), path.extension()) else {
                continue;
            };
            let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if ending == ENDING {
                kept.push((used, meta.len(), path));
            } else if ending == WRITING && used.elapsed().is_ok_and(|age| age > ABANDONED) {
                let _ = std::fs::remove_file(path);
            }
        }
        let mut bytes: u64 = kept.iter().map(|(_, size, _)| size).sum();
        let mut files = kept.len();
        if bytes <= self.max_bytes && files <= MAX_FILES {
            return;
        }
        // A tenth more than needed, not to come back at every write.
        let (most_bytes, most_files) = (self.max_bytes / 10 * 9, MAX_FILES / 10 * 9);
        kept.sort_unstable();
        for (_, size, path) in kept {
            if bytes <= most_bytes && files <= most_files {
                break;
            }
            let _ = std::fs::remove_file(path);
            bytes -= size;
            files -= 1;
        }
    }
}

fn parse(bytes: &[u8]) -> Option<Thumbnail> {
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    let head: Head = serde_json::from_slice(&bytes[..end]).ok()?;
    let picture = &bytes[end + 1..];
    if hex::encode(Sha256::digest(picture)) != head.sha256 {
        return None;
    }
    Some(Thumbnail {
        content_type: head.content_type,
        body_base64: STANDARD.encode(picture),
        width: head.width,
        height: head.height,
        source_width: head.source_width,
        source_height: head.source_height,
        etag: head.etag,
    })
}

/// The folder, for this user only: its pictures come from private buckets.
fn create(folder: &Path) -> std::io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small(fill: u8, bytes: usize) -> Small {
        Small {
            content_type: "image/jpeg",
            bytes: vec![fill; bytes],
            width: 320,
            height: 200,
            source_width: 640,
            source_height: 400,
        }
    }

    fn body(thumbnail: &Thumbnail) -> Vec<u8> {
        STANDARD.decode(&thumbnail.body_base64).unwrap()
    }

    fn there(folder: &Path) -> Vec<String> {
        let files = std::fs::read_dir(folder).unwrap();
        let mut names: Vec<String> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn used(cache: &Cache, name: &str, ago: u64) {
        let file = std::fs::File::options()
            .write(true)
            .open(cache.path(name))
            .unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(ago))
            .unwrap();
    }

    #[test]
    fn what_is_kept_comes_back_whole() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path().join("deep/thumbnails"), 1_000_000);
        assert_eq!(cache.get("a"), None);
        cache.put("a", &small(b'\n', 500), "\"v1\"").unwrap();
        let kept = cache.get("a").unwrap();
        assert_eq!(body(&kept), vec![b'\n'; 500]);
        assert_eq!((kept.width, kept.height), (320, 200));
        assert_eq!((kept.source_width, kept.source_height), (640, 400));
        assert_eq!(
            (kept.etag.as_str(), kept.content_type.as_str()),
            ("\"v1\"", "image/jpeg")
        );
        assert_eq!(
            there(&cache.folder),
            ["a.thumb"],
            "nothing half written stays"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cache.folder)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn a_name_tells_each_part_apart() {
        let name = Cache::name(&["a", "bc", "1"]);
        assert_eq!(name.len(), 64);
        assert_eq!(name, Cache::name(&["a", "bc", "1"]));
        for other in [&["ab", "c", "1"][..], &["a", "bc", "2"], &["a", "bc1"]] {
            assert_ne!(name, Cache::name(other));
        }
    }

    /// What a cut in the middle of a write, or a disk at fault, leaves.
    #[test]
    fn a_file_that_is_not_whole_is_thrown_away() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path().into(), 1_000_000);
        cache.put("a", &small(7, 500), "v").unwrap();
        let whole = std::fs::read(cache.path("a")).unwrap();
        let mut changed = whole.clone();
        *changed.last_mut().unwrap() = 8;
        let empty = vec![0; whole.len()];
        for broken in [
            &whole[..whole.len() - 1],
            &whole[..10],
            &[],
            &changed,
            &empty,
        ] {
            std::fs::write(cache.path("a"), broken).unwrap();
            assert_eq!(cache.get("a"), None);
            assert!(there(folder.path()).is_empty());
        }
    }

    #[test]
    fn the_ones_used_longest_ago_leave_first() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path().into(), 10_000);
        for (n, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            cache.put(name, &small(1, 2_000), "v").unwrap();
            used(&cache, name, 1_000 - n as u64);
        }
        assert_eq!(there(folder.path()).len(), 4);
        // `a` is asked for again; `b` is now the oldest.
        assert!(cache.get("a").is_some());
        cache.put("e", &small(1, 2_000), "v").unwrap();
        assert_eq!(
            there(folder.path()),
            ["a.thumb", "c.thumb", "d.thumb", "e.thumb"]
        );
    }

    #[test]
    fn a_write_that_was_abandoned_goes_and_one_under_way_stays() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path().into(), 10_000);
        for (name, ago) in [
            ("old.writing", 4_000),
            ("now.writing", 5),
            ("notes.txt", 9_000),
        ] {
            let path = folder.path().join(name);
            std::fs::write(&path, "x").unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(ago))
                .unwrap();
        }
        cache.put("a", &small(1, 10), "v").unwrap();
        assert_eq!(
            there(folder.path()),
            ["a.thumb", "notes.txt", "now.writing"]
        );
    }

    /// Two workers: the same names, room for a few, reading all along.
    #[test]
    fn two_writers_on_one_folder_never_show_a_wrong_picture() {
        let folder = tempfile::tempdir().unwrap();
        std::thread::scope(|threads| {
            for _ in 0..2 {
                for _ in 0..2 {
                    threads.spawn(|| {
                        let cache = Cache::new(folder.path().into(), 40_000);
                        for turn in 0..300_usize {
                            let n = (turn * 7) % 13;
                            let name = format!("{n}");
                            if turn % 3 == 0 {
                                cache.put(&name, &small(n as u8, 5_000 + n), "v").unwrap();
                            } else if let Some(kept) = cache.get(&name) {
                                assert_eq!(body(&kept), vec![n as u8; 5_000 + n]);
                            }
                        }
                    });
                }
            }
        });
        let names = there(folder.path());
        assert!(
            names.iter().all(|name| name.ends_with(".thumb")),
            "{names:?}"
        );
        assert!(names.len() <= 8 + 4, "{names:?}");
    }
}
