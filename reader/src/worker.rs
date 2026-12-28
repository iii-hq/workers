//! The two functions, without the engine around them.
use std::sync::Arc;

use iii_helpers::observability::capture_otel_context;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::calls::Caller;
use crate::config::Live;
use crate::contract::{Reply, Request, Window};
use crate::failure::Failure;
use crate::read::{self, Found, Link, Outcome};
use crate::shelf::{Asked, Shelf, key_of};
use crate::status::{self, Status};
use crate::windows::Windows;

/// How many files are read at a time.
const AT_ONCE: usize = 4;

pub struct Reader {
    workers: Arc<dyn Caller>,
    live: Arc<Live>,
    shelf: Arc<Shelf>,
    windows: Windows,
    turns: Arc<Semaphore>,
}

impl Reader {
    pub fn new(workers: Arc<dyn Caller>, live: Arc<Live>) -> Arc<Self> {
        Arc::new(Self {
            workers,
            live,
            shelf: Arc::default(),
            windows: Windows::default(),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
        })
    }

    pub async fn status(&self) -> Status {
        status::status(&*self.workers).await
    }

    /// Always answers in the contract's words, never with an error of the engine.
    pub async fn web_fetch(&self, payload: Value) -> Reply {
        let Some(request) = Request::parse(payload) else {
            return refuse(Failure::invalid_request());
        };
        if !request.is_plain() {
            return Reply::pass();
        }
        let settings = self.live.get();
        let key = key_of(&request.url, &request.headers);
        let (fresh, keep) = (request.wants_fresh(), settings.keep());
        let (patience, window) = (request.patience(), request.window());
        // After this, what is left of the call may be too short for web's own fetch.
        let late = Instant::now() + patience / 2;
        let (workers, turns) = (self.workers.clone(), self.turns.clone());
        let asked = self.shelf.ask(key, fresh, keep, move || {
            let link = Link {
                url: request.url,
                headers: request.headers,
            };
            in_this_call(async move { read::read(&*workers, link, settings, &turns).await })
        });
        tokio::time::timeout(patience, self.answer(&asked, window, late))
            .await
            .unwrap_or_else(|_| Reply::still_reading())
    }

    async fn answer(&self, asked: &Asked, window: Window, late: Instant) -> Reply {
        let is_first = window.offset == 0;
        let reply = match asked.outcome.clone().await {
            Err(_) if !is_first && self.windows.are_webs(&asked.key) => Reply::pass(),
            Err(failure) => {
                // `web` answers a first window itself then.
                if is_first {
                    self.windows.left_to_web(asked.key);
                }
                refuse(failure)
            }
            // The next call for the link is passed at once.
            Ok(Found::Pass) if Instant::now() > late => return Reply::still_reading(),
            Ok(Found::Pass) => {
                if is_first {
                    self.windows.left_to_web(asked.key);
                }
                Reply::pass()
            }
            // Off the runtime: a long text takes a while to turn into plain text.
            Ok(Found::Text(read)) => {
                self.windows.answered_here(asked.key);
                tokio::task::spawn_blocking(move || Reply::text(&read, window))
                    .await
                    .unwrap_or_else(|_| refuse(Failure::internal()))
            }
        };
        self.shelf.handed_out(asked);
        reply
    }
}

fn refuse(failure: Failure) -> Reply {
    tracing::info!(code = failure.code, "a link was not read");
    Reply::failed(failure)
}

/// The read runs in a task of its own, since it goes on after the answer, and a task starts without its call's
/// context. This hands it on: the baggage, by which `web` knows the reader's own requests and never sends them back
/// here, and the invocation, which names the reader as the caller.
fn in_this_call(
    work: impl Future<Output = Outcome> + Send + 'static,
) -> impl Future<Output = Outcome> + Send + 'static {
    iii_sdk::scope(
        iii_sdk::current_invocation(),
        capture_otel_context().attach(work),
    )
}
