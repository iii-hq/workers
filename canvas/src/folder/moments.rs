//! For the tests: what somebody does with their own tools in the very moment a
//! file takes its place. It happens when the test says, and not when a busy
//! machine lets it.

use std::cell::RefCell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// A file is about to take its place, or to be taken away.
    Before,
    /// It is there, and what was there is in hand.
    After,
    /// Whoever was in the middle of writing was waited for.
    Waited,
}

type Somebody = Box<dyn FnMut(Moment)>;

thread_local! {
    static SOMEBODY: RefCell<Option<Somebody>> = const { RefCell::new(None) };
}

pub fn pass(moment: Moment) {
    if let Some(mut somebody) = SOMEBODY.take() {
        somebody(moment);
        SOMEBODY.set(Some(somebody));
    }
}

/// Does `work` with somebody else at the same files.
pub fn beside<T>(somebody: impl FnMut(Moment) + 'static, work: impl FnOnce() -> T) -> T {
    SOMEBODY.set(Some(Box::new(somebody)));
    let done = work();
    SOMEBODY.set(None);
    done
}
