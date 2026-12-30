//! Accessibility-tree snapshot: the model's default perception. Serializes
//! the AX tree as an indented text outline with stable element refs
//! (`e1`, `e2`, …) that `browser::act` / `browser::evaluate` resolve back to
//! CDP backend node ids. Text is what the model reads; refs are how it acts.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use chromiumoxide::cdp::browser_protocol::accessibility::{AxNode, AxPropertyName};

use crate::steps::{self, Element};

/// Roles that carry no signal on their own and are skipped unless named —
/// pure structure the model doesn't need spelled out.
const SKIP_UNNAMED_ROLES: &[&str] = &[
    "none",
    "generic",
    "InlineTextBox",
    "LineBreak",
    "StaticText",
    "paragraph",
];

pub struct SnapshotResult {
    pub tree: String,
    pub refs: HashMap<String, i64>,
    /// What each ref is, for the person who watches an agent act on it.
    pub elements: HashMap<String, Element>,
    pub truncated: bool,
    /// One entry per emitted line, without the `[ref=eN]` suffix: the
    /// ref-stable identity used as the diff-mode baseline (ref names are
    /// session-monotonic, so the same node gets a different name in every
    /// snapshot and raw lines would always differ).
    pub keys: Vec<String>,
    /// The emitted lines with refs, parallel to `keys`; diff mode reports
    /// added lines in this form so they are directly actionable.
    pub lines: Vec<String>,
}

fn ax_value_string(
    v: &Option<chromiumoxide::cdp::browser_protocol::accessibility::AxValue>,
) -> String {
    v.as_ref()
        .and_then(|val| val.value.as_ref())
        .map(|val| match val {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

/// How far up the button is looked for that has the words somebody acts on.
const UP: usize = 8;

/// What an act on this node is on, for a person: the button around its words, or
/// the field around what is written there.
fn acted_on(node: &AxNode, by_id: &HashMap<&str, &AxNode>) -> Element {
    // Whatever is in an editor has for a name what somebody wrote.
    let is_written = |node: &AxNode| {
        let mut properties = node.properties.iter().flatten();
        properties.any(|property| property.name == AxPropertyName::Editable)
    };
    let mut at = Some(node);
    for _ in 0..UP {
        let Some(here) = at else { break };
        let role = ax_value_string(&here.role);
        if steps::is_a_field(&role) || steps::is_for_use(&role) && !is_written(here) {
            return Element::of(&role, &ax_value_string(&here.name));
        }
        let parent = here.parent_id.as_ref();
        at = parent.and_then(|id| by_id.get(id.inner().as_str()).copied());
    }
    match is_written(node) {
        true => Element::a_field(),
        false => Element::of(&ax_value_string(&node.role), &ax_value_string(&node.name)),
    }
}

/// The same for the first node of `Accessibility.getPartialAXTree`, which brings
/// those above it.
pub fn acted_on_first(nodes: &[AxNode]) -> Option<Element> {
    let by_id = nodes.iter().map(|n| (n.node_id.inner().as_str(), n));
    Some(acted_on(nodes.first()?, &by_id.collect()))
}

/// Serialize the flat `Accessibility.getFullAXTree` node list into an
/// indented outline, assigning refs to nodes that are backed by a DOM node.
/// `ref_counter` is the tab's monotonic counter: names continue from where
/// the previous snapshot stopped, so refs from different snapshots, pages or
/// wakes of one tab never collide.
pub fn serialize(nodes: &[AxNode], max_nodes: usize, ref_counter: &AtomicU64) -> SnapshotResult {
    let by_id: HashMap<&str, &AxNode> = nodes
        .iter()
        .map(|n| (n.node_id.inner().as_str(), n))
        .collect();

    let root = nodes.first();
    let mut out = String::new();
    let (mut refs, mut elements) = (HashMap::new(), HashMap::new());
    let mut keys = Vec::new();
    let mut lines = Vec::new();
    let mut emitted = 0usize;
    let mut truncated = false;

    // Iterative DFS: (node id, depth). The AX tree can be deep; no recursion.
    let mut stack: Vec<(&str, usize)> = root
        .map(|r| vec![(r.node_id.inner().as_str(), 0)])
        .unwrap_or_default();

    while let Some((id, depth)) = stack.pop() {
        let Some(node) = by_id.get(id) else { continue };

        if emitted >= max_nodes {
            truncated = true;
            break;
        }

        let role = ax_value_string(&node.role);
        let name = ax_value_string(&node.name);
        let value = ax_value_string(&node.value);
        let skip_line =
            node.ignored || (name.is_empty() && SKIP_UNNAMED_ROLES.contains(&role.as_str()));

        let child_depth = if skip_line { depth } else { depth + 1 };
        if let Some(children) = &node.child_ids {
            for child in children.iter().rev() {
                stack.push((child.inner().as_str(), child_depth));
            }
        }

        if skip_line {
            continue;
        }

        let mut line = format!("{}- {role}", "  ".repeat(depth));
        if !name.is_empty() {
            line.push_str(&format!(" \"{}\"", crate::session::truncate(&name, 120)));
        }
        if !value.is_empty() && value != name {
            line.push_str(&format!(" = {}", crate::session::truncate(&value, 120)));
        }
        keys.push(line.clone());
        if let Some(backend_id) = &node.backend_dom_node_id {
            let r = format!("e{}", ref_counter.fetch_add(1, Ordering::Relaxed) + 1);
            refs.insert(r.clone(), *backend_id.inner());
            elements.insert(r.clone(), acted_on(node, &by_id));
            line.push_str(&format!(" [ref={r}]"));
        }
        lines.push(line.clone());
        out.push_str(&line);
        out.push('\n');
        emitted += 1;
    }

    if truncated {
        out.push_str("… [snapshot truncated: raise max_snapshot_nodes or snapshot a subtree]\n");
    }

    SnapshotResult {
        tree: out,
        refs,
        elements,
        truncated,
        keys,
        lines,
    }
}

/// Diff of the current snapshot against the previous one, over ref-less key
/// lines. Multiset semantics: a line appearing twice before and once now
/// counts one removal. `added` holds indices into the current snapshot's
/// lines so the caller can report the ref-bearing form.
pub struct SnapshotDiffResult {
    pub added: Vec<usize>,
    pub removed: Vec<String>,
    pub unchanged: u64,
}

pub fn diff_keys(previous: &[String], current: &[String]) -> SnapshotDiffResult {
    let mut old_counts: HashMap<&str, i64> = HashMap::new();
    for k in previous {
        *old_counts.entry(k.as_str()).or_default() += 1;
    }
    let mut added = Vec::new();
    let mut unchanged = 0u64;
    for (i, k) in current.iter().enumerate() {
        match old_counts.get_mut(k.as_str()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                unchanged += 1;
            }
            _ => added.push(i),
        }
    }
    let mut removed = Vec::new();
    for k in previous {
        if let Some(n) = old_counts.get_mut(k.as_str())
            && *n > 0
        {
            *n -= 1;
            removed.push(k.clone());
        }
    }
    SnapshotDiffResult {
        added,
        removed,
        unchanged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chromiumoxide::cdp::browser_protocol::accessibility::{AxNodeId, AxValue, AxValueType};
    use chromiumoxide::cdp::browser_protocol::dom::BackendNodeId;
    use serde_json::json;

    fn value(s: &str) -> AxValue {
        AxValue {
            r#type: AxValueType::String,
            value: Some(serde_json::Value::String(s.to_string())),
            related_nodes: None,
            sources: None,
        }
    }

    fn node(id: &str, role: &str, name: &str, children: &[&str], backend: Option<i64>) -> AxNode {
        AxNode {
            node_id: AxNodeId::new(id),
            ignored: false,
            ignored_reasons: None,
            role: Some(value(role)),
            chrome_role: None,
            name: Some(value(name)),
            description: None,
            value: None,
            properties: None,
            parent_id: None,
            child_ids: Some(children.iter().map(|c| AxNodeId::new(*c)).collect()),
            backend_dom_node_id: backend.map(BackendNodeId::new),
            frame_id: None,
        }
    }

    #[test]
    fn an_act_on_words_is_on_the_button_or_the_field_that_has_them() {
        let mut nodes = vec![
            node("1", "RootWebArea", "Mail", &[], None),
            node("2", "button", "Send it", &[], None),
            node("3", "StaticText", "Send", &[], None),
            node("4", "textbox", "Message", &[], None),
            node("5", "StaticText", "Dear Ana", &[], None),
            node("6", "generic", "", &[], None),
            node("7", "link", "Dear Bia", &[], None),
            node("8", "option", "Tuesday", &[], None),
            node("9", "StaticText", "Tuesday", &[], None),
            node("10", "heading", "Inbox", &[], None),
        ];
        let above = [0, 1, 2, 1, 4, 1, 6, 1, 8, 1];
        for (node, above) in nodes.iter_mut().zip(above) {
            node.parent_id = (above > 0).then(|| AxNodeId::new(above.to_string()));
        }
        for written in [3, 4, 5, 6] {
            let richtext =
                json!([{ "name": "editable", "value": { "type": "token", "value": "richtext" } }]);
            nodes[written].properties = Some(serde_json::from_value(richtext).unwrap());
        }
        let by_id: HashMap<_, _> = nodes
            .iter()
            .map(|n| (n.node_id.inner().as_str(), n))
            .collect();
        let field = |name| Element::of("textbox", name);
        let on = [
            Element::unknown(),
            Element::of("button", "Send it"),
            Element::of("button", "Send it"),
            field("Message"),
            field("Message"),
            // An editor that says nothing of itself, and what is in it.
            field(""),
            field(""),
            Element::of("option", ""),
            Element::of("option", ""),
            Element::of("heading", "Inbox"),
        ];
        for (node, on) in nodes.iter().zip(on) {
            assert_eq!(acted_on(node, &by_id), on, "{:?}", node.name);
        }
    }

    #[test]
    fn serializes_named_nodes_with_refs() {
        let nodes = vec![
            node("1", "RootWebArea", "Checkout", &["2", "3"], Some(10)),
            node("2", "button", "Place order", &[], Some(11)),
            node("3", "generic", "", &[], Some(12)),
        ];
        let result = serialize(&nodes, 100, &AtomicU64::new(0));
        assert!(result.tree.contains("RootWebArea \"Checkout\" [ref=e1]"));
        assert!(result.tree.contains("  - button \"Place order\" [ref=e2]"));
        assert!(!result.tree.contains("generic"));
        assert_eq!(result.refs.get("e2"), Some(&11));
        assert!(!result.truncated);
        assert_eq!(result.keys.len(), result.lines.len());
        assert!(result.keys[1].ends_with("\"Place order\""));
        assert!(result.lines[1].ends_with("[ref=e2]"));
    }

    #[test]
    fn ref_names_continue_across_snapshots() {
        let nodes = vec![node("1", "RootWebArea", "App", &[], Some(10))];
        let counter = AtomicU64::new(0);
        let first = serialize(&nodes, 100, &counter);
        let second = serialize(&nodes, 100, &counter);
        assert!(first.refs.contains_key("e1"));
        assert!(second.refs.contains_key("e2"));
        assert!(!second.refs.contains_key("e1"));
    }

    #[test]
    fn unnamed_skip_roles_collapse_but_children_survive() {
        let nodes = vec![
            node("1", "RootWebArea", "App", &["2"], None),
            node("2", "generic", "", &["3"], Some(20)),
            node("3", "link", "Docs", &[], Some(21)),
        ];
        let result = serialize(&nodes, 100, &AtomicU64::new(0));
        assert!(result.tree.contains("- link \"Docs\""));
        // link is nested under the root, not under the skipped generic
        assert!(result.tree.contains("\n  - link"));
    }

    #[test]
    fn truncates_at_cap() {
        let mut nodes = vec![node("1", "RootWebArea", "App", &["2", "3", "4"], None)];
        for i in 2..=4 {
            nodes.push(node(
                &i.to_string(),
                "button",
                &format!("b{i}"),
                &[],
                Some(i),
            ));
        }
        let result = serialize(&nodes, 2, &AtomicU64::new(0));
        assert!(result.truncated);
        assert!(result.tree.contains("[snapshot truncated"));
    }

    #[test]
    fn diff_reports_added_removed_unchanged() {
        let previous = vec!["- a".to_string(), "- b".to_string(), "- b".to_string()];
        let current = vec!["- a".to_string(), "- b".to_string(), "- c".to_string()];
        let diff = diff_keys(&previous, &current);
        assert_eq!(diff.added, vec![2]);
        assert_eq!(diff.removed, vec!["- b".to_string()]);
        assert_eq!(diff.unchanged, 2);
    }

    #[test]
    fn diff_of_identical_snapshots_is_empty() {
        let keys = vec!["- a".to_string(), "- b".to_string()];
        let diff = diff_keys(&keys, &keys);
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert_eq!(diff.unchanged, 2);
    }
}
