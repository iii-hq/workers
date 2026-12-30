//! The functions that say what there is and change nothing, for the workers that
//! let something run by itself what only reads: the chat of `home`, and the
//! widgets that agents write (`widgets`). And the ones that say what happened,
//! which a widget may observe.
//!
//! The engine has no word for either, and a function's name proves nothing, so
//! these are tables of exact ids. What is not here asks. A worker says the same of
//! a function of its own by registering it with `metadata.read_only: true`
//! ([`says_it_reads`]) or `metadata.tells_only: true` ([`says_it_tells`]).

use serde_json::Value;

/// Says what there is and changes nothing. Not here, and so asked about: what
/// is written in other chats and what the person has not sent there yet
/// (`session::list` and `session::get` give the draft), what a queue's messages
/// carry, logs, traces and what Sentinel keeps of one error (they hold what every
/// call was given; its list has each problem's title with the values taken out,
/// how often it came and its state, as its widgets do), any file or address of
/// its choosing.
///
/// What a worker writes for itself as it answers is no change: a cache, the day a
/// credential was used, something of its own put right that it puts right by
/// itself too.
pub const READ: &[&str] = &[
    "home::get",
    // The engine, its workers and what they can do.
    "engine::functions::list",
    "engine::functions::info",
    "engine::workers::list",
    "engine::workers::info",
    "engine::observers::list",
    "engine::observers::get",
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
    "compose::operation",
    "mesh::status",
    // What the chats are doing, not what they say.
    "session::mention::search",
    "session::mention::get",
    "session::sizes",
    "harness::status",
    "harness::projects::list",
    "harness::observers::list",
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
    "canvas::find",
    "canvas::rounds::list",
    "canvas::rounds::get",
    "canvas::notes::list",
    "widgets::guide",
    "widgets::list",
    "widgets::read",
    "iii-cloud::alerts",
    "iii-cloud::handoffs",
    "iii-cloud::check::get",
    "iii-cloud::environments::options",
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

/// They say what there is as well, and more comes of it than an answer: an agent
/// that somebody talks to reads them as it reads the rest, and nothing calls them
/// over and over by itself, as a widget would.
pub const READ_AND_MORE: &[&str] = &[
    // Makes the chat of Home when there is none.
    "home::look",
    // Calls the functions that other workers named for a widget's choices.
    "home::widgets",
    // May ask a model that is paid for, and says no function twice to a chat.
    "directory::search_functions",
    // Takes a project up that the daemon didn't have.
    "compose::status",
    // Each machine is asked again, and brought to what it should have.
    "mesh::nodes::list",
    "mesh::nodes::get",
    // Has the usage of every account asked for, for ten minutes; a sign-in that
    // waits goes on.
    "harness::accounts::list",
    "harness::accounts::usage::read",
    // Lists the whole bucket again, which a cloud charges for.
    "storage::latestObjects",
    // Brings the fonts a canvas lacks, which is a new version of it.
    "canvas::get",
    // The notes are read then, and their round is being drawn.
    "canvas::notes::read",
    // Asks the cloud and git, and settles what waits.
    "iii-cloud::status",
    // Fetches a commit into the person's folder.
    "iii-cloud::version::changes",
];

/// Called when something happened, and observing them does nothing but hear it.
/// Not here, and so in no widget: what makes something as it is observed (a route,
/// a trigger on a table, a schedule, a webhook, a place in a queue), what waits for
/// its observers' answers, and what tells what was said, run or logged
/// (`session`, `harness`, `shell`, `iii-cloud::on-change` with the log of a run).
pub const TELLS: &[&str] = &[
    "engine::on-functions-changed",
    "engine::on-workers-changed",
    "directory::skills::on-change",
    "directory::agents::on-change",
    "directory::kits::on-change",
    "router::models::on-changed",
    "router::provider::on-changed",
    "tunnel::on-changed",
    "home::on-changed",
    "worktree::on-created",
    "worktree::on-claimed",
    "worktree::on-released",
    "worktree::on-removed",
    "worktree::on-landed",
    "worktree::on-land-blocked",
    "state::on-changed",
    "storage::on-latest-changed",
    "sentinel::on-group-changed",
    "cron::on-run",
    "cron::on-schedule-changed",
    "workflow::on-run-completed",
    "eval::on-completed",
    "kanban::on-change",
    "kanban::on-comment",
    "canvas::on-change",
    "canvas::on-notes",
    "system::on-sample",
];

/// Whether the metadata a function was registered with says that it only reads.
/// It is its worker's own word, which binds nobody: whoever trusts it still asks
/// the rules of the conversation.
pub fn says_it_reads(metadata: &Value) -> bool {
    metadata["read_only"] == true
}

/// Whether it says that observing the function does nothing but hear of its calls.
/// Its worker's own word, as [`says_it_reads`] is.
pub fn says_it_tells(metadata: &Value) -> bool {
    metadata["tells_only"] == true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_is_one_function_named_in_full() {
        let all: Vec<_> = READ.iter().chain(READ_AND_MORE).chain(TELLS).collect();
        for (at, id) in all.iter().enumerate() {
            let full = id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ":-_".contains(c));
            assert!(full && id.contains("::"), "{id}");
            assert!(!all[..at].contains(id), "{id} twice");
        }
    }

    /// What no table of these may ever have, whoever adds to it: observing it does
    /// something, holds a message back, or shows what somebody said or ran.
    #[test]
    fn none_of_them_does_something_as_it_is_observed() {
        for id in [
            "http::on-request",
            "database::on-row-changed",
            "queue::on-message",
            "cron::on-tick",
            "github::pr::on-event",
            "storage::on-object-created",
            "storage::on-object-deleted",
            "mesh::on-node-changed",
            "tmux::on-changed",
            "iii-cloud::on-change",
            "shell::on-job-finished",
        ] {
            assert!(!TELLS.contains(&id), "{id}");
        }
        for id in TELLS {
            let name = id.rsplit("::").next().unwrap();
            assert!(name.starts_with("on-"), "{id} is called, not told");
            let family = id.split("::").next().unwrap();
            assert!(!["session", "harness", "shell"].contains(&family), "{id}");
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
        assert!(says_it_tells(&json!({ "tells_only": true })));
        assert!(!says_it_tells(&json!({ "read_only": true })));
        for not in [
            json!({}),
            json!(null),
            json!({ "read_only": "true" }),
            json!({ "read_only": 1 }),
        ] {
            assert!(!says_it_reads(&not) && !says_it_tells(&not), "{not}");
        }
    }
}
