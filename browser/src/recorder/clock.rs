//! The clock of a recording. The screencast sends a picture only when the
//! page repaints, and up to 30 a second, so its pictures say nothing about
//! time. The clock does: 15 times a second it films the newest picture there
//! is, new or repeated, in the slot of that moment.
//!
//! A slot carries its time to the encoder. When the encoder takes longer
//! than a slot to accept a picture, the slots that passed meanwhile are left
//! out and the next picture lands where it belongs: the film loses repeated
//! pictures, never seconds.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

/// Pictures per second of film.
pub const RATE: u64 = 15;

/// Where the pictures come from: the tab's newest one, latest wins.
pub trait Pictures: Send {
    /// The newest picture as a JPEG when it changed since the last call.
    fn fresh(&mut self) -> Option<Vec<u8>>;
}

/// Where the pictures go: the encoder, or a list in the tests.
pub trait Film: Send {
    fn put(
        &mut self,
        slot: u64,
        picture: &[u8],
    ) -> impl Future<Output = std::io::Result<()>> + Send;
}

/// When `slot` begins, in milliseconds of film.
pub fn slot_ms(slot: u64) -> u64 {
    (slot * 1_000 + RATE / 2) / RATE
}

/// The slot that shows at `elapsed`.
fn slot_at(elapsed: Duration) -> u64 {
    (elapsed.as_micros() * u128::from(RATE) / 1_000_000) as u64
}

/// The slot a tick is for. A tick comes at its slot's beginning give or take
/// the timer's millisecond, so the nearest one is meant.
fn tick_slot(elapsed: Duration) -> u64 {
    slot_at(elapsed + Duration::from_micros(500_000 / RATE))
}

/// When a recording was asked to stop, once it was.
pub type Stop = watch::Receiver<Option<Instant>>;

/// Resolves once a recording is asked to stop, or whoever could ask is gone,
/// with the moment of it.
pub async fn asked(stop: &mut Stop) -> Instant {
    let at = stop.wait_for(Option::is_some).await;
    at.ok().and_then(|at| *at).unwrap_or_else(Instant::now)
}

/// The moment a recording was asked to stop, and the picture of that moment
/// when it is a new one.
type Ending = (Instant, Option<Vec<u8>>);

async fn ending(stop: &mut Stop, pictures: &mut dyn Pictures) -> Ending {
    let at = asked(stop).await;
    (at, pictures.fresh())
}

/// Give the film a picture. A stop asked meanwhile is noted at once: the page
/// goes on while the encoder holds us, and what it shows after the stop is
/// not part of the film.
async fn shoot<F: Film>(
    film: &mut F,
    slot: u64,
    picture: &[u8],
    stop: &mut Stop,
    pictures: &mut dyn Pictures,
) -> std::io::Result<Option<Ending>> {
    let mut put = pin!(film.put(slot, picture));
    tokio::select! {
        biased;
        done = &mut put => done.map(|()| None),
        end = ending(stop, pictures) => put.await.map(|()| Some(end)),
    }
}

/// Film until `stop`, beginning with `first` in slot 0 and ending with the
/// picture that shows at the stop. `written` counts the pictures the encoder
/// took. The error is the encoder's: it no longer takes pictures.
pub async fn run<F: Film>(
    film: &mut F,
    pictures: &mut dyn Pictures,
    first: Vec<u8>,
    mut stop: Stop,
    written: &AtomicU64,
) -> std::io::Result<()> {
    let began = Instant::now();
    let period = Duration::from_nanos(1_000_000_000 / RATE);
    let mut ticks = interval_at(began + period, period);
    // A late tick is not made up for: the slot it finds is the current one.
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut picture = first;
    let mut last = 0;
    let mut end = shoot(film, 0, &picture, &mut stop, pictures).await?;
    written.fetch_add(1, Ordering::Relaxed);
    loop {
        if end.is_none() {
            tokio::select! {
                biased;
                asked = ending(&mut stop, pictures) => end = Some(asked),
                _ = ticks.tick() => {}
            }
        }
        let over = end.is_some();
        let (slot, newer) = match end.take() {
            Some((at, newer)) => (slot_at(at.saturating_duration_since(began)), newer),
            None => (tick_slot(began.elapsed()), pictures.fresh()),
        };
        if let Some(newer) = newer {
            picture = newer;
        }
        if slot > last {
            end = shoot(film, slot, &picture, &mut stop, pictures).await?;
            written.fetch_add(1, Ordering::Relaxed);
            last = slot;
        }
        if over {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// The newest of `(at, picture)` on the paused clock.
    struct Script {
        began: Instant,
        pictures: Vec<(Duration, u8)>,
        shown: Option<u8>,
    }

    impl Pictures for Script {
        fn fresh(&mut self) -> Option<Vec<u8>> {
            let now = self.began.elapsed();
            let newest = self
                .pictures
                .iter()
                .filter(|(at, _)| *at <= now)
                .map(|(_, picture)| *picture)
                .next_back()?;
            (self.shown != Some(newest)).then(|| {
                self.shown = Some(newest);
                vec![newest]
            })
        }
    }

    /// Keeps what it is given; `slow` makes one slot take that long.
    #[derive(Clone, Default)]
    struct Roll {
        shots: Arc<Mutex<Vec<(u64, u8)>>>,
        slow: Option<(u64, Duration)>,
        breaks_at: Option<u64>,
    }

    impl Film for Roll {
        async fn put(&mut self, slot: u64, picture: &[u8]) -> std::io::Result<()> {
            if self.breaks_at.is_some_and(|at| slot >= at) {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.shots.lock().unwrap().push((slot, picture[0]));
            if let Some((at, long)) = self.slow
                && at == slot
            {
                tokio::time::sleep(long).await;
            }
            Ok(())
        }
    }

    /// Film `long` of `script` and return the shots and what was counted.
    async fn film(
        mut roll: Roll,
        script: Vec<(u64, u8)>,
        long: Duration,
    ) -> (Vec<(u64, u8)>, u64, std::io::Result<()>) {
        let mut pictures = Script {
            began: Instant::now(),
            pictures: script
                .into_iter()
                .map(|(ms, picture)| (Duration::from_millis(ms), picture))
                .collect(),
            shown: Some(0),
        };
        let (stop, stopped) = watch::channel(None);
        let written = AtomicU64::new(0);
        let shots = roll.shots.clone();
        tokio::spawn(async move {
            tokio::time::sleep(long).await;
            let _ = stop.send(Some(Instant::now()));
        });
        let end = run(&mut roll, &mut pictures, vec![0], stopped, &written).await;
        let shots = shots.lock().unwrap().clone();
        (shots, written.load(Ordering::Relaxed), end)
    }

    fn slots(shots: &[(u64, u8)]) -> Vec<u64> {
        shots.iter().map(|(slot, _)| *slot).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_still_page_fills_every_slot() {
        let (shots, written, end) = film(Roll::default(), Vec::new(), Duration::from_secs(8)).await;
        assert!(end.is_ok());
        assert_eq!(slots(&shots), (0..=120).collect::<Vec<_>>());
        assert_eq!(written, 121);
        assert!(shots.iter().all(|(_, picture)| *picture == 0));
    }

    #[tokio::test(start_paused = true)]
    async fn thirty_pictures_a_second_make_fifteen() {
        // One picture every 33 ms for 4 s, the most the live view sends.
        let script = (1..=120).map(|n| (n * 33, n as u8)).collect();
        let (shots, _, _) = film(Roll::default(), script, Duration::from_secs(4)).await;
        assert_eq!(slots(&shots), (0..=60).collect::<Vec<_>>());
        for (slot, picture) in &shots {
            let newest = slot_ms(*slot) / 33;
            assert!(
                u64::from(*picture).abs_diff(newest) <= 1,
                "slot {slot} shows picture {picture}, the newest was {newest}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_encoder_loses_pictures_and_no_time() {
        // Slot 15 takes 2 s: the slots until 3 s are gone, the rest is there,
        // each at its own time.
        let roll = Roll {
            slow: Some((15, Duration::from_secs(2))),
            ..Roll::default()
        };
        let (shots, written, _) =
            film(roll, vec![(1_500, 1), (2_500, 2)], Duration::from_secs(5)).await;
        let expected: Vec<u64> = (0..=15).chain(45..=75).collect();
        assert_eq!(slots(&shots), expected);
        assert_eq!(written, expected.len() as u64);
        // The picture nobody could film is skipped, the newest shows.
        assert!(shots.iter().all(|(_, picture)| *picture != 1));
        assert_eq!(shots.last(), Some(&(75, 2)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_the_encoder_makes_wait_is_the_end_all_the_same() {
        // Slot 15 takes 2 s, and the stop comes half a second into them. The
        // page changes before the stop and after it.
        let roll = Roll {
            slow: Some((15, Duration::from_secs(2))),
            ..Roll::default()
        };
        let script = vec![(1_200, 7), (2_000, 9)];
        let (shots, _, _) = film(roll, script, Duration::from_millis(1_500)).await;
        assert_eq!(slots(&shots), (0..=15).chain([22]).collect::<Vec<_>>());
        assert_eq!(shots.last(), Some(&(22, 7)));
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_picture_is_the_one_at_the_stop() {
        // Changes 20 ms before the stop, between two ticks.
        let (shots, _, _) = film(
            Roll::default(),
            vec![(1_010, 7)],
            Duration::from_millis(1_030),
        )
        .await;
        assert_eq!(shots.last(), Some(&(15, 0)), "slot 15 began before it");
        let (shots, _, _) = film(
            Roll::default(),
            vec![(1_060, 7)],
            Duration::from_millis(1_070),
        )
        .await;
        assert_eq!(shots.last(), Some(&(16, 7)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_at_once_still_films_the_first_picture() {
        let (shots, written, end) = film(Roll::default(), Vec::new(), Duration::ZERO).await;
        assert!(end.is_ok());
        assert_eq!(shots, [(0, 0)]);
        assert_eq!(written, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_encoder_that_is_gone_ends_the_clock() {
        let roll = Roll {
            breaks_at: Some(30),
            ..Roll::default()
        };
        let (shots, written, end) = film(roll, Vec::new(), Duration::from_secs(60)).await;
        assert_eq!(end.unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(shots.len() as u64, written);
        assert_eq!(written, 30);
    }

    #[test]
    fn slots_and_their_times_agree() {
        for slot in 0..100_000 {
            let begins = Duration::from_millis(slot_ms(slot));
            assert_eq!(tick_slot(begins), slot);
            assert_eq!(tick_slot(begins + Duration::from_millis(2)), slot);
        }
        assert_eq!(slot_at(Duration::from_millis(66)), 0);
        assert_eq!(slot_at(Duration::from_millis(67)), 1);
    }
}
