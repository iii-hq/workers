//! What an agent may call without asking, said the same in both files of
//! rules.

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../../iii-permissions.yaml"),
    include_str!("../../../iii-permissions.yaml"),
];

const FREE: [&str; 6] = [
    "cockpit::dashboard::get",
    "cockpit::dashboard::look",
    "cockpit::dashboard::widgets",
    "cockpit::dashboard::apply",
    "cockpit::dashboard::undo",
    "cockpit::dashboard::show",
];
const REFUSED: [&str; 14] = [
    "cockpit::dashboard::import",
    "cockpit::dashboard::here",
    "cockpit::dashboard::on-engine-change",
    "cockpit::dashboard::on-session-deleted",
    "cockpit::dashboard::chat::get",
    "cockpit::dashboard::chat::set",
    "cockpit::dashboard::chat::fresh",
    "cockpit::dashboard::chat::harnesses",
    "cockpit::dashboard::chat::talk",
    "cockpit::dashboard::chat::on-changed",
    "cockpit::context::get",
    "cockpit::context::set",
    "cockpit::context::on-changed",
    "cockpit::state::compare-and-set",
];
/// Those that have no id of before, and whether an agent calls them freely.
const OF_NOW: [(&str, bool); 7] = [
    ("cockpit::open", true),
    ("cockpit::here", false),
    ("cockpit::on-open", false),
    ("cockpit::sidebar::get", true),
    ("cockpit::sidebar::apply", true),
    ("cockpit::sidebar::undo", true),
    ("cockpit::sidebar::import", false),
];
/// A deny would keep agents from observing them.
const NO_RULE: [&str; 2] = [
    "cockpit::dashboard::on-changed",
    "cockpit::dashboard::on-show",
];
/// The same, of those that have no id of before.
const NO_RULE_OF_NOW: [&str; 1] = ["cockpit::sidebar::on-changed"];

fn rules(file: &str) -> Vec<&str> {
    let (_, rules) = file.split_once("\nrules:\n").expect("a list of rules");
    let rules = rules.lines().filter_map(|line| line.strip_prefix("  - "));
    rules.map(|rule| rule.trim().trim_matches('\'')).collect()
}

/// The first rule that is about `id` decides: `Some(true)` lets it through.
fn verdict(rules: &[&str], id: &str) -> Option<bool> {
    let about = |rule: &&&str| {
        let rule = rule.trim_start_matches('!');
        rule == id
            || rule
                .strip_suffix('*')
                .is_some_and(|start| id.starts_with(start))
    };
    let rule = rules.iter().find(about)?;
    Some(!rule.starts_with('!'))
}

#[test]
fn both_files_let_agents_arrange_the_dashboard_and_speak_for_no_device() {
    for file in RULES {
        let rules = rules(file);
        for id in FREE {
            assert_eq!(verdict(&rules, id), Some(true), "{id}");
        }
        for id in REFUSED.into_iter().chain(["cockpit::on-config-change"]) {
            assert_eq!(verdict(&rules, id), Some(false), "{id}");
        }
        for id in NO_RULE.into_iter().chain(NO_RULE_OF_NOW) {
            assert_eq!(verdict(&rules, id), None, "{id}");
        }
        for (id, free) in OF_NOW {
            assert_eq!(verdict(&rules, id), Some(free), "{id}");
        }
    }
}

/// What holds for a function holds under its id of before, when the worker was
/// `home`.
#[test]
fn the_ids_of_before_have_the_same_rules() {
    for file in RULES {
        let rules = rules(file);
        for id in FREE.iter().chain(&REFUSED).chain(&NO_RULE) {
            let before = id.replacen("cockpit::", "home::", 1);
            let before = before.replacen("home::dashboard::", "home::", 1);
            assert_eq!(verdict(&rules, &before), verdict(&rules, id), "{before}");
        }
    }
}

/// Every function there is, is decided above.
#[tokio::test]
async fn no_function_is_forgotten() {
    for id in crate::common::every_function().await.into_keys() {
        // One of before has the rules of its other name: see above.
        let id = match id.starts_with("home::") {
            true => iii_renamed_functions::other_name(&id).expect("its other name"),
            false => id,
        };
        let of_now = OF_NOW.iter().map(|(id, _)| id).chain(&NO_RULE_OF_NOW);
        let mut decided = FREE.iter().chain(&REFUSED).chain(&NO_RULE).chain(of_now);
        assert!(decided.any(|known| *known == id), "{id}");
    }
}
