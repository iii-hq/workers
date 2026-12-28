//! The name a function is counted under.
//!
//! Some workers register a function for one browser tab, one connection or one
//! process, with an id in its name (`ade::settings::k3j9x2ab::console-3f2a…`).
//! There is no end to those, and nothing to learn from one, so they are counted
//! together, under their group (`ade::*`). The rule looks at the name alone, so
//! that a function has the same name in every reading.

/// Characters of a name; a longer one is counted under its group.
const LONGEST: usize = 256;
/// Hexadecimal characters in a row, with a digit among them, that are an id.
const HEX: usize = 8;
/// Letters and digits in a row that are one with three digits or more.
const MIXED: usize = 16;
/// How the console names a browser tab, and how much follows at least.
const TAB: (&str, usize) = ("console-", 10);

pub fn counted(function_id: &str) -> String {
    let mut parts = function_id.split("::");
    if function_id.len() <= LONGEST && !parts.clone().any(of_one) {
        return function_id.to_string();
    }
    let group = parts.next().unwrap_or_default();
    match of_one(group) || group.len() > LONGEST {
        true => "*".to_string(),
        false => format!("{group}::*"),
    }
}

/// Whether `part` names one of many: a number, or something with an id in it.
fn of_one(part: &str) -> bool {
    let digits = |text: &str| text.bytes().filter(u8::is_ascii_digit).count();
    let id = |run: &str, at_least: usize, of_them: usize| {
        run.len() >= at_least && digits(run) >= of_them
    };
    let mut hex = part.split(|c: char| !c.is_ascii_hexdigit());
    let mut mixed = part.split(|c: char| !c.is_ascii_alphanumeric());
    let tab = part.strip_prefix(TAB.0);
    tab.is_some_and(|tab| tab.len() >= TAB.1)
        || (!part.is_empty() && digits(part) == part.len())
        || hex.any(|run| id(run, HEX, 1))
        || mixed.any(|run| id(run, MIXED, 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_of_one_tab_or_connection_is_counted_under_its_group() {
        for (id, name) in [
            (
                "ade::settings::k3jqxzab::console-3f2a9c1e-77b0-4c55-9a51-0f6a2b1c9d10",
                "ade::*",
            ),
            // Without https the console makes its tab another id.
            (
                "ade::settings::k3jqxzab::console-mjq2vxab-qwertyui",
                "ade::*",
            ),
            (
                "acp::__on_event::9f1c2d3e4a5b6c7d8e9f0a1b2c3d4e5f",
                "acp::*",
            ),
            ("iii::harness-tui::4711::12", "iii::*"),
            (
                "code-runner::rt-0f6a2b1c-9d10-4c55-9a51-77b03f2a9c1e::run",
                "code-runner::*",
            ),
            ("x::01JGZ8Y5M3QK7W2V9T4R6P0N1B", "x::*"),
            ("0f6a2b1c-9d10-4c55-9a51-77b03f2a9c1e::run", "*"),
        ] {
            assert_eq!(counted(id), name);
        }
        assert_eq!(counted(&format!("a::{}", "b".repeat(LONGEST))), "a::*");
        assert_eq!(counted(&"a".repeat(LONGEST + 1)), "*");
    }

    #[test]
    fn names_stay() {
        for id in [
            "home::look",
            "state::compare-and-set",
            "provider::openai-codex::stream",
            "email::imap4::fetch",
            "judge::v2::ask",
            "mcp::GitHub::list_pull_requests",
            "facade::decade",
            "ade::console-ui",
            "",
        ] {
            assert_eq!(counted(id), id);
        }
    }
}
