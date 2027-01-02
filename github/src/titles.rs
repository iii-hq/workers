//! What a person calls each function, in the iii app and on the registry: the
//! `title` of its metadata. Its description is for agents.

use serde_json::{Value, json};

const TITLES: [(&str, &str); 77] = [
    ("github::pending", "See what waits for you"),
    ("github::item", "Read one pull request or issue"),
    ("github::info", "See which version runs here"),
    ("github::exec", "Run any gh command"),
    ("github::api", "Call any part of GitHub's API"),
    ("github::repo::list", "List someone's repositories"),
    ("github::repo::view", "See what a repository is"),
    ("github::repo::overview", "See what is open in a repository"),
    ("github::repo::recent", "List the repositories you work in"),
    (
        "github::repo::options",
        "List the repositories a widget can show",
    ),
    (
        "github::repo::choices",
        "List a repository's labels and people",
    ),
    ("github::pr::list", "List pull requests"),
    ("github::pr::view", "See one pull request"),
    ("github::pr::checks", "See if the checks passed"),
    (
        "github::pr::attention",
        "See what a pull request still needs",
    ),
    ("github::pr::diff", "Read what a pull request changes"),
    ("github::pr::files", "See the files a pull request changes"),
    ("github::pr::viewed", "Mark a file as read"),
    ("github::pr::create", "Open a pull request"),
    ("github::pr::edit", "Change a pull request"),
    ("github::pr::comment", "Comment on a pull request"),
    ("github::pr::reply", "Answer a comment on the code"),
    ("github::pr::review", "Approve, or ask for changes"),
    ("github::pr::dismiss-review", "Take back a review"),
    ("github::pr::ready", "Take a pull request out of draft"),
    ("github::pr::merge", "Merge a pull request"),
    (
        "github::pr::disable-auto-merge",
        "Stop a pull request from merging itself",
    ),
    (
        "github::pr::revert",
        "Open a pull request that undoes another",
    ),
    ("github::pr::artifacts", "List a pull request's artifacts"),
    ("github::pr::artifact", "See one artifact"),
    (
        "github::pr::artifact-media",
        "Load a picture, a video or a report",
    ),
    ("github::pr::watch", "Watch a pull request until it ends"),
    ("github::pr::unwatch", "Stop watching a pull request"),
    ("github::pr::watch-status", "See how a watch is going"),
    ("github::pr::event-detail", "Read one event in full"),
    (
        "github::pr::recover",
        "Ask again for events that were missed",
    ),
    ("github::branch::create", "Create a branch"),
    ("github::commit::create", "Commit files to a branch"),
    ("github::issue::list", "List issues"),
    ("github::issue::view", "Read one issue and its comments"),
    ("github::issue::create", "Create an issue"),
    ("github::issue::edit", "Change an issue"),
    ("github::issue::close", "Close an issue"),
    ("github::issue::reopen", "Open an issue again"),
    ("github::issue::comment", "Comment on an issue"),
    ("github::run::list", "List the latest workflow runs"),
    ("github::run::view", "See one run, step by step"),
    ("github::run::rerun", "Run a workflow again"),
    ("github::run::cancel", "Stop a run"),
    ("github::run::failed-log", "See why a run failed"),
    ("github::workflow::list", "List a repository's workflows"),
    ("github::workflow::run", "Start a workflow"),
    ("github::release::list", "List releases"),
    ("github::release::view", "Read one release"),
    ("github::release::create", "Create a release"),
    ("github::search::code", "Search code on GitHub"),
    ("github::search::issues", "Search issues on GitHub"),
    ("github::search::prs", "Search pull requests on GitHub"),
    ("github::search::repos", "Search repositories on GitHub"),
    ("github::gist::list", "List your gists"),
    ("github::gist::view", "Read one gist"),
    ("github::gist::create", "Create a gist"),
    ("github::gist::edit", "Change a gist"),
    ("github::gist::delete", "Delete a gist"),
    ("github::gist::revisions", "See a gist's history"),
    ("github::gist::comments", "Read a gist's comments"),
    ("github::gist::comment", "Comment on a gist"),
    ("github::gist::comment::edit", "Change a comment on a gist"),
    (
        "github::gist::comment::delete",
        "Delete a comment on a gist",
    ),
    (
        "github::setup::webhooks-status",
        "See what webhooks still need",
    ),
    (
        "github::setup::enable-http-listener",
        "Turn on the listener for webhooks",
    ),
    ("github::setup::enable-webhooks", "Turn webhooks on or off"),
    ("github::webhooks::receive", "Take in an event from GitHub"),
    (
        "github::webhooks::tunnel-changed",
        "Follow a change of the tunnel",
    ),
    (
        "github::webhooks::maintain",
        "Clean up old watches and events",
    ),
    ("github::on-called", "A GitHub function ran"),
    (
        "github::pr::on-event",
        "Something happened in a pull request",
    ),
];

/// The functions that only read, whatever they are asked: `read_only` of their
/// metadata, for a policy or a tool list that must not go by the name, and for
/// a live binding of `a2ui`, which may query them. `tests/titles.rs` holds them
/// to `iii-permissions.yaml`.
const READS: [&str; 32] = [
    "github::info",
    "github::issue::list",
    "github::issue::view",
    "github::item",
    "github::pending",
    "github::pr::artifact",
    "github::pr::artifact-media",
    "github::pr::artifacts",
    "github::pr::attention",
    "github::pr::checks",
    "github::pr::diff",
    "github::pr::event-detail",
    "github::pr::files",
    "github::pr::list",
    "github::pr::view",
    "github::pr::watch-status",
    "github::release::list",
    "github::release::view",
    "github::repo::choices",
    "github::repo::list",
    "github::repo::overview",
    "github::repo::recent",
    "github::repo::view",
    "github::run::failed-log",
    "github::run::list",
    "github::run::view",
    "github::search::code",
    "github::search::issues",
    "github::search::prs",
    "github::search::repos",
    "github::setup::webhooks-status",
    "github::workflow::list",
];

/// The metadata `function_id` registers with. `tests/titles.rs` fails for one
/// that has no title here.
pub(crate) fn metadata(function_id: &str) -> Value {
    let mut metadata = json!({});
    if let Some((_, title)) = TITLES.iter().find(|(id, _)| *id == function_id) {
        metadata["title"] = json!(title);
    }
    if READS.contains(&function_id) {
        metadata["read_only"] = json!(true);
    }
    metadata
}
