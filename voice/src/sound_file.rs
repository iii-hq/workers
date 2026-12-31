//! A recording as a file: WAV, or what phones and chat apps write. That is M4A
//! (AAC or Apple Lossless), MP3, FLAC, and Opus in OGG, WebM or MP4. The first
//! bytes say which, never the name.
//!
//! A file may come from anybody, so nothing in it is believed: how long it is
//! counts while it is decoded, and one that hands out more than it holds is
//! refused.

use std::io::{Cursor, ErrorKind};
use std::ops::RangeInclusive;

use sherpa_onnx::LinearResampler;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::RegisterableAudioDecoder;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::default::{get_codecs, get_probe};
use symphonia_adapter_libopus::OpusDecoder;

use crate::audio::{DecodedAudio, TARGET_SAMPLE_RATE, decode_wav, downmix, resampler};
use crate::problem::Problem;

/// The code for a file of a kind that is not read here. The page then has the
/// browser read it.
const UNREADABLE: &str = "unreadable_sound";
/// The longest compressed recording: its samples take 700 MB of memory. A WAV
/// is held by its own size.
const MAX_SECS: usize = 3 * 60 * 60;
/// The packets a file hands out may sum to at most this many times its own size,
/// so an index that names the same bytes again can't go on for ever.
const MAX_GROWTH: u64 = 2;
/// Opus decodes at this rate, whatever it was recorded at.
const OPUS_RATE: u32 = 48_000;
/// The rates of these formats.
const RATES: RangeInclusive<u32> = 1_000..=768_000;
/// Packets that may be broken in a recording that still counts.
const MAX_BROKEN: u32 = 1_000;

/// Whether a compressed recording may be a long one, whose samples take a lot of
/// memory. A message of two minutes is smaller, at the quality phones record in.
pub fn is_large(bytes: &[u8]) -> bool {
    bytes.len() > 2 * 1024 * 1024 && !bytes.starts_with(b"RIFF")
}

/// `bytes` as 16 kHz mono samples.
pub fn decode(bytes: Vec<u8>) -> Result<DecodedAudio, String> {
    if bytes.starts_with(b"RIFF") {
        return decode_wav(&bytes).map_err(|e| unreadable(&format!("The WAV can't be read: {e}")));
    }
    decode_compressed(bytes, MAX_SECS, MAX_GROWTH)
}

fn unreadable(why: &str) -> String {
    let message = format!(
        "{why}. `voice::transcribe` reads WAV, M4A, MP3, FLAC, and Opus in OGG or WebM; convert \
         anything else first, for example `ffmpeg -i in.wma out.wav`."
    );
    Problem::new(UNREADABLE, message, &[]).into()
}

fn decode_compressed(
    bytes: Vec<u8>,
    max_secs: usize,
    max_growth: u64,
) -> Result<DecodedAudio, String> {
    // Every packet is a part of the file, so all of them together are not
    // larger. `max_growth` times that leaves room for the byte each one counts
    // extra (a test lowers it to prove the guard fires).
    let most = max_growth * bytes.len() as u64;
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut file = get_probe()
        .probe(&Hint::new(), source, Default::default(), Default::default())
        .map_err(|_| unreadable("This is no recording of a known kind"))?;
    let (mut track, mut decoder) = sound_of(&*file)?;
    let mut heard = Heard::default();
    let mut interleaved: Vec<f32> = Vec::new();
    let (mut handed_out, mut broken) = (0u64, 0u32);
    loop {
        // A byte for each, or packets without any would never end.
        handed_out += 1;
        let packet = match file.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // Whoever recorded it stopped in the middle: what is there counts.
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            // One recording after the other in the same OGG file.
            Err(Error::ResetRequired) if handed_out <= most => {
                (track, decoder) = sound_of(&*file)?;
                continue;
            }
            Err(e) => return Err(format!("the recording is damaged: {e}")),
        };
        handed_out += packet.data.len() as u64;
        if handed_out > most {
            return Err("the recording is damaged: it lists more sound than it holds".to_string());
        }
        if packet.track_id != track {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(sound) => {
                let (rate, channels) = (sound.spec().rate(), sound.spec().channels().count());
                sound.copy_to_vec_interleaved(&mut interleaved);
                heard.add(&interleaved, rate, channels)?;
            }
            Err(Error::DecodeError(_) | Error::IoError(_)) if broken < MAX_BROKEN => broken += 1,
            Err(e) => return Err(format!("the recording is damaged: {e}")),
        }
        if heard.samples.len() > max_secs * TARGET_SAMPLE_RATE as usize {
            return Err(format!(
                "the recording is longer than {} minutes; split it",
                max_secs / 60
            ));
        }
    }
    let heard = heard.finish();
    if heard.samples.is_empty() && broken > 0 {
        return Err("the recording is damaged: none of its sound can be read".to_string());
    }
    Ok(heard)
}

/// The track with the sound, and what decodes it. A video has one too.
fn sound_of(file: &dyn FormatReader) -> Result<(u32, Box<dyn AudioDecoder>), String> {
    let track = file
        .default_track(TrackType::Audio)
        .ok_or_else(|| unreadable("The file has no sound of a known kind"))?;
    let Some(CodecParameters::Audio(params)) = &track.codec_params else {
        return Err(unreadable("The file has no sound of a known kind"));
    };
    let options = AudioDecoderOptions::default();
    let decoder = if params.codec == CODEC_ID_OPUS {
        let mut params = params.clone();
        params.with_sample_rate(OPUS_RATE);
        OpusDecoder::try_registry_new(&params, &options)
    } else {
        get_codecs().make_audio_decoder(params, &options)
    };
    let decoder = decoder.map_err(|e| {
        unreadable(&format!(
            "The sound in the file is of an unknown kind ({e})"
        ))
    })?;
    Ok((track.id, decoder))
}

/// What was decoded so far, at 16 kHz and in one channel: an hour in the
/// file's own rate and channels takes six times as much.
#[derive(Default)]
struct Heard {
    samples: Vec<f32>,
    /// The rate and channels the recording started with.
    source: Option<(u32, usize)>,
    /// The rate of the last packet, and what changes it to ours.
    rate: u32,
    resampler: Option<LinearResampler>,
}

impl Heard {
    fn add(&mut self, interleaved: &[f32], rate: u32, channels: usize) -> Result<(), String> {
        if interleaved.is_empty() {
            return Ok(());
        }
        if rate != self.rate {
            if !RATES.contains(&rate) {
                return Err(format!("the recording is damaged: it says {rate} Hz"));
            }
            self.flush();
            self.resampler = match rate {
                TARGET_SAMPLE_RATE => None,
                _ => Some(resampler(rate, TARGET_SAMPLE_RATE)?),
            };
            self.rate = rate;
        }
        self.source.get_or_insert((rate, channels));
        let mono = downmix(interleaved, channels);
        match &self.resampler {
            Some(resampler) => self.samples.extend(resampler.resample(&mono, false)),
            None => self.samples.extend(mono),
        }
        Ok(())
    }

    /// The resampler keeps the last samples until it knows what follows them.
    fn flush(&mut self) {
        if let Some(resampler) = self.resampler.take() {
            self.samples.extend(resampler.resample(&[], true));
        }
    }

    fn finish(mut self) -> DecodedAudio {
        self.flush();
        let (source_sample_rate, channels) = self.source.unwrap_or_default();
        DecodedAudio {
            duration_secs: self.samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
            samples: self.samples,
            source_sample_rate,
            source_channels: channels as u16,
        }
    }
}

#[cfg(test)]
mod tests;
