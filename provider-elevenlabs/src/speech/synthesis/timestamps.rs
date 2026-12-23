//! Decode the recording once. Either optional alignment can fail independently.

use std::borrow::Cow;

use base64::Engine as _;
use iii_sdk::errors::Error;
use llm_router::speech::SpokenWord;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::alignment::{WireAlignment, words_from_alignment};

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
    let audio = base64::engine::general_purpose::STANDARD
        .decode(wire.audio_base64.trim())
        .map_err(|_| Error::Handler("provider/bad_response: invalid audio_base64".into()))?;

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
