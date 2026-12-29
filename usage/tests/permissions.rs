//! What an agent may call without asking, said the same in both files of
//! rules.

const RULES: [&str; 2] = [
    include_str!("../iii-permissions.yaml"),
    include_str!("../../iii-permissions.yaml"),
];

#[test]
fn agents_read_what_was_used_and_throw_nothing_away() {
    for file in RULES {
        let lines = file.lines().map(str::trim);
        let rules: Vec<_> = lines
            .filter(|line| line.contains("usage::") && line.starts_with("- "))
            .collect();
        for rule in [
            "- '!usage::forget'",
            "- '!usage::export'",
            "- '!usage::everywhere'",
            "- '!*::usage::source'",
            "- '!usage::state::*'",
            "- usage::report",
        ] {
            assert!(rules.contains(&rule), "{rule}: {rules:?}");
        }
    }
}
