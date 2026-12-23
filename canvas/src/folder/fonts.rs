//! Google's fonts, brought into `assets/fonts/` once: the page that asks for
//! one draws the same from then on, without the network.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use super::names::Rel;
use super::{Canvas, Store, lock};
use crate::error::{Res, codes, refuse};
use crate::page::fetch::{Fetch, MAX_FONT, MAX_STYLE};
use crate::page::fonts;

/// A style names its files: the first pass brings one, the next the others.
const PASSES: usize = 3;
const AT_ONCE: usize = 6;
/// Files brought in one pass.
const MOST: usize = 60;
/// How long until one that failed is asked for again.
const AGAIN: Duration = Duration::from_secs(60);

/// Brings the fonts canvases ask for.
pub struct Fonts {
    fetch: Arc<dyn Fetch>,
    failed: Mutex<HashMap<String, Instant>>,
    /// Canvases being served now: one at a time for each.
    busy: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Fonts {
    pub fn new(fetch: Arc<dyn Fetch>) -> Self {
        Self {
            fetch,
            failed: Mutex::default(),
            busy: Mutex::default(),
        }
    }

    /// Brings every font the screens of a canvas wait for. Returns once they
    /// are here, or can't be had.
    pub async fn bring(&self, store: &Arc<Store>, id: &str) -> Res<()> {
        let gate = lock(&self.busy).entry(id.to_string()).or_default().clone();
        let _alone = gate.lock().await;
        for _ in 0..PASSES {
            let waiting = on(store, id, |canvas| canvas.waiting_fonts()).await?;
            let waiting: Vec<String> = {
                let mut failed = lock(&self.failed);
                failed.retain(|_, when| when.elapsed() < AGAIN);
                let new = waiting
                    .into_iter()
                    .filter(|address| !failed.contains_key(address));
                new.take(MOST).collect()
            };
            if waiting.is_empty() {
                break;
            }
            let found: Vec<_> = futures_util::stream::iter(waiting)
                .map(|address| async {
                    let found = self.one(&address).await;
                    (address, found)
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            let mut here = Vec::new();
            for (address, found) in found {
                match found {
                    Ok(file) => here.push(file),
                    Err(refusal) => {
                        tracing::info!("a font can't be fetched: {address}: {refusal}");
                        lock(&self.failed).insert(address, Instant::now());
                    }
                }
            }
            if here.is_empty() {
                break;
            }
            on(store, id, move |canvas| {
                here.iter()
                    .try_for_each(|(place, bytes)| canvas.dir.write(place, bytes).map(|_| ()))
            })
            .await?;
        }
        let mut busy = lock(&self.busy);
        // Nobody else waits for it.
        if busy
            .get(id)
            .is_some_and(|gate| Arc::strong_count(gate) <= 2)
        {
            busy.remove(id);
        }
        Ok(())
    }

    async fn one(&self, address: &str) -> Res<(Rel, Vec<u8>)> {
        let unusable = || refuse(codes::UNSUPPORTED, "this isn't a font of Google's");
        let (place, bytes) = match fonts::style(address) {
            Some(style) => {
                let bytes = self.fetch.get(&style, MAX_STYLE).await?;
                if fonts::faces(&String::from_utf8_lossy(&bytes)).is_empty() {
                    return Err(unusable());
                }
                (fonts::style_place(&style), bytes)
            }
            None => {
                let file = fonts::file(address).ok_or_else(unusable)?;
                let bytes = self.fetch.get(&file, MAX_FONT).await?;
                (fonts::file_place(&file), bytes)
            }
        };
        Ok((Rel::parse(&place).ok_or_else(unusable)?, bytes))
    }
}

/// Work on a canvas, off the threads that serve the calls.
pub async fn on<T: Send + 'static>(
    store: &Arc<Store>,
    id: &str,
    work: impl FnOnce(&mut Canvas) -> Res<T> + Send + 'static,
) -> Res<T> {
    let (store, id) = (store.clone(), id.to_string());
    blocking(move || store.with(&id, work)).await
}

/// The same for who only looks.
pub async fn look<T: Send + 'static>(
    store: &Arc<Store>,
    id: &str,
    work: impl FnOnce(&mut Canvas) -> Res<T> + Send + 'static,
) -> Res<T> {
    let (store, id) = (store.clone(), id.to_string());
    blocking(move || store.look(&id, work)).await
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| {
        refuse(
            codes::BROKEN,
            format!("this canvas can't be worked on: {error}"),
        )
    })?
}

impl Canvas<'_> {
    /// The addresses of the fonts that aren't here yet.
    pub fn waiting_fonts(&mut self) -> Res<BTreeSet<String>> {
        let folder = format!("{}/", fonts::FOLDER);
        let mut waiting = BTreeSet::new();
        for board in &self.file.boards {
            let away =
                |place: &String| place.starts_with(&folder) && !self.file.files.contains_key(place);
            if let Some(version) = &board.version
                && board.uses.iter().any(away)
            {
                waiting.extend(self.version(version)?.waiting);
            }
        }
        Ok(waiting)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::testing::*;
    use super::*;
    use crate::page::fonts::tests::{ADDRESS, INTER};

    /// Google, with one font.
    #[derive(Default)]
    struct Fake {
        asked: AtomicUsize,
        down: bool,
    }

    #[async_trait::async_trait]
    impl Fetch for Fake {
        async fn get(&self, address: &str, _: usize) -> Res<Vec<u8>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            match address {
                _ if self.down => Err(refuse(codes::OFFLINE, "no network")),
                ADDRESS => Ok(INTER.into()),
                _ if address.contains("empty") => Ok(b"/* nothing */".to_vec()),
                _ => Ok(b"wOF2".to_vec()),
            }
        }
    }

    fn page(address: &str) -> String {
        format!("<link rel=stylesheet href='{address}'><p>Pay")
    }

    #[tokio::test]
    async fn a_font_is_brought_once_and_the_screen_draws_with_it() {
        let box_ = std::sync::Arc::new(canvas());
        let store = &box_.store;
        let fake = Arc::new(Fake::default());
        let fonts = Fonts::new(fake.clone());
        let before = box_.draw("cart", &page(ADDRESS));
        box_.finish();
        let both = tokio::join!(fonts.bring(store, &box_.id), fonts.bring(store, &box_.id));
        both.0.unwrap();
        both.1.unwrap();
        assert_eq!(
            fake.asked.load(Ordering::SeqCst),
            2,
            "the style, and the file it needs"
        );
        let now = box_.board("cart");
        assert_ne!(now.version, before.version);
        assert_eq!(now.ink, before.ink, "nobody changed the screen");
        assert!(box_.with(|canvas| Ok(canvas.drawing().is_none())).unwrap());
        let whole = box_
            .with(|canvas| canvas.whole(&canvas.version(now.version.as_deref().unwrap())?))
            .unwrap();
        assert!(whole.html.contains("data:font/woff2"), "{}", whole.html);
        // Another screen with it asks for nothing.
        box_.draw("pay", &page(ADDRESS));
        fonts.bring(store, &box_.id).await.unwrap();
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn one_that_cant_be_had_is_not_asked_for_at_every_look() {
        for (down, address) in [
            (true, ADDRESS),
            (false, "https://fonts.googleapis.com/css2?family=empty"),
        ] {
            let box_ = canvas();
            let fake = Arc::new(Fake {
                down,
                ..Fake::default()
            });
            let fonts = Fonts::new(fake.clone());
            let board = box_.draw("cart", &page(address));
            for _ in 0..3 {
                fonts.bring(&box_.store, &box_.id).await.unwrap();
            }
            assert_eq!(fake.asked.load(Ordering::SeqCst), 1, "{address}");
            assert_eq!(box_.board("cart").version, board.version);
        }
    }
}
