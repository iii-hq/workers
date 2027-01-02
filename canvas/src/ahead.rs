//! Pictures before anybody asks for them. When a round ends, the ones its
//! screens don't have yet are made, one at a time and only while nobody waits
//! for another: the person then opens the canvas and they are there, also when
//! the browser isn't any more.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

use crate::error::{Res, codes};
use crate::folder::{Canvas, Event, What};
use crate::functions::view::widths;
use crate::pictures::Screen;
use crate::worker::Worker;

/// How long a browser that is busy with other pages is left alone, and how
/// many times.
const PAUSE: Duration = Duration::from_secs(20);
const TIMES: usize = 3;

pub struct Ahead {
    worker: Arc<Worker>,
    queue: Mutex<Queue>,
    more: Notify,
}

#[derive(Default)]
struct Queue {
    /// The canvases to go through.
    next: VecDeque<String>,
    /// The ones whose pictures wait for a browser.
    without: HashSet<String>,
}

/// A picture that isn't there.
struct Missing {
    board: String,
    screen: Screen,
    width: u32,
}

impl Ahead {
    pub fn new(worker: Arc<Worker>) -> Self {
        Self {
            worker,
            queue: Mutex::default(),
            more: Notify::new(),
        }
    }

    /// Goes on for the life of the worker.
    pub fn follow(worker: &Arc<Worker>) {
        let ahead = Arc::new(Self::new(worker.clone()));
        let (listening, mut events) = (ahead.clone(), worker.events());
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => listening.hear(&event),
                    // Pictures of a round it missed are made when they are
                    // asked for.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        });
        tokio::spawn(async move {
            loop {
                ahead.more.notified().await;
                ahead.catch_up().await;
            }
        });
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A round began or ended, or the browser is there again.
    pub fn hear(&self, event: &Event) {
        let Event::Changed {
            canvas_id, what, ..
        } = event
        else {
            return;
        };
        let mut queue = self.queue();
        let goes = match what {
            What::Round => true,
            What::Pictures => queue.without.remove(canvas_id),
            _ => false,
        };
        if goes && !queue.next.contains(canvas_id) {
            queue.next.push_back(canvas_id.clone());
            self.more.notify_one();
        }
    }

    /// Makes what is missing on every canvas that was heard of.
    pub async fn catch_up(&self) {
        loop {
            let Some(id) = self.queue().next.pop_front() else {
                return;
            };
            if let Err(refusal) = self.make(&id).await {
                tracing::debug!(canvas = %id, "its pictures wait to be asked for: {refusal}");
                if refusal.code == codes::OFFLINE {
                    self.queue().without.insert(id);
                }
            }
        }
    }

    async fn make(&self, id: &str) -> Res<()> {
        self.worker.with_fonts(id).await?;
        let mut tried = HashSet::new();
        // Again until nothing is missing: screens change meanwhile.
        loop {
            let mut missing = self.worker.look(id, missing).await?;
            missing.retain(|one| !tried.contains(&(one.screen.version_id.clone(), one.width)));
            if missing.is_empty() {
                return Ok(());
            }
            for one in missing {
                tried.insert((one.screen.version_id.clone(), one.width));
                self.one(one).await?;
            }
        }
    }

    /// Refused only when no other can be made either.
    async fn one(&self, one: Missing) -> Res<()> {
        for _ in 0..TIMES {
            self.worker.pictures.nobody_waits().await;
            let (board, version) = (one.board.clone(), one.screen.version_id.clone());
            let is_now = move |canvas: &mut Canvas| {
                let board = canvas.board(&board);
                Ok(board.is_ok_and(|board| board.version.as_ref() == Some(&version)))
            };
            if !self.worker.look(&one.screen.canvas_id, is_now).await? {
                return Ok(());
            }
            let shot = self
                .worker
                .pictures
                .shot(&self.worker.store, &one.screen, one.width);
            match shot.await {
                Err(refusal) if refusal.code == codes::BUSY => tokio::time::sleep(PAUSE).await,
                Err(refusal) if [codes::OFFLINE, codes::DISK].contains(&refusal.code) => {
                    return Err(refusal);
                }
                // What is wrong with this page is said to whoever looks at it.
                _ => return Ok(()),
            }
        }
        Ok(())
    }
}

/// The pictures the screens of a canvas don't have: the small ones first,
/// which the table of the canvas shows, and of those the last ones drawn. What
/// the open round drew waits for its end.
fn missing(canvas: &mut Canvas) -> Res<Vec<Missing>> {
    let there = canvas.dir.files("shots")?;
    let there: HashSet<String> = there.into_iter().map(|(name, _)| name).collect();
    let drawing = canvas.drawing().map(|round| round.drawn.clone());
    let drawing = drawing.unwrap_or_default();
    let mut missing = Vec::new();
    for board in &canvas.file.boards {
        let Some(version_id) = board.version.clone().filter(|_| !board.is_picture()) else {
            continue;
        };
        if drawing.contains(&board.id) {
            continue;
        }
        for (step, width) in widths(board.w, board.h).into_iter().enumerate() {
            if !there.contains(&format!("{version_id}-{width}.png")) {
                let screen = Screen {
                    canvas_id: canvas.id.clone(),
                    version: canvas.version(&version_id)?,
                    version_id: version_id.clone(),
                };
                let one = Missing {
                    board: board.id.clone(),
                    screen,
                    width,
                };
                missing.push(((step, -board.drawn_at), one));
            }
        }
    }
    missing.sort_by_key(|(place, _)| *place);
    Ok(missing.into_iter().map(|(_, one)| one).collect())
}
