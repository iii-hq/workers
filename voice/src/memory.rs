//! How much memory the engine's computer has left, for somebody about to
//! choose a model that takes some, and when a model that is in it leaves.

use std::sync::Arc;
use std::time::Duration;

use sysinfo::{MemoryRefreshKind, System};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::configuration::ConfigCell;

/// How often models without use are looked for.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// When something was last used.
pub struct Clock(std::sync::Mutex<Instant>);

impl Default for Clock {
    fn default() -> Self {
        Self(std::sync::Mutex::new(Instant::now()))
    }
}

impl Clock {
    fn at(&self) -> std::sync::MutexGuard<'_, Instant> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn touch(&self) {
        *self.at() = Instant::now();
    }

    /// Nobody used it for `after`.
    pub fn idle(&self, after: Duration) -> bool {
        self.at().elapsed() >= after
    }
}

/// The model of the live words and that of the second pass, while they are in
/// memory. Whoever works with one holds it; whoever asks about one only looks,
/// and a look is no use of it.
pub struct Kept<L, F> {
    live: Mutex<Option<Arc<L>>>,
    last: Mutex<Option<Arc<F>>>,
    clock: Clock,
}

impl<L, F> Default for Kept<L, F> {
    fn default() -> Self {
        Self {
            live: Mutex::new(None),
            last: Mutex::new(None),
            clock: Clock::default(),
        }
    }
}

impl<L, F> Kept<L, F> {
    pub async fn put_live(&self, model: Arc<L>) {
        let mut live = self.live.lock().await;
        self.clock.touch();
        *live = Some(model);
    }

    pub async fn put_last(&self, model: Arc<F>) {
        let mut last = self.last.lock().await;
        self.clock.touch();
        *last = Some(model);
    }

    /// The live model to work with, when it is the one wanted.
    pub async fn use_live(&self, wanted: impl FnOnce(&L) -> bool) -> Option<Arc<L>> {
        self.clock.touch();
        let live = self.live.lock().await;
        live.as_ref().filter(|model| wanted(model)).cloned()
    }

    pub async fn use_last(&self, wanted: impl FnOnce(&F) -> bool) -> Option<Arc<F>> {
        self.clock.touch();
        let last = self.last.lock().await;
        last.as_ref().filter(|model| wanted(model)).cloned()
    }

    pub async fn look_live<T>(&self, look: impl FnOnce(&L) -> T) -> Option<T> {
        self.live.lock().await.as_deref().map(look)
    }

    pub async fn look_last<T>(&self, look: impl FnOnce(&F) -> T) -> Option<T> {
        self.last.lock().await.as_deref().map(look)
    }

    /// Takes both out when nobody used either for `after`. A dictation that is
    /// open holds its own, and that is a use.
    pub async fn take_idle(&self, after: Duration) -> (Option<Arc<L>>, Option<Arc<F>>) {
        let mut live = self.live.lock().await;
        let mut last = self.last.lock().await;
        let held = live.as_ref().is_some_and(|m| Arc::strong_count(m) > 1)
            || last.as_ref().is_some_and(|m| Arc::strong_count(m) > 1);
        if held {
            self.clock.touch();
        }
        if held || !self.clock.idle(after) {
            return (None, None);
        }
        (live.take(), last.take())
    }

    #[cfg(test)]
    pub fn is_idle(&self, after: Duration) -> bool {
        self.clock.idle(after)
    }

    /// The next use loads them again.
    pub async fn drop_both(&self) {
        *self.live.lock().await = None;
        *self.last.lock().await = None;
    }

    pub async fn drop_last(&self) {
        *self.last.lock().await = None;
    }
}

/// Free the models as their time comes, whatever the setting is by then: at once
/// while nothing that listens is switched on.
pub async fn watch<W: Future<Output = ()>>(cfg: ConfigCell, unload: impl Fn(Duration) -> W) {
    let mut tick = tokio::time::interval(LOOK_EVERY);
    loop {
        tick.tick().await;
        let cfg = cfg.read().await.clone();
        let minutes = cfg.unload_after_minutes;
        if !cfg.parts.listens() {
            unload(Duration::ZERO).await;
        } else if minutes > 0 {
            unload(Duration::from_secs(minutes * 60)).await;
        }
    }
}

/// Bytes a program could take now without the computer running short. A
/// container's own limit counts. `None` when the system does not say.
pub fn free() -> Option<u64> {
    let mut system = System::new();
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    let free = system.available_memory();
    let limited = system.cgroup_limits().map(|limits| limits.free_memory);
    Some(limited.map_or(free, |limit| free.min(limit))).filter(|free| *free > 0)
}

/// Memory a model takes while in use, on the processor: what this worker grew
/// by with it loaded and one sentence written (`README.md`, "Memory"). Only
/// what was measured is here.
pub fn taken_by(model: &str) -> Option<u64> {
    // Piper is a program of its own for each text, and its voices of one
    // quality are the same network with other weights.
    if model.starts_with("piper-") {
        let mut of = PIPER.iter();
        let of = of.find(|(quality, _)| model.ends_with(quality))?;
        return Some(of.1 * 1_000_000);
    }
    MEASURED
        .iter()
        .find(|(id, _)| *id == model)
        .map(|(_, megabytes)| megabytes * 1_000_000)
}

const MEASURED: [(&str, u64); 5] = [
    ("parakeet-tdt-0.6b-v3", 1_090),
    ("parakeet-tdt-0.6b-v2", 1_080),
    ("whisper-base", 390),
    ("whisper-tiny", 250),
    ("zipformer-en-20m", 90),
];

/// By the end of the voice's id: `-x-low` ends in `-low` too.
const PIPER: [(&str, u64); 4] = [
    ("-x-low", 160),
    ("-low", 170),
    ("-medium", 200),
    ("-high", 270),
];

/// `1.2 GB`, `640 MB`.
pub fn said(bytes: u64) -> String {
    if bytes < 995_000_000 {
        format!("{} MB", bytes.div_ceil(1_000_000))
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }
}

/// The sentence for a model that takes more than there is.
pub fn note(takes: u64, free: u64) -> Option<String> {
    (takes > free).then(|| {
        format!(
            "Needs about {} of memory; the engine's computer has {} free.",
            said(takes),
            said(free)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerConfig;

    #[test]
    fn a_small_computer_is_told_before_the_choice() {
        assert_eq!(
            note(1_240_000_000, 912_000_000).as_deref(),
            Some("Needs about 1.2 GB of memory; the engine's computer has 912 MB free.")
        );
        assert_eq!(note(1_240_000_000, 1_240_000_000), None);
        assert_eq!(said(999_999_999), "1.0 GB");
    }

    #[test]
    fn a_piper_voice_takes_what_its_quality_does() {
        let takes = |id: &str| taken_by(id).map(|bytes| bytes / 1_000_000);
        assert_eq!(takes("piper-it-it-riccardo-x-low"), Some(160));
        assert_eq!(takes("piper-en-gb-alan-low"), Some(170));
        assert_eq!(takes("piper-pt-br-faber-medium"), Some(200));
        assert_eq!(takes("piper-uk-ua-mykyta-high"), Some(270));
        for voice in crate::models::catalog() {
            let piper = voice.id.starts_with("piper-");
            assert!(!piper || takes(voice.id).is_some(), "{}", voice.id);
        }
    }

    /// A dictation and a second pass, then nobody. Answers the seconds after
    /// which nothing was in memory, for an hour at most.
    async fn leaves_after(cfg: WorkerConfig, meanwhile: impl Fn(u64, &Kept<&str, &str>)) -> u64 {
        let kept = Arc::new(Kept::<&str, &str>::default());
        // A model takes a while to load, and only then is it of use.
        tokio::time::sleep(Duration::from_secs(1_000)).await;
        kept.put_live(Arc::new("live")).await;
        kept.put_last(Arc::new("last")).await;
        let cell: ConfigCell = Arc::new(tokio::sync::RwLock::new(Arc::new(cfg)));
        let unloading = kept.clone();
        let watching = tokio::spawn(watch(cell, move |after| {
            let kept = unloading.clone();
            async move { drop(kept.take_idle(after).await) }
        }));
        let mut secs = 0;
        while secs < 3_600 && kept.look_live(|_| ()).await.is_some() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            secs += 1;
            meanwhile(secs, &kept);
        }
        watching.abort();
        assert_eq!(kept.look_last(|_| ()).await.is_some(), secs == 3_600);
        secs
    }

    fn after(minutes: u64) -> WorkerConfig {
        WorkerConfig {
            unload_after_minutes: minutes,
            ..WorkerConfig::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn models_leave_memory_at_the_minutes_of_the_setting() {
        let nobody = |_: u64, _: &Kept<&str, &str>| {};
        let by_default = leaves_after(WorkerConfig::default(), nobody).await;
        assert!((300..=311).contains(&by_default), "{by_default}");
        let one = leaves_after(after(1), nobody).await;
        assert!((60..=71).contains(&one), "{one}");
        assert_eq!(leaves_after(after(0), nobody).await, 3_600, "0 keeps them");
        let mut off = after(0);
        off.parts.dictation = false;
        assert_eq!(leaves_after(off.clone(), nobody).await, 3_600);
        off.parts.voice_chat = false;
        let off = leaves_after(off, nobody).await;
        assert!(off <= 11, "{off}: nothing that listens is on");
    }

    #[tokio::test(start_paused = true)]
    async fn a_use_keeps_the_models_and_a_look_does_not() {
        let used = leaves_after(after(1), |secs, kept| {
            if secs <= 200 && secs % 50 == 0 {
                let found = futures::FutureExt::now_or_never(kept.use_last(|_| true));
                assert!(found.unwrap().is_some(), "gone after {secs} s");
            }
        });
        assert!((260..=271).contains(&used.await));
        let looked = leaves_after(after(1), |_, kept| {
            let _ = futures::FutureExt::now_or_never(kept.look_last(|_| ()));
        });
        assert!((60..=71).contains(&looked.await), "a look is no use");
    }

    #[tokio::test(start_paused = true)]
    async fn a_model_somebody_works_with_stays() {
        let kept = Kept::<&str, &str>::default();
        kept.put_live(Arc::new("live")).await;
        kept.put_last(Arc::new("last")).await;
        let open = kept.use_live(|_| true).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3_600)).await;
        assert!(kept.take_idle(Duration::from_secs(60)).await.0.is_none());
        assert!(kept.look_last(|_| ()).await.is_some(), "both or none");
        // A choice frees what it can at once, and this it cannot.
        assert!(kept.take_idle(Duration::ZERO).await.0.is_none());
        drop(open);
        // Its last moment of work counts.
        assert!(kept.take_idle(Duration::from_secs(60)).await.0.is_none());
        assert!(kept.take_idle(Duration::ZERO).await.0.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_model_that_has_just_come_is_in_use() {
        let kept = Kept::<&str, &str>::default();
        let long = Duration::from_secs(3_600);
        tokio::time::sleep(long).await;
        kept.put_live(Arc::new("live")).await;
        assert!(kept.take_idle(long).await.0.is_none());
        tokio::time::sleep(long).await;
        kept.put_last(Arc::new("last")).await;
        assert!(kept.take_idle(long).await.1.is_none());
    }

    #[test]
    fn this_computer_says_what_it_has() {
        assert!(free().is_some_and(|bytes| bytes > 1_000_000));
    }
}
