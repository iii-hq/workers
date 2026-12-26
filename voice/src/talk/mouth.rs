//! The voice, as it comes from the service: speeches with their pauses, and
//! maybe silence between them, which nobody has to download.

/// Louder than this, in one of its samples, is a voice.
const VOICE: u16 = 260;
/// Louder than this on the whole, a chunk of a microphone holds more than a
/// quiet room: 1 % of full scale.
const ROOM: f64 = 330.0;
/// Silence that still belongs to a speech: a pause between two sentences.
const PAUSE_SECS: f64 = 1.0;
/// Sound from before the first loud sample that goes with it: a word may begin
/// very softly.
const LEAD_SECS: f64 = 0.2;

/// Whether somebody is heard in this 16-bit little-endian PCM.
pub fn audible(pcm: &[u8]) -> bool {
    pcm.chunks_exact(2)
        .any(|sample| i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs() > VOICE)
}

/// Whether a chunk of a microphone is louder than a quiet room.
pub fn loud(pcm: &[u8]) -> bool {
    let samples = pcm.len() / 2;
    let power: f64 = pcm
        .chunks_exact(2)
        .map(|sample| f64::from(i16::from_le_bytes([sample[0], sample[1]])).powi(2))
        .sum();
    samples > 0 && (power / samples as f64).sqrt() > ROOM
}

#[derive(Debug)]
pub struct Mouth {
    bytes_a_sec: f64,
    /// Bytes of silence since the last voice.
    quiet: usize,
    /// The end of a silence that was not given.
    lead: Vec<u8>,
}

/// What a piece of sound gave.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    /// What the app gets of it.
    pub sound: Vec<u8>,
    /// How long that plays.
    pub secs: f64,
    /// There was a voice in it.
    pub voice: bool,
}

impl Mouth {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            bytes_a_sec: f64::from(sample_rate) * 2.0,
            // Before the first word there is nothing.
            quiet: usize::MAX,
            lead: Vec::new(),
        }
    }

    /// Whole samples.
    fn bytes(&self, secs: f64) -> usize {
        (secs * self.bytes_a_sec) as usize / 2 * 2
    }

    pub fn say(&mut self, pcm: Vec<u8>) -> Said {
        let voice = audible(&pcm);
        let mut sound = pcm;
        if voice {
            self.quiet = 0;
            let mut lead = std::mem::take(&mut self.lead);
            lead.append(&mut sound);
            sound = lead;
        } else if self.quiet >= self.bytes(PAUSE_SECS) {
            self.lead.append(&mut sound);
            let over = self.lead.len().saturating_sub(self.bytes(LEAD_SECS));
            self.lead.drain(..over);
            return Said::default();
        } else {
            self.quiet += sound.len();
        }
        Said {
            secs: sound.len() as f64 / self.bytes_a_sec,
            sound,
            voice,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(level: i16, secs: f64) -> Vec<u8> {
        level.to_le_bytes().repeat((secs * 16_000.0) as usize)
    }

    #[test]
    fn silence_between_two_speeches_is_not_sent_and_a_pause_is() {
        let mut mouth = Mouth::new(16_000);
        assert_eq!(
            mouth.say(piece(0, 0.5)),
            Said::default(),
            "nobody spoke yet"
        );
        let first = mouth.say(piece(4_000, 0.1));
        assert!(first.voice);
        // With the 0.2 s from before it, where a soft beginning is.
        assert!((first.secs - 0.3).abs() < 1e-9, "{}", first.secs);
        for _ in 0..10 {
            let pause = mouth.say(piece(20, 0.1));
            assert_eq!((pause.sound.len(), pause.voice), (3_200, false));
        }
        for _ in 0..50 {
            assert_eq!(mouth.say(piece(20, 0.1)), Said::default());
        }
        let next = mouth.say(piece(4_000, 0.1));
        assert_eq!(next.sound.len(), 3_200 * 3);
        assert_eq!(next.sound[..2], 20i16.to_le_bytes());
    }

    #[test]
    fn a_loud_sample_of_either_sign_is_a_voice() {
        assert!(audible(&piece(i16::MIN, 0.01)));
        assert!(audible(&piece(300, 0.01)));
        assert!(!audible(&piece(-200, 0.01)));
        assert!(!audible(&[]));
    }
}
