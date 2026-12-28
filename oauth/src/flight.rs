//! One task at a time for one thing: whoever asks meanwhile gets its result, and it comes to its end when all of them
//! have given up.
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};

use crate::error::{OauthError, Res};

pub type Flight<T> = Shared<BoxFuture<'static, Res<T>>>;

/// The task under way, if there is one.
pub struct Board<T: Clone> {
    under_way: Mutex<Option<Boarding<T>>>,
}

struct Boarding<T: Clone> {
    key: String,
    number: Arc<()>,
    flight: Flight<T>,
}

impl<T: Clone> Default for Board<T> {
    fn default() -> Self {
        Self {
            under_way: Mutex::new(None),
        }
    }
}

impl<T: Clone + Send + Sync + 'static> Board<T> {
    /// The result of the task under way for `key`, or of `work`, which starts now. Another `key` starts anew.
    pub fn join(
        self: &Arc<Self>,
        key: &str,
        work: impl Future<Output = Res<T>> + Send + 'static,
    ) -> Flight<T> {
        let mut under_way = self
            .under_way
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(boarding) = under_way.as_ref()
            && boarding.key == key
        {
            return boarding.flight.clone();
        }
        let number = Arc::new(());
        let landing = Landing {
            board: self.clone(),
            number: number.clone(),
        };
        let task = tokio::spawn(async move {
            let result = work.await;
            drop(landing);
            result
        });
        let flight = async move { task.await.unwrap_or_else(|_| Err(OauthError::internal())) }
            .boxed()
            .shared();
        *under_way = Some(Boarding {
            key: key.to_owned(),
            number,
            flight: flight.clone(),
        });
        flight
    }
}

/// Takes a task off the board however it ends. Its result is for those who asked while it ran, and for nobody later.
struct Landing<T: Clone> {
    board: Arc<Board<T>>,
    number: Arc<()>,
}

impl<T: Clone> Drop for Landing<T> {
    fn drop(&mut self) {
        let mut under_way = self
            .board
            .under_way
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if under_way
            .as_ref()
            .is_some_and(|boarding| Arc::ptr_eq(&boarding.number, &self.number))
        {
            *under_way = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    async fn counted(runs: Arc<AtomicU32>) -> Res<u32> {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(runs.fetch_add(1, Ordering::SeqCst) + 1)
    }

    async fn breaks() -> Res<u32> {
        panic!("made up")
    }

    #[tokio::test]
    async fn o21_those_who_ask_meanwhile_share_one_task() {
        let (board, runs) = (Arc::new(Board::default()), Arc::new(AtomicU32::new(0)));
        let first = board.join("a", counted(runs.clone()));
        let second = board.join("a", counted(runs.clone()));
        assert_eq!((first.await, second.await), (Ok(1), Ok(1)));
        assert_eq!(board.join("a", counted(runs.clone())).await, Ok(2));
    }

    #[tokio::test]
    async fn o22_a_task_ends_without_anybody_waiting() {
        let (board, runs) = (Arc::new(Board::default()), Arc::new(AtomicU32::new(0)));
        drop(board.join("a", counted(runs.clone())));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            board.join("a", counted(runs.clone())).await,
            Ok(2),
            "nobody gets the old result"
        );
    }

    #[tokio::test]
    async fn another_key_is_another_task_and_a_panic_ends_one() {
        let (board, runs) = (Arc::new(Board::default()), Arc::new(AtomicU32::new(0)));
        let first = board.join("a", counted(runs.clone()));
        let second = board.join("b", counted(runs.clone()));
        let (first, second) = (first.await.unwrap(), second.await.unwrap());
        assert_eq!(first + second, 3);
        let broken = board.join("a", breaks());
        assert_eq!(broken.await, Err(OauthError::internal()));
        assert_eq!(board.join("a", counted(runs.clone())).await, Ok(3));
    }
}
