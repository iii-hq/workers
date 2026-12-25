//! For the tests: what somebody does with their own tools in the very moment a
//! file takes its place, and a disk that refuses, or a worker that is stopped,
//! at any one step of its writing. It happens when the test says, and not when
//! a busy machine lets it.

use std::cell::{Cell, RefCell};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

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

/// What goes wrong at a step of writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// The disk refuses it, and takes the next one.
    Once,
    /// The disk refuses it and all that come after it.
    Full,
    /// The worker is stopped right before it, and does nothing more.
    Stopped,
}

thread_local! {
    /// The steps until then, and what happens. Whether it did.
    static TROUBLE: Cell<Option<(usize, Trouble)>> = const { Cell::new(None) };
    static HAPPENED: Cell<bool> = const { Cell::new(false) };
}

/// Every change to the disk asks here first.
pub fn step() -> io::Result<()> {
    let refused = || Err(io::ErrorKind::StorageFull.into());
    match TROUBLE.get() {
        None => Ok(()),
        Some((0, Trouble::Stopped)) if !std::thread::panicking() => {
            HAPPENED.set(true);
            resume_unwind(Box::new(Trouble::Stopped))
        }
        Some((0, trouble)) => {
            HAPPENED.set(true);
            if trouble == Trouble::Once {
                TROUBLE.set(None);
            }
            refused()
        }
        Some((left, trouble)) => {
            TROUBLE.set(Some((left - 1, trouble)));
            Ok(())
        }
    }
}

/// Does `work` with trouble at one of its steps, counted from 0. What came of
/// it, `None` when it was stopped; and whether it had that many.
pub fn with_trouble<T>(at: usize, trouble: Trouble, work: impl FnOnce() -> T) -> (Option<T>, bool) {
    HAPPENED.set(false);
    TROUBLE.set(Some((at, trouble)));
    let done = catch_unwind(AssertUnwindSafe(work));
    TROUBLE.set(None);
    let done = match done {
        Ok(done) => Some(done),
        Err(stopped) if stopped.is::<Trouble>() => None,
        Err(failed) => resume_unwind(failed),
    };
    (done, HAPPENED.get())
}
