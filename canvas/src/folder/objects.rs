//! The bytes of every version, each under its own sha256: `objects/ab/cd…`.
//! What is there is never written again, and is checked when it is read.

use sha2::{Digest, Sha256};

use super::dir::{Dir, Stat};
use super::names::Rel;
use crate::error::Res;

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn is_sha(sha: &str) -> bool {
    sha.len() == 64
        && sha
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// `None` for what is no sha256: a caller's version never becomes a path.
fn place(sha: &str) -> Option<Rel> {
    is_sha(sha)
        .then(|| Rel::parse(&format!("objects/{}/{}", &sha[..2], &sha[2..])))
        .flatten()
}

/// Keeps `bytes` and says their sha256.
pub fn put(dir: &Dir, bytes: &[u8]) -> Res<String> {
    let sha = sha256(bytes);
    if let Some(at) = place(&sha)
        && dir.stat(&at)?.map(|stat| stat.size) != Some(bytes.len() as u64)
    {
        dir.write(&at, bytes)?;
    }
    Ok(sha)
}

/// `None` when they were dropped, or are no longer what their name says.
pub fn get(dir: &Dir, sha: &str) -> Res<Option<Vec<u8>>> {
    let Some(at) = place(sha) else {
        return Ok(None);
    };
    match dir.read(&at, super::MAX_FILE)? {
        Some((bytes, _)) if sha256(&bytes) == sha => Ok(Some(bytes)),
        Some(_) => {
            // Somebody went over it. Away with it, so that `put` writes it
            // again.
            dir.remove(&at)?;
            Ok(None)
        }
        None => Ok(None),
    }
}

pub fn has(dir: &Dir, sha: &str) -> Res<bool> {
    match place(sha) {
        Some(at) => Ok(dir.stat(&at)?.is_some()),
        None => Ok(false),
    }
}

/// How many bytes one has. `None` when it isn't there.
pub fn size(dir: &Dir, sha: &str) -> Res<Option<u64>> {
    let stat = place(sha).map(|at| dir.stat(&at)).transpose()?;
    Ok(stat.flatten().map(|stat| stat.size))
}

/// The one whose sha256 begins with `start`, at least eight letters of it.
pub fn find(dir: &Dir, start: &str) -> Res<Option<String>> {
    let hex = start
        .bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    if !hex || !(8..=64).contains(&start.len()) {
        return Ok(None);
    }
    let (shelf, rest) = start.split_at(2);
    let files = dir.files(&format!("objects/{shelf}"))?;
    let mut found = files.iter().filter(|(name, _)| name.starts_with(rest));
    Ok(match (found.next(), found.next()) {
        (Some((name, _)), None) => Some(format!("{shelf}{name}")),
        _ => None,
    })
}

/// All of them, by their sha256.
pub fn all(dir: &Dir) -> Res<Vec<(String, Stat)>> {
    let mut all = Vec::new();
    for shelf in dir.folders("objects")? {
        for (rest, stat) in dir.files(&format!("objects/{shelf}"))? {
            let sha = format!("{shelf}{rest}");
            if is_sha(&sha) {
                all.push((sha, stat));
            }
        }
    }
    Ok(all)
}

/// Whether it was there.
pub fn remove(dir: &Dir, sha: &str) -> Res<bool> {
    place(sha).map_or(Ok(false), |at| dir.remove(&at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_kept_once_and_checked() {
        let folder = tempfile::tempdir().unwrap();
        let dir = Dir::new(folder.path().to_path_buf());
        let sha = put(&dir, b"cart").unwrap();
        assert_eq!(put(&dir, b"cart").unwrap(), sha);
        assert_eq!(get(&dir, &sha).unwrap().unwrap(), b"cart");
        let other = put(&dir, b"payment").unwrap();
        // Somebody's editor went over it.
        let at = place(&sha).unwrap();
        dir.write(&at, b"c4rt").unwrap();
        assert_eq!(get(&dir, &sha).unwrap(), None);
        put(&dir, b"cart").unwrap();
        assert_eq!(get(&dir, &sha).unwrap().unwrap(), b"cart");
        for bad in ["", "..", "../../x", &sha[1..], &sha.to_uppercase()] {
            assert_eq!(get(&dir, bad).unwrap(), None, "{bad:?}");
            assert!(!has(&dir, bad).unwrap());
        }
        let all = all(&dir).unwrap();
        assert_eq!(all.iter().map(|(_, stat)| stat.size).sum::<u64>(), 4 + 7);
        assert!(remove(&dir, &sha).unwrap() && !remove(&dir, &sha).unwrap());
        assert!(has(&dir, &other).unwrap() && !has(&dir, &sha).unwrap());
    }
}
