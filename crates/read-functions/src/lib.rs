//! The functions that say what there is and change nothing, for the workers that
//! let something run by itself what only reads: the chat of `home`, and the
//! widgets that agents write (`widgets`).
//!
//! The engine has no word for it, and a function's name proves nothing, so this
//! is a table of exact ids. What is not here asks. A worker says the same of a
//! function of its own by registering it with `metadata.read_only: true`
//! ([`says_it_reads`]).

use serde_json::Value;

/// Says what there is and changes nothing. Not here, and so asked about: what
/// is written in other chats and what the person has not sent there yet
/// (`session::list` and `session::get` give the draft), what a queue's messages
/// carry, logs, traces and what Sentinel keeps of one error (they hold what every
/// call was given; its list has each problem's title with the values taken out,
/// how often it came and its state, as its widgets do), any file or address of
/// its choosing.
pub const READ: &[&str] = &[
    "home::get",
    "home::look",
    "home::widgets",
    // The engine, its workers and what they can do.
    "engine::functions::list",
    "engine::functions::info",
    "engine::workers::list",
    "engine::workers::info",
    "engine::observers::list",
    "engine::observers::get",
    "directory::search_functions",
    "directory::skills::list",
    "directory::skills::get",
    "directory::registry::workers::list",
    "directory::registry::workers::info",
    "configuration::list",
    "configuration::schema",
    "http::status",
    "ade::status",
    "tunnel::status",
    "compose::list",
    "compose::status",
    "compose::operation",
    "mesh::status",
    "mesh::nodes::list",
    "mesh::nodes::get",
    // What the chats are doing, not what they say.
    "session::mention::search",
    "session::mention::get",
    "session::sizes",
    "harness::status",
    "harness::projects::list",
    "harness::observers::list",
    "harness::accounts::list",
    "harness::accounts::usage::read",
    "harness::accounts::pins",
    "router::provider::list",
    "router::models::list",
    "router::models::get",
    "router::models::budget",
    "router::models::supports",
    "tmux::status",
    "tmux::sessions::list",
    "tmux::ports::list",
    "worktree::list",
    "worktree::get",
    "worktree::status",
    "vscode::instances::list",
    // Data.
    "state::get",
    "state::list",
    "state::list_keys",
    "state::entries",
    "state::scopes",
    "state::watchers",
    "queue::overview",
    "queue::topics",
    "queue::stats",
    "engine::queue::list_topics",
    "engine::queue::topic_stats",
    "engine::queue::dlq_topics",
    "storage::listBuckets",
    "storage::listObjects",
    "storage::latestObjects",
    "storage::headObject",
    "database::listDatabases",
    "database::listTables",
    "database::describeTable",
    "database::describeSchema",
    "database::health",
    // Problems.
    "sentinel::status",
    "sentinel::groups::list",
    // Time.
    "cron::schedules::list",
    "cron::schedules::get",
    "cron::schedules::fires",
    "cron::schedules::preview",
    "cron::runs::list",
    "workflow::list",
    "workflow::status",
    "eval::status",
    "eval::result",
    // Work.
    "github::info",
    "github::pending",
    "github::item",
    "github::pr::list",
    "github::pr::view",
    "github::pr::diff",
    "github::pr::files",
    "github::pr::checks",
    "github::pr::attention",
    "github::pr::watch-status",
    "github::pr::artifacts",
    "github::pr::artifact",
    "github::issue::list",
    "github::issue::view",
    "github::repo::list",
    "github::repo::view",
    "github::repo::recent",
    "github::repo::overview",
    "github::repo::choices",
    "github::run::list",
    "github::run::view",
    "github::run::failed-log",
    "github::workflow::list",
    "github::release::list",
    "github::release::view",
    "github::search::repos",
    "github::search::issues",
    "github::search::prs",
    "github::search::code",
    "github::setup::webhooks-status",
    "kanban::config::info",
    "kanban::board::get",
    "kanban::overview::get",
    "kanban::ticket::list",
    "kanban::ticket::get",
    "kanban::ticket::links",
    "kanban::project::list",
    "kanban::milestone::list",
    "kanban::milestone::get",
    "kanban::release::list",
    "kanban::comment::list",
    "kanban::activity::list",
    "kanban::agent::list",
    "canvas::list",
    "canvas::get",
    "canvas::find",
    "canvas::rounds::list",
    "canvas::rounds::get",
    "canvas::notes::list",
    "canvas::notes::read",
    "widgets::guide",
    "widgets::list",
    "widgets::read",
    "iii-cloud::status",
    "iii-cloud::alerts",
    "iii-cloud::handoffs",
    "iii-cloud::check::get",
    "iii-cloud::environments::options",
    "iii-cloud::version::changes",
    // Machines.
    "system::snapshot",
    "system::history",
    "system::volumes",
    "system::disks",
    "system::gpus",
    "system::interfaces",
    "system::sensors",
    "tailscale::status",
    "tailscale::version",
    "tailscale::ip",
    "tailscale::peers::list",
    "tailscale::dns::status",
    "tailscale::serve::list",
    "tailscale::exit-node::list",
    "tailscale::accounts::list",
    // Values in, values out.
    "fp::get",
    "fp::pick",
    "fp::omit",
    "fp::take",
    "fp::drop",
    "fp::map",
    "fp::filter",
    "fp::split",
    "fp::join",
    "fp::uniq",
    "fp::uniqBy",
    "fp::size",
    "fp::compact",
    "fp::nth",
    "fp::getOr",
    "fp::flatten",
    "fp::sortBy",
    "fp::reverse",
    "fp::sum",
    "fp::mean",
    "fp::min",
    "fp::max",
    "fp::groupBy",
    "fp::countBy",
];

/// Whether the metadata a function was registered with says that it only reads.
/// It is its worker's own word, which binds nobody: whoever trusts it still asks
/// the rules of the conversation.
pub fn says_it_reads(metadata: &Value) -> bool {
    metadata["read_only"] == true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_is_one_function_named_in_full() {
        for (at, id) in READ.iter().enumerate() {
            let full = id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ":-_".contains(c));
            assert!(full && id.contains("::"), "{id}");
            assert!(!READ[..at].contains(id), "{id} twice");
        }
    }

    /// What no table of reads may ever have, whoever adds to it.
    #[test]
    fn none_of_them_shows_what_was_said_or_given() {
        for id in [
            "configuration::get",
            "session::get",
            "session::list",
            "session::messages",
            "queue::find",
            "storage::getObject",
            "web::fetch",
            "shell::fs::read",
        ] {
            assert!(!READ.contains(&id), "{id}");
        }
    }

    #[test]
    fn a_worker_says_it_of_its_own_with_one_word() {
        assert!(says_it_reads(
            &json!({ "read_only": true, "title": "List the orders" })
        ));
        for not in [
            json!({}),
            json!(null),
            json!({ "read_only": "true" }),
            json!({ "read_only": 1 }),
        ] {
            assert!(!says_it_reads(&not), "{not}");
        }
    }
}
