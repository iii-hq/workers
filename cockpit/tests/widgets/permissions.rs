//! What an agent may call, said the same in both files of rules.

use cockpit::widgets::functions::catalog;

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../../iii-permissions.yaml"),
    include_str!("../../../iii-permissions.yaml"),
];

/// The first rule that is about `id` decides: `Some(true)` lets it through.
fn free(file: &str, id: &str) -> Option<bool> {
    let (_, rules) = file.split_once("\nrules:\n").expect("a list of rules");
    let rules = rules.lines().filter_map(|line| line.strip_prefix("  - "));
    let mut rules = rules.map(|rule| rule.trim().trim_matches('\''));
    let rule = rules.find(|rule| {
        let about = rule.trim_start_matches('!');
        let start = about.strip_suffix('*');
        about == id || start.is_some_and(|start| id.starts_with(start))
    })?;
    Some(!rule.starts_with('!'))
}

#[test]
fn agents_write_widgets_and_do_nothing_else_with_them() {
    for file in RULES {
        for spec in catalog() {
            let id = spec.about.id;
            let expected = match id {
                // A deny would keep agents from observing it.
                "cockpit::widgets::on-change" => None,
                // The harness and approval-gate have it go by `write`. A rule here
                // would count for itself, also where a person refuses `write`.
                "cockpit::widgets::push" => None,
                _ => Some(spec.about.agents),
            };
            assert_eq!(free(file, id), expected, "{id}");
        }
        for id in [
            "cockpit::widgets::on-conversation-deleted",
            "widget::anything",
        ] {
            assert_eq!(free(file, id), Some(false), "{id}");
        }
    }
}
