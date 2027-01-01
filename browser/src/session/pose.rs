//! Pictures of a page and what is done at a place of it (a click, a tap, the
//! wheel) keep out of each other's way. A picture can take the page to another
//! scale or size: a whole page, a screenshot, or a capture for those who watch,
//! at another scale than the browser paints at. Chromium looks for what is
//! under a click by the last painted picture. So one that comes meanwhile can
//! land beside what was meant, and over a frame of another site in the page
//! behind it, or nowhere. There that goes on until the page painted again.
//!
//! So a click waits for the picture, and for the page to paint if one was just
//! taken; long after the last one it waits for nothing. And a picture waits
//! for a click that is on its way.

use std::sync::LazyLock;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, timeout_at};

use crate::live::LiveHost;

use super::*;

/// The longest that one waits for the other: a page that is stuck answers
/// neither, and one that nobody sees paints nothing.
const LIMIT: Duration = Duration::from_millis(500);

/// A short wait of the worker's for something that a page is about to do. The tests
/// make it so many times as long: what comes of it must not depend on how busy their
/// machine is.
pub(crate) fn patient(limit: Duration) -> Duration {
    static TIMES: LazyLock<u32> = LazyLock::new(|| {
        let times = std::env::var("BROWSER_TEST_WAITS_LONGER").ok();
        let times = times.filter(|_| cfg!(debug_assertions));
        times.and_then(|times| times.parse().ok()).unwrap_or(1)
    });
    limit * *TIMES
}

/// Back once the page painted what it was told before.
const PAINTED: &str = "document.hidden || \
    new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Picture {
    /// None, and the page stands at its own scale.
    #[default]
    None,
    /// Being taken since then, or about to be, then at the latest.
    Begun(Instant),
    /// Taken then, and the page is not known to have painted since.
    Taken(Instant),
}

#[derive(Debug, Clone, Copy, Default)]
struct Now {
    picture: Picture,
    /// What is being done at places of the page, and since when there was
    /// always something.
    acts: usize,
    acts_since: Option<Instant>,
}

/// Of one page: see the module.
#[derive(Default)]
pub(super) struct Pose(watch::Sender<Now>);

/// A picture being taken. It ends with this, also when it is given up.
pub(crate) struct Posing<'a> {
    pose: &'a Pose,
    /// Where those who watch by video press on the page themselves, and which
    /// picture that waits for (`pose` in live-view/host.js).
    video: Option<(Arc<LiveHost>, String)>,
}

impl Drop for Posing<'_> {
    fn drop(&mut self) {
        let taken = Picture::Taken(Instant::now());
        self.pose.0.send_modify(|now| now.picture = taken);
        if let Some((host, picture)) = self.video.take() {
            tokio::spawn(async move {
                let args = serde_json::json!({ "picture": picture });
                let _ = host.call("posed", args).await;
            });
        }
    }
}

/// Something being done at a place of the page, until this goes.
pub(crate) struct Acting<'a>(&'a Pose);

impl Drop for Acting<'_> {
    fn drop(&mut self) {
        self.0.0.send_modify(|now| {
            now.acts -= 1;
            if now.acts == 0 {
                now.acts_since = None;
            }
        });
    }
}

impl Pose {
    /// `change` it, if it is as it should be. In one go: another may come
    /// between a look and a change.
    fn change(&self, change: impl FnOnce(&mut Now) -> bool) -> bool {
        self.0.send_if_modified(change)
    }

    /// One picture at a time. It waits for what is being done, `by` then at
    /// the latest, and for `also` in the same time: a finger that stays on the
    /// video must not leave a click without its turn.
    async fn begin<T>(&self, by: Instant, also: impl Future<Output = T>) -> (Posing<'_>, T) {
        let free = async {
            let mut done = self.0.subscribe();
            loop {
                let waited = |since: Instant| Instant::now() >= by.min(since + patient(LIMIT));
                if self.change(|now| {
                    let free = now.acts_since.is_none_or(waited);
                    if free {
                        now.picture = Picture::Begun(by);
                    }
                    free
                }) {
                    return Posing {
                        pose: self,
                        video: None,
                    };
                }
                let since = done.borrow_and_update().acts_since;
                if let Some(since) = since {
                    let done = done.wait_for(|now| now.acts == 0);
                    let _ = timeout_at(by.min(since + patient(LIMIT)), done).await;
                }
            }
        };
        let (posing, also) = tokio::join!(free, also);
        let begun = Picture::Begun(Instant::now());
        self.0.send_modify(|now| now.picture = begun);
        (posing, also)
    }

    /// At once, but while a picture is taken and right after one. `painted` is
    /// back when the page painted. The limit counts from the picture and not
    /// from the call, so that several clicks on a page that is stuck wait once.
    async fn act<F: Future>(&self, painted: impl Fn() -> F) -> Acting<'_> {
        let asked = Instant::now();
        let until = |since: Instant| since.min(asked) + patient(LIMIT);
        let mut taken = self.0.subscribe();
        loop {
            let at = taken.borrow_and_update().picture;
            match at {
                Picture::Begun(since) if Instant::now() < until(since) => {
                    let taken = taken.wait_for(|now| now.picture != at);
                    let _ = timeout_at(until(since), taken).await;
                }
                Picture::Taken(since) if Instant::now() < until(since) => {
                    if timeout_at(until(since), painted()).await.is_ok() {
                        self.change(|now| {
                            let same = now.picture == at;
                            if same {
                                now.picture = Picture::None;
                            }
                            same
                        });
                    }
                }
                _ => {
                    if self.change(|now| {
                        // Unless another picture began meanwhile.
                        let same = now.picture == at;
                        if same {
                            now.acts += 1;
                            now.acts_since.get_or_insert_with(Instant::now);
                        }
                        same
                    }) {
                        return Acting(self);
                    }
                }
            }
        }
    }
}

impl Session {
    /// A picture is about to be taken, at `density` (to which a page that is
    /// zoomed in adds nothing: it is painted so already), or (None) at another
    /// size than the page's; it is over when what this gives is dropped. With
    /// `emulation` held: one at a time. None where the page stays as it is: in
    /// a browser that paints at that density anyway, and in one that is no
    /// Chromium.
    pub(crate) async fn pose(&self, density: Option<f64>) -> Option<Posing<'_>> {
        let paints_at = match &self.backing {
            Backing::Shared(shared) if shared.engine.is_spawned_server() => return None,
            // A window has the density of its screen.
            Backing::Shared(shared) if self.headless => Some(shared.frame_density),
            _ => None,
        };
        let same = |(at, density): (f64, f64)| (at - density).abs() < 0.001;
        if paints_at.zip(density).is_some_and(same) {
            return None;
        }
        let by = Instant::now() + patient(LIMIT);
        let (mut posing, video) = self.pose.begin(by, self.pose_by_video(by)).await;
        posing.video = video;
        Some(posing)
    }

    /// The same for those who watch by video, whose presses don't come here.
    async fn pose_by_video(&self, by: Instant) -> Option<(Arc<LiveHost>, String)> {
        if !self.streamed() {
            return None;
        }
        let host = async {
            let streams = self.streams.lock().await;
            let mut hosts = streams.open.values().map(|stream| &stream.host);
            hosts.find(|host| !host.closed()).cloned()
        };
        let host = timeout_at(by, host).await.ok()??;
        let picture = uuid::Uuid::new_v4().to_string();
        let args = serde_json::json!({ "target_id": self.target_id(), "picture": picture });
        let _ = timeout_at(by, host.call("pose", args)).await;
        Some((host, picture))
    }

    /// Something is about to be done at a place of the page, until what this
    /// gives is dropped.
    pub(crate) async fn act_at_a_place(&self) -> Acting<'_> {
        let painted = || {
            let params = runtime::EvaluateParams::builder()
                .expression(PAINTED)
                .await_promise(true)
                .build()
                .expect("an expression is all it needs");
            self.page.execute(params)
        };
        self.pose.act(painted).await
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::{pending, ready};

    use super::*;

    const PAINT: Duration = Duration::from_millis(32);
    const NO_TIME: Duration = Duration::ZERO;

    /// How long a click waits on a page that takes `paint` to paint, and
    /// whether it asked the page at all.
    async fn click(pose: &Pose, paint: Option<Duration>) -> (Duration, bool) {
        let (from, asked) = (Instant::now(), Cell::new(false));
        let painted = async || {
            asked.set(true);
            match paint {
                Some(paint) => tokio::time::sleep(paint).await,
                None => pending().await,
            }
        };
        drop(pose.act(painted).await);
        (from.elapsed(), asked.get())
    }

    /// A picture that takes `long`.
    async fn picture(pose: &Pose, long: Duration) {
        let _posing = pose.begin(Instant::now() + LIMIT, ready(())).await;
        tokio::time::sleep(long).await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_click_right_after_a_picture_waits_and_only_the_first() {
        let pose = Pose::default();
        assert_eq!(click(&pose, Some(PAINT)).await, (NO_TIME, false));
        picture(&pose, PAINT).await;
        assert_eq!(click(&pose, Some(PAINT)).await, (PAINT, true));
        assert_eq!(click(&pose, Some(PAINT)).await, (NO_TIME, false));
        picture(&pose, PAINT).await;
        tokio::time::sleep(LIMIT).await;
        assert_eq!(click(&pose, Some(PAINT)).await, (NO_TIME, false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_click_waits_for_the_picture_being_taken_and_the_next_picture_for_it() {
        let pose = Pose::default();
        let from = Instant::now();
        let act = async {
            let acting = pose.act(async || tokio::time::sleep(PAINT).await).await;
            assert_eq!(from.elapsed(), PAINT * 3);
            tokio::time::sleep(PAINT).await;
            drop(acting);
        };
        // Asked for while the click is on its way.
        let another = async {
            tokio::time::sleep(PAINT * 7 / 2).await;
            picture(&pose, PAINT).await;
            assert_eq!(from.elapsed(), PAINT * 5);
        };
        tokio::join!(picture(&pose, PAINT * 2), act, another);
    }

    #[tokio::test(start_paused = true)]
    async fn a_picture_that_begins_as_the_page_is_about_to_paint_comes_first() {
        let pose = Pose::default();
        picture(&pose, PAINT).await;
        let second = async {
            tokio::time::sleep(PAINT / 2).await;
            picture(&pose, PAINT).await;
        };
        let (clicked, ()) = tokio::join!(click(&pose, Some(PAINT)), second);
        assert_eq!(clicked, (PAINT / 2 + PAINT * 2, true));
    }

    /// A finger stays on the video for as long as the picture waits for it.
    #[tokio::test(start_paused = true)]
    async fn a_click_while_the_picture_waits_for_a_finger_comes_after_both() {
        let pose = Pose::default();
        let picture = async {
            let finger = tokio::time::sleep(LIMIT);
            let _posing = pose.begin(Instant::now() + LIMIT, finger).await;
            tokio::time::sleep(PAINT).await;
        };
        let late = async {
            tokio::time::sleep(LIMIT - PAINT).await;
            click(&pose, Some(PAINT)).await
        };
        let ((), clicked) = tokio::join!(picture, late);
        assert_eq!(clicked, (PAINT * 3, true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_is_stuck_is_waited_for_once() {
        let pose = Pose::default();
        picture(&pose, PAINT).await;
        assert_eq!(click(&pose, None).await, (LIMIT, true));
        assert_eq!(click(&pose, None).await, (NO_TIME, false));

        // A picture that never comes, and then one that comes late.
        let posing = pose.begin(Instant::now() + LIMIT, ready(())).await;
        assert_eq!(click(&pose, None).await, (LIMIT, false));
        assert_eq!(click(&pose, None).await, (NO_TIME, false));
        drop(posing);
        let late = picture(&pose, LIMIT - PAINT);
        let (clicked, ()) = tokio::join!(click(&pose, None), late);
        assert_eq!(clicked, (LIMIT, true));

        // A click that never ends.
        tokio::time::sleep(LIMIT).await;
        let _acting = pose.act(async || ()).await;
        for wait in [LIMIT, NO_TIME] {
            let from = Instant::now();
            drop(pose.begin(Instant::now() + LIMIT, ready(())).await);
            assert_eq!(from.elapsed(), wait);
        }
    }
}
