//! `shell::worktree::*`: git worktrees made by the worker, so that a page, a
//! chat and another worker all get the same one.
//!
//! A worktree is a `<repo>.<branch>` folder beside the repository's main
//! checkout, as the IDE page has always made them.

mod base;
mod clone_dir;
mod create;
mod fast_checkout;
mod git;
mod index_stat;

// The binary names only some of these; the library's tests use the rest.
#[allow(unused_imports)]
pub use create::{CREATE_FN_ID, CreateRequest, CreateResponse, create};
#[allow(unused_imports)]
pub use fast_checkout::{CheckoutCache, Filled};
