//! The names a report shows: of functions, and of models.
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

/// A model's `<provider>::<name>` for a report. A local model may be named by
/// the path of its file, which holds a person's name and folders: only the last
/// part of one is shown.
pub fn model(name: &str) -> String {
    let mut at = 0;
    for part in name.split("::") {
        if is_path(part) {
            let path = name[at..].trim_end_matches(['/', '\\']);
            let last = path.rsplit(['/', '\\']).next().unwrap_or_default();
            return format!("{}{last}", &name[..at]);
        }
        at += part.len() + 2;
    }
    name.to_string()
}

/// An id with a slash is none: `openai/gpt-5.5`, and OpenRouter's
/// `~openai/gpt-luna-latest`. So a relative folder (`models/x`) isn't either,
/// but a model file in one is.
fn is_path(part: &str) -> bool {
    const FILES: [&str; 6] = [".gguf", ".ggml", ".safetensors", ".onnx", ".bin", ".pt"];
    let part = part.trim();
    let lower = part.to_ascii_lowercase();
    let home = part.strip_prefix('~');
    let home = home.is_some_and(|rest| rest.starts_with('/') || rest.matches('/').count() != 1);
    home || part.starts_with(['/', '.'])
        || part.contains('\\')
        || part.get(1..3) == Some(":/")
        || lower.starts_with("file:")
        || FILES.iter().any(|end| lower.ends_with(end))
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

    /// Prevents: a person's name and folders shown to every agent, as the name
    /// of a local model.
    #[test]
    fn of_a_models_path_only_the_last_part_is_shown() {
        for (name, shown) in [
            ("llamacpp::/home/ana/models/x.gguf", "llamacpp::x.gguf"),
            ("llamacpp::/home/ana::old/models/x/", "llamacpp::x"),
            ("llamacpp::llamacpp::/home/ana/x", "llamacpp::llamacpp::x"),
            ("llamacpp::~/models/x", "llamacpp::x"),
            ("llamacpp::~ana/models/x", "llamacpp::x"),
            ("llamacpp::../ana/x", "llamacpp::x"),
            ("llamacpp::models/Ana/x.GGUF", "llamacpp::x.GGUF"),
            ("llamacpp::file:///home/ana/x", "llamacpp::x"),
            (r"llamacpp::C:\Users\Ana\x", "llamacpp::x"),
            ("llamacpp::d:/ana/x", "llamacpp::x"),
            ("/home/ana/x", "x"),
        ] {
            assert_eq!(model(name), shown);
        }
        for name in [
            "openrouter::anthropic/claude-opus-5-6",
            "openrouter::~openai/gpt-luna-latest",
            "fireworks::accounts/fireworks/models/kimi-k3",
            "ollama::qwen3:8b",
            "anthropic::claude-opus-5-6[1m]",
            "é:/",
            "",
        ] {
            assert_eq!(model(name), name);
        }
    }
}
