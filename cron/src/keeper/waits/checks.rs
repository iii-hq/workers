//! When to ask the harness again while a schedule waits for its model.

use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::watch;

use crate::chats::ChatChanges;
use crate::keeper::{Patience, sleep_until};

pub(super) struct Checks {
    changes: watch::Receiver<()>,
    delay: TimeDelta,
    pub(super) looked: DateTime<Utc>,
}

impl Checks {
    pub(super) fn new(chats: &ChatChanges, patience: &Patience) -> Self {
        Self {
            changes: chats.models(),
            delay: patience.look,
            looked: DateTime::<Utc>::MIN_UTC,
        }
    }

    pub(super) async fn wait(
        &mut self,
        now: impl Fn() -> DateTime<Utc>,
        until: DateTime<Utc>,
        turn: impl Fn() -> TimeDelta,
        patience: &Patience,
    ) {
        // Give chats the first moments after the limit. Once we checked
        // then, a failed write must not have us try again without a pause.
        let due = until + patience.after;
        let next = |at: DateTime<Utc>, delay: TimeDelta, apart: TimeDelta| {
            let check = at + delay + apart;
            if due > self.looked && check >= until {
                due.max(at) + turn()
            } else {
                check
            }
        };
        // Stagger the first checks. Later ones are already that far apart.
        let first = self.looked == DateTime::<Utc>::MIN_UTC;
        let regular = next(
            now(),
            self.delay,
            if first { turn() } else { TimeDelta::zero() },
        );
        tokio::select! {
            biased;
            Ok(()) = self.changes.changed() => {
                // Count everything up to the check as one change. A change
                // during the check itself stays unread until the next wait.
                let at = now();
                let soon = next(at, TimeDelta::milliseconds(100), turn()).min(regular);
                tokio::time::sleep((soon - at).to_std().unwrap_or_default()).await;
                self.changes.mark_unchanged();
                self.delay = patience.look;
            }
            _ = sleep_until(&now, regular) => {
                self.delay = (self.delay * 2).min(patience.look * 10);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    fn clock() -> impl Fn() -> DateTime<Utc> {
        let start = Instant::now();
        move || DateTime::UNIX_EPOCH + TimeDelta::from_std(start.elapsed()).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn four_hours_without_news() {
        let patience = Patience::default();
        let chats = ChatChanges::default();
        let mut checks = Checks::new(&chats, &patience);
        let now = clock();
        let until = now() + TimeDelta::hours(4);
        let mut count = 0;
        for minute in [1, 3, 7, 15].into_iter().chain((25..240).step_by(10)) {
            checks.wait(&now, until, TimeDelta::zero, &patience).await;
            checks.looked = now();
            count += 1;
            assert_eq!(now().timestamp(), minute * 60);
        }
        assert_eq!(count, 26);
        checks.wait(&now, until, TimeDelta::zero, &patience).await;
        assert_eq!(now().timestamp(), 4 * 3600 + 10);
    }

    #[tokio::test(start_paused = true)]
    async fn news_brings_the_check_forward_in_turn_and_resets_the_interval() {
        let patience = Patience::default();
        let chats = ChatChanges::default();
        let mut checks = Checks::new(&chats, &patience);
        let now = clock();
        let until = now() + TimeDelta::hours(1);
        let turn = || patience.apart * 2;
        checks.wait(&now, until, turn, &patience).await;
        checks.looked = now();
        assert_eq!(now().timestamp(), 66);

        chats.model_changed();
        checks.wait(&now, until, turn, &patience).await;
        assert_eq!((now() - checks.looked).num_seconds(), 6);
        checks.looked = now();
        checks.wait(&now, until, turn, &patience).await;
        assert_eq!((now() - checks.looked).num_seconds(), 60);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_it_waits_for_stands_even_with_news_and_after_a_restart() {
        let patience = Patience::default();
        let chats = ChatChanges::default();
        let mut checks = Checks::new(&chats, &patience);
        let now = clock();
        let turn = || patience.apart * 2;
        let until = now() + TimeDelta::seconds(1);
        chats.model_changed();
        checks.wait(&now, until, turn, &patience).await;
        assert_eq!(now().timestamp(), 17);
        // The write failed. Wait for the next check instead of spinning.
        checks.looked = now();
        checks.wait(&now, until, turn, &patience).await;
        assert_eq!(now().timestamp(), 77);
        let mut restarted = Checks::new(&chats, &patience);
        restarted.wait(&now, until, turn, &patience).await;
        assert_eq!(now().timestamp(), 83);
    }
}
