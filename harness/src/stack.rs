//! Room on the stack for the deep calls of a turn.

use std::pin::Pin;

/// Boxes the future `make` hands out, in a frame that is gone before it runs.
///
/// A debug build keeps room in the caller's frame for every future it names, as
/// long as the caller runs, also for one that goes straight into a box:
/// `Box::pin(f(..)).await` still keeps that room. A step of a turn awaits dozens
/// of large ones, one inside the other, on a thread's default 2 MiB.
///
/// Called in one place, a large function goes in here where it is called. Called
/// in many, it hands out the box itself (`put_turn` over `put_turn_unboxed`), so
/// that none of its callers has to think of it.
#[inline(never)]
pub(crate) fn boxed<F: Future>(make: impl FnOnce() -> F) -> Pin<Box<F>> {
    Box::pin(make())
}
