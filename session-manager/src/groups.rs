//! Chat groups: a label the person puts on root conversations, across
//! projects. A group is no record of its own. Every member carries it whole
//! (`metadata.chat_group`), and only the `session::groups` functions write it,
//! for all members in one call. So a group ends with its last member, and a
//! client learns of any change from the members' `session::on-meta-updated`.
//!
//! A call that dies halfway leaves members with two versions; the highest
//! `revision` is the group, and the next save writes it to all of them.
//!
//! A sub-agent or a side chat is in no group, whatever it carries: it goes
//! with its root. A side chat is made by `session::fork`, which keeps the
//! source's group, and loses it with the write that makes it one.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::archive;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionMeta};

/// The metadata key a member carries its group under
/// ([`crate::reserved`]). `session::fork` keeps it: a fork joins its source's.
pub const GROUP_KEY: &str = "chat_group";

const MAX_ID: usize = 64;
const MAX_NAME: usize = 80;
const MAX_ICON: usize = 16;
const MAX_COLOR: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatGroup {
    pub id: String,
    pub name: String,
    /// One or two letters or an emoji, for a client to draw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A colour name, for a client to draw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Groups are listed by it, the smallest first.
    pub position: f64,
    /// Goes up by one with each change to the group itself.
    pub revision: u64,
}

pub fn group_in(metadata: &JsonMap) -> Option<ChatGroup> {
    serde_json::from_value(metadata.get(GROUP_KEY)?.clone()).ok()
}

/// The group a session is in: never a child's, which can't be taken out of one.
pub fn group_of(meta: &SessionMeta) -> Option<ChatGroup> {
    if archive::is_child(meta) {
        return None;
    }
    group_in(meta.metadata.as_ref()?)
}

/// Take the group off a child. For every write that can make a session one, or
/// a root again.
pub fn drop_from_child(meta: &mut SessionMeta) {
    if archive::is_child(meta)
        && let Some(metadata) = meta.metadata.as_mut()
    {
        metadata.remove(GROUP_KEY);
    }
}

/// A group and the conversations in it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct GroupMembers {
    #[serde(flatten)]
    pub group: ChatGroup,
    /// Its members, archived and snoozed ones included.
    pub session_ids: Vec<String>,
}

/// Every group the sessions carry, in list order.
pub fn collect(metas: &[SessionMeta]) -> Vec<GroupMembers> {
    let mut by_id: BTreeMap<String, GroupMembers> = BTreeMap::new();
    for meta in metas {
        let Some(group) = group_of(meta) else {
            continue;
        };
        let entry = by_id
            .entry(group.id.clone())
            .or_insert_with(|| GroupMembers {
                group: group.clone(),
                session_ids: Vec::new(),
            });
        if group.revision > entry.group.revision {
            entry.group = group;
        }
        entry.session_ids.push(meta.session_id.clone());
    }
    let mut groups: Vec<GroupMembers> = by_id.into_values().collect();
    groups.sort_by(|a, b| {
        a.group
            .position
            .total_cmp(&b.group.position)
            .then_with(|| a.group.id.cmp(&b.group.id))
    });
    groups
}

fn refused(message: impl Into<String>) -> SessionError {
    SessionError::InvalidRequest(message.into())
}

/// An id a client chose: what a URL or a file name takes as it is.
pub fn checked_id(id: &str) -> Result<(), SessionError> {
    let fits = !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if fits {
        return Ok(());
    }
    Err(refused(format!(
        "a group id has 1 to {MAX_ID} letters, digits, _ or -"
    )))
}

pub fn checked_name(name: &str) -> Result<String, SessionError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(refused(format!(
            "a group name has 1 to {MAX_NAME} characters on one line"
        )));
    }
    Ok(name.to_string())
}

/// An icon or a colour: short, one word; empty takes it away.
fn checked_word(
    what: &str,
    value: Option<String>,
    max: usize,
) -> Result<Option<String>, SessionError> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let fits = value.chars().count() <= max
        && !value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '<');
    if fits {
        return Ok(Some(value));
    }
    Err(refused(format!(
        "a group {what} has at most {max} characters and no spaces"
    )))
}

pub fn checked_icon(icon: Option<String>) -> Result<Option<String>, SessionError> {
    checked_word("icon", icon, MAX_ICON)
}

pub fn checked_color(color: Option<String>) -> Result<Option<String>, SessionError> {
    checked_word("colour", color, MAX_COLOR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn member(id: &str, group: serde_json::Value) -> SessionMeta {
        serde_json::from_value(json!({
            "session_id": id,
            "title": "",
            "description": "",
            "status": "idle",
            "metadata": { "chat_group": group },
            "created_at": 0,
            "updated_at": 0,
            "message_count": 0
        }))
        .unwrap()
    }

    #[test]
    fn the_highest_revision_is_the_group_and_every_carrier_a_member() {
        let old = json!({ "id": "g", "name": "Old", "position": 2.0, "revision": 1 });
        let new = json!({ "id": "g", "name": "New", "position": 1.0, "revision": 2 });
        let other = json!({ "id": "a", "name": "Other", "position": 1.5, "revision": 9 });
        let metas = [
            member("s1", old.clone()),
            member("s2", new),
            member("s3", other),
            member("s4", old),
            member("s5", json!("g")),
        ];
        let groups = collect(&metas);
        let names: Vec<&str> = groups.iter().map(|g| g.group.name.as_str()).collect();
        assert_eq!(names, ["New", "Other"]);
        assert_eq!(groups[0].session_ids, ["s1", "s2", "s4"]);
    }

    // Prevents: a group that lives on with a side chat nobody sees in it.
    #[test]
    fn a_child_is_in_no_group_whatever_it_carries() {
        let group = json!({ "id": "g", "name": "Week", "position": 0.0, "revision": 1 });
        let child = |key: &str| {
            let mut meta = member("s1", group.clone());
            let metadata = meta.metadata.get_or_insert_with(Default::default);
            metadata.insert(key.to_string(), json!("s0"));
            meta
        };
        for key in ["side_chat_of", "parent_session_id", "spawned_by"] {
            let mut meta = child(key);
            assert_eq!(collect(std::slice::from_ref(&meta)), [], "{key}");
            drop_from_child(&mut meta);
            assert!(!meta.metadata.unwrap().contains_key(GROUP_KEY), "{key}");
        }
        let mut root = child("project_id");
        drop_from_child(&mut root);
        assert_eq!(collect(&[root]).len(), 1);
    }

    #[test]
    fn names_ids_and_icons_are_checked() {
        assert_eq!(checked_name("  This week ").unwrap(), "This week");
        assert!(checked_name(" ").is_err());
        assert!(checked_name("two\nlines").is_err());
        assert!(checked_name(&"x".repeat(81)).is_err());
        assert!(checked_id("grp_1-a").is_ok());
        assert!(checked_id("a/b").is_err());
        assert!(checked_id("").is_err());
        assert_eq!(checked_icon(Some(String::new())).unwrap(), None);
        assert!(checked_icon(Some("two words".into())).is_err());
        // A family emoji is seven characters.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
        assert_eq!(
            checked_icon(Some(family.into())).unwrap().as_deref(),
            Some(family)
        );
    }
}
