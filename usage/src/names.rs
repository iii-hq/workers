//! The name a function is counted under.
//!
//! Some workers register a function for one browser tab, one connection or one
//! process, with an id of its own in the name (`fn::console-3f2a…`). Such a
//! part is replaced by `*`: it says nothing afterwards, and there is no end to
//! them. The rule looks at the name alone, so the same function has the same
//! name in every reading.

/// Characters a part of a name has at most.
const LONGEST: usize = 64;
/// Hexadecimal characters in a row, with a digit among them, that are an id.
const HEX: usize = 8;
/// Letters and digits in a row that are one with three digits or more.
const MIXED: usize = 16;

pub fn counted(function_id: &str) -> String {
    let parts = function_id.split("::");
    let parts: Vec<_> = parts
        .map(|part| if of_one(part) { "*" } else { part })
        .collect();
    parts.join("::")
}

/// Whether `part` names one of many: a number, or something with an id in it.
fn of_one(part: &str) -> bool {
    let digits = |text: &str| text.bytes().filter(u8::is_ascii_digit).count();
    let id = |run: &str, at_least: usize, of_them: usize| {
        run.len() >= at_least && digits(run) >= of_them
    };
    let mut hex = part.split(|c: char| !c.is_ascii_hexdigit());
    let mut mixed = part.split(|c: char| !c.is_ascii_alphanumeric());
    part.len() > LONGEST
        || (!part.is_empty() && digits(part) == part.len())
        || hex.any(|run| id(run, HEX, 1))
        || mixed.any(|run| id(run, MIXED, 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_of_one_tab_or_connection_is_cut() {
        for (id, name) in [
            (
                "ui::on-changed::console-3f2a9c1e-77b0-4c55-9a51-0f6a2b1c9d10",
                "ui::on-changed::*",
            ),
            (
                "acp::__on_event::9f1c2d3e4a5b6c7d8e9f0a1b2c3d4e5f",
                "acp::__on_event::*",
            ),
            ("iii::harness-tui::4711::12", "iii::harness-tui::*::*"),
            (
                "code-runner::rt-0f6a2b1c-9d10-4c55-9a51-77b03f2a9c1e::run",
                "code-runner::*::run",
            ),
            ("x::01JGZ8Y5M3QK7W2V9T4R6P0N1B", "x::*"),
        ] {
            assert_eq!(counted(id), name);
        }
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
            "",
        ] {
            assert_eq!(counted(id), id);
        }
    }
}
