//! Decode the recording once. Either optional alignment can fail independently.

use std::borrow::Cow;

use base64::Engine as _;
use iii_sdk::errors::Error;
use llm_router::speech::SpokenWord;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::alignment::{WireAlignment, words_from_alignment};
use crate::answers::MOST_SOUND_BYTES;

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    audio_base64: Cow<'a, str>,
    #[serde(borrow, default)]
    alignment: Option<&'a RawValue>,
    #[serde(borrow, default)]
    normalized_alignment: Option<&'a RawValue>,
}

#[derive(Default)]
pub(super) struct Timing {
    pub words: Option<Vec<SpokenWord>>,
    pub end: Option<f64>,
}

// Allow normalization to expand numbers and abbreviations, but cap both
// the JSON parsed into vectors and the characters expanded into time pairs.
const MAX_INPUT_CHARS: usize = 100_000;
const MAX_ALIGNMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_ALIGNED_CHARS: usize = 200_000;

// Reserve 1 MiB of the engine's 64 MiB message for the other fields and
// framing. The upstream JSON also carries two alignments and its own fields.
const AUDIO_AND_WORDS: usize = 63 * 1024 * 1024;
pub(super) const MAX_REPLY_BYTES: usize = AUDIO_AND_WORDS + 2 * MAX_ALIGNMENT_BYTES + 1024 * 1024;

pub(super) fn words_fit(audio_bytes: usize, words: &[SpokenWord]) -> bool {
    serde_json::to_vec(words)
        .is_ok_and(|json| json.len() <= AUDIO_AND_WORDS.saturating_sub(audio_bytes))
}

fn decode_audio(encoded: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let too_large = || {
        Error::Handler(format!(
            "provider/bad_response: audio exceeds {limit} bytes"
        ))
    };
    if encoded.len() > limit.div_ceil(3) * 4 {
        return Err(too_large());
    }
    let audio = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| Error::Handler("provider/bad_response: invalid audio_base64".into()))?;
    // The last base64 group can contain one, two or three bytes.
    if audio.len() > limit {
        return Err(too_large());
    }
    Ok(audio)
}

fn parse_alignment(raw: &RawValue, input_chars: usize) -> Option<WireAlignment> {
    let json = raw.get();
    let max_bytes = (128 * input_chars).clamp(8192, MAX_ALIGNMENT_BYTES);
    if json.len() > max_bytes || !json.starts_with('{') {
        return None;
    }
    let alignment: WireAlignment = serde_json::from_str(json).ok()?;
    let limit = (16 * input_chars).clamp(256, MAX_ALIGNED_CHARS);
    let count = alignment
        .characters
        .iter()
        .flat_map(|s| s.chars())
        .take(limit + 1)
        .count();
    (count <= limit).then_some(alignment)
}

pub(super) fn decode(bytes: &[u8], text: &str, model: &str) -> Result<(Vec<u8>, Timing), Error> {
    let wire: Envelope<'_> = serde_json::from_slice(bytes)
        .map_err(|_| Error::Handler("provider/bad_response: invalid timestamped reply".into()))?;
    let audio = decode_audio(wire.audio_base64.trim(), MOST_SOUND_BYTES)?;

    let mut timing = Timing::default();
    let input_chars = text.chars().take(MAX_INPUT_CHARS + 1).count();
    if input_chars <= MAX_INPUT_CHARS {
        for raw in [wire.alignment, wire.normalized_alignment]
            .into_iter()
            .flatten()
        {
            let Some(alignment) = parse_alignment(raw, input_chars) else {
                continue;
            };
            timing.end = timing.end.or_else(|| alignment.end_secs());
            timing.words = timing
                .words
                .or_else(|| words_from_alignment(text, &alignment, model));
            if timing.end.is_some() && timing.words.is_some() {
                break;
            }
        }
    }
    Ok((audio, timing))
}

#[cfg(test)]
mod tests;
