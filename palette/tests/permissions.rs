//! What an agent may call, said the same in both files of rules.

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../iii-permissions.yaml"),
    include_str!("../../iii-permissions.yaml"),
];

/// The first rule about `id`, or none: then the person is asked.
fn rule<'a>(file: &'a str, id: &str) -> Option<&'a str> {
    let (_, rules) = file.split_once("\nrules:\n").expect("a list of rules");
    let rules = rules.lines().filter_map(|line| line.strip_prefix("  - "));
    let mut rules = rules.map(|rule| rule.trim().trim_matches('\''));
    rules.find(|rule| {
        let about = rule.trim_start_matches('!');
        about == id
            || about
                .strip_suffix('*')
                .is_some_and(|start| id.starts_with(start))
    })
}

#[test]
fn an_agent_picks_nothing_and_asks_to_search() {
    for file in RULES {
        assert_eq!(rule(file, "palette::picked"), Some("!palette::picked"));
        assert_eq!(rule(file, "palette::search"), None, "it shows chats");
    }
}
