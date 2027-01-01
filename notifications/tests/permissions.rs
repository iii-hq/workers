//! What an agent may call without asking, said the same in both files of
//! rules.

/// The rules for agents: this worker's, and the ones of the repository.
const RULES: [&str; 2] = [
    include_str!("../iii-permissions.yaml"),
    include_str!("../../iii-permissions.yaml"),
];

const FREE: [&str; 5] = [
    "notifications::send",
    "notifications::withdraw",
    "notifications::list",
    "notifications::settings::get",
    "notifications::chat::set",
];
const REFUSED: [&str; 15] = [
    "notifications::on-config-change",
    "notifications::ways::list",
    "notifications::ways::set",
    "notifications::ways::quiet",
    "notifications::ways::test",
    "notifications::on-ways-changed",
    "notifications::settings::questions",
    "notifications::settings::set",
    "notifications::on-settings-changed",
    "notifications::present",
    "notifications::shown",
    "notifications::close",
    "notifications::on-changed",
    "notifications::on-session-deleted",
    "notifications::state::compare-and-set",
];
const NO_RULE: [&str; 0] = [];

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
fn both_files_let_agents_tell_the_person_and_speak_for_no_device() {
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
        iii_function_titles::registered(async |iii| iii_notifications::boot::start(iii, false))
            .await;
    assert_eq!(
        functions["notifications::on-config-change"]["internal"],
        true
    );
    for id in functions.keys() {
        let decided = FREE.iter().chain(&REFUSED).chain(&NO_RULE);
        assert!(decided.clone().any(|known| known == id), "{id}");
    }
}
