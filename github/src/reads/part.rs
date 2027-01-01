//! Which list of a pull request's files a part belongs to, and where it begins.

use iii_sdk::errors::Error;
use serde_json::Value;

use super::gh::failure;
use crate::functions::writes::{BASE_MOVED, HEAD_MOVED};

/// GitHub lists 3,000 files of a pull request, 100 a page.
pub(super) const LAST_PAGE: usize = 30;

/// What the list is of: with another commit, or another branch it goes into, it
/// is another list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Of<'a> {
    pub head: &'a str,
    pub base: &'a str,
}

impl<'a> Of<'a> {
    pub fn read(pull: &'a Value) -> Self {
        Self {
            head: pull["headRefOid"].as_str().unwrap_or_default(),
            base: pull["baseRefName"].as_str().unwrap_or_default(),
        }
    }

    /// Fails when it is no longer the same.
    pub fn still(self, now: Of<'_>, number: u64) -> Result<(), Error> {
        let (code, what) = if self.head != now.head {
            (HEAD_MOVED, format!("has a new commit, {}", now.head))
        } else if self.base != now.base {
            (BASE_MOVED, format!("goes into {} now", now.base))
        } else {
            return Ok(());
        };
        let why = format!("#{number} {what}: read its files from the start");
        Err(failure(code, why))
    }
}

/// Where a part of the files begins: what they are of, the page, and GitHub's
/// cursor for the marks.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Start<'a> {
    pub of: Of<'a>,
    pub page: usize,
    pub cursor: &'a str,
}

impl<'a> Start<'a> {
    pub fn read(text: &'a str) -> Option<Self> {
        let mut parts = text.splitn(4, ' ');
        let (head, base) = (parts.next()?, parts.next()?);
        let of = Of { head, base };
        let page = parts.next()?.parse().ok()?;
        let cursor = parts.next().filter(|cursor| !cursor.is_empty())?;
        (2..=LAST_PAGE)
            .contains(&page)
            .then_some(Self { of, page, cursor })
    }

    pub fn write(&self) -> String {
        let Of { head, base } = self.of;
        format!("{head} {base} {} {}", self.page, self.cursor)
    }
}
