//! ElevenLabs text-to-speech requests and their binary or timestamped replies.

use base64::Engine as _;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::speech::measure_audio_duration;

use super::{
    DEFAULT_SPEAK_MODEL, DEFAULT_VOICE_ID, Resolved, SPEAK_TIMEOUT_SECS, SpeakRequest,
    SpeakResponse, Voices, fits, resolve, speak_format, wav_from_pcm16,
};
use crate::accents::tag_of;
use crate::alignment::reads_audio_tags;
use crate::answers::{MOST_SOUND_BYTES, body, is_text, refused};

mod timestamps;

const CHARACTER_COST_HEADER: &str = "character-cost";

/// A checked speak request, ready to send once the credential resolves.
pub(super) struct SpeakPlan {
    text: String,
    model: String,
    voice: Option<String>,
    output_format: &'static str,
    mime: &'static str,
    wrap_wav: bool,
    words: bool,
    /// The country asked for, and the tag that asks for it.
    accent: Option<(String, String)>,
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
        settings.validate()?;
        let accent = settings.accent.take();
        let output_format = fits(text, output_format, settings.speed)?;
        let mut body = serde_json::json!({ "text": text, "model_id": model });
        // A text in English is not read as a Brazilian would.
        let language = super::language_code(req.language.as_deref());
        let accent = accent
            .filter(|accent| {
                let spoken = super::language_code(Some(accent));
                language.is_none() || language == spoken
            })
            .filter(|_| reads_audio_tags(&model))
            .and_then(|accent| Some((tag_of(&accent)?, accent)))
            .map(|(tag, accent)| (accent, tag));
        if let Some(language) = language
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
            accent,
            body,
        })
    }

    /// What goes out: the text, and the accent before it. The caller's words
    /// and their timings are of `text` alone.
    fn body(&self, with_accent: bool) -> serde_json::Value {
        let mut body = self.body.clone();
        if let Some((_, tag)) = self.accent.as_ref().filter(|_| with_accent) {
            body["text"] = serde_json::json!(format!("{tag} {}", self.text));
        }
        body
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

fn elevenlabs_host(api_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(api_url) else {
        return false;
    };
    url.host_str()
        .is_some_and(|host| host == "elevenlabs.io" || host.ends_with(".elevenlabs.io"))
}

pub async fn speak(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    voices: &Voices,
    req: SpeakRequest,
) -> Result<SpeakResponse, Error> {
    let mut plan = SpeakPlan::new(req)?;
    let resolved = resolve(iii, cache).await?;
    if plan.words && !elevenlabs_host(&resolved.api_url) {
        plan.words = crate::configuration::word_times(iii).await;
    }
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
    let has_it = match &plan.accent {
        Some((accent, _)) => {
            voices
                .is_from(http, api_url, credential, &voice_id, accent)
                .await
        }
        None => true,
    };
    let endpoint = if plan.words { "/with-timestamps" } else { "" };
    let response = http
        .post(format!(
            "{api_url}/text-to-speech/{voice_id}{endpoint}?output_format={}",
            plan.output_format
        ))
        .header("xi-api-key", credential)
        .timeout(std::time::Duration::from_secs(SPEAK_TIMEOUT_SECS))
        .json(&plan.body(!has_it))
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: {e}")))?;
    if !response.status().is_success() {
        return Err(refused(response, credential).await);
    }
    let characters_billed = characters_billed(response.headers());
    let (raw, timing) = if plan.words {
        let bytes = body(response, timestamps::MAX_REPLY_BYTES, credential).await?;
        timestamps::decode(&bytes, &plan.text, &plan.model)?
    } else {
        if is_text(&response) {
            return Err(Error::Handler(
                "provider/bad_response: the answer is text, not sound".into(),
            ));
        }
        (
            body(response, MOST_SOUND_BYTES, credential).await?,
            timestamps::Timing::default(),
        )
    };
    if raw.is_empty() {
        return Err(Error::Handler(
            "provider/bad_response: empty audio body".into(),
        ));
    }
    let duration = if plan.output_format == "pcm_16000" {
        // Both WAV and raw PCM arrive as mono PCM16 without a header.
        Some(raw.len() as f64 / 32_000.0)
    } else {
        measure_audio_duration(&raw, plan.mime)
    };
    let audio = if plan.wrap_wav {
        wav_from_pcm16(&raw, 16_000)
    } else {
        raw
    };
    let audio_base64 = base64::engine::general_purpose::STANDARD.encode(audio);
    let words = timing
        .words
        .filter(|words| timestamps::words_fit(audio_base64.len(), words));
    Ok(SpeakResponse {
        model: plan.model,
        audio_base64,
        mime: plan.mime.to_string(),
        voice: voice_id,
        duration_secs: duration.or(timing.end),
        words,
        characters_billed,
    })
}

#[cfg(test)]
mod tests;
