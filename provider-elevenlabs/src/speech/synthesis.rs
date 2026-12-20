//! ElevenLabs text-to-speech requests and their binary or timestamped replies.

use base64::Engine as _;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::speech::measure_audio_duration;
use serde::Deserialize;

use super::{
    DEFAULT_SPEAK_MODEL, DEFAULT_VOICE_ID, Resolved, SPEAK_TIMEOUT_SECS, SpeakRequest,
    SpeakResponse, Voices, fits, resolve, speak_format, wav_from_pcm16,
};
use crate::alignment::{WireAlignment, words_from_alignment};
use crate::answers::{MOST_SOUND_BYTES, body, is_text, json, refused};

const CHARACTER_COST_HEADER: &str = "character-cost";

/// What `POST /text-to-speech/{voice}/with-timestamps` answers.
#[derive(Debug, Deserialize)]
struct WireTimestamped {
    audio_base64: String,
    #[serde(default)]
    alignment: Option<WireAlignment>,
    #[serde(default)]
    normalized_alignment: Option<WireAlignment>,
}

/// A checked speak request, ready to send once the credential resolves.
pub(super) struct SpeakPlan {
    text: String,
    model: String,
    voice: Option<String>,
    output_format: &'static str,
    mime: &'static str,
    wrap_wav: bool,
    words: bool,
    body: serde_json::Value,
}

impl SpeakPlan {
    pub(super) fn new(req: SpeakRequest) -> Result<Self, Error> {
        let text = req.text.trim();
        if text.is_empty() {
            return Err(Error::Handler(
                "provider/invalid_input: text is empty".into(),
            ));
        }
        let model = req
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_SPEAK_MODEL.to_string());
        let (output_format, mime, wrap_wav) = speak_format(req.format.as_deref())?;
        let mut settings = req.voice_settings.unwrap_or_default();
        settings.speed = settings.speed.or(req.speed);
        let output_format = fits(text, output_format, settings.speed)?;
        let mut body = serde_json::json!({ "text": text, "model_id": model });
        if let Some(language) = req.language.filter(|l| !l.trim().is_empty())
            && model != "eleven_multilingual_v2"
        {
            body["language_code"] = serde_json::json!(language);
        }
        if !settings.is_empty() {
            body["voice_settings"] = serde_json::json!(settings);
        }
        Ok(Self {
            text: text.to_string(),
            model,
            voice: req
                .voice
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            output_format,
            mime,
            wrap_wav,
            words: req.words.unwrap_or(false),
            body,
        })
    }
}

/// Accept integer charges including decimal spellings like 70.0 without rounding.
fn characters_billed(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(CHARACTER_COST_HEADER)?.to_str().ok()?.trim();
    let whole = match value.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() && fraction.bytes().all(|b| b == b'0') => {
            whole
        }
        Some(_) => return None,
        None => value,
    };
    whole.parse().ok()
}

pub async fn speak(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    voices: &Voices,
    req: SpeakRequest,
) -> Result<SpeakResponse, Error> {
    let plan = SpeakPlan::new(req)?;
    let resolved = resolve(iii, cache).await?;
    synthesize(http, voices, &resolved, plan).await
}

pub(super) async fn synthesize(
    http: &reqwest::Client,
    voices: &Voices,
    resolved: &Resolved,
    plan: SpeakPlan,
) -> Result<SpeakResponse, Error> {
    let Resolved {
        credential,
        api_url,
    } = resolved;
    let voice_id = match &plan.voice {
        Some(voice) => voices.resolve(http, api_url, credential, voice).await?,
        None => DEFAULT_VOICE_ID.to_string(),
    };
    let endpoint = if plan.words { "/with-timestamps" } else { "" };
    let response = http
        .post(format!(
            "{api_url}/text-to-speech/{voice_id}{endpoint}?output_format={}",
            plan.output_format
        ))
        .header("xi-api-key", credential)
        .timeout(std::time::Duration::from_secs(SPEAK_TIMEOUT_SECS))
        .json(&plan.body)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: {e}")))?;
    if !response.status().is_success() {
        return Err(refused(response, credential).await);
    }
    let characters_billed = characters_billed(response.headers());
    let (raw, alignments) = if plan.words {
        // The limit covers the entire reply, including base64 and both alignments.
        let wire: WireTimestamped = json(response, MOST_SOUND_BYTES, credential).await?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(wire.audio_base64.trim())
            .map_err(|_| Error::Handler("provider/bad_response: invalid audio_base64".into()))?;
        (raw, [wire.alignment, wire.normalized_alignment])
    } else {
        if is_text(&response) {
            return Err(Error::Handler(
                "provider/bad_response: the answer is text, not sound".into(),
            ));
        }
        (
            body(response, MOST_SOUND_BYTES, credential).await?,
            [None, None],
        )
    };
    if raw.is_empty() {
        return Err(Error::Handler(
            "provider/bad_response: empty audio body".into(),
        ));
    }
    // The alignment of the text as sent first, the normalised one after:
    // the first that has timed characters for the words.
    let timed = alignments.into_iter().flatten().find_map(|a| {
        let words = words_from_alignment(&plan.text, &a, &plan.model)?;
        Some((words, a.end_secs()))
    });
    let duration = if plan.output_format == "pcm_16000" {
        // Both WAV and raw PCM arrive as mono PCM16 without a header.
        Some(raw.len() as f64 / 32_000.0)
    } else {
        measure_audio_duration(&raw, plan.mime)
    };
    let duration_secs = duration.or_else(|| timed.as_ref().and_then(|(_, end)| *end));
    let words = timed.map(|(words, _)| words);
    let audio = if plan.wrap_wav {
        wav_from_pcm16(&raw, 16_000)
    } else {
        raw
    };
    Ok(SpeakResponse {
        model: plan.model,
        audio_base64: base64::engine::general_purpose::STANDARD.encode(audio),
        mime: plan.mime.to_string(),
        voice: voice_id,
        duration_secs,
        words,
        characters_billed,
    })
}

#[cfg(test)]
mod tests;
