//! `shell::worktree::*`: git worktrees made by the worker, so that a page, a
//! chat and another worker all get the same one.
//!
//! A worktree is a `<repo>.<branch>` folder beside the repository's main
//! checkout, as the IDE page has always made them. What is made here is
//! marked, and only what is marked is ever removed here.

mod aside;
mod base;
mod beside;
mod caches;
mod clone_dir;
pub(crate) mod create;
pub(crate) mod disk;
mod elsewhere;
mod fast_checkout;
pub(crate) mod git;
mod ignored;
mod index_stat;
mod kept;
pub(crate) mod list;
mod losses;
mod mark;
mod named;
mod overview;
mod packages;
mod packages_fit;
mod packages_place;
pub(crate) mod processes;
mod remove;
mod restore;
mod running;
mod setup;
mod sweep;
#[cfg(test)]
pub(crate) mod testing;
mod title;
pub(crate) mod usage;

pub use aside::bring_all_back;
// The binary names only some of these; the library's tests use the rest.
#[allow(unused_imports)]
pub use caches::{FREE_FN_ID, FreeRequest, Freed, free};
#[allow(unused_imports)]
pub use create::{CREATE_FN_ID, CreateRequest, CreateResponse, create};
#[allow(unused_imports)]
pub use disk::{DiskUse, free_bytes};
#[allow(unused_imports)]
pub use fast_checkout::{CheckoutCache, Filled};
#[allow(unused_imports)]
pub use overview::{LIST_FN_ID, ListRequest, ListResponse, MadeWorktree, list};
#[allow(unused_imports)]
pub use packages::{PACKAGES_FN_ID, PackagesRequest, PackagesResponse, packages};
#[allow(unused_imports)]
pub use remove::{REMOVE_FN_ID, RemoveRequest, Removed, remove};
#[allow(unused_imports)]
pub use restore::{RESTORE_FN_ID, RestoreRequest, restore};
#[allow(unused_imports)]
pub use setup::{Setups, register as register_setups};
#[allow(unused_imports)]
pub use sweep::{Kept, SWEEP_FN_ID, SweepRequest, SweepResponse, sweep};
#[allow(unused_imports)]
pub use title::{NAME_FN_ID, NameRequest, NameResponse, name};
#[allow(unused_imports)]
pub use usage::{USAGE_FN_ID, UsageRequest, UsageResponse, usage};
