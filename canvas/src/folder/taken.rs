//! What other engines sent and was taken in here, also of canvases that were
//! deleted since: what a person took away doesn't come back because the same
//! package comes twice.
//!
//! One small file for each canvas that ever came, beside the canvases, in a
//! folder that can't be one. Nothing in it is ever forgotten to make room for
//! something else: of one canvas the last number is enough, since no older one
//! is taken in, and who sends too many canvases is refused the next.

use serde::{Deserialize, Serialize};

use super::arriving::PACKAGES;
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

impl Store {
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
    pub(crate) fn remember(&self, came: &Came) -> Res<()> {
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
