//! Which engine a browser's saved copy belongs to.
//!
//! The page keeps the last chat list and chats in the browser, to show them
//! before the engine has answered. It may do that only for the engine they
//! came from, and the page's own address doesn't say which one that is: the
//! same port can serve another project tomorrow. So this worker hands out an
//! id. The page shows its copy only while the address has that id, asked over
//! a new connection (`GET /ws/copy-id`), and saves a list only when the same id
//! came over the engine connection the list came by (`ade::copy-id`).
//!
//! It is made of a random part, kept in `<data_dir>/copy-id` (a data
//! directory that is deleted or replaced gives a new id), the engine's
//! address and the namespace. Only a hash leaves the worker. Without a data
//! directory to write to there is no id, and the page keeps no copy.
//!
//! So it is this ADE's id, not the engine's, which has none: one ADE folder
//! that is pointed at another engine on the same address keeps its id, and the
//! page shows the old list until the new engine has answered. Under Compose
//! every project has a data directory of its own.

use std::path::Path;

use sha2::{Digest, Sha256};

const FILE: &str = "copy-id";

pub async fn load(data_dir: &Path, engine_url: &str, namespace: Option<&str>) -> Option<String> {
    let kept = match kept(data_dir).await {
        Ok(kept) => kept,
        Err(error) => {
            tracing::warn!(
                data_dir = %data_dir.display(),
                %error,
                "no id for saved copies: the page shows chats once the engine has answered"
            );
            return None;
        }
    };
    let mut hash = Sha256::new();
    // Each part with its length, so no two sets of parts read the same.
    for part in [kept.as_str(), engine_url, namespace.unwrap_or_default()] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    Some(
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// The random part, made on first use. Of two ADEs that start on one data
/// directory at the same moment, both read what the first one wrote. (Without
/// links the later one's may stay: the other has another id until it restarts,
/// and its pages save nothing beside the first one's.)
async fn kept(data_dir: &Path) -> std::io::Result<String> {
    let path = data_dir.join(FILE);
    if let Some(id) = read(&path).await? {
        return Ok(id);
    }
    tokio::fs::create_dir_all(data_dir).await?;
    let new = data_dir.join(format!("{FILE}.{}.tmp", uuid::Uuid::new_v4()));
    tokio::fs::write(&new, uuid::Uuid::new_v4().to_string()).await?;
    // A link, unlike a rename, never replaces a file that is there.
    let linked = tokio::fs::hard_link(&new, &path).await;
    let kept = match &linked {
        // Not every file system has links.
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
            tokio::fs::rename(&new, &path).await
        }
        _ => Ok(()),
    };
    let _ = tokio::fs::remove_file(&new).await;
    kept?;
    read(&path)
        .await?
        .ok_or_else(|| std::io::Error::other(format!("{} is not an id", path.display())))
}

async fn read(path: &Path) -> std::io::Result<Option<String>> {
    match tokio::fs::read_to_string(path).await {
        Ok(text) => Ok(uuid::Uuid::parse_str(text.trim())
            .ok()
            .map(|id| id.to_string())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGINE: &str = "ws://127.0.0.1:1";

    #[tokio::test]
    async fn it_stays_the_same_and_says_nothing_of_what_it_is_made_of() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data/ade");
        let first = load(&data, ENGINE, Some("garden")).await.unwrap();
        assert_eq!(load(&data, ENGINE, Some("garden")).await.unwrap(), first);
        assert_eq!(first.len(), 64);
        let kept = std::fs::read_to_string(data.join(FILE)).unwrap();
        assert!(!first.contains(&kept.replace('-', "")));
        // Nothing else is left in the directory.
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn another_engine_namespace_or_data_directory_has_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let here = load(dir.path(), ENGINE, Some("garden")).await.unwrap();
        for other in [
            load(dir.path(), "ws://127.0.0.1:2", Some("garden")).await,
            load(dir.path(), ENGINE, Some("kitchen")).await,
            load(dir.path(), ENGINE, None).await,
        ] {
            assert_ne!(other.unwrap(), here);
        }
        std::fs::remove_file(dir.path().join(FILE)).unwrap();
        let wiped = load(dir.path(), ENGINE, Some("garden")).await.unwrap();
        assert_ne!(wiped, here);
    }

    #[tokio::test]
    async fn two_that_start_together_agree() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = tokio::join!(
            load(dir.path(), ENGINE, None),
            load(dir.path(), ENGINE, None)
        );
        assert!(one.is_some());
        assert_eq!(one, two);
    }

    #[tokio::test]
    async fn without_a_place_to_keep_it_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, "").unwrap();
        assert_eq!(load(&file, ENGINE, None).await, None);
        // Not ours to replace either.
        std::fs::write(dir.path().join(FILE), "something else").unwrap();
        assert_eq!(load(dir.path(), ENGINE, None).await, None);
    }
}
