//! The functions whose old output may go.
//!
//! Their result is only what they read, or what a command printed: calling
//! them again gives it again, as it is now. Every other result stays. It can
//! hold an answer, be the only record of a change, or come from a function
//! nobody here knows. `session::tool-output::report` says what stays for that
//! reason, so an entry is added on evidence, and with a new
//! [`RULES`](super::RULES) number.
//!
//! Before adding one, check that
//! - its failures are marked in a way the rules see. An ACP agent's result
//!   carries no exit code, so `agent::execute` is missing;
//! - the id proves what was done. The kind in `agent::read` is the ACP
//!   agent's own word, so that is missing too, and so is every `agent::`;
//! - it cannot change anything. `web::fetch`, `browser::fetch` and
//!   `browser::session-fetch` can send a POST, and their result does not say;
//! - no model writes its result, as one does for a harness's own web search
//!   or fetch.

/// Function ids, as a result records them. Sorted.
pub(super) const READERS: [&str; 35] = [
    "browser::auto-fetch",
    "browser::console::read",
    "browser::dom::read",
    "browser::dynamic-fetch",
    "browser::elements",
    "browser::find-in-page",
    "browser::network::read",
    "browser::snapshot",
    "browser::stealthy-fetch",
    "browser::to-markdown",
    "claude-code::Bash",
    "claude-code::Glob",
    "claude-code::Grep",
    "claude-code::LS",
    "claude-code::Read",
    "coder::list-folder",
    "coder::read-file",
    "coder::search",
    "coder::tree",
    "engine::logs::list",
    "engine::traces::list",
    "engine::traces::spans",
    "engine::traces::tree",
    "github::run::failed-log",
    "github::search::code",
    "pi::bash",
    "pi::grep",
    "pi::read",
    "sandbox::exec",
    "sandbox::fs::read",
    "shell::exec",
    "shell::fs::grep",
    "shell::fs::ls",
    "shell::fs::read",
    // A background job, with its output.
    "shell::status",
];

/// Whether an old result of `function_id` may lose its output.
pub fn is_reader(function_id: &str) -> bool {
    READERS.contains(&function_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_are_sorted_and_named_once() {
        assert!(READERS.is_sorted_by(|a, b| a < b));
    }

    /// Prevents: the only copy of an answer or the only record of a change
    /// going because nobody listed the function that returned it.
    #[test]
    fn answers_changes_and_unknown_functions_are_no_readers() {
        for function_id in [
            "",
            "agent::execute",
            "agent::fetch",
            "agent::read",
            "agent::search",
            "agent::subagent",
            "agent_call",
            "approval::resolve",
            "browser::fetch",
            "browser::session-fetch",
            "claude-code::Agent",
            "claude-code::Edit",
            "claude-code::Task",
            "claude-code::WebFetch",
            "claude-code::WebSearch",
            "coder::update-file",
            "database::execute",
            "devin::session::get",
            "fp::pipe",
            "github::api",
            "github::pr::create",
            "harness::ask",
            "iii::iii_call",
            "kanban::ticket::create",
            "mcp::linear::save_issue",
            "pi::task",
            "router::chat",
            "shell::fs::sed",
            "shell::fs::write",
            "web::fetch",
        ] {
            assert!(!is_reader(function_id), "{function_id}");
        }
    }
}
