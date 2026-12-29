//! `github::items::*`: what a page for pull requests and one for issues shows,
//! in the shape every worker with such items answers
//! (docs/sops/items-for-pages.md), so that a page needs to know none of them.
//!
//! They share one reader: however many windows ask for the same list, GitHub
//! is asked once. What only keeps a page up to date stops at the last tenth of
//! the login's hourly points and gives its last answer ([`crate::reads::limit`]).
//!
//! The worker has the clock, and the page none: while `on-change` is observed,
//! [`open`] reads the items that somebody has open when they are due, and
//! [`looks`] the lists.

mod address;
#[cfg(all(test, unix))]
mod again_tests;
mod ask;
pub mod can;
#[cfg(all(test, unix))]
mod can_tests;
mod change;
pub mod changes;
#[cfg(all(test, unix))]
mod changes_tests;
#[cfg(all(test, unix))]
mod check_tests;
pub mod choices;
#[cfg(all(test, unix))]
mod choices_tests;
pub mod format;
#[cfg(all(test, unix))]
mod format_tests;
pub(crate) mod given;
#[cfg(all(test, unix))]
mod host_tests;
mod known;
pub mod list;
mod looks;
#[cfg(all(test, unix))]
mod looks_again_tests;
mod me;
mod merge;
mod names;
pub mod on_change;
#[cfg(all(test, unix))]
mod on_change_tests;
#[cfg(all(test, unix))]
mod on_tests;
mod open;
#[cfg(all(test, unix))]
mod open_tests;
mod parts;
mod problems;
pub mod read;
#[cfg(all(test, unix))]
mod read_tests;
pub mod reports;
#[cfg(all(test, unix))]
mod reports_tests;
pub(crate) mod rows;
mod said;
pub mod search;
pub(crate) mod seen;
pub(crate) mod shown;
pub mod sources;
pub mod talk;
#[cfg(all(test, unix))]
mod tests;
#[cfg(all(test, unix))]
mod vectors;
pub mod whole_file;

use iii_sdk::IIIClient;

use crate::configuration::ConfigCell;
use crate::functions::{FunctionSpec, spec};
use crate::reads::artifacts;
use crate::reads::gh::coded;
use crate::reads::kept::Order;
use crate::reads::register;
pub(crate) use change::{wrote, wrote_in};
use choices::ChoiceOf;
use format::Kind;
pub(crate) use me::own_host;

/// Something was written to GitHub: every list is read again, with the checks
/// that can have moved.
pub(crate) fn forget() {
    forget_before(Order::next());
}

/// Somebody is told of a change that is known since then. Whoever reads again
/// must not get an answer from before it.
fn forget_before(order: Order) {
    ask::forget(order);
    parts::forget(order);
    artifacts::forget_before(order);
}

/// Register the functions. Keep in lockstep with [`catalog`].
pub fn register_all(iii: &IIIClient, cell: &ConfigCell) {
    register(
        iii,
        cell,
        sources::SOURCES_ID,
        sources::SOURCES_DESC,
        |c, _: sources::SourcesRequest| async move { sources::sources(&c).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        list::LIST_ID,
        list::LIST_DESC,
        |c, r| async move { list::list(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        read::READ_ID,
        read::READ_DESC,
        |c, r| async move { read::read(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        changes::FILES_ID,
        changes::FILES_DESC,
        |c, r| async move { changes::changes(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        whole_file::FILE_ID,
        whole_file::FILE_DESC,
        |c, r| async move { whole_file::whole_file(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        choices::CHOICES_ID,
        choices::CHOICES_DESC,
        |c, r| async move { choices::choices(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        reports::REPORTS_ID,
        reports::REPORTS_DESC,
        |c, r| async move { reports::reports(&c, &r).await.map_err(coded) },
    );
    register(
        iii,
        cell,
        reports::REPORT_ID,
        reports::REPORT_DESC,
        |c, r| async move { reports::report(&c, &r).await.map_err(coded) },
    );
}

/// The wire surface, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<sources::SourcesRequest, sources::SourcesResponse>(
            sources::SOURCES_ID,
            sources::SOURCES_DESC,
        ),
        spec::<search::ListRequest, list::ListResponse>(list::LIST_ID, list::LIST_DESC),
        spec::<read::ReadRequest, read::ReadResponse>(read::READ_ID, read::READ_DESC),
        spec::<changes::ChangesRequest, changes::ChangesResponse>(
            changes::FILES_ID,
            changes::FILES_DESC,
        ),
        spec::<whole_file::WholeFileRequest, crate::reads::code::FileResponse>(
            whole_file::FILE_ID,
            whole_file::FILE_DESC,
        ),
        spec::<choices::ChoicesRequest, choices::ChoicesResponse>(
            choices::CHOICES_ID,
            choices::CHOICES_DESC,
        ),
        spec::<reports::ReportsRequest, reports::ReportsResponse>(
            reports::REPORTS_ID,
            reports::REPORTS_DESC,
        ),
        spec::<reports::ReportRequest, reports::ReportResponse>(
            reports::REPORT_ID,
            reports::REPORT_DESC,
        ),
    ]
}

/// The GraphQL documents, for a test against GitHub's schema.
pub(crate) fn documents() -> Vec<(&'static str, String)> {
    let host = "github.com";
    vec![
        ("items me", me::ME_QUERY.into()),
        (
            "items list",
            ask::query(Kind::PullRequest, 3, 0, host, false),
        ),
        (
            "items list, elsewhere",
            ask::query(Kind::PullRequest, 1, 2, "ghe.example.com", false),
        ),
        (
            "items list, issues",
            ask::query(Kind::Issue, 2, 1, host, false),
        ),
        (
            "items list, and rows",
            ask::query(Kind::PullRequest, 1, 1, host, true),
        ),
        ("items parts", parts::query(Kind::PullRequest)),
        ("items parts, issues", parts::query(Kind::Issue)),
        (
            "choices, authors",
            choices::query(ChoiceOf::Author, 2, false),
        ),
        (
            "choices, people",
            choices::query(ChoiceOf::Assignee, 1, false),
        ),
        (
            "choices, reviewers",
            choices::query(ChoiceOf::Reviewer, 1, true),
        ),
        ("choices, labels", choices::query(ChoiceOf::Label, 1, false)),
        (
            "choices, milestones",
            choices::query(ChoiceOf::Milestone, 1, false),
        ),
    ]
}
