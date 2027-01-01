//! What an agent may call without asking, said the same in both files of
//! rules.

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../../iii-permissions.yaml"),
    include_str!("../../../iii-permissions.yaml"),
];

const FREE: [&str; 6] = [
    "home::get",
    "home::look",
    "home::widgets",
    "home::apply",
    "home::undo",
    "home::show",
];
const REFUSED: [&str; 15] = [
    "home::import",
    "home::here",
    "home::on-engine-change",
    "home::on-session-deleted",
    "home::chat::get",
    "home::chat::set",
    "home::chat::fresh",
    "home::chat::harnesses",
    "home::chat::talk",
    "home::chat::on-changed",
    "home::context::get",
    "home::context::set",
    "home::context::on-changed",
    "cockpit::state::compare-and-set",
    "home::state::compare-and-set",
];
/// A deny would keep agents from observing them.
const NO_RULE: [&str; 2] = ["home::on-changed", "home::on-show"];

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
fn both_files_let_agents_arrange_home_and_speak_for_no_device() {
    for file in RULES {
        let rules = rules(file);
        for id in FREE {
            assert_eq!(verdict(&rules, id), Some(true), "{id}");
        }
        for id in REFUSED {
            assert_eq!(verdict(&rules, id), Some(false), "{id}");
        }
        for id in NO_RULE {
            assert_eq!(verdict(&rules, id), None, "{id}");
        }
    }
}

/// Every function there is, is decided above.
#[tokio::test]
async fn no_function_is_forgotten() {
    let functions =
        iii_function_titles::registered(async |iii| cockpit::dashboard::boot::start(iii)).await;
    for id in functions.keys() {
        let decided = FREE.iter().chain(&REFUSED).chain(&NO_RULE);
        assert!(decided.clone().any(|known| known == id), "{id}");
    }
}
