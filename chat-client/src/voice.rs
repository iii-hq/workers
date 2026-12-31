//! What a person says aloud, for a message: the sound as it comes from a page or from the iii app, and the words that
//! the `voice` worker hears in it.
//!
//! The sound stays in the memory of this machine until the person is done, and what was begun and left is thrown away.
//! Who listens is what the person chose in the settings of `voice`; where nobody does, the message is its sound alone.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_chat_protocol::entry::MAX_TEXT;
use iii_chat_protocol::parts::MAX_PEAKS;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use crate::chat::Chat;
use crate::events::ChatEvent;
use crate::link::ask;
use crate::session::new_id;

/// The sound is 16 kHz, one channel, 16 bits.
const RATE: usize = 16_000;
const SECOND: usize = RATE * 2;
const MOST_SECONDS: usize = 5 * 60;
const HEADER: usize = 44;
/// `voice` takes so much at a time.
const PUSH: usize = 64 * 1024;
/// What was begun and not touched for so long is thrown away.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// So many at a time: a person speaks into one.
const AT_ONCE: usize = 4;
/// Room for the length and for what the person writes beside the words.
const MOST_WORDS: usize = MAX_TEXT - 2_000;

const START: &str = "voice::dictation::start";
const STOP: &str = "voice::dictation::stop";
const HEARD: &str = "chat-client::on-voice-words";
const START_MS: u64 = 15_000;
const PUSH_MS: u64 = 10_000;
/// The last words are written only once everything was heard, and a model may tidy them.
const STOP_MS: u64 = 90_000;

fn unknown() -> ChatError {
    ChatError::new("NOT_FOUND", "This recording is over. Record it again.")
}

/// The words of a dictation, segment by segment.
#[derive(Debug, Default)]
struct Words(BTreeMap<u64, String>);

impl Words {
    /// An event of `voice`: `partial` takes the place of what its segment had, `final` is what it keeps.
    fn hear(&mut self, event: &Value) {
        let (Some(segment), Some(text)) = (event["segment"].as_u64(), event["text"].as_str())
        else {
            return;
        };
        if matches!(event["kind"].as_str(), Some("partial" | "final")) {
            self.0.insert(segment, text.trim().to_owned());
        }
    }

    fn text(&self) -> String {
        let words = self.0.values().filter(|words| !words.is_empty());
        words.map(String::as_str).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Default)]
struct Recording {
    conversation: String,
    sound: Vec<u8>,
    /// Of the next part.
    seq: u64,
    /// What was heard in the end. Then the dictation is over.
    text: Option<String>,
    /// What became of it, for who asks again because the answer was lost.
    ended: Option<(As, Ended)>,
    /// On to `voice`, one part after the other and beside the calls of the page.
    listener: Option<Listener>,
}

type Listener = (UnboundedSender<Vec<u8>>, JoinHandle<()>);

impl Recording {
    /// Takes a part. One that comes again, as when its answer was lost, is taken once. Answers whether it was new.
    fn take(&mut self, seq: u64, part: &[u8], most: usize) -> Res<bool> {
        if seq < self.seq {
            return Ok(false);
        }
        if seq > self.seq {
            return Err(ChatError::new(
                "PART_MISSING",
                format!("Part {} did not arrive.", self.seq),
            ));
        }
        if !part.len().is_multiple_of(2) {
            return Err(ChatError::invalid("pcm16 has two bytes for each sample"));
        }
        if self.sound.len() + part.len() > most {
            return Err(ChatError::new(
                "TOO_LONG",
                format!("A voice message has at most {}.", length(most)),
            ));
        }
        self.sound.extend_from_slice(part);
        self.seq += 1;
        Ok(true)
    }

    fn seconds(&self) -> u32 {
        (self.sound.len() / SECOND) as u32
    }
}

fn length(bytes: usize) -> String {
    match bytes / SECOND {
        seconds if seconds < 120 => format!("{seconds} seconds"),
        seconds => format!("{} minutes", seconds / 60),
    }
}

fn samples(sound: &[u8]) -> impl Iterator<Item = i16> + '_ {
    let pairs = sound.chunks_exact(2);
    pairs.map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
}

/// How strong a sound is, 0 to 1: the root of the mean of its squares.
fn strength(sound: &[u8]) -> f64 {
    let count = (sound.len() / 2).max(1) as f64;
    let sum: f64 = samples(sound)
        .map(|s| (f64::from(s) / 32768.0).powi(2))
        .sum();
    (sum / count).sqrt()
}

/// How loud a sound is, 0 to 100 as one hears it: 0 at 60 dB below the loudest there is.
fn loud(sound: &[u8]) -> u8 {
    let strength = strength(sound);
    if strength <= 0.0 {
        return 0;
    }
    let decibels = 20.0 * strength.log10();
    ((decibels + 60.0) / 60.0 * 100.0).round().clamp(0.0, 100.0) as u8
}

/// The line that is drawn of a sound: ten a second of a short one, and the loudest part of it is 100.
fn peaks(sound: &[u8]) -> Vec<u8> {
    let many = (sound.len() / (SECOND / 10)).clamp(1, MAX_PEAKS);
    let count = sound.len() / 2;
    let parts: Vec<f64> = (0..many)
        .map(|at| strength(&sound[count * at / many * 2..count * (at + 1) / many * 2]))
        .collect();
    let most = parts.iter().copied().fold(0.0, f64::max);
    // Nothing but silence stays flat.
    if most < 0.001 {
        return vec![0; many];
    }
    let height = |part: f64| ((part / most).sqrt() * 100.0).round() as u8;
    parts.into_iter().map(height).collect()
}

/// The sound as a WAV file.
fn wav(sound: &[u8]) -> Vec<u8> {
    let size = sound.len() as u32;
    let mut file = Vec::with_capacity(HEADER + sound.len());
    file.extend(b"RIFF");
    file.extend((size + 36).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // PCM, one channel.
    file.extend(1u16.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend((RATE as u32).to_le_bytes());
    file.extend((SECOND as u32).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(sound);
    file
}

/// What was heard, as a message can have it.
fn as_words(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}'))
        .take(MOST_WORDS)
        .collect();
    text.trim().to_owned()
}

#[derive(Default)]
struct One {
    /// The dictation of `voice`, when somebody listens.
    dictation: Option<String>,
    /// By itself: `voice` ends a dictation once its last words were taken here, and who ends it holds the rest.
    shown: Mutex<Shown>,
    /// It ended, and only its answer is kept.
    over: AtomicBool,
    recording: tokio::sync::Mutex<Recording>,
}

/// What a page shows while somebody speaks.
#[derive(Default)]
struct Shown {
    words: Words,
    seconds: u32,
    /// Of the part that came last.
    level: u8,
    /// How often it was told.
    seq: u64,
}

impl One {
    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn event(&self, id: &str) -> ChatEvent {
        let mut shown = self.shown();
        shown.seq += 1;
        ChatEvent::Voice {
            id: id.to_owned(),
            seq: shown.seq,
            words: shown.words.text(),
            seconds: shown.seconds,
            level: shown.level,
        }
    }
}

type Shared = Arc<One>;

/// What is being recorded on this machine.
#[derive(Default)]
pub struct Recordings(Mutex<HashMap<String, (Instant, Shared)>>);

impl Recordings {
    fn all(&self) -> MutexGuard<'_, HashMap<String, (Instant, Shared)>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The recording, which somebody still wants.
    fn of(&self, id: &str) -> Res<Shared> {
        let mut all = self.all();
        let (at, one) = all.get_mut(id).ok_or_else(unknown)?;
        *at = Instant::now();
        Ok(one.clone())
    }

    fn remove(&self, id: &str) -> Option<Shared> {
        self.all().remove(id).map(|(_, one)| one)
    }

    /// How many are not over yet.
    fn open(&self) -> usize {
        let all = self.all();
        let over = |one: &Shared| one.over.load(Ordering::Relaxed);
        all.values().filter(|(_, one)| !over(one)).count()
    }

    /// Those that nobody touched for a while leave.
    fn left(&self) -> Vec<Shared> {
        let mut all = self.all();
        let old = all.extract_if(|_, (at, _)| at.elapsed() > KEPT);
        old.map(|(_, (_, one))| one).collect()
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Begun {
    pub id: String,
    /// Somebody writes down what is said.
    pub words: bool,
    /// Why nobody does, when words were wanted. Else empty.
    pub why: String,
}

/// A voice message to send: the `voice` of `chat-client::message::send`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Spoken {
    /// A file of the conversation, by its id.
    pub file: String,
    pub seconds: u32,
    pub peaks: Vec<u8>,
    /// Empty when nobody listened.
    pub words: String,
}

/// What becomes of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum As {
    /// A voice message.
    Voice,
    /// Words for the field.
    Words,
    /// Nothing.
    Drop,
}

/// One of them is there: `voice` for a voice message, `text` for words, none for what is dropped.
#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Ended {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<Spoken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

async fn stop(iii: &IIIClient, dictation: &str, how: Value) -> Result<Value, Error> {
    let mut stop = json!({ "session_id": dictation });
    if let (Some(stop), Value::Object(how)) = (stop.as_object_mut(), how) {
        stop.extend(how);
    }
    ask(iii, STOP, stop, STOP_MS).await
}

/// Gives a dictation what is said. After a part that it does not take it hears no more, and what it heard stays.
async fn listen(
    iii: Arc<IIIClient>,
    dictation: String,
    mut parts: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
) {
    use base64::Engine;
    let mut seq = 0;
    while let Some(part) = parts.recv().await {
        for piece in part.chunks(PUSH) {
            seq += 1;
            let sound = base64::engine::general_purpose::STANDARD.encode(piece);
            let push = json!({ "session_id": dictation, "seq": seq, "pcm16_base64": sound });
            if let Err(error) = ask(&iii, "voice::dictation::push", push, PUSH_MS).await {
                tracing::warn!(code = error.code(), "nobody writes down what is said now");
                return;
            }
        }
    }
}

impl Chat {
    /// The most a recording can have: five minutes, and never more than a file may have in this team.
    fn most_sound(&self) -> usize {
        let file = usize::try_from(self.max_file_bytes()).unwrap_or(usize::MAX);
        let most = file.saturating_sub(HEADER) / SECOND * SECOND;
        most.min(MOST_SECONDS * SECOND)
    }

    pub async fn voice_begin(self: &Arc<Self>, conversation: &str, words: bool) -> Res<Begun> {
        self.session()?.may_write(conversation)?;
        self.throw_away().await;
        if self.recordings.open() >= AT_ONCE {
            return Err(ChatError::new(
                "TOO_MANY",
                "Something else is being recorded on this machine.",
            ));
        }
        let (mut dictation, mut why) = (None, String::new());
        if words {
            // The sound goes to whom the person chose there, with their yes to it.
            let start = json!({ "output_function_id": HEARD, "sample_rate": RATE });
            match self.other("Voice", START, start, START_MS).await {
                Ok(answer) => dictation = answer["session_id"].as_str().map(str::to_owned),
                Err(error) if error.code == "NOT_HERE" => {
                    why = "The Voice worker is not running on this machine.".into();
                }
                Err(error) => why = error.message,
            }
            if dictation.is_none() && why.is_empty() {
                why = "Voice did not begin.".into();
            }
        }
        let id = new_id();
        let recording = Recording {
            conversation: conversation.to_owned(),
            listener: dictation.clone().map(|dictation| {
                let (send, parts) = unbounded_channel();
                let listener = listen(self.iii.clone(), dictation, parts);
                (send, tokio::spawn(listener))
            }),
            ..Recording::default()
        };
        let begun = Begun {
            id: id.clone(),
            words: dictation.is_some(),
            why,
        };
        let one = Arc::new(One {
            dictation,
            recording: tokio::sync::Mutex::new(recording),
            ..One::default()
        });
        self.recordings.all().insert(id, (Instant::now(), one));
        let chat = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(KEPT + Duration::from_secs(1)).await;
            while let Some(chat) = chat.upgrade() {
                chat.throw_away().await;
                if chat.recordings.all().is_empty() {
                    return;
                }
                drop(chat);
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
        Ok(begun)
    }

    /// Throws away what was begun and left.
    async fn throw_away(&self) {
        for one in self.recordings.left() {
            self.forget(&one).await;
        }
    }

    async fn forget(&self, one: &Shared) {
        let over = {
            let mut recording = one.recording.lock().await;
            recording.listener = None;
            recording.text.replace(String::new()).is_some()
        };
        if let Some(dictation) = one.dictation.as_ref().filter(|_| !over) {
            let discard = json!({ "discard": true, "cleanup": false });
            if let Err(error) = stop(&self.iii, dictation, discard).await {
                tracing::debug!(code = error.code(), "a dictation ends by itself");
            }
        }
    }

    pub async fn voice_audio(&self, id: &str, seq: u64, part: Vec<u8>) -> Res<()> {
        let one = self.recordings.of(id)?;
        {
            let mut recording = one.recording.lock().await;
            if recording.text.is_some() {
                return Err(unknown());
            }
            if !recording.take(seq, &part, self.most_sound())? {
                return Ok(());
            }
            let mut shown = one.shown();
            shown.seconds = recording.seconds();
            shown.level = loud(&part);
            drop(shown);
            if let Some((listener, _)) = &recording.listener {
                // One that stopped listening is told of in the end by what it did not hear.
                let _ = listener.send(part);
            }
        }
        self.emit(one.event(id)).await;
        Ok(())
    }

    /// Words that `voice` heard, on their way to the page.
    async fn voice_words(&self, event: &Value) {
        let of = event["session_id"].as_str().unwrap_or_default();
        let all: Vec<(String, Shared)> = {
            let all = self.recordings.all();
            let all = all.iter();
            all.map(|(id, (_, one))| (id.clone(), one.clone()))
                .collect()
        };
        let of = |(_, one): &(String, Shared)| one.dictation.as_deref() == Some(of);
        for (id, one) in all.into_iter().filter(of) {
            one.shown().words.hear(event);
            self.emit(one.event(&id)).await;
        }
    }

    /// Ends a recording. It stays until what becomes of it is done, so that it can be asked for again when the server
    /// was away, and what became of it stays for a while after that: who did not get the answer asks again.
    pub async fn voice_end(&self, id: &str, what: As) -> Res<Ended> {
        if what == As::Drop {
            if let Some(one) = self.recordings.remove(id) {
                self.forget(&one).await;
            }
            return Ok(Ended::default());
        }
        let one = self.recordings.of(id)?;
        let mut recording = one.recording.lock().await;
        if let Some((was, ended)) = &recording.ended {
            return if *was == what {
                Ok(ended.clone())
            } else {
                Err(unknown())
            };
        }
        if recording.sound.is_empty() {
            return Err(ChatError::invalid("Nothing was recorded."));
        }
        if recording.text.is_none() {
            let listener = recording.listener.take();
            let text = self.last_words(&one, listener, what).await?;
            recording.text = Some(text);
        }
        let words = recording.text.clone().unwrap_or_default();
        let ended = match what {
            As::Words => Ended {
                text: Some(words),
                ..Ended::default()
            },
            _ => {
                let session = self.session()?;
                let sound = wav(&recording.sound);
                let file = session.put_file(
                    &recording.conversation,
                    "Voice message.wav",
                    "audio/wav",
                    None,
                    &sound,
                    self.max_file_bytes(),
                );
                Ended {
                    voice: Some(Spoken {
                        file: file.await?.id,
                        seconds: recording.seconds().max(1),
                        peaks: peaks(&recording.sound),
                        words,
                    }),
                    ..Ended::default()
                }
            }
        };
        recording.sound = Vec::new();
        recording.ended = Some((what, ended.clone()));
        one.over.store(true, Ordering::Relaxed);
        Ok(ended)
    }

    /// What was said, once all of it was heard. When the last answer does not come, what came until then stays.
    async fn last_words(&self, one: &One, listener: Option<Listener>, what: As) -> Res<String> {
        let Some(dictation) = &one.dictation else {
            return Ok(String::new());
        };
        if let Some((send, listener)) = listener {
            drop(send);
            let _ = tokio::time::timeout(Duration::from_millis(STOP_MS), listener).await;
        }
        // Words for the field are tidied as the person set it in Voice. What stands beside a sound is what was said.
        let how = match what {
            As::Voice => json!({ "cleanup": false }),
            _ => json!({}),
        };
        let answer = stop(&self.iii, dictation, how).await;
        let heard = as_words(&one.shown().words.text());
        match answer {
            Ok(answer) => {
                let text = as_words(answer["text"].as_str().unwrap_or_default());
                Ok(if text.is_empty() { heard } else { text })
            }
            Err(_) if what == As::Voice || !heard.is_empty() => Ok(heard),
            Err(_) => Err(ChatError::new(
                "NO_ANSWER",
                "Voice did not write down what you said. Send it as a voice message, or say it again.",
            )),
        }
    }
}

/// Hears what `voice` writes down.
pub fn register(chat: &Arc<Chat>) {
    let state = Arc::downgrade(chat);
    chat.iii.register_function(
        HEARD,
        RegisterFunction::new_async(move |event: Value| {
            let state = state.clone();
            async move {
                if let Some(chat) = state.upgrade() {
                    chat.voice_words(&event).await;
                }
                Ok::<_, Error>(json!({ "ok": true }))
            }
        })
        .description("Internal: words that the voice worker heard while a person speaks here.")
        .metadata(json!({ "internal": true }))
        // They are what somebody says to somebody.
        .observable(false),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone of 440 Hz, so many tenths of a second.
    fn tone(tenths: usize, height: f64) -> Vec<u8> {
        let samples = 0..RATE / 10 * tenths;
        samples
            .flat_map(|n| {
                let wave = (n as f64 * 440.0 * std::f64::consts::TAU / RATE as f64).sin();
                ((wave * height * 32767.0) as i16).to_le_bytes()
            })
            .collect()
    }

    #[test]
    fn a_part_that_comes_again_is_taken_once_and_none_is_left_out() {
        let mut one = Recording::default();
        let part = tone(5, 0.5);
        assert!(one.take(0, &part, SECOND).unwrap());
        assert!(!one.take(0, &part, SECOND).unwrap());
        assert_eq!(one.take(2, &part, SECOND).unwrap_err().code, "PART_MISSING");
        assert_eq!(one.take(1, &[1], SECOND).unwrap_err().code, "INVALID");
        assert!(one.take(1, &part, SECOND).unwrap());
        assert_eq!(one.seconds(), 1);
        // What came before stays when it is full.
        assert_eq!(one.take(2, &part, SECOND).unwrap_err().code, "TOO_LONG");
        assert_eq!(one.sound.len(), SECOND);
        assert_eq!(length(MOST_SECONDS * SECOND), "5 minutes");
    }

    #[test]
    fn the_line_of_a_sound_follows_it() {
        let mut sound = tone(10, 0.1);
        sound.extend(tone(10, 0.4));
        sound.extend(vec![0; SECOND]);
        let line = peaks(&sound);
        assert_eq!(line.len(), 30);
        assert_eq!((line[0], line[15], line[29]), (50, 100, 0));
        assert_eq!(peaks(&tone(600, 0.2)).len(), MAX_PEAKS);
        assert_eq!(peaks(&vec![0; SECOND]), [0; 10]);
        assert_eq!(peaks(&[1, 0]).len(), 1);
        assert!(loud(&tone(1, 1.0)) > 90 && loud(&tone(1, 0.01)) < 40);
        assert_eq!(loud(&[0, 0]), 0);
        assert_eq!(loud(&[]), 0);
    }

    #[test]
    fn a_wav_says_what_is_in_it() {
        let sound = tone(20, 0.5);
        let file = wav(&sound);
        assert_eq!(file.len(), HEADER + 2 * SECOND);
        assert_eq!((&file[..4], &file[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!(word(4) as usize, file.len() - 8);
        assert_eq!((word(24), word(28)), (16_000, 32_000));
        assert_eq!(word(40) as usize, sound.len());
    }

    #[test]
    fn words_take_the_place_of_those_before_them() {
        let mut words = Words::default();
        for (segment, kind, text) in [
            (0, "partial", "we are"),
            (0, "partial", "we are on"),
            (0, "final", "We are on time."),
            (1, "partial", " see"),
            (1, "error", "x"),
            (1, "final", "See you."),
            (2, "final", ""),
        ] {
            words.hear(&json!({ "segment": segment, "kind": kind, "text": text }));
        }
        assert_eq!(words.text(), "We are on time. See you.");
        assert_eq!(as_words(" a\r\nb\u{202e}\u{7} "), "a\nb");
        assert_eq!(as_words(&"x".repeat(20_000)).len(), MOST_WORDS);
    }

    #[test]
    fn what_is_done_with_is_not_found_again() {
        let recordings = Recordings::default();
        let one = Shared::default();
        recordings
            .all()
            .insert("a".into(), (Instant::now(), one.clone()));
        assert!(Arc::ptr_eq(&recordings.of("a").unwrap(), &one));
        assert!(recordings.left().is_empty());
        recordings.remove("a");
        assert!(recordings.of("a").is_err());
    }
}
