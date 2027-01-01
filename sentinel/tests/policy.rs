//! The investigation's permission model, tested as a manifest.
//!
//! There is no approval gate in this design: nothing an investigation calls
//! is ever held for a human to wave through. The harness policy is the whole
//! boundary, and these two lists are that policy — so a function added to
//! this worker later must not become reachable from inside an investigation
//! just because nobody thought about it.

use sentinel::functions::{INVESTIGATION_ALLOW, INVESTIGATION_DENY, catalog, investigation_allow};

fn matches(patterns: &[&str], id: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| match pattern.strip_suffix('*') {
            Some(prefix) => id.starts_with(prefix),
            None => *pattern == id,
        })
}

fn denied(id: &str) -> bool {
    matches(&INVESTIGATION_DENY, id)
}

#[test]
fn every_registered_function_is_decided_one_way_or_the_other() {
    let undecided: Vec<&str> = catalog()
        .iter()
        .map(|spec| spec.function_id)
        .filter(|id| !INVESTIGATION_ALLOW.contains(id) && !denied(id))
        .collect();
    assert!(
        undecided.is_empty(),
        "these are reachable from an investigation by default: {undecided:?}"
    );
}

#[test]
fn deny_wins_over_allow_so_nothing_allowed_may_also_be_denied() {
    // The harness evaluates deny first (`harness/src/policy.rs`), so an id on
    // both lists is refused — which would silently disable a read the
    // investigation depends on.
    let contradicted: Vec<&str> = INVESTIGATION_ALLOW
        .iter()
        .copied()
        .filter(|id| denied(id))
        .collect();
    assert!(
        contradicted.is_empty(),
        "deny wins, so these are dead entries on the allow list: {contradicted:?}"
    );
}

#[test]
fn the_allow_list_is_reads_and_its_own_record() {
    // Everything an investigation may call is a read, or this worker's own
    // record of the diagnosis and of the notes on the way. A new entry has to
    // be one of these on purpose. A pattern is none: it lets in what the
    // other worker adds next.
    for id in INVESTIGATION_ALLOW {
        let is_read = id.starts_with("coder::")
            || id.starts_with("engine::functions::")
            || id == "sentinel::evidence::get"
            || id == "sentinel::trace::get"
            || id == "sentinel::logs::list"
            || id.starts_with("github::search::");
        assert!(!id.contains('*'), "{id} is a pattern");
        assert!(
            is_read || id == "sentinel::diagnosis::record" || id == "sentinel::diagnosis::note",
            "{id} is neither a read nor its own record"
        );
    }
}

/// The error text an investigation reads may be a stranger's, and nobody
/// approves its calls: nothing it could be talked into changes GitHub.
#[test]
fn an_investigation_reads_github_and_changes_nothing_there() {
    for id in [
        "github::exec",
        "github::api",
        "github::pr::merge",
        "github::pr::create",
        "github::pr::edit",
        "github::pr::comment",
        "github::pr::reply",
        "github::pr::review",
        "github::pr::revert",
        "github::pr::stack",
        "github::pr::watch",
        "github::branch::create",
        "github::commit::create",
        "github::gist::create",
        "github::gist::edit",
        "github::gist::delete",
        "github::gist::comment",
        "github::gist::comment::edit",
        "github::gist::comment::delete",
        "github::issue::create",
        "github::issue::edit",
        "github::issue::comment",
        "github::issue::close",
        "github::run::rerun",
        "github::run::cancel",
        "github::workflow::run",
        "github::release::create",
        "github::setup::enable-webhooks",
    ] {
        assert!(
            !matches(&INVESTIGATION_ALLOW, id),
            "{id} must not be reachable from an investigation"
        );
    }
}

#[test]
fn the_engines_raw_telemetry_is_denied_so_the_redacting_proxies_are_the_only_way_in() {
    for id in [
        "engine::traces::tree",
        "engine::traces::spans",
        "engine::logs::list",
    ] {
        assert!(denied(id), "{id} would bypass the redactor");
    }
    assert!(INVESTIGATION_ALLOW.contains(&"sentinel::trace::get"));
    assert!(INVESTIGATION_ALLOW.contains(&"sentinel::logs::list"));
}

#[test]
fn an_investigation_cannot_open_or_steer_another_one() {
    for id in [
        "sentinel::investigate",
        "sentinel::investigations::get",
        "sentinel::investigations::list",
        "sentinel::investigations::cancel",
        "sentinel::groups::resolve",
        "sentinel::groups::ignore",
        "harness::send",
        "session::append",
    ] {
        assert!(
            denied(id),
            "{id} must not be reachable from an investigation"
        );
    }
}

/// Whatever the evidence says, the agent can't pick the server its words go
/// to: a GET carries a file in its address as well as a POST does in its body,
/// and `gh` takes the host from the name of the repository.
#[test]
fn nothing_it_can_call_takes_the_address_of_a_server() {
    let github: Vec<&str> = INVESTIGATION_ALLOW
        .into_iter()
        .filter(|id| id.starts_with("github::"))
        .collect();
    assert_eq!(
        github,
        [
            "github::search::code",
            "github::search::issues",
            "github::search::prs",
            "github::search::repos",
        ],
        "a search takes words, every other read a `repo` or an `owner`"
    );
    for id in [
        "web::fetch",
        "web::search",
        "web::anything-new",
        "github::repo::view",
        "github::repo::list",
        "github::pr::view",
        "github::issue::view",
        "github::run::view",
        "github::workflow::list",
        "github::exec",
        "github::api",
        "github::issue::create",
        "github::issue::comment",
        "github::pr::create",
        "github::pr::comment",
        "github::pr::merge",
        "github::release::create",
        "github::workflow::run",
        "email::send",
    ] {
        assert!(!INVESTIGATION_ALLOW.contains(&id), "{id}");
    }
    assert!(denied("web::fetch"), "not even by somebody else's list");
}

/// The list can't say which repository, so a read that takes one reads them all.
#[test]
fn of_github_an_investigation_has_the_searches_alone() {
    for reads_code in [true, false] {
        let github: Vec<_> = investigation_allow(reads_code)
            .into_iter()
            .filter(|id| id.starts_with("github::") || id.contains('*'))
            .collect();
        assert_eq!(
            github,
            [
                "github::search::code",
                "github::search::issues",
                "github::search::prs",
                "github::search::repos",
            ]
        );
    }
}

#[test]
fn there_is_no_code_to_read_without_a_checkout_to_be_held_to() {
    let without = investigation_allow(false);
    assert!(without.iter().all(|id| !id.starts_with("coder::")));
    let with = investigation_allow(true);
    assert_eq!(with, INVESTIGATION_ALLOW);
    let code: Vec<_> = with.iter().filter(|id| !without.contains(id)).collect();
    assert!(!code.is_empty());
    assert!(code.iter().all(|id| id.starts_with("coder::")), "{code:?}");
}

#[test]
fn nothing_can_run_code_or_touch_the_store() {
    for id in [
        "shell::exec",
        "database::execute",
        "state::compare-and-set",
        "queue::define",
        "storage::write",
        "worktree::create",
        "configuration::set",
    ] {
        assert!(
            denied(id),
            "{id} must not be reachable from an investigation"
        );
    }
}
