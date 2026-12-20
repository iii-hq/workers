//! One page of a scope for `state::entries`: which keys it holds and how many
//! of them fit. Shared by the adapters, so both page the same way.
//!
//! A page is a range of keys in byte order, and the cursor is the last key it
//! covered. Keys written or deleted between two pages therefore never move the
//! others: a key that is there the whole time comes exactly once.

use std::collections::BTreeSet;

/// Entries per page when the caller names no `limit`, and the most one page
/// holds.
pub const DEFAULT_LIMIT: usize = 100;
pub const MAX_LIMIT: usize = 500;

/// A page stops before the entry that would take it over this many bytes of
/// JSON. Its first entry always goes, whatever its size.
pub const MAX_PAGE_BYTES: usize = 1_000_000;

/// A value larger than this is named, not sent. One reply over the engine's
/// 16 MiB frame closes the worker's connection, and the iii app takes 8 MiB a
/// message: sent as it is, one such value would make every key after it
/// unreachable.
pub const MAX_VALUE_BYTES: usize = 8_000_000;

/// `{"key":` + `,"value":` + `}` + the comma between entries.
const ENTRY_OVERHEAD: usize = 18;

/// What to read: keys after `after` that start with `prefix`, at most `limit`.
#[derive(Debug, Clone, Default)]
pub struct EntriesPage {
    pub after: Option<String>,
    pub prefix: Option<String>,
    /// Only these, found without going over the scope's other keys.
    pub keys: Option<BTreeSet<String>>,
    pub limit: usize,
}

/// The keys of one page, before any value is measured.
#[derive(Debug, PartialEq)]
pub struct Selection<'a, T> {
    /// In byte order of the keys.
    pub picked: Vec<(&'a str, T)>,
    /// Whether matching keys follow the last one picked.
    pub more: bool,
    /// Every key that matches the prefix, on any page.
    pub total: usize,
}

impl EntriesPage {
    /// Picks the page out of a scope's keys, given in any order. Only the page
    /// itself is sorted, so a page costs one pass over the keys.
    pub fn select<'a, T>(&self, keys: impl Iterator<Item = (&'a str, T)>) -> Selection<'a, T> {
        let mut total = 0;
        let mut picked = Vec::new();
        for (key, item) in keys {
            if !self.prefix.as_deref().is_none_or(|p| key.starts_with(p)) {
                continue;
            }
            total += 1;
            if self.after.as_deref().is_none_or(|after| key > after) {
                picked.push((key, item));
            }
        }
        let more = picked.len() > self.limit;
        if more {
            picked.select_nth_unstable_by(self.limit, |a, b| a.0.cmp(b.0));
            picked.truncate(self.limit);
        }
        picked.sort_unstable_by(|a, b| a.0.cmp(b.0));
        Selection {
            picked,
            more,
            total,
        }
    }
}

/// What a page does with its next entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Fit {
    Send,
    /// The value is over [`MAX_VALUE_BYTES`]: the entry goes without it.
    Omit,
    /// The page is full: this entry starts the next one.
    Cut,
}

/// The bytes a page has used so far.
#[derive(Debug, Default)]
pub struct PageBudget {
    used: usize,
    started: bool,
}

impl PageBudget {
    pub fn fit(&mut self, key: &str, value_bytes: usize) -> Fit {
        let omitted = value_bytes > MAX_VALUE_BYTES;
        let value_bytes = if omitted { 0 } else { value_bytes };
        // The key's own length: escapes are rare, and the cut is approximate.
        let used = self.used + ENTRY_OVERHEAD + key.len() + value_bytes;
        if self.started && used > MAX_PAGE_BYTES {
            return Fit::Cut;
        }
        self.started = true;
        self.used = used;
        if omitted { Fit::Omit } else { Fit::Send }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(after: Option<&str>, prefix: Option<&str>, limit: usize) -> EntriesPage {
        EntriesPage {
            after: after.map(str::to_owned),
            prefix: prefix.map(str::to_owned),
            keys: None,
            limit,
        }
    }

    fn keys<'a>(selection: &Selection<'a, ()>) -> Vec<&'a str> {
        selection.picked.iter().map(|(key, _)| *key).collect()
    }

    #[test]
    fn a_page_is_a_sorted_range_of_matching_keys() {
        let stored = ["b", "a/2", "c", "a/1", "a/3", "é", "B"];
        let all = || stored.iter().map(|key| (*key, ()));

        let first = page(None, None, 3).select(all());
        assert_eq!(keys(&first), ["B", "a/1", "a/2"]);
        assert!(first.more);
        assert_eq!(first.total, 7);

        let rest = page(Some("a/2"), None, 10).select(all());
        assert_eq!(keys(&rest), ["a/3", "b", "c", "é"]);
        assert!(!rest.more);
        assert_eq!(rest.total, 7, "total is the scope's, not the page's");

        let matching = page(None, Some("a/"), 3).select(all());
        assert_eq!(keys(&matching), ["a/1", "a/2", "a/3"]);
        assert!(!matching.more, "exactly a full page has nothing after it");
        assert_eq!(matching.total, 3, "with a prefix, total counts its matches");
    }

    #[test]
    fn the_cursor_may_name_a_key_that_is_gone_or_empty() {
        let all = || ["", "a", "c"].into_iter().map(|key| (key, ()));
        assert_eq!(keys(&page(None, None, 1).select(all())), [""]);
        assert_eq!(keys(&page(Some(""), None, 9).select(all())), ["a", "c"]);
        assert_eq!(keys(&page(Some("b"), None, 9).select(all())), ["c"]);
    }

    #[test]
    fn a_page_is_cut_before_the_entry_that_overflows_it() {
        let mut budget = PageBudget::default();
        assert_eq!(budget.fit("a", 600_000), Fit::Send);
        assert_eq!(budget.fit("b", 600_000), Fit::Cut);

        // The first entry always goes, then nothing else fits.
        let mut budget = PageBudget::default();
        assert_eq!(budget.fit("big", MAX_PAGE_BYTES * 3), Fit::Send);
        assert_eq!(budget.fit("next", 1), Fit::Cut);
    }

    #[test]
    fn a_value_too_large_to_send_does_not_block_the_keys_after_it() {
        let mut budget = PageBudget::default();
        assert_eq!(budget.fit("a", 10), Fit::Send);
        assert_eq!(budget.fit("huge", MAX_VALUE_BYTES + 1), Fit::Omit);
        assert_eq!(budget.fit("b", 10), Fit::Send);
        assert_eq!(
            PageBudget::default().fit("edge", MAX_VALUE_BYTES),
            Fit::Send
        );
    }
}
