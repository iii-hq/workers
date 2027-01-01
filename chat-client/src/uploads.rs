//! Files that come in parts, from a page or from the iii app.
//!
//! The parts come in order. One that says where it begins may come twice, as when its answer was lost on the way: it is
//! taken once, and the last one is answered with the same file.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_chat_protocol::{ChatError, Res};

use crate::view::FileView;

/// What a closed page left behind goes away after this.
const KEPT: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Upload {
    pub data: Vec<u8>,
    /// It is with the server: whoever did not hear so asks again.
    pub added: Option<FileView>,
}

impl Upload {
    /// Takes what is new in a part. `offset`: where it begins; left out: after the last one.
    pub fn take(&mut self, part: &[u8], offset: Option<u64>, most: u64) -> Res<()> {
        let have = self.data.len();
        let from = offset.map_or(Ok(have), usize::try_from);
        let known = from.ok().and_then(|from| have.checked_sub(from));
        let known = known.ok_or_else(|| {
            ChatError::new(
                "PART_MISSING",
                "A part of this file did not arrive. Attach it again.",
            )
        })?;
        let new = part.get(known..).unwrap_or_default();
        if (have + new.len()) as u64 > most {
            self.data = Vec::new();
            let most = most / (1024 * 1024);
            return Err(ChatError::new(
                "FILE_TOO_LARGE",
                format!("A file has at most {most} MB."),
            ));
        }
        self.data.extend_from_slice(new);
        Ok(())
    }
}

/// One part at a time of each: the last one is held for as long as the file goes to the server.
type Held = Arc<tokio::sync::Mutex<Upload>>;

#[derive(Default)]
pub struct Uploads(Mutex<HashMap<String, (Instant, Held)>>);

impl Uploads {
    pub fn of(&self, id: &str) -> Held {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|_, (at, held)| at.elapsed() < KEPT || Arc::strong_count(held) > 1);
        let (at, held) = all
            .entry(id.to_owned())
            .or_insert_with(|| (Instant::now(), Held::default()));
        *at = Instant::now();
        held.clone()
    }

    pub fn forget(&self, id: &str) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: u64 = 1024 * 1024;

    #[test]
    fn a_part_that_comes_again_is_taken_once() {
        let mut upload = Upload::default();
        upload.take(b"abcd", Some(0), MOST).unwrap();
        upload.take(b"efgh", Some(4), MOST).unwrap();
        upload.take(b"efgh", Some(4), MOST).unwrap();
        upload.take(b"abcd", Some(0), MOST).unwrap();
        // Half of it is new.
        upload.take(b"ghij", Some(6), MOST).unwrap();
        assert_eq!(upload.data, b"abcdefghij");
        let error = upload.take(b"z", Some(11), MOST).unwrap_err();
        assert_eq!(error.code, "PART_MISSING");
        // A page that does not say where: in order.
        upload.take(b"kl", None, MOST).unwrap();
        assert_eq!(upload.data, b"abcdefghijkl");
    }

    #[test]
    fn a_file_that_is_too_large_is_not_kept() {
        let mut upload = Upload::default();
        let part = vec![0; 700_000];
        upload.take(&part, Some(0), MOST).unwrap();
        let error = upload.take(&part, Some(700_000), MOST).unwrap_err();
        assert_eq!(error.code, "FILE_TOO_LARGE");
        assert!(upload.data.is_empty());
    }

    #[test]
    fn each_file_is_kept_until_it_is_forgotten() {
        let uploads = Uploads::default();
        let one = uploads.of("one");
        assert!(Arc::ptr_eq(&one, &uploads.of("one")));
        assert!(!Arc::ptr_eq(&one, &uploads.of("two")));
        uploads.forget("one");
        assert!(!Arc::ptr_eq(&one, &uploads.of("one")));
    }
}
