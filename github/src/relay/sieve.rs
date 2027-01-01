//! GitHub's answer on its way to Git, a piece at a time. One that has the
//! login in it ends there.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use hyper::body::{Body, Bytes, Frame};

use super::door::Door;

pub(super) type Broken = Box<dyn std::error::Error + Send + Sync>;

pub(super) struct Sieve {
    from: reqwest::Body,
    door: Arc<Door>,
    /// The end of the last piece, which could be the start of the login.
    held: Bytes,
    over: bool,
}

impl Sieve {
    pub fn new(from: reqwest::Body, door: Arc<Door>) -> Self {
        Self {
            from,
            door,
            held: Bytes::new(),
            over: false,
        }
    }

    /// What of `bytes` can go on. `None` when the login is in it.
    fn pass(&mut self, bytes: Bytes) -> Option<Bytes> {
        let mut bytes = match self.held.is_empty() {
            true => bytes,
            false => [&self.held[..], &bytes[..]].concat().into(),
        };
        if self.door.login.is_in(&bytes) {
            return None;
        }
        let safe = bytes.len() - self.door.login.may_start_in(&bytes);
        self.held = bytes.split_off(safe);
        Some(bytes)
    }

    fn ends(&mut self, why: &'static str) -> Poll<Option<Result<Frame<Bytes>, Broken>>> {
        self.over = true;
        Poll::Ready(Some(Err(why.into())))
    }
}

impl Body for Sieve {
    type Data = Bytes;
    type Error = Broken;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Broken>>> {
        let this = self.get_mut();
        while !this.over {
            match ready!(Pin::new(&mut this.from).poll_frame(cx)) {
                Some(Ok(frame)) => {
                    this.door.heard();
                    // Trailers stay here.
                    let Ok(bytes) = frame.into_data() else {
                        continue;
                    };
                    match this.pass(bytes) {
                        None => {
                            tracing::error!("an answer of GitHub had this worker's login in it");
                            return this.ends("the answer had the login in it");
                        }
                        Some(bytes) if bytes.is_empty() => {}
                        Some(bytes) => return Poll::Ready(Some(Ok(Frame::data(bytes)))),
                    }
                }
                Some(Err(_)) => return this.ends("the answer broke off"),
                None => {
                    this.over = true;
                    let rest = std::mem::take(&mut this.held);
                    if !rest.is_empty() {
                        return Poll::Ready(Some(Ok(Frame::data(rest))));
                    }
                }
            }
        }
        Poll::Ready(None)
    }
}
