//! Which functions a widget may have in its lists, and which of them run
//! without a touch. The rules of its conversation come after these.

use iii_read_functions::{READ, SPENDS, TELLS, more_in};
use serde_json::Value;

use crate::widgets::others::Function;

/// Whole families that no widget calls or observes, whatever its conversation
/// may: what is said in conversations and what they are allowed, secrets and
/// settings, which workers there are, and what the person's app shows and how.
const FAMILIES: [&str; 9] = [
    "session",
    "harness",
    "approval",
    "secrets",
    "configuration",
    "compose",
    "cockpit",
    // The Dashboard by its ids of before.
    "home",
    "widget",
];

/// They call a function of their payload's choosing, which would be one the
/// person wasn't told of.
const CARRIERS: [&str; 14] = [
    "bridge.invoke",
    "bridge.invoke_async",
    "queue::enqueue",
    "fp::pipe",
    "fp::batch",
    "cron::schedules::create",
    "cron::schedules::update",
    "mesh::call",
    "code-runner::run",
    "code-runner::register_function",
    "sandbox-code-runner::run",
    "sandbox-code-runner::register_function",
    "workflow::run",
    "workflow::start",
];

/// Why no widget calls `function_id`, or observes it, when none does.
pub fn never(function_id: &str, observes: bool) -> Option<String> {
    // A mesh writes the machine before the function's own id.
    let mut parts: Vec<&str> = function_id.split("::").collect();
    parts.pop();
    if let Some(family) = FAMILIES.iter().find(|family| parts.contains(family)) {
        return Some(format!("no widget reaches {family}::*"));
    }
    let own = |id: &&&str| function_id == **id || function_id.ends_with(&format!("::{id}"));
    if CARRIERS.iter().find(own).is_some() {
        return Some("it calls other functions, and a widget lists each one it calls".to_string());
    }
    let harmless = if observes { TELLS } else { READ };
    if function_id.starts_with("engine::") && !harmless.contains(&function_id) {
        return Some("a widget doesn't change the engine".to_string());
    }
    None
}

/// Whether it runs by itself: the table that iii's workers share says that it
/// only reads, or its own worker does. The agent's word is not asked.
pub fn only_reads(function_id: &str, known: Option<&Function>) -> bool {
    READ.contains(&function_id) || known.is_some_and(|known| known.read_only)
}

/// The name in `given` that makes more of a function than reading it, or than hearing
/// of its calls, by the same two: with it, it runs at a touch, and isn't observed.
pub fn does_more(function_id: &str, known: Option<&Function>, given: &Value) -> Option<String> {
    more_in(
        function_id,
        known.map_or(&[], |known| &known.more_with),
        given,
    )
}

/// Whether each call of it spends the quota of a service outside, by the same two.
pub fn spends(function_id: &str, known: Option<&Function>) -> bool {
    SPENDS.contains(&function_id) || known.is_some_and(|known| known.spends_quota)
}

/// Why no widget observes `function_id`, unless it is known to only tell of what
/// happened, by the same two. Observing another one may make a route, a trigger or a
/// place in a queue, and nobody touched anything.
pub fn not_told(function_id: &str, known: Option<&Function>) -> Option<String> {
    let tells = TELLS.contains(&function_id) || known.is_some_and(|known| known.tells_only);
    (!tells).then(|| {
        format!(
            "nothing says that observing '{function_id}' does no more than hear of it, and a widget observes nothing \
             else. Read what it is about with a function of `calls`, when the widget opens and at a touch. If it is \
             of a worker you write, and observing it changes nothing, register it with the metadata {{ \
             \"tells_only\": true }}"
        )
    })
}

/// A function's id, as the engine takes one.
pub fn is_an_id(text: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || ":._-/".contains(c);
    text.len() <= 200 && text.contains("::") && text.chars().all(fine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_functions_are_in_no_widget() {
        for id in [
            "session::get",
            "harness::send",
            "harness::outside::answer",
            "approval::evaluate",
            "secrets::form::ask",
            "configuration::set",
            "compose::add",
            "cockpit::widgets::write",
            "cockpit::dashboard::get",
            "cockpit::dashboard::apply",
            "home::get",
            "home::apply",
            "widget::call",
            "laptop::compose::add",
            "fp::pipe",
            "laptop::fp::batch",
            "engine::queue::enqueue",
            "bridge.invoke",
            "engine::workers::register",
        ] {
            assert!(
                never(id, false).is_some() && never(id, true).is_some(),
                "{id}"
            );
        }
        for id in [
            "kanban::sessions::project",
            "engine::functions::list",
            "storage::putObject",
            "state::set",
            "shell::exec",
        ] {
            assert_eq!(never(id, false), None, "{id}");
        }
    }

    #[test]
    fn what_the_engine_tells_is_observed_and_never_called() {
        assert_eq!(never("engine::on-workers-changed", true), None);
        assert!(never("engine::on-workers-changed", false).is_some());
    }

    #[test]
    fn a_function_only_reads_by_the_table_or_by_its_worker() {
        let says = |read_only| Function {
            title: Some("List and get".to_string()),
            read_only,
            tells_only: !read_only,
            ..Function::default()
        };
        assert!(only_reads("state::get", None));
        assert!(only_reads("orders::list", Some(&says(true))));
        // Its name and its title prove nothing.
        assert!(!only_reads("orders::list", Some(&says(false))));
        assert!(!only_reads("orders::get", None));
        assert!(!only_reads("laptop::state::get", None));
        // Reading it leaves something behind.
        assert!(!only_reads("canvas::notes::read", None));
    }

    #[test]
    fn a_widget_observes_what_is_known_to_only_tell() {
        let says = |tells_only: bool| Function {
            read_only: !tells_only,
            tells_only,
            ..Function::default()
        };
        assert_eq!(not_told("kanban::on-change", None), None);
        assert_eq!(not_told("orders::on-new", Some(&says(true))), None);
        for (id, known) in [
            ("orders::on-new", None),
            ("orders::on-new", Some(&says(false))),
            ("http::on-request", None),
            ("queue::on-message", None),
            ("laptop::kanban::on-change", None),
            ("state::get", None),
        ] {
            assert!(
                not_told(id, known).is_some_and(|why| why.contains(id)),
                "{id}"
            );
        }
    }

    #[test]
    fn an_id_is_an_id() {
        assert!(is_an_id("orders::on-change") && is_an_id("laptop::a.b/c_d::e"));
        for wrong in ["", "orders", "orders::*", "a::b c", "a::\u{2028}"] {
            assert!(!is_an_id(wrong), "{wrong:?}");
        }
    }
}
