//! `shell::repository::*`: brings a repository onto this computer, in the
//! background, with progress, a stop and another try. And `create` makes a new
//! one from a name.
//!
//! What is cloned is a stranger's. Nothing of it runs here, git goes nowhere
//! but to the address it was given, over https or ssh, and never asks. It all
//! happens in a folder of its own beside the goal, which gets its name last.

mod account;
mod address;
mod asker;
mod begun;
mod clones;
mod create;
mod event;
mod failure;
mod follow;
mod guard;
mod hosts;
mod lines;
pub(crate) mod name;
mod note;
mod place;
mod process;
mod progress;
mod redirect;
mod relay;
mod restart;
mod run;
mod status;
#[cfg(test)]
mod testing;
mod text;
#[cfg(windows)]
pub(crate) mod windows;
mod work;

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction, current_invocation};
use serde_json::json;

#[allow(unused_imports)]
pub use account::{Account, AccountCloneRequest, AccountWorker};
#[allow(unused_imports)]
pub use clones::Clones;
#[allow(unused_imports)]
pub use create::{CommitFailure, CreateRequest, CreateResponse, NoCommit, create};
#[allow(unused_imports)]
pub use event::{ChangedArgs, Feed, ON_CHANGED_FN_ID};
#[allow(unused_imports)]
pub use failure::{Failure, Reason};
#[allow(unused_imports)]
pub use progress::Stage;
#[allow(unused_imports)]
pub use relay::Calls;
#[allow(unused_imports)]
pub use run::Found;
#[allow(unused_imports)]
pub use status::{
    CloneId, CloneRequest, CloneResponse, CloneStatus, ForgetResponse, State, StatusRequest,
    StatusResponse,
};

use crate::configuration::AppState;
use crate::telemetry::record_call;

pub const CLONE_FN_ID: &str = "shell::repository::clone";
pub const CLONE_WITH_ACCOUNT_FN_ID: &str = "shell::repository::clone-with-account";
pub const CREATE_FN_ID: &str = "shell::repository::create";
pub const STATUS_FN_ID: &str = "shell::repository::status";
pub const STOP_FN_ID: &str = "shell::repository::stop";
pub const RETRY_FN_ID: &str = "shell::repository::retry";
pub const FORGET_FN_ID: &str = "shell::repository::forget";

/// Registers `shell::repository::*` and brings back what this worker knew
/// before. The clones are to be closed when the worker ends.
pub fn register(iii: &IIIClient, state: &AppState) -> Clones {
    let own = iii_worker_paths::resolve_path("data/shell");
    let feed = event::Feed::new(Some(iii.clone()));
    let clones = Clones::new(own.clone(), feed, Arc::new(iii.clone()));
    event::register(iii, &clones);
    clones.name_unreadable();
    let (left, busy) = clones.read_back();
    tokio::spawn(clones.clone().clear(left, busy));

    let internal = json!({ "internal": true });
    let st = state.clone();
    iii.register_function(
        CREATE_FN_ID,
        RegisterFunction::new_async(move |req: CreateRequest| {
            let (own, st) = (own.clone(), st.clone());
            record_call(CREATE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                create::create(req, &cfg, &own).await.map_err(Error::from)
            })
        })
        .description(
            "Internal: make a new git repository called `name` in the folder `parent`, with a \
             README.md and a first commit. Its folder gets a plain name, with -2, -3 … when that \
             is taken; `parent` is made when it is missing. Returns { path, branch, commit?, \
             commit_failure? }: without a commit the repository is there all the same, and \
             `commit_failure.reason` is no_identity, timed_out or refused. A second call with \
             the same `key` gives the same answer. Can take a minute. S210: not such a name or \
             folder. S223: git is missing or too old. S227: too little disk space.",
        )
        .metadata(internal.clone()),
    );
    let (own, st) = (clones.clone(), state.clone());
    iii.register_function(
        CLONE_FN_ID,
        RegisterFunction::new_async(move |req: CloneRequest| {
            let (clones, st) = (own.clone(), st.clone());
            record_call(CLONE_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                clones.start(req, cfg).await.map_err(Error::from)
            })
        })
        .description(
            "Internal: clone the repository at `url` (https or ssh, a page of it, or owner/name \
             for GitHub) into `path`, a new or empty folder. Answers at once with { clone, \
             created }; `clone.id` is for shell::repository::status, and \
             shell::repository::on-changed tells when it moves on. A second call with the same \
             `key` gives the same clone. Nothing of the repository runs, submodules and Git LFS \
             files are not fetched, and a login in `url` is not used. S210: not such an address. \
             S213: the folder is not empty. S228: it is this repository already. S227: too \
             little disk space.",
        )
        .metadata(internal.clone()),
    );
    let (own, st) = (clones.clone(), state.clone());
    iii.register_function(
        CLONE_WITH_ACCOUNT_FN_ID,
        RegisterFunction::new_async(move |req: AccountCloneRequest| {
            let (clones, st) = (own.clone(), st.clone());
            record_call(CLONE_WITH_ACCOUNT_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                clones
                    .start_with_account(req, cfg, current_invocation().as_ref())
                    .await
                    .map_err(Error::from)
            })
        })
        .description(
            "Internal: like shell::repository::clone, for a repository of github.com, with the \
             login the worker `account` has (`github`), which git does not get to know. It answers \
             the screens of iii alone (S210 for any other caller). `repository_id`, the number the repository had before, \
             refuses another one that has its name now. The clone's status names the account and \
             the number. A worker without a login of its own clones nothing (`login_refused`).",
        )
        .metadata(internal.clone()),
    );
    let own = clones.clone();
    iii.register_function(
        STATUS_FN_ID,
        RegisterFunction::new_async(move |req: StatusRequest| {
            let clones = own.clone();
            record_call(STATUS_FN_ID, async move {
                clones.status(&req).map_err(Error::from)
            })
        })
        .description(
            "Internal: how the clones of shell::repository::clone stand, the newest first, or \
             the one with `id`. Returns { clones: [{ id, url, path, state, stage?, percent?, \
             received_bytes?, bytes_per_second?, heard_at, failure?, found?, … }] }.",
        )
        .metadata(internal.clone()),
    );
    let own = clones.clone();
    iii.register_function(
        STOP_FN_ID,
        RegisterFunction::new_async(move |req: CloneId| {
            let clones = own.clone();
            record_call(STOP_FN_ID, async move {
                clones.stop(&req.id).await.map_err(Error::from)
            })
        })
        .description(
            "Internal: stop a clone. Git and everything it started ends, and what it fetched is \
             deleted. Returns its status; one that has ended stays as it is.",
        )
        .metadata(internal.clone()),
    );
    let (own, st) = (clones.clone(), state.clone());
    iii.register_function(
        RETRY_FN_ID,
        RegisterFunction::new_async(move |req: CloneId| {
            let (clones, st) = (own.clone(), st.clone());
            record_call(RETRY_FN_ID, async move {
                let cfg = { st.runtime.read().await.config.clone() };
                clones
                    .retry(&req.id, cfg, current_invocation().as_ref())
                    .await
                    .map_err(Error::from)
            })
        })
        .description(
            "Internal: start a clone again, from the beginning, that failed, was stopped or was \
             interrupted by the worker's end. One with an account answers the screens of iii \
             alone. Returns its status.",
        )
        .metadata(internal.clone()),
    );
    let own = clones.clone();
    iii.register_function(
        FORGET_FN_ID,
        RegisterFunction::new_async(move |req: CloneId| {
            let clones = own.clone();
            record_call(FORGET_FN_ID, async move {
                clones.forget(&req.id).await.map_err(Error::from)
            })
        })
        .description(
            "Internal: take a clone that has ended off the list. The folder of a finished one \
             stays. Returns { forgotten }.",
        )
        .metadata(internal),
    );
    clones
}
