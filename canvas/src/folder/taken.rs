//! What other engines sent and was taken in here, also of canvases that were
//! deleted since: what a person took away doesn't come back because the same
//! package comes twice.
//!
//! One small file for each canvas that ever came, beside the canvases, in a
//! folder that can't be one. Nothing in it is ever forgotten to make room for
//! something else: of one canvas the last number is enough, since no older one
//! is taken in, and who sends too many canvases is refused the next.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::arriving::{Alone, PACKAGES};
use super::dir::Dir;
use super::model::Came;
use super::names::Rel;
use super::{MAX_JSON, Store, json, objects};
use crate::error::{Res, codes, refuse};

const FOLDER: &str = "taken_in";
/// Canvases from one key.
const MOST_CANVASES: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Taken {
    /// Whose, and what the two engines call it. Its name is made of both.
    key: String,
    canvas: String,
    /// The number of the last package.
    pub nth: u32,
    /// The ids of the last ones.
    pub packages: Vec<String>,
}

fn folder(key: &str) -> String {
    format!("{FOLDER}/{}", &objects::sha256(key.as_bytes())[..32])
}

fn place(key: &str, canvas: &str) -> Rel {
    let name = &objects::sha256(canvas.as_bytes())[..32];
    super::rel(&format!("{}/{name}.json", folder(key)))
}

/// Every file of a folder, however deep, with its size. No link is followed,
/// and what can't be read isn't there.
fn walk(folder: &Path, each: &mut impl FnMut(&Path, u64)) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.metadata() {
            Ok(look) if look.is_dir() => walk(&entry.path(), each),
            Ok(look) => each(&entry.path(), look.len()),
            Err(_) => {}
        }
    }
}

/// Bytes that a folder takes.
pub(crate) fn takes(folder: &Dir) -> u64 {
    let mut all = 0;
    walk(folder.root(), &mut |_, size| all += size);
    all
}

/// Bytes that `folder` takes more once every file of `news` is in the same
/// place there.
pub(crate) fn takes_more(folder: &Dir, news: &Dir) -> u64 {
    let (mut comes, mut goes) = (0, 0);
    walk(news.root(), &mut |path, size| {
        comes += size;
        let place = path
            .strip_prefix(news.root())
            .map(|at| folder.root().join(at));
        let was = place.ok().and_then(|at| fs::symlink_metadata(at).ok());
        goes += was.map_or(0, |was| was.len());
    });
    comes.saturating_sub(goes)
}

impl Store {
    /// Whether the canvases that came from this key may take `more` bytes than
    /// they do now, with all that was done on them here, when `most` is what
    /// they may take.
    pub(crate) fn has_room(&self, key: &str, more: u64, most: u64) -> Res<()> {
        if more == 0 {
            return Ok(());
        }
        let all = self.all_from(key)?.into_iter();
        let folders = all.filter_map(|(id, _)| self.root.folder(&id));
        let now: u64 = folders.map(|folder| takes(&folder)).sum();
        if now.saturating_add(more) <= most {
            return Ok(());
        }
        let mb = |bytes: u64| bytes.div_ceil(1_000_000);
        Err(refuse(
            codes::NO_ROOM,
            format!(
                "the canvases that came from this key take {} MB here, this package {} MB more, and {} MB is the most. \
                 Deleting one of them makes room",
                mb(now),
                mb(more),
                mb(most)
            ),
        ))
    }

    /// What was taken in of a canvas from this key. One that can't be read is
    /// no permission to take it all in again.
    pub(crate) fn taken(&self, key: &str, canvas: &str) -> Res<Option<Taken>> {
        let place = place(key, canvas);
        let Some((bytes, _)) = self.root.read(&place, MAX_JSON)? else {
            return Ok(None);
        };
        let taken = serde_json::from_slice(&bytes).map_err(|error| {
            refuse(
                codes::BROKEN,
                format!(
                    "{place} can't be read: {error}. It says what of a canvas from another engine was taken in: correct it in {}",
                    self.folder().display()
                ),
            )
        });
        taken.map(Some)
    }

    /// Whether a first package of another canvas from this key can be taken in.
    pub(crate) fn may_take_another(&self, key: &str) -> Res<()> {
        match self.root.files(&folder(key))?.len() < MOST_CANVASES {
            true => Ok(()),
            false => Err(refuse(
                codes::TOO_BIG,
                format!("{MOST_CANVASES} canvases came from this key, and no other is taken in"),
            )),
        }
    }

    /// Remembers what `came` says was taken in, with what was before.
    /// Whoever writes it is alone: between the reading and the writing another
    /// package would be forgotten.
    pub(crate) fn remember(&self, _: &Alone, came: &Came) -> Res<()> {
        let was = self.taken(&came.key, &came.canvas)?;
        let mut now = was.clone().unwrap_or_else(|| Taken {
            key: came.key.clone(),
            canvas: came.canvas.clone(),
            ..Taken::default()
        });
        now.nth = now.nth.max(came.nth);
        for package in &came.packages {
            if !now.packages.contains(package) {
                now.packages.push(package.clone());
            }
        }
        let many = now.packages.len().saturating_sub(PACKAGES);
        now.packages.drain(..many);
        if was.as_ref() != Some(&now) {
            let place = place(&came.key, &came.canvas);
            self.root.write(&place, &json(&now))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::super::What;
    use super::*;

    /// The disk didn't let the first package be remembered when it came, so who
    /// deletes the canvas does it now, in the moment the next one arrives.
    #[test]
    fn a_deleted_canvas_doesnt_forget_a_later_package() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().join("canvas"), |_| {}).unwrap();
        let came = |canvas: &str, nth: u32| Came {
            key: "key".into(),
            canvas: canvas.into(),
            nth,
            packages: vec![nth.to_string()],
            ..Came::default()
        };
        for run in 0..300 {
            let name = run.to_string();
            let first = |canvas: &mut super::super::Canvas| {
                canvas.file.came = Some(came(&name, 1));
                canvas.changed(What::Canvas);
                Ok(())
            };
            let (id, ()) = store.create("Checkout", first).unwrap();
            let both = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    both.wait();
                    store.delete(&id).unwrap();
                });
                both.wait();
                // Opening the canvas takes a moment.
                std::thread::sleep(std::time::Duration::from_micros(run % 100 * 5));
                let alone = store.alone();
                store.remember(&alone, &came(&name, 2)).unwrap();
            });
            let taken = store.taken("key", &name).unwrap().unwrap();
            assert_eq!(taken.nth, 2, "{run}");
        }
    }
}
