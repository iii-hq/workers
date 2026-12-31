//! Accessibility-tree snapshot: the model's default perception. Serializes
//! the AX tree as an indented text outline with stable element refs
//! (`e1`, `e2`, …) that `browser::act` / `browser::evaluate` resolve back to
//! CDP backend node ids. Text is what the model reads; refs are how it acts.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use chromiumoxide::cdp::browser_protocol::accessibility::{AxNode, AxPropertyName, AxValue};
use chromiumoxide::cdp::browser_protocol::dom::BackendNodeId;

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
    /// What each ref is, for the person who watches an agent act on it. Without
    /// those that this tree doesn't tell.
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
/// Nodes looked through for what somebody wrote. Where there are more, it may be.
const MOST: usize = 500;

fn role(node: &AxNode) -> &str {
    let role = node.role.as_ref().and_then(|role| role.value.as_ref());
    role.and_then(|role| role.as_str()).unwrap_or_default()
}

fn property(node: &AxNode, name: AxPropertyName) -> Option<&AxValue> {
    let mut properties = node.properties.iter().flatten();
    let found = properties.find(|property| property.name == name)?;
    Some(&found.value)
}

/// Written in, or in what is.
fn is_editable(node: &AxNode) -> bool {
    property(node, AxPropertyName::Editable).is_some()
}

/// A button that opens a list: what is on it was chosen there.
fn shows_a_choice(node: &AxNode) -> bool {
    let opens = property(node, AxPropertyName::HasPopup).and_then(|opens| opens.value.as_ref());
    opens.is_some_and(|opens| opens == "listbox")
}

fn related(node: &AxNode, name: AxPropertyName) -> impl Iterator<Item = BackendNodeId> {
    let nodes = property(node, name).and_then(|value| value.related_nodes.as_ref());
    let nodes = nodes.into_iter().flatten();
    nodes.map(|node| node.backend_dom_node_id)
}

/// What this node has its name from, when that is elsewhere.
fn labels(node: &AxNode) -> impl Iterator<Item = BackendNodeId> {
    related(node, AxPropertyName::Labelledby)
}

/// The accessibility tree of a page, or a part of it.
struct Tree<'a> {
    by_id: HashMap<&'a str, &'a AxNode>,
    by_element: HashMap<BackendNodeId, &'a AxNode>,
    /// What stands elsewhere here than in the page.
    owned: HashSet<BackendNodeId>,
}

impl<'a> Tree<'a> {
    fn new(nodes: impl IntoIterator<Item = &'a AxNode>) -> Self {
        let (mut by_id, mut by_element) = (HashMap::new(), HashMap::new());
        let mut owned = HashSet::new();
        for node in nodes {
            by_id.insert(node.node_id.inner().as_str(), node);
            by_element.extend(node.backend_dom_node_id.map(|id| (id, node)));
            owned.extend(related(node, AxPropertyName::Owns));
        }
        Self {
            by_id,
            by_element,
            owned,
        }
    }

    /// The node, and those above it.
    fn above(&self, node: &'a AxNode) -> impl Iterator<Item = &'a AxNode> {
        let parent = |node: &&AxNode| {
            let id = node.parent_id.as_ref()?;
            self.by_id.get(id.inner().as_str()).copied()
        };
        std::iter::successors(Some(node), parent).take(MOST)
    }

    /// These, and what is in them. What is not there is left out.
    fn within(&self, mut left: Vec<&'a AxNode>) -> impl Iterator<Item = &'a AxNode> {
        std::iter::from_fn(move || {
            let node = left.pop()?;
            let children = node.child_ids.iter().flatten();
            left.extend(children.filter_map(|id| self.by_id.get(id.inner().as_str())));
            Some(node)
        })
    }

    /// The button around these words, or the field around what is written there.
    /// None: an editor that says nothing of itself.
    fn on(&self, node: &'a AxNode) -> Option<&'a AxNode> {
        // Whatever is in an editor has for a name what somebody wrote, also a part
        // that can't be written in, such as whom they mention.
        let is_written = self.above(node).any(is_editable);
        let is_it = |node: &&AxNode| {
            let role = role(node);
            steps::is_a_field(role) || !is_written && steps::is_for_use(role)
        };
        let on = self.above(node).take(UP).find(is_it);
        on.or((!is_written).then_some(node))
    }

    /// What an act on this node is on, for a person. `besides`: what else its name
    /// is made of.
    fn acted_on(&self, node: &'a AxNode, besides: &'a [AxNode]) -> Element {
        let Some(on) = self.on(node) else {
            return Element::a_field();
        };
        let name = ax_value_string(&on.name);
        let is_said = !name.is_empty() && !self.is_named_by_writing(on, besides);
        Element::of(role(on), if is_said { &name } else { "" })
    }

    /// What the name of this is made of, as far as it is there: what is in it, and in
    /// its labels, and in theirs. True for a label. One more than anybody looks
    /// through, at most.
    fn parts(&self, on: &'a AxNode, besides: &'a [AxNode]) -> Vec<(&'a AxNode, bool)> {
        let is_field = steps::is_a_field(role(on));
        let labels_of = |node| {
            let there = labels(node).filter_map(|label| self.by_element.get(&label).copied());
            there.map(|label| (label, true))
        };
        // A field's own text is not its name.
        let is_own = |node| self.above(node).any(|above| above.node_id == on.node_id);
        let own = (!is_field).then_some((on, false));
        let besides = besides.iter().map(|node| (node, false));
        let mut left: Vec<_> = labels_of(on).chain(own).chain(besides).collect();
        let (mut parts, mut seen) = (Vec::new(), HashSet::new());
        while let Some((node, is_label)) = left.pop() {
            if !is_label && is_field && is_own(node) || !seen.insert(&node.node_id) {
                continue;
            }
            parts.push((node, is_label));
            if parts.len() > MOST {
                break;
            }
            let children = node.child_ids.iter().flatten();
            let children = children.filter_map(|id| self.by_id.get(id.inner().as_str()));
            left.extend(children.map(|child| (*child, false)));
            left.extend(labels_of(node));
        }
        parts
    }

    /// Its name has what is in a field or an editor: one that is in it, or in its
    /// label, as in "Other: ____", or around that.
    fn is_named_by_writing(&self, on: &'a AxNode, besides: &'a [AxNode]) -> bool {
        // A field can be a part of its own label, as in "Extend by ____ minutes", or
        // have it in what is written there.
        let is_around = |above: &AxNode| {
            is_editable(above) || steps::is_a_field(role(on)) && above.node_id == on.node_id
        };
        let is_written = |&(node, is_label): &(&'a AxNode, bool)| {
            let is_chosen = steps::is_a_field(role(node)) || shows_a_choice(node);
            is_chosen || is_editable(node) || is_label && self.above(node).any(is_around)
        };
        let parts = self.parts(on, besides);
        parts.len() > MOST || parts.iter().any(is_written)
    }

    /// The same in the tree of a whole page. None: that doesn't tell what its name is
    /// made of, as with a hidden label, or a part that `aria-owns` took from where it
    /// is. There may be a field, or an editor around it.
    fn known(&self, node: &'a AxNode) -> Option<Element> {
        let is_in_sight = |label| {
            self.within(vec![label])
                .take(MOST)
                .any(|node| !node.ignored)
        };
        let is_owned = |node: &AxNode| {
            let id = node.backend_dom_node_id;
            id.is_some_and(|id| self.owned.contains(&id))
        };
        let is_told = |on: &'a AxNode| {
            let has_all = |node| labels(node).all(|label| self.by_element.contains_key(&label));
            !self.above(on).any(is_owned)
                && self.parts(on, &[]).iter().all(|&(node, is_label)| {
                    let is_there =
                        !is_label || is_in_sight(node) && !self.above(node).any(is_owned);
                    is_there && !is_owned(node) && has_all(node)
                })
                && has_all(on)
        };
        let element = self.acted_on(node, &[]);
        let is_known = !element.has_a_name() || self.on(node).is_none_or(is_told);
        is_known.then_some(element)
    }

    /// None: it has no name that is said, or none that anybody can ask about.
    fn named(&self, node: &'a AxNode) -> Option<Named> {
        let on = self.on(node)?;
        let element = on.backend_dom_node_id?;
        if role(on) == "RootWebArea" || ax_value_string(&on.name).is_empty() {
            return None;
        }
        let is_field = steps::is_a_field(role(on));
        let is_there = |node: &AxNode| {
            let mut children = node.child_ids.iter().flatten();
            role(node) == "StaticText"
                || children.all(|id| self.by_id.contains_key(id.inner().as_str()))
        };
        let is_whole = is_field || self.within(vec![on]).all(is_there);
        Some(Named {
            on: element,
            is_field,
            left_out: labels(on).chain((!is_whole).then_some(element)).collect(),
        })
    }
}

/// What an act is on, when it has a name.
#[derive(Debug, PartialEq)]
pub struct Named {
    pub on: BackendNodeId,
    pub is_field: bool,
    /// What the name is made of and is not in the tree.
    pub left_out: Vec<BackendNodeId>,
}

/// The same for the first node of `Accessibility.getPartialAXTree`, which brings
/// those above it. `besides`: all that is in what `named_first` says is left out.
pub fn acted_on_first(nodes: &[AxNode], besides: &[AxNode]) -> Option<Element> {
    // A node that is in both says who is above it here.
    let tree = Tree::new(besides.iter().chain(nodes));
    Some(tree.acted_on(nodes.first()?, besides))
}

pub fn named_first(nodes: &[AxNode]) -> Option<Named> {
    Tree::new(nodes).named(nodes.first()?)
}

/// Serialize the flat `Accessibility.getFullAXTree` node list into an
/// indented outline, assigning refs to nodes that are backed by a DOM node.
/// `ref_counter` is the tab's monotonic counter: names continue from where
/// the previous snapshot stopped, so refs from different snapshots, pages or
/// wakes of one tab never collide.
pub fn serialize(nodes: &[AxNode], max_nodes: usize, ref_counter: &AtomicU64) -> SnapshotResult {
    let tree = Tree::new(nodes);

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
        let Some(node) = tree.by_id.get(id) else {
            continue;
        };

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
            elements.extend(tree.known(node).map(|element| (r.clone(), element)));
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
        let tree = Tree::new(&nodes);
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
            assert_eq!(tree.acted_on(node, &[]), on, "{:?}", node.name);
        }
    }

    // Prevents: whoever watches reads what somebody typed, as it is a part of the
    // name of something else.
    #[test]
    fn a_name_that_has_what_somebody_wrote_is_not_said() {
        let mut nodes = vec![
            node("1", "RootWebArea", "Survey", &["2", "5", "8"], None),
            node("2", "generic", "", &["3"], Some(2)),
            node("3", "link", "@Ana", &["4"], Some(3)),
            node("4", "StaticText", "@Ana", &[], Some(4)),
            node("5", "tab", "Rename Ana", &["6"], Some(5)),
            node("6", "generic", "", &["7"], Some(6)),
            node("7", "textbox", "", &[], Some(7)),
            node("8", "LabelText", "", &["9", "10", "11"], Some(8)),
            node("9", "checkbox", "Other Ana", &[], Some(9)),
            node("10", "StaticText", "Other ", &[], Some(10)),
            node("11", "textbox", "Which", &[], Some(11)),
            node("12", "checkbox", "News", &[], Some(12)),
            node("13", "LabelText", "", &["12", "14"], Some(13)),
            node("14", "StaticText", "News", &[], Some(14)),
            node("15", "button", "Help", &[], Some(15)),
            node("16", "generic", "", &["17"], Some(16)),
            node("17", "StaticText", "Help", &[], Some(17)),
        ];
        for at in 0..nodes.len() {
            let (id, children) = (nodes[at].node_id.clone(), nodes[at].child_ids.clone());
            let is_child = |n: &AxNode| children.iter().flatten().any(|c| *c == n.node_id);
            for child in nodes.iter_mut().filter(|n| is_child(n)) {
                child.parent_id = Some(id.clone());
            }
        }
        let mut has = |at: usize, name: &str, value: serde_json::Value| {
            let property = json!([{ "name": name, "value": value }]);
            nodes[at - 1].properties = Some(serde_json::from_value(property).unwrap());
        };
        // The link in this editor can't be edited.
        has(
            2,
            "editable",
            json!({ "type": "token", "value": "richtext" }),
        );
        for (labelled, label) in [(9, 8), (12, 13), (11, 99), (15, 16)] {
            let label = json!([{ "backendDOMNodeId": label }]);
            let label = json!({ "type": "nodeList", "relatedNodes": label });
            has(labelled, "labelledby", label);
        }
        let on = |at: usize| Tree::new(&nodes).acted_on(&nodes[at - 1], &[]);
        let (field, checkbox) = (Element::a_field(), |name| Element::of("checkbox", name));
        for (at, on_it) in [
            (3, field.clone()),
            (4, field.clone()),
            (5, Element::of("tab", "")),
            (7, field),
            (9, checkbox("")),
            (11, Element::of("textbox", "Which")),
            (12, checkbox("News")),
        ] {
            assert_eq!(on(at), on_it, "{at}");
        }
        let known = |nodes: &[AxNode], at: usize| Tree::new(nodes).known(&nodes[at - 1]);
        assert_eq!(
            (known(&nodes, 9), known(&nodes, 11)),
            (Some(checkbox("")), None)
        );
        assert_eq!(known(&nodes, 15), Some(Element::of("button", "Help")));
        nodes[16 - 1].ignored = true;
        assert_eq!(known(&nodes, 15), Some(Element::of("button", "Help")));
        nodes[17 - 1].ignored = true;
        assert_eq!(known(&nodes, 15), None);
        // More than anybody looks through.
        let rows: Vec<String> = (0..MOST).map(|n| format!("r{n}")).collect();
        let children: Vec<&str> = rows.iter().map(String::as_str).collect();
        let mut many = vec![node("1", "tab", "Ana", &children, None)];
        many.extend(rows.iter().map(|row| node(row, "generic", "", &[], None)));
        assert_eq!(acted_on_first(&many, &[]), Some(Element::of("tab", "")));
        many.pop();
        assert_eq!(acted_on_first(&many, &[]), Some(Element::of("tab", "Ana")));
    }

    // Prevents: the same by a longer way. An editor is around the label and not in it, a
    // label has a label, a button shows what was chosen, `aria-owns` took it from
    // where it is.
    #[test]
    fn no_way_to_a_name_goes_past_what_somebody_wrote() {
        let mut nodes = vec![
            node(
                "1",
                "RootWebArea",
                "Mail",
                &["2", "4", "5", "7", "8", "9", "11", "13", "14"],
                None,
            ),
            node("2", "generic", "", &["3"], Some(2)),
            // It doesn't say that an editor is around it.
            node("3", "generic", "Ana", &[], Some(3)),
            node("4", "button", "Ana", &[], Some(4)),
            node("5", "button", "Go to Ana", &["6"], Some(5)),
            node("6", "image", "Ana", &[], Some(6)),
            node("7", "button", "Ana", &[], Some(7)),
            node("8", "button", "Mine", &[], Some(8)),
            node("9", "textbox", "Ana", &["10"], Some(9)),
            node("10", "heading", "Ana", &[], Some(10)),
            node("11", "list", "", &["12"], Some(11)),
            node("12", "link", "Ana", &[], Some(12)),
            node("13", "button", "Mine", &[], Some(13)),
            node("14", "generic", "Mine", &[], Some(14)),
        ];
        for at in 0..nodes.len() {
            let (id, children) = (nodes[at].node_id.clone(), nodes[at].child_ids.clone());
            let is_child = |n: &AxNode| children.iter().flatten().any(|c| *c == n.node_id);
            for child in nodes.iter_mut().filter(|n| is_child(n)) {
                child.parent_id = Some(id.clone());
            }
        }
        let editable =
            json!({ "name": "editable", "value": { "type": "token", "value": "richtext" } });
        let popup = json!({ "name": "hasPopup", "value": { "type": "token", "value": "listbox" } });
        let to = |name: &str, on: i64| {
            let nodes = json!([{ "backendDOMNodeId": on }]);
            json!({ "name": name, "value": { "type": "nodeList", "relatedNodes": nodes } })
        };
        for (at, property) in [
            (2, editable.clone()),
            (4, to("labelledby", 3)),
            (6, to("labelledby", 3)),
            (7, popup),
            (8, to("labelledby", 14)),
            (9, to("labelledby", 10)),
            (11, to("owns", 12)),
            (13, to("labelledby", 8)),
        ] {
            nodes[at - 1].properties = Some(serde_json::from_value(json!([property])).unwrap());
        }
        let tree = Tree::new(&nodes);
        let (button, field) = (|name| Some(Element::of("button", name)), Element::a_field());
        for (at, on) in [
            (4, button("")),
            (5, button("")),
            (7, button("")),
            (8, button("Mine")),
            (9, Some(field.clone())),
            (10, Some(field)),
            // The page has to say.
            (12, None),
            (13, button("Mine")),
        ] {
            assert_eq!(tree.known(&nodes[at - 1]), on, "{at}");
        }
        // One label of a label is out of sight.
        nodes[14 - 1].ignored = true;
        let tree = Tree::new(&nodes);
        assert_eq!(tree.known(&nodes[8 - 1]), None);
        assert_eq!(tree.known(&nodes[13 - 1]), None);
    }

    // What is asked for by an element has no more than those above it.
    #[test]
    fn what_a_name_is_made_of_is_asked_for_when_it_is_not_there() {
        let in_a = |parent: &str, mut node: AxNode| {
            node.parent_id = Some(AxNodeId::new(parent));
            node
        };
        let icon = in_a("2", node("3", "image", "", &[], Some(3)));
        let button = |children: &[&str]| node("2", "button", "Save Ana", children, Some(2));
        let text = in_a("2", node("4", "StaticText", "Save", &["-1"], Some(4)));
        let field = in_a("2", node("5", "textbox", "", &["6"], Some(5)));
        let whole = [button(&["4"]), text.clone()];
        let left_out = |nodes: &[AxNode]| named_first(nodes).map(|named| named.left_out);
        assert_eq!(left_out(&whole), Some(vec![]));
        let save = |name| Some(Element::of("button", name));
        assert_eq!(acted_on_first(&whole, &[]), save("Save Ana"));
        let part = [icon, button(&["3", "4", "5"])];
        assert_eq!(left_out(&part), Some(vec![BackendNodeId::new(2)]));
        assert_eq!(acted_on_first(&part, &[text]), save("Save Ana"));
        assert_eq!(
            acted_on_first(&part, std::slice::from_ref(&field)),
            save("")
        );
        // Nobody asks for all of a field, or of what has no name.
        assert_eq!(left_out(&[field, button(&["5"])]), None);
        let mut own = node("5", "textbox", "Which", &["6"], Some(5));
        own.parent_id = Some(AxNodeId::new("2"));
        assert_eq!(left_out(&[own, button(&["5"])]), Some(vec![]));
        let page = node("1", "RootWebArea", "Ana", &["2"], Some(1));
        assert_eq!(left_out(&[page]), None);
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
