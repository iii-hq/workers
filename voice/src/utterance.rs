//! Where an utterance starts and ends, by volume alone.
//!
//! The live model closes a sentence only once it wrote one, so a language it
//! does not know never closes. This detector hears that somebody speaks, not
//! what: a stretch above the room's own level opens an utterance, and the
//! configured silence closes it.

use crate::audio::TARGET_SAMPLE_RATE;
use crate::config::WorkerConfig;

/// 20 ms.
const FRAME: usize = TARGET_SAMPLE_RATE as usize / 50;
/// Level (RMS, full scale 1.0) under which nothing counts as speech.
const QUIET: f32 = 0.005;
/// Highest level a noisy room can ask for, so speech always opens.
const LOUD: f32 = 0.05;
/// How far above the room speech opens an utterance, and how far above it
/// still counts as going on.
const OPEN_OVER_ROOM: f32 = 3.0;
const KEEP_OVER_ROOM: f32 = 1.8;
/// Loud frames, of the last [`ONSET_WINDOW`], that open an utterance.
const ONSET_FRAMES: u32 = 4;
const ONSET_WINDOW: u32 = 6;
/// Loud frames an utterance needs, or it was a knock.
const SPOKEN_FRAMES: u32 = 8;
/// The room is the quietest moment of the last three seconds: speech always
/// pauses, a fan never does.
const ROOM_BUCKET_FRAMES: usize = 10;
const ROOM_BUCKETS: usize = 15;
/// Buckets heard before the room's level counts.
const ROOM_READY: usize = 5;

/// One closed utterance, in samples since the first one fed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn secs(&self) -> (f32, f32) {
        let secs = |samples: usize| samples as f32 / TARGET_SAMPLE_RATE as f32;
        (secs(self.start), secs(self.end))
    }
}

struct Open {
    start: usize,
    /// End of the last frame that counted as speech.
    voiced_to: usize,
    voiced_frames: u32,
}

pub struct Detector {
    silence: usize,
    longest: usize,
    carry: Vec<f32>,
    fed: usize,
    room: std::collections::VecDeque<f32>,
    bucket_min: f32,
    bucket_frames: usize,
    /// One bit per recent frame, newest lowest: loud or not.
    recent: u32,
    open: Option<Open>,
    /// End of the last frame of speech, in this utterance or the one before.
    voiced_to: usize,
    closed: u32,
    loudest: f32,
}

impl Detector {
    pub fn new(cfg: &WorkerConfig) -> Self {
        Self::with(
            samples(cfg.stt.silence_after_speech_secs),
            samples(cfg.stt.max_utterance_secs).max(TARGET_SAMPLE_RATE as usize),
        )
    }

    fn with(silence: usize, longest: usize) -> Self {
        Self {
            silence: silence.max(FRAME),
            longest,
            carry: Vec::with_capacity(FRAME),
            fed: 0,
            room: std::collections::VecDeque::with_capacity(ROOM_BUCKETS),
            bucket_min: f32::MAX,
            bucket_frames: 0,
            recent: 0,
            open: None,
            voiced_to: 0,
            closed: 0,
            loudest: 0.0,
        }
    }

    /// Samples fed so far.
    pub fn fed(&self) -> usize {
        self.fed + self.carry.len()
    }

    /// Utterances closed so far, knocks excluded.
    pub fn closed(&self) -> u32 {
        self.closed
    }

    /// Level of the loudest frame so far.
    pub fn loudest(&self) -> f32 {
        self.loudest
    }

    /// Where the utterance in progress started, once it is more than a knock.
    pub fn speaking_since(&self) -> Option<usize> {
        self.open
            .as_ref()
            .filter(|open| open.voiced_frames >= SPOKEN_FRAMES)
            .map(|open| open.start)
    }

    /// Where the audio still worth keeping starts, `None` before anything
    /// was heard.
    pub fn open_since(&self) -> Option<usize> {
        self.open.as_ref().map(|open| open.start)
    }

    /// Where the last speech ended, before the silence that closes it.
    pub fn voiced_to(&self) -> usize {
        self.voiced_to
    }

    /// Feed samples; answers the utterances that closed.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Span> {
        let mut spans = Vec::new();
        self.carry.extend_from_slice(samples);
        let carry = std::mem::take(&mut self.carry);
        let mut frames = carry.chunks_exact(FRAME);
        for frame in &mut frames {
            self.fed += FRAME;
            spans.extend(self.frame(level(frame)));
        }
        self.carry.extend_from_slice(frames.remainder());
        spans
    }

    /// Whatever was being said is accounted for elsewhere.
    pub fn forget(&mut self) {
        self.open = None;
        self.recent = 0;
    }

    /// No more audio: whatever was being said closes, however short, since
    /// the person ended it on purpose.
    pub fn finish(&mut self) -> Option<Span> {
        let end = self.fed();
        let open = self.open.take()?;
        self.closed += 1;
        Some(Span {
            start: open.start,
            end,
        })
    }

    fn frame(&mut self, level: f32) -> Option<Span> {
        self.loudest = self.loudest.max(level);
        let room = self.room_level(level);
        let opens = level >= (room * OPEN_OVER_ROOM).clamp(QUIET, LOUD);
        let goes_on = level >= (room * KEEP_OVER_ROOM).clamp(QUIET * 0.7, LOUD * 0.6);
        self.recent = (self.recent << 1 | u32::from(opens)) & ((1 << ONSET_WINDOW) - 1);

        let Some(open) = &mut self.open else {
            let loud = self.recent.count_ones();
            if loud >= ONSET_FRAMES {
                self.open = Some(Open {
                    start: self.fed.saturating_sub(ONSET_WINDOW as usize * FRAME),
                    voiced_to: self.fed,
                    voiced_frames: loud,
                });
                self.voiced_to = self.fed;
            }
            return None;
        };
        if goes_on {
            open.voiced_to = self.fed;
            self.voiced_to = self.fed;
            open.voiced_frames += 1;
        }
        let quiet_for = self.fed - open.voiced_to;
        if quiet_for < self.silence && self.fed - open.start < self.longest {
            return None;
        }
        let open = self.open.take()?;
        self.recent = 0;
        if open.voiced_frames < SPOKEN_FRAMES {
            return None;
        }
        self.closed += 1;
        Some(Span {
            start: open.start,
            end: self.fed,
        })
    }

    /// The room's level with this frame heard; zero until it is known.
    fn room_level(&mut self, level: f32) -> f32 {
        self.bucket_min = self.bucket_min.min(level);
        self.bucket_frames += 1;
        if self.bucket_frames == ROOM_BUCKET_FRAMES {
            if self.room.len() == ROOM_BUCKETS {
                self.room.pop_front();
            }
            self.room.push_back(self.bucket_min);
            self.bucket_min = f32::MAX;
            self.bucket_frames = 0;
        }
        if self.room.len() < ROOM_READY {
            return 0.0;
        }
        self.room.iter().copied().fold(f32::MAX, f32::min)
    }
}

pub fn samples(secs: f64) -> usize {
    (secs * f64::from(TARGET_SAMPLE_RATE)) as usize
}

/// Where the first speech of `audio` begins, knocks aside.
pub fn begins(audio: &[f32], silence: usize) -> Option<usize> {
    let mut detector = Detector::with(silence, usize::MAX);
    let spans = detector.feed(audio);
    let first = spans.first().map(|span| span.start);
    first.or_else(|| detector.speaking_since())
}

/// Where the sound still going on at the end of `audio` began, when that was
/// after a pause and later than the `silence` that closed the sentence before
/// it. The words of that sentence are older than that, so this is the next one.
pub fn began_again(audio: &[f32], silence: usize) -> Option<usize> {
    let mut detector = Detector::with(silence / 2, usize::MAX);
    detector.feed(audio);
    let start = detector.open_since()?;
    (start >= audio.len().saturating_sub(silence)).then_some(start)
}

/// How far above the quiet moments of a stretch its loudest one is when
/// somebody speaks in it. A steady noise stays under 1.12, a voice as loud as
/// the noise over it reaches 2, and one at half of its level 1.35.
const OVER_THE_NOISE: f32 = 1.3;

/// Whether anything in `audio` reaches `least` and is more than a steady noise.
pub fn stands_out(audio: &[f32], least: f32) -> bool {
    let mut levels: Vec<f32> = audio.chunks_exact(FRAME).map(level).collect();
    levels.sort_by(f32::total_cmp);
    let noise = levels.get(levels.len() / 4).copied().unwrap_or(0.0);
    let loudest = levels.last().copied().unwrap_or(0.0);
    loudest >= least && loudest >= noise * OVER_THE_NOISE
}

/// The same for what [`is_steady`] looks at. Alone, a hiss, a hum and an air
/// conditioner stay under 1.09; a voice 15 dB below a hum, an air conditioner
/// or held music reaches 1.24.
const OVER_THE_HIGH_NOISE: f32 = 1.14;

/// Whether `audio` is a steady noise and nothing else. A hum, an air
/// conditioner and held music are low: a voice far below one of them doesn't
/// change how loud the whole is, but it does where it is higher than they are.
pub fn is_steady(audio: &[f32]) -> bool {
    if stands_out(audio, 0.0) {
        return false;
    }
    let power: Vec<f32> = audio
        .windows(4)
        .map(|it| it[3] + it[2] - it[1] - it[0])
        .collect::<Vec<_>>()
        .chunks_exact(FRAME)
        .map(|frame| level(frame).powi(2))
        .collect();
    // Longer moments than of the whole: with less of the noise left, one of
    // these varies more by itself.
    let mut moments: Vec<f32> = power.windows(3).map(|it| it.iter().sum()).collect();
    moments.sort_by(f32::total_cmp);
    let noise = moments.get(moments.len() / 4).copied().unwrap_or(0.0);
    let loudest = moments.last().copied().unwrap_or(0.0);
    loudest < noise * OVER_THE_HIGH_NOISE.powi(2)
}

fn level(frame: &[f32]) -> f32 {
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = TARGET_SAMPLE_RATE as usize;

    #[test]
    fn a_voice_stands_out_and_a_steady_noise_does_not() {
        // Noise that repeats itself nowhere, of the same power everywhere.
        let mut seed = 1_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            0.1 * (seed as f32 / 0x7fff_ffff as f32 - 0.5)
        };
        let hiss: Vec<f32> = (0..10 * RATE).map(|_| noise()).collect();
        assert!(!stands_out(&hiss, 0.0));
        // Also with a little quiet around it, as an utterance is cut.
        let quiet = vec![0.0; RATE / 2];
        let around = [&quiet[..], &hiss, &quiet].concat();
        assert!(!stands_out(&around, 0.0));
        // One word in it, as loud as it.
        let voice = crate::session::tests::spoken(0.6, 0.0);
        let mut said = hiss.clone();
        for (sample, voice) in said[RATE..].iter_mut().zip(voice) {
            *sample += voice * 0.6;
        }
        assert!(stands_out(&said, 0.0));
        assert!(!stands_out(&said, 0.5), "fainter than asked for");
    }

    #[test]
    fn a_voice_far_below_a_low_noise_is_no_steady_noise() {
        let tones = |parts: &[(f32, f32)], secs: f32| -> Vec<f32> {
            let at = |i: usize, (hz, level): &(f32, f32)| {
                level * (i as f32 / RATE as f32 * hz * std::f32::consts::TAU).sin()
            };
            (0..(secs * RATE as f32) as usize)
                .map(|i| parts.iter().map(|part| at(i, part)).sum())
                .collect()
        };
        let with = |mut noise: Vec<f32>, other: &[f32]| {
            for (sample, other) in noise.iter_mut().zip(other) {
                *sample += other;
            }
            noise
        };
        let room = noise(12.0, 0.0004);
        let noises = [
            (
                "hum",
                tones(&[(60.0, 0.03), (120.0, 0.06), (180.0, 0.02)], 12.0),
            ),
            (
                "air conditioner",
                with(
                    tones(&[(100.0, 0.063), (200.0, 0.031)], 12.0),
                    &noise(12.0, 0.01),
                ),
            ),
            (
                "music",
                tones(&[(220.0, 0.04), (277.0, 0.04), (330.0, 0.04)], 12.0),
            ),
        ];
        // "Why five tries?", after four seconds of the noise alone.
        let said = include_bytes!("../tests/fixtures/why-five-tries.wav");
        let said = crate::audio::decode_wav(said).unwrap().samples;
        let loudness = level(&said);
        let voice = [vec![0.0; 4 * RATE], said].concat();
        for (name, noise) in noises {
            let noise = with(noise, &room);
            assert!(is_steady(&noise), "{name} alone");
            for below in [9.0, 12.0, 15.0] {
                let gain = level(&noise) / loudness * 10f32.powf(-below / 20.0);
                let voice: Vec<f32> = voice.iter().map(|sample| sample * gain).collect();
                let said = with(noise.clone(), &voice);
                assert!(!is_steady(&said), "{name}, a voice {below} dB below it");
            }
        }
        for level in [0.01, 0.05, 0.08] {
            assert!(is_steady(&noise(20.0, level)), "a hiss alone");
        }
    }

    fn detector() -> Detector {
        Detector::new(&WorkerConfig::default())
    }

    /// Noise at `level` for `secs`.
    fn noise(secs: f32, level: f32) -> Vec<f32> {
        let mut seed = 0x2545_F491u32;
        (0..(secs * RATE as f32) as usize)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                // Uniform noise has an RMS of its peak over the root of three.
                ((seed % 2001) as f32 / 1000.0 - 1.0) * level * 3f32.sqrt()
            })
            .collect()
    }

    /// Speech-like: syllables of 160 ms with gaps of 60 ms over a room.
    fn speech(secs: f32, level: f32, room: f32) -> Vec<f32> {
        let mut out = Vec::new();
        while out.len() < (secs * RATE as f32) as usize {
            out.extend(noise(0.16, level));
            out.extend(noise(0.06, room));
        }
        out
    }

    fn feed(detector: &mut Detector, audio: &[f32]) -> Vec<Span> {
        // Chunks that never line up with a frame.
        audio.chunks(1_111).flat_map(|c| detector.feed(c)).collect()
    }

    #[test]
    fn silence_after_speech_closes_the_utterance() {
        let mut d = detector();
        let mut audio = vec![0.0; RATE];
        audio.extend(speech(1.5, 0.08, 0.0));
        assert!(feed(&mut d, &audio).is_empty());
        assert!(d.speaking_since().is_some(), "still speaking");
        let spans = feed(&mut d, &vec![0.0; RATE]);
        assert_eq!(spans.len(), 1);
        let (start, end) = spans[0].secs();
        assert!((0.8..=1.05).contains(&start), "{start}");
        assert!((3.0..=3.6).contains(&end), "{end}");
        assert!(d.speaking_since().is_none());
        assert_eq!(d.closed(), 1);
    }

    #[test]
    fn who_goes_on_after_the_silence_began_again() {
        let silence = RATE * 4 / 5;
        let after = |pause: f32, more: f32, room: f32| {
            let mut audio = noise(1.0, room);
            audio.extend(speech(1.5, 0.09, room));
            audio.extend(noise(pause, room));
            let onset = audio.len();
            audio.extend(speech(more, 0.09, room));
            audio.truncate(onset + (more * RATE as f32) as usize);
            (began_again(&audio, silence), onset)
        };
        for room in [0.0, 0.012] {
            for more in [0.12, 0.3, 0.6] {
                let (began, onset) = after(0.9, more, room);
                let began = began.expect("somebody speaks");
                assert!((onset - 2_000..=onset).contains(&began), "{began} {onset}");
            }
            // Nobody went on, or not for long enough to tell.
            assert_eq!(after(0.9, 0.0, room).0, None);
            assert_eq!(after(0.9, 0.04, room).0, None);
            // The pause is one of the sentence's own, or no pause at all.
            assert_eq!(after(0.25, 0.3, room).0, None);
            // Older than the silence that closed the sentence: its own words.
            assert_eq!(after(0.9, 1.0, room).0, None);
        }
        assert_eq!(began_again(&[], silence), None);
        assert_eq!(begins(&[], silence), None);
        // A sentence alone is not a next one, nor is one closed by its length.
        assert_eq!(began_again(&speech(1.5, 0.08, 0.0), silence), None);
    }

    #[test]
    fn the_first_speech_is_found_after_a_knock() {
        let silence = RATE * 4 / 5;
        let mut audio = noise(1.0, 0.0);
        audio.extend(noise(0.09, 0.3));
        audio.extend(noise(1.0, 0.0));
        assert_eq!(begins(&audio, silence), None);
        let onset = audio.len();
        for end in [0.0, 1.0] {
            audio.extend(speech(0.5, 0.08, 0.0));
            audio.extend(noise(end, 0.0));
            let begins = begins(&audio, silence).unwrap();
            assert!((onset - 2_000..=onset).contains(&begins), "{begins}");
        }
    }

    #[test]
    fn a_pause_inside_a_sentence_does_not_close_it() {
        let mut d = detector();
        let mut audio = speech(1.0, 0.08, 0.0);
        audio.extend(vec![0.0; RATE / 2]);
        audio.extend(speech(1.0, 0.08, 0.0));
        assert!(feed(&mut d, &audio).is_empty());
        assert_eq!(feed(&mut d, &vec![0.0; RATE]).len(), 1);
    }

    #[test]
    fn speech_opens_from_the_first_sample() {
        let mut d = detector();
        feed(&mut d, &speech(0.6, 0.08, 0.0));
        assert_eq!(d.speaking_since(), Some(0));
    }

    #[test]
    fn a_knock_is_not_an_utterance() {
        let mut d = detector();
        let mut audio = vec![0.0; RATE];
        audio.extend(noise(0.09, 0.3));
        audio.extend(vec![0.0; 2 * RATE]);
        assert!(feed(&mut d, &audio).is_empty());
        assert_eq!(d.closed(), 0);
        assert!(d.speaking_since().is_none());
    }

    #[test]
    fn a_noisy_room_closes_too() {
        let mut d = detector();
        // A fan over the floor from the start opens, then becomes the room.
        feed(&mut d, &noise(4.0, 0.012));
        assert!(d.open_since().is_none(), "the fan is the room");
        let mut audio = speech(1.5, 0.09, 0.012);
        audio.extend(noise(1.2, 0.012));
        assert_eq!(feed(&mut d, &audio).len(), 1);
    }

    #[test]
    fn a_long_utterance_is_cut_at_the_limit() {
        let mut d = detector();
        let spans = feed(&mut d, &speech(25.0, 0.08, 0.0));
        assert_eq!(spans.len(), 1);
        let (start, end) = spans[0].secs();
        assert!((end - start - 20.0).abs() < 0.1, "{start}..{end}");
        assert!(d.speaking_since().is_some(), "the rest is a new one");
    }

    #[test]
    fn ending_on_purpose_keeps_a_short_word() {
        let mut d = detector();
        feed(&mut d, &noise(0.12, 0.08));
        assert!(d.speaking_since().is_none());
        assert!(d.finish().is_some());
        assert!(d.finish().is_none());
    }
}
