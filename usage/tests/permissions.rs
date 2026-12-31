//! What an agent may call without asking, the same by both files of rules.

const RULES: [&str; 2] = [
    include_str!("../iii-permissions.yaml"),
    include_str!("../../iii-permissions.yaml"),
];

/// Whether `rule`, in which `*` is anything, names `function`.
fn names(rule: &str, function: &str) -> bool {
    match rule.split_once('*') {
        None => rule == function,
        Some((start, rest)) => function.strip_prefix(start).is_some_and(|left| {
            let mut ends = left.char_indices().map(|(at, _)| at).chain([left.len()]);
            ends.any(|at| names(rest, &left[at..]))
        }),
    }
}

/// The first rule that names `function` decides.
fn allowed(file: &str, function: &str) -> bool {
    let rules = file
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "));
    let mut rules = rules.map(|rule| rule.trim_matches('\''));
    let rule = rules.find(|rule| names(rule.trim_start_matches('!'), function));
    !rule.unwrap_or("!").starts_with('!')
}

#[test]
fn agents_read_what_was_used_and_throw_nothing_away() {
    for file in RULES {
        assert!(allowed(file, "usage::report"));
        for function in [
            "usage::forget",
            "usage::export",
            "usage::everywhere",
            "other::usage::source",
            "usage::state::get",
        ] {
            assert!(!allowed(file, function), "{function}");
        }
    }
    let too_early = RULES[0].replace("rules:\n", "rules:\n  - 'usage::*'\n");
    assert!(
        allowed(&too_early, "usage::forget"),
        "the first one decides"
    );
}
