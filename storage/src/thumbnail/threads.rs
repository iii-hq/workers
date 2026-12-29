//! The threads pictures are made on.
//!
//! Not tokio's pool: glibc keeps up to 64 MB of what a thread freed for that
//! thread, and the pool gives each picture to another of its many threads.
//! After 400 pictures the worker held 565 MB of nothing.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce() + Send>;

/// A few threads that begin with the first job and end with this.
pub struct Threads {
    count: usize,
    jobs: OnceLock<Mutex<Sender<Job>>>,
}

impl Threads {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            jobs: OnceLock::new(),
        }
    }

    /// Run `work` on the next free thread. Answers an error when it panicked.
    /// It runs to its end even when nobody waits for the answer any more.
    pub fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tell, answer) = oneshot::channel();
        let job: Job = Box::new(move || {
            let _ = tell.send(work());
        });
        let jobs = self.jobs.get_or_init(|| Mutex::new(start(self.count)));
        // Fails only when no thread could be started; `tell` goes with it.
        let _ = jobs.lock().expect("picture threads poisoned").send(job);
        answer
    }
}

fn start(count: usize) -> Sender<Job> {
    let (jobs, next) = channel();
    let next = Arc::new(Mutex::new(next));
    for n in 0..count {
        let next = next.clone();
        let thread = std::thread::Builder::new().name(format!("picture-{n}"));
        if let Err(error) = thread.spawn(move || work_on(&next)) {
            tracing::warn!(error = %error, "a thread for thumbnails could not be started");
        }
    }
    jobs
}

fn work_on(next: &Mutex<Receiver<Job>>) {
    loop {
        let job = next.lock().expect("picture jobs poisoned").recv();
        let Ok(job) = job else {
            return;
        };
        // One bad picture does not take the thread from the next ones.
        let _ = catch_unwind(AssertUnwindSafe(job));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::Duration;

    #[tokio::test]
    async fn every_job_runs_on_one_of_them() {
        let threads = Threads::new(2);
        let answers = (0..50).map(|_| {
            threads.run(|| {
                std::thread::sleep(Duration::from_millis(1));
                std::thread::current().id()
            })
        });
        let answers: Vec<_> = answers.collect();
        let ids = futures_util::future::join_all(answers).await;
        let ids: HashSet<_> = ids.into_iter().map(Result::unwrap).collect();
        assert_eq!(ids.len(), 2);
    }

    #[tokio::test]
    async fn a_panic_is_an_error_and_the_thread_goes_on() {
        let threads = Threads::new(1);
        assert!(threads.run(|| panic!("bad bytes")).await.is_err());
        assert_eq!(threads.run(|| 7).await, Ok(7));
    }

    #[tokio::test]
    async fn a_job_nobody_waits_for_runs_all_the_same() {
        let threads = Threads::new(1);
        let (tell, told) = oneshot::channel();
        drop(threads.run(move || {
            let _ = tell.send(());
        }));
        assert!(told.await.is_ok());
    }
}
