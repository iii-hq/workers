//! A version of a screen: which bytes it is made of. Kept as JSON among the
//! objects, under its own sha256, so that a version is its content: the same
//! one always draws the same.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::css::{self, Place};
use super::walk::Use;
use super::{Facts, asset, fonts, letters};
use crate::error::Res;
use crate::folder::names::Rel;
use crate::folder::objects::sha256;

/// Files one page may use.
const MAX_ASSETS: usize = 400;

/// The bytes of a canvas's own files, by their place and by their sha256.
pub trait Files {
    /// `None` when there is no such file.
    fn sha(&mut self, place: &Rel) -> Res<Option<String>>;
    /// `None` when the bytes were dropped.
    fn bytes(&mut self, sha: &str) -> Res<Option<Vec<u8>>>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// How wide and tall the screen is.
    pub w: i32,
    pub h: i32,
    pub source: Source,
    /// What the page uses, by its place in the canvas.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, String>,
    /// Google's styles it asks for that are here, and where.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts: BTreeMap<String, String>,
    /// Files it asks for that weren't there.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub missing: BTreeSet<String>,
    /// Addresses of Google's fonts not fetched yet.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub waiting: BTreeSet<String>,
}

/// The sha256 of the page, or of the picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Page(String),
    Picture(String),
}

impl Source {
    pub fn sha(&self) -> &str {
        let (Self::Page(sha) | Self::Picture(sha)) = self;
        sha
    }
}

impl Version {
    pub fn of_picture(sha: String, w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            source: Source::Picture(sha),
            assets: BTreeMap::new(),
            fonts: BTreeMap::new(),
            missing: BTreeSet::new(),
            waiting: BTreeSet::new(),
        }
    }

    /// Every sha256 it needs.
    pub fn shas(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.source.sha()).chain(self.assets.values().map(String::as_str))
    }

    pub fn of_page(sha: String, facts: &Facts, w: i32, h: i32, files: &mut dyn Files) -> Res<Self> {
        let mut version = Self {
            source: Source::Page(sha),
            ..Self::of_picture(String::new(), w, h)
        };
        let mut text = facts.letters.clone();
        let mut styles = BTreeSet::new();
        let mut asked: Vec<(String, Use, String)> = facts
            .uses
            .iter()
            .map(|(what, address)| (String::new(), *what, address.clone()))
            .collect();
        while let Some((base, what, address)) = asked.pop() {
            if matches!(what, Use::Link | Use::Hint | Use::Frame | Use::Icon) {
                continue;
            }
            if what == Use::Style
                && let Some(style) = fonts::style(&address)
            {
                styles.insert(style);
                continue;
            }
            let Some(place) = asset(&base, &address) else {
                continue;
            };
            let name = place.to_string();
            if version.assets.contains_key(&name) || version.missing.contains(&name) {
                continue;
            }
            let found = match version.assets.len() < MAX_ASSETS {
                true => files.sha(&place)?,
                false => None,
            };
            let Some(sha) = found else {
                version.missing.insert(name);
                continue;
            };
            // A style names more files, and both hold words.
            let ext = place.stem_and_ext().1;
            if matches!(ext.as_str(), "css" | "js" | "mjs")
                && let Some(bytes) = files.bytes(&sha)?
            {
                let said = String::from_utf8_lossy(&bytes);
                text.extend(letters(&said));
                if ext == "css" {
                    css::rewrite(&said, &mut |at, address| {
                        let what = match at {
                            Place::Url => Use::Picture,
                            Place::Import => Use::Style,
                        };
                        let base = place.folder().to_string();
                        asked.push((base, what, address.to_string()));
                        css::Turn::Keep
                    });
                }
            }
            version.assets.insert(name, sha);
        }
        for address in styles {
            version.take_font(address, &text, files)?;
        }
        Ok(version)
    }

    fn take_font(
        &mut self,
        address: String,
        text: &BTreeSet<u32>,
        files: &mut dyn Files,
    ) -> Res<()> {
        let place = fonts::style_place(&address);
        let style = Rel::parse(&place).map(|place| files.sha(&place));
        let Some(style) = style.transpose()?.flatten() else {
            self.waiting.insert(address);
            return Ok(());
        };
        self.assets.insert(place.clone(), style.clone());
        let style = files.bytes(&style)?.unwrap_or_default();
        for face in fonts::faces(&String::from_utf8_lossy(&style)) {
            if !face.serves(text) {
                continue;
            }
            for file in face.files {
                let kept = fonts::file_place(&file);
                let place = Rel::parse(&kept);
                let sha = place.map(|place| files.sha(&place)).transpose()?;
                match sha.flatten() {
                    Some(sha) => {
                        self.assets.insert(kept, sha);
                    }
                    None => {
                        self.waiting.insert(file);
                    }
                }
            }
        }
        self.fonts.insert(address, place);
        Ok(())
    }

    /// As it is kept, always the same for the same version.
    pub fn json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a version is plain JSON")
    }

    /// What tells a change somebody made: the version without its fonts, which
    /// come later than the page that asks for them.
    pub fn ink(&self) -> String {
        let mut plain = self.clone();
        plain.fonts.clear();
        plain.waiting.clear();
        let font = format!("{}/", fonts::FOLDER);
        plain.assets.retain(|place, _| !place.starts_with(&font));
        plain.missing.retain(|place| !place.starts_with(&font));
        sha256(&plain.json())[..16].to_string()
    }

    /// Every place it takes a file from, or would.
    pub fn places(&self) -> BTreeSet<String> {
        let waiting = self.waiting.iter().filter_map(|address| {
            fonts::style(address)
                .map(|address| fonts::style_place(&address))
                .or_else(|| fonts::file(address).map(|address| fonts::file_place(&address)))
        });
        self.assets
            .keys()
            .chain(&self.missing)
            .cloned()
            .chain(waiting)
            .collect()
    }

    pub fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}
