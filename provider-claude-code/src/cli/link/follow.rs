//! What Claude Code says over the stream, for the Chat.
//!
//! What it answers comes from its transcript, as for a background session: it
//! writes the same file either way, each line before it says it here, with the
//! same ids (seen on 2.1.357), so `mirror.rs` reads both and nothing is shown
//! twice. What only the terminal showed comes from here: when a turn ends, and
//! how.

use super::asked::Waiting;
use super::connection::Event;
use super::failure::{Failure, Kind};
use super::open::{News, Open};
use super::turns::End;
use crate::cli::accounts;
use crate::cli::surface::PERMISSIONS_ON_CHANGED_ID;
use crate::cli::worker::Worker;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

/// How often the transcript is tried before a turn ends without its last words.
const READS: usize = 200;
const BETWEEN_READS: Duration = Duration::from_millis(50);

impl Worker {
    /// Follows `open` until Claude Code is gone.
    pub(crate) async fn follow_link(
        self: Arc<Self>,
        id: String,
        open: Arc<Open>,
        mut events: UnboundedReceiver<Event>,
    ) {
        let mut waiting = Waiting::default();
        while let Some(event) = events.recv().await {
            // The worker stops: the next one goes on with the turn (`again.rs`).
            if self.links.closed() {
                break;
            }
            let news = match event {
                Event::Message(message) => {
                    let news = open.read(&message);
                    // Shown now, not at the next regular look.
                    if matches!(message["type"].as_str(), Some("assistant" | "user")) {
                        self.poll_session(&id).await;
                    }
                    news
                }
                Event::Asked { id: asked, request } => {
                    self.ask_person(&id, &open, &mut waiting, asked, request);
                    continue;
                }
                Event::Withdrawn { id: asked } => {
                    waiting.withdraw(&asked);
                    continue;
                }
                Event::Ended => break,
            };
            self.on_news(&id, &open, news).await;
            open.told();
        }
        waiting.withdraw_all();
        if self.links.closed() {
            return;
        }
        // A new turn sees it ending and waits for the same child.
        open.end().await;
        self.links.drop_ended(&id, &open);
        self.on_news(&id, &open, open.gone()).await;
        tracing::info!(session = %id, "Claude Code ended");
    }

    pub(super) async fn on_news(self: &Arc<Self>, id: &str, open: &Open, news: Vec<News>) {
        for news in news {
            if !matches!(news, News::Mode(_) | News::Again { .. }) {
                self.read_all(id).await;
            }
            // Its last lines may not be read: the next worker tells the end.
            if self.links.closed() {
                return;
            }
            match news {
                News::Mode(mode) => self.tell_mode(id, &mode),
                News::Again { attempt, of } => self.tell_again(id, attempt, of).await,
                News::Ended(Some(turn), end) if self.turn_is(id, &turn) => {
                    self.on_answered(id, &turn, end).await;
                }
                // One Claude Code began by itself, or one a card ended in the
                // Chat, whose answer opened another. The regular look ends the
                // Chat's turn when Claude Code is gone.
                News::Ended(of, end) => {
                    let current = self.with(id, |s| {
                        let turn = s.turn.as_ref()?;
                        Some((turn.id.clone(), turn.to_be_read()))
                    });
                    let (current, to_be_read) = current.flatten().unzip();
                    // The Chat's turn is about a message still to be sent, or
                    // about what Claude Code does next: this end is not its own.
                    // Another process may have taken over while we read the transcript.
                    if to_be_read == Some(true)
                        || self
                            .links
                            .get(id)
                            .is_some_and(|now| !std::ptr::eq(now.as_ref(), open))
                    {
                        continue;
                    }
                    let goes_on = open.at_work();
                    if let End::Failed(failure) = &end {
                        if failure.kind == Kind::Gone {
                            continue;
                        }
                        // Of what the turn follows, not of one before it.
                        if !goes_on || of.is_none() {
                            self.keep_words(id, current.as_deref(), failure);
                        }
                    }
                    if goes_on {
                        continue;
                    }
                    self.on_idle(id).await;
                }
                News::Lost(Some(turn)) => {
                    // The harness hands it over again.
                    self.with(id, |s| {
                        if let Some(running) = s.turn.as_mut().filter(|t| t.id == turn) {
                            running.untyped = true;
                            s.typed_entry = None;
                        }
                    });
                    let gone = End::Failed(Failure::gone());
                    self.on_answered(id, &turn, gone).await;
                }
                News::NotRead => self.stopped_before_read(id).await,
                News::Lost(None) => {
                    self.give_up_steers(id, "Claude Code did not take them")
                        .await;
                }
            }
        }
    }

    /// Tells who watches which mode the conversation runs in.
    pub(crate) fn tell_mode(&self, id: &str, mode: &str) {
        if self.iii.is_observed(PERMISSIONS_ON_CHANGED_ID) {
            let payload = json!({ "session_id": id, "mode": mode });
            self.call_void(PERMISSIONS_ON_CHANGED_ID, payload);
        }
    }

    /// Reads what Claude Code said before the end it reports, which stands in
    /// the transcript by now: read after the turn's end it would open another.
    /// Another reader may be at it, and slow.
    pub(super) async fn read_all(self: &Arc<Self>, id: &str) {
        // Never started: there is nothing to read.
        if self.with(id, |s| s.started) != Some(true) {
            return;
        }
        for _ in 0..READS {
            if self.poll_session(id).await {
                return;
            }
            tokio::time::sleep(BETWEEN_READS).await;
        }
        tracing::warn!(session = %id, "the transcript could not be read up to the turn's end");
    }

    /// Ends the Chat's turn `turn`.
    async fn on_answered(self: &Arc<Self>, id: &str, turn: &str, end: End) {
        let (status, extra) = match end {
            End::Done => ("completed", json!({})),
            End::Stopped { .. } => ("cancelled", json!({})),
            End::Failed(failure) => {
                self.keep_words(id, Some(turn), &failure);
                ("failed", report(&failure))
            }
        };
        self.end_turn_of(id, Some(turn), status, extra, false).await;
    }

    /// Keeps what went wrong for the turn's end, unless the transcript or the
    /// proxy said it already.
    fn keep_words(&self, id: &str, turn: Option<&str>, failure: &Failure) {
        if failure.kind == Kind::Gone {
            return;
        }
        self.with(id, |s| {
            if turn.is_some() && s.turn_id().as_deref() == turn {
                s.failure.get_or_insert_with(|| accounts::Failure::Api {
                    message: failure.words.clone(),
                });
            }
        });
    }
}

fn report(failure: &Failure) -> Value {
    let mut report = json!({ "reason": failure.words });
    if failure.kind == Kind::Gone {
        report["error_kind"] = json!("agent_exited");
    }
    report
}
