//! Registers what a page needs to work on one pull request or issue: the
//! writes of [`super::pulls`], [`super::people`] and [`super::comments`].

use iii_sdk::IIIClient;

use super::comments::{self, DeleteRequest, DeleteResponse, ReactRequest};
use super::people::{self, ReviewersRequest, ReviewersResponse};
use super::pr::{EDIT_DESC, EDIT_ID, EditRequest, edit_args};
use super::pulls::{self, PullRequest, ResolveRequest, TurnRequest, UpdateRequest};
use super::{About, FunctionSpec, TextResponse, register_write, spec};
use crate::configuration::ConfigCell;
use crate::events::{CalledEmitter, summarize_args};
use crate::items::format::Kind;
use crate::reads::gh::coded;
use crate::repo::Repo;

/// What was done to a pull request.
fn on_pull(number: u64, what: &str, repo: &Repo) -> About {
    About {
        summary: format!("#{number} {what}"),
        repo: repo.as_str().to_string(),
        items: vec![(Kind::PullRequest, number)],
    }
}

/// The same for a comment. GitHub numbers issues and pull requests together, and
/// the call does not say which of them this is.
fn on_either(number: u64, what: &str, repo: &Repo) -> About {
    About {
        items: vec![(Kind::Issue, number), (Kind::PullRequest, number)],
        ..on_pull(number, what, repo)
    }
}

/// Keep in lockstep with [`catalog`].
pub(super) fn register(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    register_write(
        iii,
        cell,
        emitter,
        (EDIT_ID, EDIT_DESC),
        |r: &EditRequest| About {
            summary: summarize_args(&edit_args(r)),
            ..on_pull(r.number, "", &r.repo)
        },
        |cfg, r| async move { people::edit_pull(&cfg, &r).await },
    );
    register_write(
        iii,
        cell,
        emitter,
        (pulls::CLOSE_ID, pulls::CLOSE_DESC),
        |r: &TurnRequest| on_pull(r.number, "close", &r.repo),
        |cfg, r| async move { pulls::turn(&cfg, &r, false).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (pulls::REOPEN_ID, pulls::REOPEN_DESC),
        |r: &TurnRequest| on_pull(r.number, "reopen", &r.repo),
        |cfg, r| async move { pulls::turn(&cfg, &r, true).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (pulls::UPDATE_ID, pulls::UPDATE_DESC),
        |r: &UpdateRequest| on_pull(r.number, "update branch", &r.repo),
        |cfg, r| async move { pulls::update(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (people::REVIEWERS_ID, people::REVIEWERS_DESC),
        |r: &ReviewersRequest| on_pull(r.number, "reviewers", &r.repo),
        |cfg, r| async move { people::reviewers(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (pulls::LEAVE_ID, pulls::LEAVE_DESC),
        |r: &PullRequest| on_pull(r.number, "leave the queue", &r.repo),
        |cfg, r| async move { pulls::leave(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (pulls::RESOLVE_ID, pulls::RESOLVE_DESC),
        |r: &ResolveRequest| {
            let what = if r.resolved { "resolve" } else { "unresolve" };
            on_pull(r.number, what, &r.repo)
        },
        |cfg, r| async move { pulls::resolve(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (comments::EDIT_ID, comments::EDIT_DESC),
        |r: &comments::EditRequest| on_either(r.number, "edit a comment", &r.repo),
        |cfg, r| async move { comments::edit(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (comments::DELETE_ID, comments::DELETE_DESC),
        |r: &DeleteRequest| on_either(r.number, "delete a comment", &r.repo),
        |cfg, r| async move { comments::delete(&cfg, &r).await.map_err(coded) },
    );
    register_write(
        iii,
        cell,
        emitter,
        (comments::REACT_ID, comments::REACT_DESC),
        |r: &ReactRequest| on_either(r.number, "react", &r.repo),
        |cfg, r| async move { comments::react(&cfg, &r).await.map_err(coded) },
    );
}

/// `github::pr::edit` stands where it always did.
pub(super) fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<TurnRequest, TextResponse>(pulls::CLOSE_ID, pulls::CLOSE_DESC),
        spec::<TurnRequest, TextResponse>(pulls::REOPEN_ID, pulls::REOPEN_DESC),
        spec::<UpdateRequest, TextResponse>(pulls::UPDATE_ID, pulls::UPDATE_DESC),
        spec::<ReviewersRequest, ReviewersResponse>(people::REVIEWERS_ID, people::REVIEWERS_DESC),
        spec::<PullRequest, TextResponse>(pulls::LEAVE_ID, pulls::LEAVE_DESC),
        spec::<ResolveRequest, TextResponse>(pulls::RESOLVE_ID, pulls::RESOLVE_DESC),
        spec::<comments::EditRequest, TextResponse>(comments::EDIT_ID, comments::EDIT_DESC),
        spec::<DeleteRequest, DeleteResponse>(comments::DELETE_ID, comments::DELETE_DESC),
        spec::<ReactRequest, TextResponse>(comments::REACT_ID, comments::REACT_DESC),
    ]
}

/// The GraphQL documents, for `reads::documents`.
pub(crate) fn documents() -> Vec<(&'static str, String)> {
    vec![
        ("merge message", super::merge_message::MESSAGE.into()),
        ("merge with body", super::merge_message::WITH_BODY.into()),
        ("pull state", pulls::STATE_QUERY.into()),
        ("pull queue", pulls::QUEUE_QUERY.into()),
        ("leave queue", pulls::LEAVE_MUTATION.into()),
        ("thread", pulls::THREAD_QUERY.into()),
        ("resolve", pulls::resolve_mutation(true)),
        ("unresolve", pulls::resolve_mutation(false)),
        ("comment", comments::COMMENT_QUERY.into()),
        ("reacted", comments::REACTED_QUERY.into()),
        ("edit comment", comments::EDITS[0].1.into()),
        ("edit review", comments::EDITS[1].1.into()),
        ("edit line comment", comments::EDITS[2].1.into()),
        ("delete comment", comments::DELETES[0].1.into()),
        ("delete line comment", comments::DELETES[1].1.into()),
        ("react", comments::react_mutation(true)),
        ("react back", comments::react_mutation(false)),
    ]
}
