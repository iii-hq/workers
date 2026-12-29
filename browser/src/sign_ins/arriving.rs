//! A package on its way in. Whoever reaches the worker can send bytes, so no
//! more is kept than the first few before they name a code that waits, and then
//! one package at a time, for as long as the code waits.

use std::time::Duration;

use futures::{Stream, StreamExt};
use iii_browser_sign_ins::{MAX_PACKAGE, Refusal, id_at_start};
use tokio::sync::oneshot;

/// Why there is no package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRead {
    Refused(Refusal),
    /// It broke off, or took too long.
    Broken,
}

/// Held by whoever reads a package.
pub struct Reading(oneshot::Receiver<()>);

/// Held by the code the package is for. The reading ends when this is dropped.
pub(super) struct Waits(oneshot::Sender<()>);

pub(super) fn reading() -> (Waits, Reading) {
    let (waits, reads) = oneshot::channel();
    (Waits(waits), Reading(reads))
}

impl Waits {
    /// Nobody reads any more.
    pub(super) fn is_done(&self) -> bool {
        self.0.is_closed()
    }
}

impl Reading {
    /// The code is over, or another one took its place.
    async fn ended(&mut self) {
        // Nothing is ever sent.
        let _ = (&mut self.0).await;
    }
}

/// The next piece, or that there is no code for it any more.
async fn next<S: Stream + Unpin>(
    stream: &mut S,
    held: Option<&mut Reading>,
) -> Result<Option<S::Item>, NotRead> {
    let Some(reading) = held else {
        return Ok(stream.next().await);
    };
    tokio::select! {
        biased;
        () = reading.ended() => Err(NotRead::Refused(Refusal::CodeOver)),
        piece = stream.next() => Ok(piece),
    }
}

/// The stream's bytes, read no further than a package may be long. `admit` is
/// asked as soon as they say for which code they are; what it gives is held
/// until the package has been dealt with. `None` of it when they never said.
pub async fn read_package<S, B, E>(
    mut stream: S,
    within: Duration,
    admit: impl FnOnce([u8; 16]) -> Result<Reading, Refusal>,
) -> Result<(Vec<u8>, Option<Reading>), NotRead>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
{
    let read = async move {
        let mut package = Vec::new();
        let mut admit = Some(admit);
        let mut held = None;
        while let Some(chunk) = next(&mut stream, held.as_mut()).await? {
            let chunk = chunk.map_err(|_| NotRead::Broken)?;
            let chunk = chunk.as_ref();
            if package.len() + chunk.len() > MAX_PACKAGE {
                return Err(NotRead::Refused(Refusal::TooLarge));
            }
            package.extend_from_slice(chunk);
            if held.is_none()
                && let Some(id) = id_at_start(&package).map_err(NotRead::Refused)?
                && let Some(admit) = admit.take()
            {
                held = Some(admit(id).map_err(NotRead::Refused)?);
            }
        }
        Ok((package, held))
    };
    tokio::time::timeout(within, read)
        .await
        .unwrap_or(Err(NotRead::Broken))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use futures::stream;

    use super::*;

    const WITHIN: Duration = Duration::from_secs(60);
    const ID: [u8; 16] = [7; 16];

    /// For a code that waits as long as the test does.
    fn held() -> Reading {
        let (waits, reads) = reading();
        std::mem::forget(waits);
        reads
    }

    fn start() -> Vec<u8> {
        [&[1u8][..], &ID].concat()
    }

    fn whole(chunks: Vec<Vec<u8>>) -> impl Stream<Item = Result<Vec<u8>, ()>> + Unpin {
        stream::iter(chunks.into_iter().map(Ok))
    }

    #[tokio::test]
    async fn the_code_is_asked_for_once_and_as_soon_as_it_is_named() {
        let asked = Cell::new(0);
        let mut chunks: Vec<Vec<u8>> = start().into_iter().map(|byte| vec![byte]).collect();
        chunks.push(vec![9; 100]);
        let read = read_package(whole(chunks), WITHIN, |id| {
            asked.set(asked.get() + 1);
            assert_eq!(id, ID);
            Ok(held())
        })
        .await;
        let (package, held) = read.unwrap();
        assert_eq!((package.len(), held.is_some(), asked.get()), (117, true, 1));
    }

    /// The stream after it would panic when read.
    #[tokio::test]
    async fn nothing_more_is_read_for_a_code_that_does_not_wait() {
        for (first, refusal) in [
            (start(), Refusal::OtherCode),
            (vec![2; 17], Refusal::OtherVersion),
        ] {
            let stream = stream::iter([first])
                .chain(stream::once(async { panic!("read on") }))
                .map(Ok::<_, ()>);
            let read = read_package(Box::pin(stream), WITHIN, |_| Err(Refusal::OtherCode)).await;
            assert_eq!(read.err(), Some(NotRead::Refused(refusal)));
        }
    }

    #[tokio::test]
    async fn one_byte_too_many_is_too_large() {
        let fill = |more: usize| whole(vec![start(), vec![0; MAX_PACKAGE - 17 + more]]);
        let read = read_package(fill(0), WITHIN, |_| Ok(held())).await;
        assert_eq!(read.ok().unwrap().0.len(), MAX_PACKAGE);
        let read = read_package(fill(1), WITHIN, |_| Ok(held())).await;
        assert_eq!(read.err(), Some(NotRead::Refused(Refusal::TooLarge)));
    }

    #[tokio::test]
    async fn one_that_breaks_off_is_no_package() {
        let stream = stream::iter([Ok(start()), Err(()), Ok(vec![0; 100])]);
        let read = read_package(stream, WITHIN, |_| Ok(held())).await;
        assert_eq!(read.err(), Some(NotRead::Broken));
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_takes_too_long_is_no_package_and_holds_nothing() {
        let (waits, reads) = reading();
        assert!(!waits.is_done());
        let stream = whole(vec![start()]).chain(stream::pending());
        let read = read_package(stream, WITHIN, |_| Ok(reads)).await;
        assert_eq!(read.err(), Some(NotRead::Broken));
        assert!(waits.is_done());
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_stalls_is_let_go_when_its_code_is_over() {
        let (waits, reads) = reading();
        let stream = whole(vec![start()]).chain(stream::pending());
        let read = tokio::spawn(read_package(stream, WITHIN, |_| Ok(reads)));
        let begun = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!read.is_finished());
        drop(waits);
        let over = NotRead::Refused(Refusal::CodeOver);
        assert_eq!(read.await.unwrap().err(), Some(over));
        assert!(begun.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn one_too_short_to_name_a_code_is_left_to_the_other_checks() {
        let read = read_package(whole(vec![vec![1; 5]]), WITHIN, |_| Ok(held())).await;
        let (package, held) = read.ok().unwrap();
        assert!(package == [1; 5] && held.is_none());
    }
}
