//! The functions that say what there is and change nothing, for the workers that
//! let something run by itself what only reads: in `cockpit`, the chat of the
//! Dashboard and the widgets that agents write. And the ones that say what
//! happened, which a widget may observe.
//!
//! The engine has no word for either, and a function's name proves nothing, so
//! these are tables of exact ids. What is not here asks. A worker says the same of
//! a function of its own by registering it with `metadata.read_only: true`
//! ([`says_it_reads`]) or `metadata.tells_only: true` ([`says_it_tells`]), and
//! names with `metadata.more_with: ["fresh"]` ([`says_more_with`]) what it may be
//! given that makes it do more than that. With `metadata.spends_quota: true`
//! ([`says_it_spends`]) it says that each call asks a service outside.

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
    "cockpit::dashboard::get",
    "home::get",
    "cockpit::sidebar::get",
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
    "router::kinds",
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
    "storage::findObjects",
    "storage::headObject",
    "database::listDatabases",
    "database::listTables",
    "database::describeTable",
    "database::describeSchema",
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
    "cockpit::widgets::guide",
    "cockpit::widgets::list",
    "cockpit::widgets::read",
    "iii-cloud::alerts",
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
    // Makes the chat of the Dashboard when there is none.
    "cockpit::dashboard::look",
    "home::look",
    // Calls the functions that other workers named for a widget's choices.
    "cockpit::dashboard::widgets",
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
    // Runs git in each folder that has one.
    "iii-cloud::handoffs",
    // Shows the statements that run now, with the values in them, whoever sent them.
    "database::health",
    // Has every question and answer of the run, whole.
    "eval::result",
];

/// What some of [`READ`] may be given that makes more of it than a read. For GitHub,
/// an answer that was kept is asked for anew, which takes from the calls it gives the
/// person in an hour. For Sentinel, each problem comes with what an agent wrote of it.
const MORE_WITH: &[(&str, &[&str])] = &[
    ("github::item", &["fresh"]),
    ("github::pending", &["fresh"]),
    ("github::pr::artifact", &["fresh"]),
    ("github::pr::artifacts", &["fresh"]),
    ("github::pr::files", &["fresh"]),
    ("github::repo::overview", &["fresh"]),
    ("sentinel::groups::list", &["with_diagnosis"]),
];

/// Of [`READ`], the ones that ask a service outside at each call, which counts its
/// calls or charges for them, and keep no answer for the next one. Whoever calls them
/// by itself holds them back: GitHub's are the person's, for all their tools.
///
/// Those of `storage` don't say where the bucket is, so one on this computer is held
/// back as one in a cloud. `iii-cloud::environments::options` keeps its answer for a
/// minute, and none while one of the person's teams doesn't answer.
pub const SPENDS: &[&str] = &[
    "github::pr::list",
    "github::pr::view",
    "github::pr::diff",
    "github::pr::checks",
    "github::pr::attention",
    "github::issue::list",
    "github::issue::view",
    "github::repo::list",
    "github::repo::view",
    "github::repo::recent",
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
    "storage::listObjects",
    "storage::findObjects",
    "storage::headObject",
    "iii-cloud::environments::options",
];

/// Called when something happened, and observing them does nothing but hear it.
/// Not here, and so in no widget: what makes something as it is observed (a route,
/// a trigger on a table, a schedule, a webhook, a place in a queue), what waits for
/// its observers' answers, what makes its worker work harder while it is observed
/// (`system::on-sample`, once a second instead of every ten), and what tells what was said, run or logged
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
    "cockpit::dashboard::on-changed",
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
];

/// Whether the metadata a function was registered with says that it only reads.
/// It is its worker's own word, which binds nobody: whoever trusts it still asks
/// the rules of the conversation.
///
/// Who says it answers for it: the function has no effect at all, also when it is
/// called once a second for hours, with nobody at work. A read that spends the quota
/// of a service outside says that as well ([`says_it_spends`]).
pub fn says_it_reads(metadata: &Value) -> bool {
    metadata["read_only"] == true && names(&metadata["more_with"]).is_some()
}

/// Whether it says that observing the function does nothing but hear of its calls.
/// Its worker's own word, as [`says_it_reads`] is.
pub fn says_it_tells(metadata: &Value) -> bool {
    metadata["tells_only"] == true && names(&metadata["more_with"]).is_some()
}

/// Whether it says that each call spends the quota of a service outside. Anything but
/// `false` is a yes: a word that can't be read holds back more, never less.
pub fn says_it_spends(metadata: &Value) -> bool {
    !matches!(metadata["spends_quota"], Value::Null | Value::Bool(false))
}

/// `None`: something is named there that can't be read, so nothing is known.
fn names(more_with: &Value) -> Option<Vec<String>> {
    let one =
        |name: &Value| Some(name.as_str()?.to_string()).filter(|name| !plain(name).is_empty());
    match more_with {
        Value::Null => Some(Vec::new()),
        Value::Array(all) => all.iter().map(one).collect(),
        _ => None,
    }
}

/// What the function's own worker names as making more of it than a read.
pub fn says_more_with(metadata: &Value) -> Vec<String> {
    names(&metadata["more_with"]).unwrap_or_default()
}

/// The name in `given` that makes more of `function_id` than a read, by the table
/// here or by `said`, its worker's ([`says_more_with`]). It is one wherever it
/// stands in `given` and however it is written, unless it is `false` or `null`:
/// what a worker takes for a yes is not known here.
pub fn more_in(function_id: &str, said: &[String], given: &Value) -> Option<String> {
    let table = MORE_WITH.iter().find(|(id, _)| *id == function_id);
    let table = table
        .into_iter()
        .flat_map(|(_, names)| names.iter().copied());
    let names: Vec<String> = table
        .chain(said.iter().map(String::as_str))
        .map(plain)
        .collect();
    if names.is_empty() {
        return None;
    }
    named(&names, given)
}

fn named(names: &[String], given: &Value) -> Option<String> {
    match given {
        Value::Object(fields) => fields.iter().find_map(|(name, value)| {
            let no = value.is_null() || *value == false;
            match names.contains(&plain(name)) && !no {
                true => Some(name.clone()),
                false => named(names, value),
            }
        }),
        Value::Array(items) => items.iter().find_map(|item| named(names, item)),
        // Some workers take an object written as text.
        Value::String(text) if text.trim_start().starts_with(['{', '[']) => {
            named(names, &serde_json::from_str(text).ok()?)
        }
        _ => None,
    }
}

/// A name as every way of writing it: `no_cache`, `noCache`, `NO-CACHE`.
fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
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

    #[test]
    fn what_spends_a_quota_is_a_read() {
        for id in SPENDS {
            assert!(READ.contains(id), "{id}");
        }
        for (said, spends) in [
            (json!({}), false),
            (json!({ "spends_quota": false }), false),
            (json!({ "spends_quota": true }), true),
            (json!({ "spends_quota": "yes" }), true),
        ] {
            assert_eq!(says_it_spends(&said), spends, "{said}");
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
            "system::on-sample",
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
            "database::health",
            "eval::result",
        ] {
            assert!(!READ.contains(&id), "{id}");
        }
    }

    #[test]
    fn what_makes_more_of_a_read_can_not_be_hidden() {
        let own = says_more_with(&json!({ "read_only": true, "more_with": ["no_cache"] }));
        for (id, given) in [
            ("github::pending", json!({ "fresh": true })),
            ("github::pending", json!({ "fresh": "true" })),
            ("github::pending", json!({ "fresh": "false" })),
            ("github::pending", json!({ "fresh": 1 })),
            ("github::pending", json!({ "Fresh": true })),
            ("github::pending", json!({ "FRESH ": true })),
            ("github::pending", json!({ "options": { "fresh": true } })),
            (
                "github::pending",
                json!({ "all": [{ "a": [{ "fresh": true }] }] }),
            ),
            ("github::pending", json!([{ "fresh": true }])),
            ("github::pending", json!("{\"fresh\": true}")),
            (
                "github::pending",
                json!({ "options": " {\"fresh\": true}" }),
            ),
            ("github::pending", json!({ "fresh": { "fresh": false } })),
            (
                "sentinel::groups::list",
                json!({ "status": ["open"], "withDiagnosis": true }),
            ),
            ("orders::list", json!({ "noCache": true })),
            ("orders::list", json!({ "no-cache": {} })),
        ] {
            assert!(more_in(id, &own, &given).is_some(), "{id} {given}");
        }
        for (id, given) in [
            ("github::pending", json!({ "repo": "acme/shop" })),
            ("github::pending", json!({ "fresh": false })),
            ("sentinel::groups::list", json!({ "status": ["open"] })),
            ("github::pending", json!({ "fresh": null })),
            ("github::pending", json!({ "state": "fresh" })),
            ("github::search::issues", json!({ "query": "{fresh" })),
            ("orders::list", json!({ "fresh": true })),
            ("orders::list", json!(null)),
        ] {
            assert_eq!(more_in(id, &own, &given), None, "{id} {given}");
        }
        assert!(MORE_WITH.iter().all(|(id, _)| READ.contains(id)));
    }

    /// A worker that says it in a way that can't be read said that there is
    /// something, and not what.
    #[test]
    fn a_word_that_can_not_be_read_makes_it_no_read() {
        for more_with in [
            json!("fresh"),
            json!(true),
            json!([1]),
            json!([""]),
            json!({}),
        ] {
            let said = json!({ "read_only": true, "tells_only": true, "more_with": more_with });
            assert!(!says_it_reads(&said) && !says_it_tells(&said), "{said}");
        }
        let said = json!({ "read_only": true, "tells_only": true, "more_with": [] });
        assert!(says_it_reads(&said) && says_it_tells(&said));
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
