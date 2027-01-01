//! The regular tabs on disk. Those of the default profile are in `tabs.json`,
//! where they were before there were others. A tab in another profile is in
//! `profile-tabs.json`: a worker from before reads `tabs.json` alone and knows
//! no profiles, so it would open such a tab with the default one's sign-ins.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Sessions, TabRecord, TabStore};
use crate::profile::{create_private_dir, write_private};

/// The number in a tab's id (`b7`).
fn slot_of(id: &str) -> u64 {
    id.strip_prefix('b')
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn read(path: &Path) -> TabStore {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return TabStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_else(|e| {
        tracing::warn!(
            path = %path.display(),
            error = %e,
            "saved tabs unreadable; starting without them"
        );
        TabStore::default()
    })
}

/// Both files as one list, in strip order, with windows beside their opener.
/// A worker that knew nothing of the second file may have given one of its
/// numbers again; the tab in a profile then gets a new one.
fn merge(mut tabs: TabStore, others: TabStore) -> TabStore {
    let highest = tabs
        .tabs
        .iter()
        .chain(&others.tabs)
        .map(|record| slot_of(&record.id))
        .max()
        .unwrap_or(0);
    tabs.next_slot = tabs.next_slot.max(others.next_slot).max(highest);
    let taken: HashSet<String> = tabs.tabs.iter().map(|record| record.id.clone()).collect();
    let mut renamed = HashMap::new();
    let mut remap = |id: &mut String| {
        if taken.contains(id) {
            let replacement = renamed.entry(id.clone()).or_insert_with(|| {
                tabs.next_slot += 1;
                format!("b{}", tabs.next_slot)
            });
            id.clone_from(replacement);
        }
    };
    let mut keys = HashMap::new();
    let mut key = |other, old| {
        let next = keys.len() as u64 + 1;
        *keys.entry((other, old)).or_insert(next)
    };
    for record in &mut tabs.tabs {
        if let Some(kept) = &mut record.kept {
            kept.remap(&mut |old| key(false, old), &mut |_| {});
        }
    }
    for mut record in others.tabs {
        remap(&mut record.id);
        if let Some(kept) = &mut record.kept {
            kept.remap(&mut |old| key(true, old), &mut remap);
        }
        if let Some(window) = &mut record.window {
            remap(&mut window.opener);
            remap(&mut window.first);
        }
        tabs.tabs.push(record);
    }
    // The files keep the order within a family. Sort families as a whole.
    let mut opened = HashMap::new();
    for record in &tabs.tabs {
        let first = record.window.as_ref().map_or(&record.id, |w| &w.first);
        opened.entry(first.clone()).or_insert(record.created_ms);
    }
    tabs.tabs.sort_by_key(|record| {
        let first = record.window.as_ref().map_or(&record.id, |w| &w.first);
        opened[first]
    });
    tabs
}

fn write(path: &Path, store: &TabStore) -> std::io::Result<()> {
    let next = path.with_extension("json.tmp");
    write_private(&next, &serde_json::to_vec_pretty(store)?)?;
    std::fs::rename(&next, path)
}

impl Sessions {
    pub(super) fn profile_tabs_path(&self) -> PathBuf {
        self.data_dir.join("profile-tabs.json")
    }

    pub(super) fn read_saved_tabs(&self) -> TabStore {
        merge(read(&self.store_path()), read(&self.profile_tabs_path()))
    }

    /// Each file atomically: a temporary one, then a rename.
    pub(super) fn save_tabs(&self, store: TabStore) -> std::io::Result<()> {
        create_private_dir(&self.data_dir)?;
        let next_slot = store.next_slot;
        let (others, tabs): (Vec<TabRecord>, Vec<TabRecord>) = store
            .tabs
            .into_iter()
            .partition(|record| record.profile.is_some());
        let path = self.profile_tabs_path();
        // Nobody who has no profiles gets the file.
        let saved = if others.is_empty() && !path.exists() {
            Ok(())
        } else {
            write(
                &path,
                &TabStore {
                    next_slot,
                    tabs: others,
                },
            )
        };
        write(&self.store_path(), &TabStore { next_slot, tabs })?;
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(next_slot: u64, tabs: &[(&str, Option<&str>, i64)]) -> TabStore {
        let tabs: Vec<serde_json::Value> = tabs
            .iter()
            .map(|(id, profile, created_ms)| {
                serde_json::json!({
                    "id": id, "url": "https://a.test/", "title": "A",
                    "profile": profile, "created_ms": created_ms
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({ "next_slot": next_slot, "tabs": tabs })).unwrap()
    }

    fn ids(store: &TabStore) -> Vec<(&str, Option<&str>)> {
        store
            .tabs
            .iter()
            .map(|record| (record.id.as_str(), record.profile.as_deref()))
            .collect()
    }

    #[test]
    fn a_saved_request_follows_its_tab_and_stays_apart_from_another_hold() {
        use crate::holder::{Holds, Now, Place};
        let mut plain = store(1, &[("b1", None, 1)]);
        let mut work = store(1, &[("b1", Some("work"), 2)]);
        let mut one = Holds::default();
        one.take("b1", "phone", &None, Place::default(), Now::read());
        plain.tabs[0].kept = one.kept("b1");
        let mut two = Holds::default();
        let (id, _) = two.ask(
            "b1",
            &None,
            "Sign in",
            "Done",
            Place::default(),
            Now::read(),
        );
        work.tabs[0].kept = two.kept("b1");
        let mut restored = Holds::default();
        for record in merge(plain, work).tabs {
            restored.restore(&record.id, record.kept.unwrap());
        }
        assert_eq!(restored.tab_of(&id).as_deref(), Some("b2"));
        assert!(restored.give_back("b1", Now::read()));
        assert!(restored.is_held("b2"));
    }

    #[test]
    fn both_files_are_one_strip_in_the_order_the_tabs_were_opened() {
        let merged = merge(
            store(5, &[("b1", None, 10), ("b4", None, 40)]),
            store(5, &[("b2", Some("a1"), 20)]),
        );
        assert_eq!(
            ids(&merged),
            [("b1", None), ("b2", Some("a1")), ("b4", None)]
        );
        assert_eq!(merged.next_slot, 5);
    }

    #[test]
    fn windows_follow_their_own_opener_when_an_older_worker_reused_its_id() {
        let mut work = store(3, &[("b1", Some("a1"), 10), ("b3", Some("a1"), 30)]);
        work.tabs[1].window = Some(super::super::Window {
            opener: "b1".into(),
            first: "b1".into(),
            by: crate::field::By::Page,
        });
        let merged = merge(store(2, &[("b1", None, 20)]), work);
        assert_eq!(
            ids(&merged),
            [("b4", Some("a1")), ("b3", Some("a1")), ("b1", None)]
        );
        let window = merged.tabs[1].window.as_ref().unwrap();
        assert_eq!(window.opener, "b4");
        assert_eq!(window.first, "b4");
    }

    #[test]
    fn a_number_that_was_given_twice_goes_to_neither_a_new_tab_nor_both() {
        // An older worker started over in `tabs.json` and opened b1 to b3.
        let merged = merge(
            store(3, &[("b1", None, 50), ("b2", None, 60), ("b3", None, 70)]),
            store(9, &[("b2", Some("a1"), 20), ("b9", Some("a1"), 90)]),
        );
        assert_eq!(
            ids(&merged),
            [
                ("b10", Some("a1")),
                ("b1", None),
                ("b2", None),
                ("b3", None),
                ("b9", Some("a1"))
            ]
        );
        assert_eq!(merged.next_slot, 10, "the next tab is b11");
    }
}
