//! Whether pictures of the screens can be made now, and what a person presses
//! to make it so: the `browser` worker draws them, with a Chromium it may have
//! to bring first.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;

use crate::error::{Refusal, codes};
use crate::folder::What;
use crate::worker::Worker;

/// How the refusals begin that a browser which comes later takes away.
pub const NO_CHROMIUM: &str = "chromium_missing";
pub const NO_WORKER: &str = "pictures need the browser worker";

/// Between two looks at an install.
const STEP: Duration = Duration::from_millis(700);
/// Looks in which the browser worker may not answer: it is being restarted.
const LOST: u32 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    /// There is no Chromium, and it can be installed.
    Missing,
    Installing,
    /// Pictures can't be made here, and an install wouldn't help: `why`.
    #[default]
    Off,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct Ready {
    pub state: State,
    /// How far the install is, from 0 to 1. Missing: nobody can say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    /// In words for a person: why not, or why the last install failed.
    /// `missing` without it: nobody tried to install one yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Ready {
    pub fn off(refusal: &Refusal) -> Self {
        Self {
            state: State::Off,
            progress: None,
            why: Some(refusal.message.clone()),
        }
    }
}

/// Whether pictures fail only for want of a browser, which may come.
pub fn is_want(refusal: &Refusal) -> bool {
    let message = &refusal.message;
    refusal.code == codes::OFFLINE
        && (message.starts_with(NO_CHROMIUM) || message.starts_with(NO_WORKER))
}

impl Worker {
    /// How it is now. When what was missing is there, every screen hears it.
    pub async fn readiness(self: &Arc<Self>) -> Ready {
        let ready = self.pictures.readiness().await;
        match ready.state {
            State::Ready if self.pictures.forget_want() => self.tell_pictures().await,
            State::Installing => self.follow_install(),
            _ => {}
        }
        ready
    }

    /// Brings what is missing, once. Whoever asks again hears how far it is.
    pub async fn install(self: &Arc<Self>) -> Ready {
        let now = self.readiness().await;
        if now.state != State::Missing {
            return now;
        }
        if let Err(refusal) = self.pictures.install().await {
            return Ready {
                state: State::Missing,
                progress: None,
                why: Some(refusal.message),
            };
        }
        self.follow_install();
        Ready {
            state: State::Installing,
            ..Ready::default()
        }
    }

    /// Stays with an install to its end, whoever began it, and tells how it
    /// ended.
    fn follow_install(self: &Arc<Self>) {
        if self.following.swap(true, Ordering::AcqRel) {
            return;
        }
        let worker = self.clone();
        tokio::spawn(async move {
            let mut lost = 0;
            loop {
                tokio::time::sleep(STEP).await;
                match worker.pictures.readiness().await.state {
                    State::Installing => lost = 0,
                    State::Off if lost < LOST => lost += 1,
                    _ => break,
                }
            }
            worker.pictures.forget_want();
            worker.following.store(false, Ordering::Release);
            worker.tell_pictures().await;
        });
    }

    /// Whoever shows a canvas asks for its pictures again.
    async fn tell_pictures(&self) {
        let told = self
            .off_thread(|store| store.tell_all(What::Pictures))
            .await;
        if let Err(refusal) = told {
            tracing::warn!("nobody heard of the pictures: {refusal}");
        }
    }
}
