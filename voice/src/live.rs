//! Live words by the service that listens: each sentence goes to it while it
//! is said, and what it answers when the sentence ends is the final text.
//!
//! The volume says where a sentence begins and ends, as in a dictation without
//! live words, so nothing is sent while nobody speaks: a service charges for
//! silence too. A sentence whose words cannot be had this way goes whole, as
//! every sentence did before.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::audio::{self, TARGET_SAMPLE_RATE};
use crate::problem::Service;

/// Sound after the last of the speech that still goes: the end of a word is
/// fainter than its volume says.
pub const TAIL_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 3 / 10;
/// The most sound looked at in one step, so that a sentence that begins and
/// ends within one push still goes with its own tail alone.
pub const STEP_SAMPLES: usize = TARGET_SAMPLE_RATE as usize / 10;
/// A sentence shorter than this that comes back empty goes whole: a service
/// begins to write only after its first seconds.
const SHORT_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 3;
/// A microphone that brings nothing for so long is not coming back soon, and
/// the service would close on its own.
const NO_SOUND: Duration = Duration::from_secs(8);
/// From the end of the sound to the final text.
const ANSWER: Duration = Duration::from_secs(8);

/// The sound of a sentence, 16-bit PCM; an `Err` means that it is given up.
pub type Sound = futures::channel::mpsc::UnboundedReceiver<Result<Vec<u8>, String>>;

/// Who writes a sentence while it is said.
pub trait Writer: Send + Sync {
    /// Its text once `sound` ends; the text so far goes to `words`, each in
    /// place of the one before.
    fn write(
        &self,
        sound: Sound,
        words: mpsc::UnboundedSender<String>,
    ) -> BoxFuture<'static, Result<String, String>>;
    fn service(&self) -> Service;
}

/// The live words of a dictation.
#[derive(Clone)]
pub struct Live {
    pub writer: Arc<dyn Writer>,
    /// It failed once: the rest of the dictation, or of the call, goes whole.
    stopped: Arc<AtomicBool>,
    turn: Arc<Semaphore>,
}

/// Held by a sentence until its final text is here, or won't come.
pub struct Turn {
    _only_one: OwnedSemaphorePermit,
}

impl Live {
    pub fn new(writer: Arc<dyn Writer>) -> Self {
        Self {
            writer,
            stopped: Arc::default(),
            turn: Arc::new(Semaphore::new(1)),
        }
    }

    /// None while the sentence before waits for its text. The next one goes on
    /// its way as soon as that came, with what was said of it so far; ended by
    /// then, it goes whole. So a service that takes the sound and never answers
    /// was given one sentence for nothing, not all that were said meanwhile.
    pub fn turn(&self) -> Option<Turn> {
        let permit = self.turn.clone().try_acquire_owned().ok()?;
        Some(Turn { _only_one: permit })
    }

    pub fn works(&self) -> bool {
        !self.stopped.load(Ordering::Relaxed)
    }

    /// Whether this is the first time.
    pub fn stop(&self) -> bool {
        !self.stopped.swap(true, Ordering::Relaxed)
    }

    /// The same dictation goes on in another session.
    pub fn goes_on_from(&mut self, before: &Live) {
        self.stopped = before.stopped.clone();
        self.turn = before.turn.clone();
    }
}

/// How the live words of one sentence ended.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Text(String),
    /// The microphone stopped halfway: nobody's fault.
    GivenUp,
    Broke,
}

/// Follow one sentence: its `sound` until that ends, the text so far to
/// `show`, and how it ended.
pub async fn follow<F: Future<Output = ()>>(
    writer: &dyn Writer,
    mut sound: mpsc::UnboundedReceiver<Vec<u8>>,
    show: impl Fn(String) -> F,
) -> End {
    let (relay, piped) = futures::channel::mpsc::unbounded();
    let mut relay = Relay(Some(relay));
    let (say, mut words) = mpsc::unbounded_channel();
    let mut writing = writer.write(piped, say);
    let mut last = String::new();
    let mut until = Instant::now() + NO_SOUND;
    loop {
        tokio::select! {
            biased;
            Some(text) = words.recv() => {
                let text = text.trim();
                if !text.is_empty() && text != last {
                    last = text.to_string();
                    show(last.clone()).await;
                }
            }
            text = &mut writing => return match text {
                Ok(text) => End::Text(text.trim().to_string()),
                Err(_) => End::Broke,
            },
            piece = sound.recv(), if relay.0.is_some() => match piece {
                Some(piece) => {
                    relay.send(Ok(piece));
                    until = Instant::now() + NO_SOUND;
                }
                None => {
                    relay.0 = None;
                    until = Instant::now() + ANSWER;
                }
            },
            () = tokio::time::sleep_until(until) => {
                if relay.0.is_some() {
                    return End::GivenUp;
                }
                tracing::warn!("the live text of a sentence did not come in time");
                return End::Broke;
            }
        }
    }
}

/// The sound on its way out. Dropped before the sentence ended, it says so,
/// and nobody writes what is left.
struct Relay(Option<futures::channel::mpsc::UnboundedSender<Result<Vec<u8>, String>>>);

impl Relay {
    fn send(&self, piece: Result<Vec<u8>, String>) {
        if let Some(out) = &self.0 {
            let _ = out.unbounded_send(piece);
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.send(Err("the sentence was given up".into()));
    }
}

/// One sentence on its way to its writer.
pub struct Sentence {
    sound: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// Where it begins, and up to where it was sent, in samples since the
    /// first one of the session.
    from: usize,
    sent: usize,
    text: JoinHandle<Option<String>>,
}

impl Sentence {
    /// `text` follows the receiving end of `sound`.
    pub fn new(
        from: usize,
        sound: mpsc::UnboundedSender<Vec<u8>>,
        text: JoinHandle<Option<String>>,
    ) -> Self {
        Self {
            sound: Some(sound),
            from,
            sent: from,
            text,
        }
    }

    /// Send what is not sent yet of `heard`, whose last sample is the one
    /// numbered `end`, up to `until`.
    pub fn send(&mut self, heard: &[f32], end: usize, until: usize) {
        let until = until.min(end);
        let first = end - heard.len();
        if until <= self.sent.max(first) {
            return;
        }
        let new = &heard[self.sent.max(first) - first..until - first];
        self.sent = until;
        if let Some(sound) = &self.sound {
            let _ = sound.send(audio::f32_to_pcm16(new));
        }
    }

    /// Nothing more is said in it. Answers up to where it was sent.
    pub fn ends(&mut self) -> usize {
        self.sound = None;
        self.sent
    }

    /// Its final text; `None` when the sentence must go whole.
    pub async fn text(mut self) -> Option<String> {
        let text = (&mut self.text).await.ok().flatten()?;
        (!text.is_empty() || self.sent - self.from >= SHORT_SAMPLES).then_some(text)
    }
}

impl Drop for Sentence {
    fn drop(&mut self) {
        self.text.abort();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use futures::StreamExt;

    use super::*;

    /// Writes how many samples it heard, one text a piece.
    #[derive(Default)]
    pub(crate) struct Counts {
        /// Fails once it heard so many samples.
        pub breaks_at: Option<usize>,
        /// What it answers at the end, in place of the count.
        pub answers: Option<&'static str>,
        /// Never answers.
        pub hangs: bool,
        /// Samples of each sentence, and whether it was given up.
        pub heard: Arc<std::sync::Mutex<Vec<(usize, bool)>>>,
    }

    impl Writer for Counts {
        fn write(
            &self,
            mut sound: Sound,
            words: mpsc::UnboundedSender<String>,
        ) -> BoxFuture<'static, Result<String, String>> {
            let heard = self.heard.clone();
            let index = {
                let mut heard = heard.lock().unwrap();
                heard.push((0, false));
                heard.len() - 1
            };
            let (breaks_at, answers, hangs) = (self.breaks_at, self.answers, self.hangs);
            // What a service gets does not end with who waits for its text.
            let (reply, replied) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let mut samples = 0;
                while let Some(piece) = sound.next().await {
                    let Ok(piece) = piece else {
                        heard.lock().unwrap()[index].1 = true;
                        return;
                    };
                    samples += piece.len() / 2;
                    heard.lock().unwrap()[index].0 = samples;
                    if breaks_at.is_some_and(|at| samples >= at) {
                        let _ = reply.send(Err("no more".to_string()));
                        return;
                    }
                    let _ = words.send(format!("{samples}"));
                }
                if hangs {
                    std::future::pending::<()>().await;
                }
                let text = answers.map_or_else(|| format!("{samples} in all"), str::to_string);
                let _ = reply.send(Ok(text));
            });
            Box::pin(async move { replied.await.unwrap_or_else(|_| Err("gone".into())) })
        }

        fn service(&self) -> Service {
            Service::of("elevenlabs")
        }
    }

    async fn run(writer: Counts, pieces: usize, ends: bool) -> (End, Vec<String>) {
        let (sound, heard) = mpsc::unbounded_channel();
        let feeding = async {
            for _ in 0..pieces {
                let _ = sound.send(vec![0; 3200]);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if ends {
                drop(sound);
            } else {
                std::future::pending::<()>().await;
            }
        };
        let shown = std::sync::Mutex::new(Vec::new());
        let following = follow(&writer, heard, |text| {
            shown.lock().unwrap().push(text);
            std::future::ready(())
        });
        tokio::pin!(feeding, following);
        let end = tokio::select! {
            end = &mut following => end,
            () = &mut feeding => following.await,
        };
        let shown = shown.lock().unwrap().clone();
        (end, shown)
    }

    #[tokio::test(start_paused = true)]
    async fn the_text_comes_while_it_is_said_and_the_final_one_when_it_ends() {
        let (end, shown) = run(Counts::default(), 3, true).await;
        assert_eq!(shown, ["1600", "3200", "4800"]);
        assert_eq!(end, End::Text("4800 in all".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_microphone_that_stops_gives_the_sentence_up_and_a_silent_service_broke() {
        let writer = Counts::default();
        let heard = writer.heard.clone();
        let started = Instant::now();
        let (end, _) = run(writer, 2, false).await;
        assert_eq!(end, End::GivenUp);
        assert!(started.elapsed() < Duration::from_secs(10));
        tokio::task::yield_now().await;
        assert_eq!(*heard.lock().unwrap(), [(3200, true)], "and is told");

        let started = Instant::now();
        let hangs = Counts {
            hangs: true,
            ..Counts::default()
        };
        assert_eq!(run(hangs, 1, true).await.0, End::Broke);
        assert!(started.elapsed() < Duration::from_secs(10));
        let breaks = Counts {
            breaks_at: Some(3200),
            ..Counts::default()
        };
        assert_eq!(run(breaks, 9, true).await.0, End::Broke);
    }

    #[tokio::test]
    async fn each_sample_goes_once_and_only_up_to_the_end_of_the_speech() {
        let (sound, mut out) = mpsc::unbounded_channel();
        let mut sentence = Sentence::new(100, sound, tokio::spawn(async { None }));
        let heard: Vec<f32> = (0..400).map(|i| i as f32 / 1000.0).collect();
        // The first sample it has is the one numbered 50.
        sentence.send(&heard[..200], 250, 200);
        sentence.send(&heard[..250], 300, 200);
        sentence.send(&heard, 450, 1000);
        sentence.ends();
        let mut sent = Vec::new();
        while let Some(piece) = out.recv().await {
            sent.extend(piece);
        }
        assert_eq!(sent, audio::f32_to_pcm16(&heard[50..]));
    }
}
