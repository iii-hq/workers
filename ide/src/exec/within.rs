//! Steps before a command runs that may never come back: looking at its folder
//! and starting it, on a drive that no longer answers. Each runs on a thread
//! of its own, and the call waits for it only until its deadline.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

/// A step that runs this long stands still, and the same one fails at once until
/// it is back: a page asks for its folder every few seconds, and each time would
/// hold one more thread.
const STANDS_STILL: Duration = Duration::from_secs(30);

/// How long a step may take at least. A call with a tiny limit still starts its
/// command, and says that it ran out of time.
const AT_LEAST: Duration = Duration::from_secs(1);

/// Until when a step of a call with this limit is waited for.
pub(crate) fn deadline_of(timeout_ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(timeout_ms).max(AT_LEAST)
}

struct Step {
    same: String,
    /// Unset while it waits for a thread.
    since: OnceLock<Instant>,
}

/// The steps that are out. One that came back is gone: its thread held it.
static OUT: Mutex<Vec<Weak<Step>>> = Mutex::new(Vec::new());

/// What `work` answers, or an error at `deadline`. `work` can't be stopped: it
/// goes on behind, and what it answers then is dropped. `what` says in the
/// error what stood still. Two steps are the same when `what` is and `uses`,
/// which names everything else `work` touches.
pub(crate) async fn within<T: Send + 'static>(
    deadline: Instant,
    what: String,
    uses: impl std::fmt::Debug,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let same = format!("{what} {uses:?}");
    unless_out_for(STANDS_STILL, deadline, what, same, work).await
}

async fn unless_out_for<T: Send + 'static>(
    still: Duration,
    deadline: Instant,
    what: String,
    same: String,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let asked = Instant::now();
    let step = go(still, same).map_err(|out_for| no_answer(&what, out_for))?;
    let answer = tokio::task::spawn_blocking(move || {
        step.since.get_or_init(Instant::now);
        let answer = work();
        drop(step);
        answer
    });
    match tokio::time::timeout_at(deadline.into(), answer).await {
        Ok(answer) => answer.map_err(|e| format!("{what}: {e}")),
        Err(_) => Err(no_answer(&what, asked.elapsed())),
    }
}

/// The step, now out. An error when the same one has run for `still`: for how
/// long.
fn go(still: Duration, same: String) -> Result<Arc<Step>, Duration> {
    let mut out = OUT.lock().unwrap_or_else(PoisonError::into_inner);
    out.retain(|step| step.strong_count() > 0);
    let longest = out
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|step| step.same == same)
        .filter_map(|step| step.since.get().map(Instant::elapsed))
        .max();
    if let Some(out_for) = longest.filter(|out_for| *out_for >= still) {
        return Err(out_for);
    }
    let step = Arc::new(Step {
        same,
        since: OnceLock::new(),
    });
    out.push(Arc::downgrade(&step));
    Ok(step)
}

fn no_answer(what: &str, after: Duration) -> String {
    format!(
        "{what}: no answer for {} ms, so the command was not run. A folder this call uses may be \
         on a drive that no longer answers.",
        after.as_millis()
    )
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn soon(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    /// A look at a folder that answers once `back` is sent or dropped.
    fn stuck() -> (mpsc::Sender<()>, impl FnOnce() + Send + 'static) {
        let (back, wait) = mpsc::channel::<()>();
        (back, move || {
            let _ = wait.recv();
        })
    }

    #[tokio::test]
    async fn a_step_that_stands_still_ends_the_wait_at_the_deadline() {
        let (back, look) = stuck();
        let asked = Instant::now();
        let error = within(soon(100), "folder /dead-1".into(), (), look)
            .await
            .unwrap_err();
        assert!(asked.elapsed() < Duration::from_secs(5));
        assert!(error.starts_with("folder /dead-1: no answer"), "{error}");
        drop(back);
    }

    #[tokio::test]
    async fn the_same_step_fails_at_once_until_it_is_back() {
        let ask = async |same: &str, ms: u64, look: Box<dyn FnOnce() + Send>| {
            let still = Duration::from_millis(50);
            unless_out_for(still, soon(ms), "folder".into(), same.into(), look).await
        };
        let (back, look) = stuck();
        ask("dead-2", 200, Box::new(look)).await.unwrap_err();

        let asked = Instant::now();
        let again = ask("dead-2", 60_000, Box::new(|| ())).await;
        assert!(again.is_err(), "nobody looks a second time");
        assert!(asked.elapsed() < Duration::from_secs(5));
        let other = ask("fine-2", 60_000, Box::new(|| ())).await;
        assert!(other.is_ok(), "another folder is looked at");

        drop(back);
        let give_up = soon(20_000);
        while ask("dead-2", 60_000, Box::new(|| ())).await.is_err() {
            assert!(Instant::now() < give_up, "it is back, and still refused");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Calls for one folder at the same time are everyday, not a dead drive.
    #[tokio::test]
    async fn a_step_that_is_out_for_a_moment_holds_up_nobody() {
        let (back, look) = stuck();
        let busy = || "folder /busy-3".to_string();
        within(soon(50), busy(), (), look).await.unwrap_err();
        assert_eq!(within(soon(60_000), busy(), (), || 7).await, Ok(7));
        drop(back);
    }
}
