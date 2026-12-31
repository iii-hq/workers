//! Archived conversations and the size of a conversation's tree — the rules
//! behind `session::archive` / `session::unarchive`, the `archived` filter of
//! `session::list` and `session::search`, and `session::sizes`.
//!
//! A conversation is archived when its root session has
//! `metadata.archived_at` (epoch milliseconds, a JSON number). Sub-agents
//! and side chats are never marked: a session **counts as archived** when it
//! or any ancestor has the key. A session's parent is its
//! `metadata.parent_session_id`, else its `metadata.side_chat_of` (the link
//! `session::search` reports and the harness's cascade delete follows); a
//! parent that is not stored ends the walk, and so does a cycle.
//!
//! A conversation's **tree** is the session and every session that has it as
//! an ancestor; its size is what deleting that tree frees. Everything here
//! works on the metas one call already loaded, so a list pays for the
//! ancestor walk once.

use std::collections::{HashMap, HashSet};

use crate::error::SessionError;
use crate::store::StoredSize;
use crate::types::{JsonMap, SessionMeta, SessionSize};

/// The metadata key that marks a root conversation archived. Written only by
/// `session::archive` and `session::unarchive` (D16): `create`, `ensure`,
/// `patch-meta` and `set-harness` refuse it, `session::set-meta` keeps the
/// stored value whatever map it is given, and `session::fork` drops it.
pub const ARCHIVED_AT_KEY: &str = "archived_at";

/// The session's own archive mark: `metadata.archived_at` as epoch ms, when
/// it is a JSON number.
pub fn archived_at(meta: &SessionMeta) -> Option<i64> {
    archived_at_in(meta.metadata.as_ref()?)
}

/// [`archived_at`] of a metadata map.
pub fn archived_at_in(metadata: &JsonMap) -> Option<i64> {
    let value = metadata.get(ARCHIVED_AT_KEY)?;
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|ms| ms as i64))
}

/// Keep the stored `archived_at` across a write that replaces the whole
/// metadata map (`session::set-meta`): only `session::archive` and
/// `session::unarchive` change it, so a client holding an old copy neither
/// unarchives nor re-archives the conversation by writing it back.
pub fn keep_archived_at(stored: Option<&JsonMap>, next: &mut JsonMap) {
    match stored.and_then(|metadata| metadata.get(ARCHIVED_AT_KEY)) {
        Some(value) => {
            next.insert(ARCHIVED_AT_KEY.to_string(), value.clone());
        }
        None => {
            next.remove(ARCHIVED_AT_KEY);
        }
    }
}

fn meta_str<'a>(meta: &'a SessionMeta, key: &str) -> Option<&'a str> {
    meta.metadata
        .as_ref()?
        .get(key)?
        .as_str()
        .filter(|value| !value.is_empty())
}

/// Whether `meta` is a child conversation, which `session::archive` refuses:
/// its metadata has `spawned_by` (any value, the mark `roots: true` reads), or
/// a parent the tree walk follows (a non-empty `parent_session_id` or
/// `side_chat_of` string). `parent_session_id: ""` is a root, as everywhere.
pub fn is_child(meta: &SessionMeta) -> bool {
    meta.metadata
        .as_ref()
        .is_some_and(|metadata| metadata.contains_key("spawned_by"))
        || parent_id(meta).is_some()
}

/// Whether `meta` is a side chat: a non-empty `metadata.side_chat_of` string
/// (what `session::list { side_chats: false }` leaves out).
pub fn is_side_chat(meta: &SessionMeta) -> bool {
    meta_str(meta, "side_chat_of").is_some()
}

/// The id of `meta`'s parent: `metadata.parent_session_id`, else
/// `metadata.side_chat_of` (non-empty strings only).
fn parent_id(meta: &SessionMeta) -> Option<&str> {
    meta_str(meta, "parent_session_id").or_else(|| meta_str(meta, "side_chat_of"))
}

/// `session/invalid_request` when a write other than `session::archive` /
/// `session::unarchive` names `archived_at` (D16): `create` / `ensure`
/// metadata, `patch-meta` `set` / `unset`, `set-harness` `unset`.
pub fn refuse_archived_at_write<'k>(
    mut keys: impl Iterator<Item = &'k str>,
) -> Result<(), SessionError> {
    if keys.any(|key| key == ARCHIVED_AT_KEY) {
        return Err(SessionError::InvalidRequest(
            "archived_at is written by session::archive and session::unarchive".into(),
        ));
    }
    Ok(())
}

/// Every stored session by id, to walk parents without another store read.
pub struct Forest<'a> {
    metas: &'a [SessionMeta],
    by_id: HashMap<&'a str, &'a SessionMeta>,
}

impl<'a> Forest<'a> {
    pub fn new(metas: &'a [SessionMeta]) -> Self {
        let by_id = metas.iter().map(|m| (m.session_id.as_str(), m)).collect();
        Self { metas, by_id }
    }

    pub fn get(&self, session_id: &str) -> Option<&'a SessionMeta> {
        self.by_id.get(session_id).copied()
    }

    fn parent(&self, meta: &SessionMeta) -> Option<&'a SessionMeta> {
        parent_id(meta).and_then(|id| self.get(id))
    }

    /// `meta`, then each ancestor in turn, up to the first unknown parent or
    /// the first session met twice.
    pub fn lineage(&self, meta: &'a SessionMeta) -> Vec<&'a str> {
        let mut out = vec![meta.session_id.as_str()];
        let mut seen: HashSet<&str> = HashSet::from([meta.session_id.as_str()]);
        let mut current = meta;
        while let Some(parent) = self.parent(current) {
            if !seen.insert(parent.session_id.as_str()) {
                break;
            }
            out.push(parent.session_id.as_str());
            current = parent;
        }
        out
    }

    /// The ids of every session that counts as archived. Each session is
    /// walked once: a walk stops at a session already decided and hands its
    /// answer down the path it took.
    pub fn archived_ids(&self) -> HashSet<&'a str> {
        let mut decided: HashMap<&'a str, bool> = HashMap::with_capacity(self.metas.len());
        for meta in self.metas {
            if decided.contains_key(meta.session_id.as_str()) {
                continue;
            }
            let mut path: Vec<&'a str> = Vec::new();
            let mut on_path: HashSet<&'a str> = HashSet::new();
            let mut current = Some(meta);
            let mut archived = false;
            while let Some(session) = current {
                let id = session.session_id.as_str();
                if let Some(&known) = decided.get(id) {
                    archived = known;
                    break;
                }
                if !on_path.insert(id) {
                    // A cycle with no mark on it.
                    break;
                }
                path.push(id);
                if archived_at(session).is_some() {
                    archived = true;
                    break;
                }
                current = self.parent(session);
            }
            for id in path {
                decided.insert(id, archived);
            }
        }
        decided
            .into_iter()
            .filter_map(|(id, archived)| archived.then_some(id))
            .collect()
    }

    /// The sessions whose stored size the trees of `targets` need: each
    /// stored target and every stored session below it. Children are indexed
    /// by parent once per call and the walk goes down from the targets only,
    /// so the cost follows the trees asked for, not every session's
    /// ancestry. A session is listed once, with every target whose tree
    /// holds it; a session met twice in one walk (a cycle) ends that branch,
    /// and an unknown target has no tree. The same members as the sessions
    /// with a target in their [`Forest::lineage`].
    pub fn tree_members(&self, targets: &HashSet<&str>) -> Vec<TreeMember<'a>> {
        let mut children: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for meta in self.metas {
            if let Some(parent) = parent_id(meta) {
                children
                    .entry(parent)
                    .or_default()
                    .push(meta.session_id.as_str());
            }
        }
        let mut order: Vec<&'a str> = Vec::new();
        let mut in_trees_of: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for target in targets {
            let Some(root) = self.get(target) else {
                continue;
            };
            let root = root.session_id.as_str();
            let mut seen: HashSet<&'a str> = HashSet::from([root]);
            let mut stack = vec![root];
            while let Some(id) = stack.pop() {
                let trees = in_trees_of.entry(id).or_insert_with(|| {
                    order.push(id);
                    Vec::new()
                });
                trees.push(root);
                for &child in children.get(id).into_iter().flatten() {
                    if seen.insert(child) {
                        stack.push(child);
                    }
                }
            }
        }
        order
            .into_iter()
            .map(|session_id| TreeMember {
                session_id,
                in_trees_of: in_trees_of.remove(session_id).unwrap_or_default(),
            })
            .collect()
    }
}

/// A session that belongs to the tree of at least one target.
pub struct TreeMember<'a> {
    pub session_id: &'a str,
    /// The targets whose tree holds it (itself included when it is one).
    pub in_trees_of: Vec<&'a str>,
}

/// Each target's tree size, and the size of the union of those trees (every
/// member counted once), from the stored size of each member. A member the
/// store did not answer for counts as a session of no bytes.
pub fn tree_sizes<'a>(
    members: &[TreeMember<'a>],
    stored: &HashMap<String, StoredSize>,
) -> (HashMap<&'a str, SessionSize>, SessionSize) {
    let mut sizes: HashMap<&'a str, SessionSize> = HashMap::new();
    let mut union = SessionSize::default();
    for member in members {
        let own = stored.get(member.session_id).copied().unwrap_or_default();
        add(&mut union, own);
        for target in &member.in_trees_of {
            add(sizes.entry(target).or_default(), own);
        }
    }
    (sizes, union)
}

fn add(size: &mut SessionSize, own: StoredSize) {
    size.transcript_bytes += own.transcript_bytes;
    size.attachment_bytes += own.attachment_bytes;
    size.bytes += own.transcript_bytes + own.attachment_bytes;
    size.sessions += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SessionKind, SessionStatus};
    use serde_json::json;

    fn session(id: &str, metadata: serde_json::Value) -> SessionMeta {
        let metadata: JsonMap = serde_json::from_value(metadata).unwrap();
        SessionMeta {
            session_id: id.into(),
            title: id.into(),
            description: String::new(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: SessionKind::User,
            harness: None,
            earlier_harnesses: None,
            metadata: Some(metadata),
            forked_from: None,
            draft: None,
            draft_attachments: None,
            draft_revision: Some(0),
            draft_unchecked_revision: None,
            created_at: 1,
            updated_at: 1,
            message_count: 0,
        }
    }

    fn sorted(ids: HashSet<&str>) -> Vec<&str> {
        let mut ids: Vec<&str> = ids.into_iter().collect();
        ids.sort();
        ids
    }

    #[test]
    fn archived_follows_parents_and_side_chats() {
        let metas = vec![
            session("root", json!({ "archived_at": 5 })),
            session(
                "sub",
                json!({ "parent_session_id": "root", "spawned_by": "agent" }),
            ),
            session(
                "subsub",
                json!({ "parent_session_id": "sub", "spawned_by": "agent" }),
            ),
            session("side", json!({ "side_chat_of": "root" })),
            session("side-sub", json!({ "parent_session_id": "side" })),
            session("active", json!({})),
            session("active-sub", json!({ "parent_session_id": "active" })),
            session("orphan", json!({ "parent_session_id": "gone" })),
        ];
        let forest = Forest::new(&metas);
        assert_eq!(
            sorted(forest.archived_ids()),
            vec!["root", "side", "side-sub", "sub", "subsub"]
        );
    }

    /// Review B: an empty link is no link, for the refusal and the walk alike.
    #[test]
    fn an_empty_parent_link_is_a_root() {
        let empty = session("e", json!({ "parent_session_id": "", "side_chat_of": "" }));
        assert!(!is_child(&empty));
        assert!(!is_side_chat(&empty));
        let null = session("n", json!({ "parent_session_id": null }));
        assert!(!is_child(&null));
        assert!(is_child(&session("s", json!({ "side_chat_of": "r" }))));
        assert!(is_side_chat(&session("s", json!({ "side_chat_of": "r" }))));
        assert!(is_child(&session("a", json!({ "spawned_by": "" }))));
    }

    #[test]
    fn a_cycle_ends_the_walk() {
        let metas = vec![
            session("a", json!({ "parent_session_id": "b" })),
            session("b", json!({ "parent_session_id": "a" })),
            session("c", json!({ "parent_session_id": "c" })),
            session("x", json!({ "parent_session_id": "y", "archived_at": 1 })),
            session("y", json!({ "parent_session_id": "x" })),
        ];
        let forest = Forest::new(&metas);
        assert_eq!(sorted(forest.archived_ids()), vec!["x", "y"]);
        assert_eq!(forest.lineage(&metas[0]), vec!["a", "b"]);
        assert_eq!(forest.lineage(&metas[2]), vec!["c"]);
    }

    #[test]
    fn only_a_number_marks_a_session() {
        let metas = vec![
            session("n", json!({ "archived_at": null })),
            session("s", json!({ "archived_at": "yesterday" })),
            session("f", json!({ "archived_at": 1.5e12 })),
        ];
        let forest = Forest::new(&metas);
        assert_eq!(sorted(forest.archived_ids()), vec!["f"]);
        assert_eq!(archived_at(&metas[2]), Some(1_500_000_000_000));
    }

    #[test]
    fn children_are_marked_by_any_link() {
        assert!(!is_child(&session("r", json!({ "project_id": "p" }))));
        assert!(!is_child(&session(
            "r",
            json!({ "parent_session_id": null })
        )));
        assert!(is_child(&session("s", json!({ "spawned_by": null }))));
        assert!(is_child(&session("p", json!({ "parent_session_id": "r" }))));
        assert!(is_child(&session("c", json!({ "side_chat_of": "r" }))));
    }

    /// Review (CodeRabbit 4923816908): the walk goes down from the targets,
    /// and finds what the ancestry rule says: every stored session with a
    /// target in its lineage, each once, cycles and unknown links included.
    #[test]
    fn tree_members_are_the_sessions_with_a_target_in_their_lineage() {
        use std::collections::{BTreeMap, BTreeSet};
        // A fixed pseudo-random forest: parents, side chats, empty and
        // unknown links, self-links and longer cycles.
        let mut seed: u64 = 0x5eed;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let metas: Vec<SessionMeta> = (0..300)
            .map(|i| {
                let parent = format!("s{}", next(320));
                let metadata = match next(6) {
                    0 => json!({}),
                    1 => json!({ "parent_session_id": "" }),
                    2 => json!({ "side_chat_of": parent }),
                    _ => json!({ "parent_session_id": parent }),
                };
                session(&format!("s{i}"), metadata)
            })
            .collect();
        let forest = Forest::new(&metas);
        let by_lineage = |targets: &HashSet<&str>| -> BTreeMap<String, BTreeSet<String>> {
            metas
                .iter()
                .filter_map(|meta| {
                    let trees: BTreeSet<String> = forest
                        .lineage(meta)
                        .into_iter()
                        .filter(|id| targets.contains(id))
                        .map(str::to_string)
                        .collect();
                    (!trees.is_empty()).then(|| (meta.session_id.clone(), trees))
                })
                .collect()
        };
        let walked = |targets: &HashSet<&str>| -> BTreeMap<String, BTreeSet<String>> {
            let members = forest.tree_members(targets);
            let out: BTreeMap<String, BTreeSet<String>> = members
                .iter()
                .map(|m| {
                    (
                        m.session_id.to_string(),
                        m.in_trees_of.iter().map(|id| id.to_string()).collect(),
                    )
                })
                .collect();
            assert_eq!(out.len(), members.len(), "a member listed twice");
            out
        };
        let names: Vec<String> = (0..320).map(|i| format!("s{i}")).collect();
        for round in 0..40 {
            let size = [1, 2, 5, 40][round % 4];
            let targets: HashSet<&str> = (0..size)
                .map(|_| names[next(320) as usize].as_str())
                .collect();
            assert_eq!(
                walked(&targets),
                by_lineage(&targets),
                "targets {targets:?}"
            );
        }
        let all: HashSet<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(walked(&all), by_lineage(&all));
    }

    /// One tree asked for in a long chain reads that tree, and the walk ends.
    #[test]
    fn a_deep_chain_is_walked_from_the_target_down() {
        let metas: Vec<SessionMeta> = (0..20_000)
            .map(|i| {
                if i == 0 {
                    session("c0", json!({}))
                } else {
                    session(
                        &format!("c{i}"),
                        json!({ "parent_session_id": format!("c{}", i - 1) }),
                    )
                }
            })
            .collect();
        let forest = Forest::new(&metas);
        assert_eq!(forest.tree_members(&HashSet::from(["c0"])).len(), 20_000);
        assert_eq!(forest.tree_members(&HashSet::from(["c19990"])).len(), 10);
        assert!(forest.tree_members(&HashSet::from(["gone"])).is_empty());
    }

    #[test]
    fn a_tree_size_sums_its_members_once() {
        let metas = vec![
            session("root", json!({})),
            session("sub", json!({ "parent_session_id": "root" })),
            session("side", json!({ "side_chat_of": "root" })),
            session("other", json!({})),
        ];
        let forest = Forest::new(&metas);
        let stored: HashMap<String, StoredSize> = [
            ("root", 100, 1_000),
            ("sub", 10, 0),
            ("side", 1, 5),
            ("other", 7, 0),
        ]
        .into_iter()
        .map(|(id, t, a)| {
            (
                id.to_string(),
                StoredSize {
                    transcript_bytes: t,
                    attachment_bytes: a,
                },
            )
        })
        .collect();
        // A list holding a conversation and its own sub-agent counts the
        // sub-agent once in the union.
        let targets: HashSet<&str> = HashSet::from(["root", "sub"]);
        let members = forest.tree_members(&targets);
        assert_eq!(members.len(), 3);
        let (sizes, union) = tree_sizes(&members, &stored);
        assert_eq!(
            sizes["root"],
            SessionSize {
                bytes: 1_116,
                transcript_bytes: 111,
                attachment_bytes: 1_005,
                sessions: 3,
            }
        );
        assert_eq!(sizes["sub"].bytes, 10);
        assert_eq!(sizes["sub"].sessions, 1);
        assert_eq!(union, sizes["root"]);
    }
}
