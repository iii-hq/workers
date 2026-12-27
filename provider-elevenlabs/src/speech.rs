//! `provider::elevenlabs::transcribe` and `provider::elevenlabs::speak`:
//! the ElevenLabs speech-to-text (Scribe) and text-to-speech endpoints on
//! the router-resolved credential. Voices are addressed by id or by name;
//! names resolve through `GET /v1/voices` once per process and again on a
//! miss.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::terms::{TermLimits, fitting};
use llm_router::speech::SpokenWord;
use llm_router::types::credential::Credential;
use llm_router::types::events::ErrorKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::accents::country;
use crate::answers::{MOST_LIST_BYTES, MOST_SOUND_BYTES, MOST_TRANSCRIPT_BYTES, json};
use crate::errors::classify_bus_error;
use crate::state;
use crate::voices::home_of;

mod synthesis;
pub use synthesis::speak;

pub const DEFAULT_API_URL: &str = "https://api.elevenlabs.io/v1";
/// ElevenLabs answers `scribe_v1`, the default until now, with this one, at
/// its price (their changelog of 2026-11-30).
pub const DEFAULT_TRANSCRIBE_MODEL: &str = "scribe_v3";
pub const DEFAULT_SPEAK_MODEL: &str = "eleven_multilingual_v2";
/// George, one of the premade voices every account has.
pub const DEFAULT_VOICE_ID: &str = "JBFqnCBsd6RMkjVDRZzb";

/// The language of a tag, as ElevenLabs takes it: it refuses `pt-BR` with an
/// HTTP 400 and takes `pt`.
pub(crate) fn language_code(tag: Option<&str>) -> Option<String> {
    tag.and_then(|tag| tag.trim().split(['-', '_']).next())
        .map(str::to_ascii_lowercase)
        .filter(|code| !code.is_empty())
}
/// Scribe accepts files up to 5 GB; the bus does not, and a transcript of
/// this much audio takes minutes.
const MAX_AUDIO_BYTES: usize = 100 * 1024 * 1024;
const TRANSCRIBE_TIMEOUT_SECS: u64 = 280;
const SPEAK_TIMEOUT_SECS: u64 = 110;
/// The voice directory fetch sits on the speak request path.
const VOICES_TIMEOUT_SECS: u64 = 20;
/// Words further apart than this start a new transcript segment.
const SEGMENT_GAP_SECS: f64 = 0.8;

/// The secret inside a resolved credential: the API key, or the OAuth
/// access token for accounts that log in instead.
pub fn secret_of(credential: &Credential) -> &str {
    match credential {
        Credential::ApiKey { key } => key,
        Credential::Oauth { access_token, .. } => access_token,
    }
}

pub fn api_url_or_default(api_url: Option<&str>) -> String {
    api_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(DEFAULT_API_URL)
        .trim_end_matches('/')
        .to_string()
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TranscribeRequest {
    /// Speech-to-text model id; `scribe_v3` when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// The audio, base64. Any common container; `mime` names it.
    pub audio_base64: String,
    /// MIME type of the audio; `audio/wav` when omitted.
    #[serde(default)]
    pub mime: Option<String>,
    /// ISO 639-1 or 639-3 language code, or a BCP-47 tag, of which the
    /// language goes out (`pt-BR` as `pt`); detected when omitted.
    #[serde(default)]
    pub language: Option<String>,
    /// Accepted for the shared contract; Scribe takes no prompt.
    #[serde(default)]
    pub prompt: Option<String>,
    /// Names and terms Scribe listens for. ElevenLabs charges 20% more for a
    /// recording with them. At most 100 of at most 50 characters and 5 words
    /// go out, without `<>{}[]\`; the others are left out.
    #[serde(default)]
    pub terms: Vec<String>,
}

/// Over 100 of them every recording is billed as 20 seconds or more.
const TERMS: TermLimits = TermLimits {
    count: 100,
    chars: 50,
    words: 5,
    refused: REFUSED_IN_TERMS,
};
pub(crate) const REFUSED_IN_TERMS: &[char] = &['<', '>', '{', '}', '[', ']', '\\'];

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_secs: Option<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TranscribeResponse {
    pub model: String,
    pub text: String,
    /// Sentences, cut at punctuation or a pause, with word timings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<TranscriptSegment>,
    /// Language Scribe detected (ISO 639-3, e.g. `eng`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpeakRequest {
    /// Text-to-speech model id; `eleven_multilingual_v2` when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Text to speak. Audio tags such as `[whispers]` are passed on to the
    /// models that read them.
    pub text: String,
    /// Voice id, or the name of a voice on the account; George when omitted.
    #[serde(default)]
    pub voice: Option<String>,
    /// `mp3` (default), `wav`, `pcm16`, `opus` (Ogg with the opus codec; `ogg` is an alias).
    #[serde(default)]
    pub format: Option<String>,
    /// ISO 639-1 language to enforce, or a BCP-47 tag, of which the language
    /// goes out (`pt-BR` as `pt`); ignored by models that pick it from the
    /// text. Its region asks for nothing: `voice_settings.accent` does.
    #[serde(default)]
    pub language: Option<String>,
    /// Speaking-rate multiplier, 0.7 to 1.2; 1.0 is the voice's own pace.
    /// `voice_settings.speed` wins when both are given.
    #[serde(default)]
    pub speed: Option<f64>,
    /// Also return `words`: the words of `text` split on whitespace, each
    /// with its start and end in the audio. Markup interpreted by the
    /// selected model is left out.
    #[serde(default)]
    pub words: Option<bool>,
    /// ElevenLabs voice settings for this request; settings left out keep
    /// ElevenLabs' defaults.
    #[serde(default)]
    pub voice_settings: Option<VoiceSettings>,
}

/// The `voice_settings` ElevenLabs takes on a text-to-speech request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct VoiceSettings {
    /// 0 to 1: lower is more expressive, higher is steadier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stability: Option<f64>,
    /// 0 to 1: how closely the output keeps to the original voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity_boost: Option<f64>,
    /// 0 to 1: style exaggeration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<f64>,
    /// Speaking-rate multiplier, 0.7 to 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_speaker_boost: Option<bool>,
    /// The country to read with, as `pt-BR`: one that
    /// `provider::elevenlabs::accents` lists. A model that reads audio tags is
    /// told it before the text, unless the voice is from there or `language`
    /// is another one; ElevenLabs charges for the tag. Others leave it out. Not
    /// one of ElevenLabs' own settings, and never sent as one.
    #[serde(default, skip_serializing)]
    pub accent: Option<String>,
    // Keep names only, so the handler can return provider/invalid_input
    // before resolving a credential. Never forward an unknown setting.
    #[serde(flatten, skip_serializing)]
    #[schemars(skip)]
    unknown: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

impl VoiceSettings {
    fn validate(&self) -> Result<(), Error> {
        if self
            .speed
            .is_some_and(|speed| !(0.7..=1.2).contains(&speed))
        {
            return Err(Error::Handler(
                "provider/invalid_input: speed must be between 0.7 and 1.2 inclusive".into(),
            ));
        }
        let Some(key) = self.unknown.keys().next() else {
            return Ok(());
        };
        // Show short setting names without copying arbitrary text into errors.
        let name = if !key.is_empty()
            && key.len() <= 32
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            format!(" `{key}`")
        } else {
            String::new()
        };
        Err(Error::Handler(format!(
            "provider/invalid_input: unknown voice setting{name}. Accepted settings are \
             stability, similarity_boost, style, speed, use_speaker_boost and accent"
        )))
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SpeakResponse {
    pub model: String,
    pub audio_base64: String,
    pub mime: String,
    /// The voice id used.
    pub voice: String,
    /// Playing time measured from the audio. If measurement fails, only
    /// requests with `words: true` can fall back to an alignment end.
    /// Omitted when neither is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    /// When `words` was asked for: one entry per word of the text, in
    /// order, times in seconds from the start of the audio. Absent when
    /// no usable alignment is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<SpokenWord>>,
    /// Characters of quota ElevenLabs charged, from its `character-cost`
    /// header. Omitted unless the charge is a nonnegative whole number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters_billed: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct WireWord {
    #[serde(default)]
    text: String,
    #[serde(default)]
    start: Option<f64>,
    #[serde(default)]
    end: Option<f64>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireTranscript {
    #[serde(default)]
    language_code: Option<String>,
    text: String,
    #[serde(default)]
    words: Vec<WireWord>,
}

#[derive(Debug, Deserialize)]
struct WireVoice {
    voice_id: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireVoices {
    #[serde(default)]
    voices: Vec<WireVoice>,
}

/// Where a voice is from, and when it was asked. A voice that is unknown or
/// that the key may not look up is asked again after a while, not on every
/// sentence.
type Homes = HashMap<String, (Instant, Option<String>)>;
const HOME_FRESH: Duration = Duration::from_secs(600);
const MOST_HOMES: usize = 256;

/// Per-process voice directory: name → id, fetched lazily, and the country of
/// the voices that were to speak with an accent.
#[derive(Default)]
pub struct Voices {
    known: Mutex<Vec<(String, String)>>,
    homes: Mutex<Homes>,
}

impl Voices {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    async fn refresh(
        &self,
        http: &reqwest::Client,
        api_url: &str,
        credential: &str,
    ) -> Result<(), Error> {
        let response = http
            .get(format!("{api_url}/voices"))
            .header("xi-api-key", credential)
            .timeout(std::time::Duration::from_secs(VOICES_TIMEOUT_SECS))
            .send()
            .await
            .map_err(|e| Error::Handler(format!("provider/upstream: voices fetch failed: {e}")))?;
        let wire: WireVoices = json(response, MOST_LIST_BYTES, credential).await?;
        let mut known = self.known.lock().await;
        *known = wire
            .voices
            .into_iter()
            .map(|v| (v.name.unwrap_or_default(), v.voice_id))
            .collect();
        Ok(())
    }

    /// Whether the voice `id` is itself from the country of `accent`, so that
    /// nothing has to be asked for. Unknown is no.
    async fn is_from(
        &self,
        http: &reqwest::Client,
        api_url: &str,
        credential: &str,
        id: &str,
        accent: &str,
    ) -> bool {
        let there = |home: &Option<String>| {
            let home = home.as_deref().and_then(country);
            home.is_some() && home == country(accent)
        };
        let known = self.homes.lock().await.get(id).cloned();
        if let Some((_, home)) = known.filter(|(at, _)| at.elapsed() < HOME_FRESH) {
            return there(&home);
        }
        let home = home_of(http, api_url, credential, id).await;
        let home = home.unwrap_or_else(|error| {
            tracing::info!(%error, "nobody says where the voice is from");
            None
        });
        let is = there(&home);
        let mut homes = self.homes.lock().await;
        if homes.len() >= MOST_HOMES {
            homes.clear();
        }
        homes.insert(id.to_string(), (Instant::now(), home));
        is
    }

    async fn lookup(&self, name: &str) -> Option<String> {
        let wanted = name.trim().to_ascii_lowercase();
        self.known
            .lock()
            .await
            .iter()
            .find(|(n, _)| {
                let n = n.to_ascii_lowercase();
                n == wanted || n.split(" - ").next().map(str::trim) == Some(wanted.as_str())
            })
            .map(|(_, id)| id.clone())
    }

    /// A voice id for `voice`: ids pass through, names resolve against the
    /// account's voices (refreshing the directory once on a miss).
    pub async fn resolve(
        &self,
        http: &reqwest::Client,
        api_url: &str,
        credential: &str,
        voice: &str,
    ) -> Result<String, Error> {
        if looks_like_voice_id(voice) {
            return Ok(voice.to_string());
        }
        if let Some(id) = self.lookup(voice).await {
            return Ok(id);
        }
        self.refresh(http, api_url, credential).await?;
        self.lookup(voice).await.ok_or_else(|| {
            Error::Handler(format!(
                "provider/invalid_input: no voice named \"{voice}\" on this ElevenLabs account; \
                 pass a voice id or a name from GET /v1/voices"
            ))
        })
    }
}

/// ElevenLabs voice ids are 20 alphanumeric characters.
fn looks_like_voice_id(value: &str) -> bool {
    value.len() == 20 && value.chars().all(|c| c.is_ascii_alphanumeric())
}

fn extension_for(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or("").trim() {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/webm" | "video/webm" => "webm",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        _ => "wav",
    }
}

/// The ElevenLabs `output_format`, the MIME the caller gets, and whether
/// the raw PCM must be wrapped into a WAV container first.
fn speak_format(format: Option<&str>) -> Result<(&'static str, &'static str, bool), Error> {
    match format
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .unwrap_or("mp3")
    {
        "mp3" => Ok(("mp3_44100_128", "audio/mpeg", false)),
        "wav" => Ok(("pcm_16000", "audio/wav", true)),
        "pcm16" | "pcm" => Ok(("pcm_16000", "audio/pcm", false)),
        "opus" | "ogg" => Ok(("opus_48000_64", "audio/ogg", false)),
        other => Err(Error::Handler(format!(
            "provider/invalid_input: format `{other}` is not one of mp3, wav, pcm16, opus (ogg)"
        ))),
    }
}

/// Letters a slow voice reads in a second.
const LETTERS_A_SECOND: f64 = 12.0;

/// Characters of `text`, those that stand for a syllable or a word counted as
/// the letters they take the time of.
fn letters(text: &str) -> f64 {
    let is_syllable = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}');
    text.chars()
        .map(|c| if is_syllable(c) { 3.0 } else { 1.0 })
        .sum()
}

/// The output format to ask for. An MP3 that may be too long gets half the
/// bytes a second. A text whose sound could not come back is refused before it
/// is paid for, by the time a slow voice takes: a normal one might fit, but
/// asking again is free, and a sound that was paid for and lost is not.
fn fits(
    text: &str,
    output_format: &'static str,
    speed: Option<f64>,
) -> Result<&'static str, Error> {
    let pace = LETTERS_A_SECOND * speed.unwrap_or(1.0);
    let most = |bytes_a_second: f64| MOST_SOUND_BYTES as f64 / bytes_a_second * pace;
    let letters = letters(text);
    let (output_format, most) = match output_format {
        "mp3_44100_128" if letters <= most(16_000.0) => return Ok(output_format),
        "mp3_44100_128" => ("mp3_44100_64", most(8_000.0)),
        "opus_48000_64" => (output_format, most(8_000.0)),
        _ => (output_format, most(32_000.0)),
    };
    if letters <= most {
        return Ok(output_format);
    }
    // Of this text: a sign that stands for a syllable takes longer.
    let most = (text.chars().count() as f64 * most / letters).floor();
    Err(Error::Handler(format!(
        "provider/invalid_input: the text is too long to come back as one sound in this format, \
         {most:.0} characters at most; read it in parts, or ask for opus or mp3"
    )))
}

/// A 16 kHz mono 16-bit WAV around raw little-endian PCM.
pub(crate) fn wav_from_pcm16(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Sentences out of Scribe's word list: cut at sentence punctuation or a
/// pause longer than [`SEGMENT_GAP_SECS`]. Spacing entries join words;
/// audio events (laughter, music) are dropped from the text.
fn segments_from_words(words: &[WireWord]) -> Vec<TranscriptSegment> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut start: Option<f64> = None;
    let mut end: Option<f64> = None;
    let flush = |text: &mut String,
                 start: &mut Option<f64>,
                 end: &mut Option<f64>,
                 out: &mut Vec<TranscriptSegment>| {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(TranscriptSegment {
                text: trimmed.to_string(),
                start_secs: *start,
                end_secs: *end,
            });
        }
        text.clear();
        *start = None;
        *end = None;
    };
    for word in words {
        match word.kind.as_deref() {
            Some("audio_event") => continue,
            Some("spacing") => {
                text.push_str(&word.text);
                continue;
            }
            _ => {}
        }
        if let (Some(prev_end), Some(this_start)) = (end, word.start)
            && this_start - prev_end > SEGMENT_GAP_SECS
        {
            flush(&mut text, &mut start, &mut end, &mut out);
        }
        if start.is_none() {
            start = word.start;
        }
        text.push_str(&word.text);
        end = word.end.or(end);
        if word
            .text
            .trim_end()
            .ends_with(['.', '?', '!', '。', '？', '！'])
        {
            flush(&mut text, &mut start, &mut end, &mut out);
        }
    }
    flush(&mut text, &mut start, &mut end, &mut out);
    out
}

pub(crate) struct Resolved {
    pub(crate) credential: String,
    pub(crate) api_url: String,
}

pub(crate) async fn resolve(iii: &IIIClient, cache: &ScaffoldCache) -> Result<Resolved, Error> {
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = match cache
        .resolve(
            iii,
            crate::PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            if classify_bus_error(&e) == ErrorKind::AuthExpired {
                cache.forget_resolved();
            }
            return Err(e);
        }
    };
    let credential = resolved
        .credential
        .as_ref()
        .map(secret_of)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            Error::Handler(
                "provider/not_configured: no api_key in the llm-router entry for elevenlabs \
                 (set ELEVENLABS_API_KEY or paste the key in Settings)"
                    .into(),
            )
        })?;
    Ok(Resolved {
        credential,
        api_url: api_url_or_default(resolved.api_url.as_deref()),
    })
}

/// A field for each term, as their own clients send the list.
fn with_terms(form: reqwest::multipart::Form, terms: &[String]) -> reqwest::multipart::Form {
    fitting(terms, TERMS)
        .into_iter()
        .fold(form, |form, term| form.text("keyterms", term))
}

async fn write_down(
    http: &reqwest::Client,
    resolved: &Resolved,
    form: reqwest::multipart::Form,
) -> Result<WireTranscript, Error> {
    let response = http
        .post(format!("{}/speech-to-text", resolved.api_url))
        .header("xi-api-key", &resolved.credential)
        .timeout(std::time::Duration::from_secs(TRANSCRIBE_TIMEOUT_SECS))
        .multipart(form)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: {e}")))?;
    json(response, MOST_TRANSCRIPT_BYTES, &resolved.credential).await
}

pub async fn transcribe(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &ScaffoldCache,
    req: TranscribeRequest,
) -> Result<TranscribeResponse, Error> {
    let encoded = req.audio_base64.trim();
    if encoded.len() > MAX_AUDIO_BYTES / 3 * 4 + 4 {
        return Err(Error::Handler(format!(
            "provider/invalid_input: audio_base64 is {} characters, more than a {MAX_AUDIO_BYTES}-byte file encodes to",
            encoded.len()
        )));
    }
    let audio = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| {
            Error::Handler(format!(
                "provider/invalid_input: audio_base64 is not base64: {e}"
            ))
        })?;
    if audio.is_empty() {
        return Err(Error::Handler(
            "provider/invalid_input: audio is empty".into(),
        ));
    }
    if audio.len() > MAX_AUDIO_BYTES {
        return Err(Error::Handler(format!(
            "provider/invalid_input: audio is {} bytes, over the {MAX_AUDIO_BYTES}-byte limit",
            audio.len()
        )));
    }
    let model = req
        .model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_TRANSCRIBE_MODEL.to_string());
    let resolved = resolve(iii, cache).await?;
    let mime = req.mime.unwrap_or_else(|| "audio/wav".to_string());
    let file = reqwest::multipart::Part::bytes(audio)
        .file_name(format!("audio.{}", extension_for(&mime)))
        .mime_str(mime.split(';').next().unwrap_or("audio/wav").trim())
        .map_err(|e| Error::Handler(format!("provider/invalid_input: mime `{mime}`: {e}")))?;
    let mut form = reqwest::multipart::Form::new()
        .part("file", file)
        .text("model_id", model.clone())
        .text("timestamps_granularity", "word")
        .text("diarize", "false")
        .text("tag_audio_events", "false");
    if let Some(language) = language_code(req.language.as_deref()) {
        form = form.text("language_code", language);
    }
    form = with_terms(form, &req.terms);
    let wire = write_down(http, &resolved, form).await?;
    let duration_secs = wire
        .words
        .iter()
        .filter_map(|w| w.end)
        .fold(None, |acc: Option<f64>, e| {
            Some(acc.map_or(e, |a| a.max(e)))
        });
    Ok(TranscribeResponse {
        model,
        text: wire.text.trim().to_string(),
        segments: segments_from_words(&wire.words),
        language: wire.language_code,
        duration_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::synthesis::{SpeakPlan, synthesize};
    use super::*;
    use crate::test_bus::Bus;
    use crate::test_server::{Asked, IN_BUFFERS, Reply, server};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_is_not_followed_so_the_key_stays_home() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::time::{Duration, timeout};

        let elsewhere = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = elsewhere.local_addr().unwrap().port();
        let gateway = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", gateway.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut sock, _) = gateway.accept().await.unwrap();
            let _ = sock.read(&mut [0u8; 4096]).await;
            let answer = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://localhost:{port}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
            let _ = sock.write_all(answer.as_bytes()).await;
        });

        let (voices, http) = (Voices::default(), crate::register::http_client());
        let (outcome, followed) = tokio::join!(
            timeout(
                Duration::from_secs(2),
                voices.refresh(&http, &url, "sk-test")
            ),
            timeout(Duration::from_millis(500), elsewhere.accept()),
        );
        assert!(followed.is_err(), "the redirect target was contacted");
        let err = outcome.expect("answered").expect_err("a redirect fails");
        assert!(err.to_string().contains("HTTP 307"), "{err}");
    }

    async fn at(answer: impl Fn(&Asked) -> Reply + Send + 'static) -> Resolved {
        let (host, _) = server(answer).await;
        Resolved {
            credential: "test-key".into(),
            api_url: format!("{host}/v1"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_recording_goes_with_a_field_for_each_term_that_fits() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let resolved = at(move |asked: &Asked| {
            log.lock().unwrap().push(asked.body.clone());
            (200, r#"{"text":"Acme web","words":[]}"#.to_string()).into()
        })
        .await;
        let (_bus, iii) = Bus::start(&resolved.api_url, Vec::new()).await;
        let (http, cache) = (crate::register::http_client(), ScaffoldCache::new());
        for terms in [
            serde_json::json!(["Acme web", "one two three four five six", "x[0]"]),
            serde_json::json!([]),
        ] {
            let ask = serde_json::json!({ "audio_base64": "UklGRg==", "terms": terms });
            let ask = serde_json::from_value(ask).unwrap();
            transcribe(&iii, &http, &cache, ask).await.unwrap();
        }
        let seen = seen.lock().unwrap();
        let fields = |body: &str| body.matches("name=\"keyterms\"").count();
        assert_eq!((fields(&seen[0]), fields(&seen[1])), (1, 0), "{seen:?}");
        assert!(seen[0].contains("\r\n\r\nAcme web\r\n"), "{}", seen[0]);
    }

    /// What speaking and writing answer there.
    async fn both(resolved: &Resolved) -> [Result<usize, String>; 2] {
        let http = crate::register::http_client();
        let request = serde_json::from_value(serde_json::json!({ "text": "Hi" })).unwrap();
        let plan = SpeakPlan::new(request).unwrap();
        let sound = synthesize(&http, &Voices::default(), resolved, plan).await;
        let words = write_down(&http, resolved, reqwest::multipart::Form::new()).await;
        [
            sound
                .map(|s| {
                    base64::engine::general_purpose::STANDARD
                        .decode(s.audio_base64)
                        .unwrap()
                        .len()
                })
                .map_err(|e| e.to_string()),
            words.map(|w| w.text.len()).map_err(|e| e.to_string()),
        ]
    }

    #[test]
    fn a_text_whose_sound_could_not_come_back_is_refused_before_it_is_paid() {
        let text = |letters: usize| "a".repeat(letters);
        for (format, most) in [("mp3", 73_000), ("wav", 18_000), ("opus", 73_000)] {
            let (output, _, _) = speak_format(Some(format)).unwrap();
            assert!(fits(&text(most), output, None).is_ok(), "{format}");
            let error = fits(&text(most + 1_000), output, None).unwrap_err();
            assert!(error.to_string().contains("too long"), "{error}");
        }
        // Slower, or in signs that stand for syllables, it lasts longer. The
        // limit it names is one that this text has.
        assert!(fits(&text(60_000), "mp3_44100_128", Some(0.7)).is_err());
        let syllables = "\u{8a9e}".repeat(26_000);
        let error = fits(&syllables, "mp3_44100_128", None).unwrap_err();
        assert!(
            error.to_string().contains(" 24641 characters at most"),
            "{error}"
        );
        assert!(fits(&syllables[..24_641 * 3], "mp3_44100_128", None).is_ok());
        // The most that a model takes, 40,000 letters, comes as MP3.
        assert_eq!(
            fits(&text(36_000), "mp3_44100_128", None).unwrap(),
            "mp3_44100_128"
        );
        assert_eq!(
            fits(&text(40_000), "mp3_44100_128", None).unwrap(),
            "mp3_44100_64"
        );
        // What is let through can be carried, in base64 and with room to spare.
        const { assert!(MOST_SOUND_BYTES / 3 * 4 < 63 * 1024 * 1024) };
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_text_too_long_is_refused_by_the_function_and_the_token_is_kept() {
        let (host, log) = server(|asked: &Asked| -> Reply {
            match asked.path.contains("text-to-speech") {
                true => (
                    401,
                    r#"{"detail":{"status":"invalid_api_key"}}"#.to_string(),
                )
                    .into(),
                false => (200, r#"{"voices":[]}"#.to_string()).into(),
            }
        })
        .await;
        let (bus, iii) = Bus::start(&format!("{host}/v1"), Vec::new()).await;
        let (http, cache) = (crate::register::http_client(), ScaffoldCache::new());
        let voices = Voices::default();
        let read = async |letters: usize| {
            let text = "a".repeat(letters);
            let ask = serde_json::from_value(serde_json::json!({ "text": text })).unwrap();
            let read = speak(&iii, &http, &cache, &voices, ask).await;
            read.unwrap_err().to_string()
        };
        assert!(read(80_000).await.contains("too long"));
        assert!(log.lock().unwrap().is_empty(), "nothing is paid for");
        assert!(read(40_000).await.contains("provider/auth_expired"));
        let paths: Vec<String> = log.lock().unwrap().iter().map(|a| a.path.clone()).collect();
        assert!(
            paths
                .iter()
                .all(|p| p.ends_with("output_format=mp3_44100_64")),
            "{paths:?}"
        );
        let request = serde_json::from_value(serde_json::json!({})).unwrap();
        crate::voices::voices(&iii, &http, &cache, request)
            .await
            .unwrap();
        let request = serde_json::from_value(serde_json::json!({})).unwrap();
        crate::check::check(&iii, &http, &cache, request)
            .await
            .unwrap();
        // Each of the two reads the key as it is now. The token is this
        // process's own: with the state down, nothing could read it back.
        assert_eq!(bus.asked("router::provider::resolve"), 3);
        assert_eq!(bus.asked("state::get"), 1);
    }

    #[tokio::test]
    async fn long_answers_that_are_real_arrive_whole() {
        const SOUND: usize = 40 * 1024 * 1024;
        let long = at(|asked: &Asked| {
            if asked.path.contains("speech-to-text") {
                let word = r#"{"text":"palavra","start":1.0,"end":1.4,"type":"word"}"#;
                let words = vec![word; 200_000].join(",");
                let body = format!(r#"{{"text":"palavra","words":[{words}]}}"#);
                (200, body).into()
            } else {
                (200, "audio/mpeg", &vec![0xff_u8; SOUND][..]).into()
            }
        })
        .await;
        assert_eq!(both(&long).await, [Ok(SOUND), Ok(7)]);
    }

    #[tokio::test]
    async fn an_answer_without_a_text_is_not_a_silence() {
        let odd = at(|_| (200, "{}".to_string()).into()).await;
        let [_, words] = both(&odd).await;
        assert!(words.unwrap_err().contains("provider/bad_response"));
    }

    #[tokio::test]
    async fn a_page_is_neither_sound_nor_words() {
        for mime in ["text/html; charset=utf-8", "application/json"] {
            let page = at(move |_| (200, mime, &b"<p>Sign in</p>"[..]).into()).await;
            for answer in both(&page).await {
                let error = answer.unwrap_err();
                assert!(error.contains("provider/bad_response"), "{error}");
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_of_the_plan_is_told_as_one_and_without_the_key() {
        let resolved = at(|asked| {
            let message = format!("{} needs a plan", asked.key);
            let detail = serde_json::json!({ "code": "subscription_required", "message": message });
            (403, serde_json::json!({ "detail": detail }).to_string()).into()
        })
        .await;
        for answer in both(&resolved).await {
            let error = answer.unwrap_err();
            assert!(error.contains("provider/plan_denied"), "{error}");
            assert!(!error.contains("test-key"), "{error}");
        }
    }

    #[tokio::test]
    async fn an_answer_without_an_end_is_left() {
        for status in [200, 500] {
            let taken = Arc::new(AtomicUsize::new(0));
            let counter = taken.clone();
            let resolved = at(move |_| Reply {
                endless: Some(counter.clone()),
                ..(status, "audio/mpeg", &b"{\"text\":\"Hi\"}"[..]).into()
            })
            .await;
            assert!(both(&resolved).await.iter().all(Result::is_err));
            let most = match status {
                200 => MOST_SOUND_BYTES + MOST_TRANSCRIPT_BYTES,
                _ => 0,
            };
            assert!(taken.load(Ordering::Relaxed) < most + IN_BUFFERS);
        }
    }

    fn word(text: &str, start: f64, end: f64) -> WireWord {
        WireWord {
            text: text.into(),
            start: Some(start),
            end: Some(end),
            kind: Some("word".into()),
        }
    }

    fn space() -> WireWord {
        WireWord {
            text: " ".into(),
            start: None,
            end: None,
            kind: Some("spacing".into()),
        }
    }

    #[test]
    fn words_become_sentences_at_punctuation_and_pauses() {
        let words = vec![
            word("Hello", 0.0, 0.4),
            space(),
            word("there.", 0.5, 0.9),
            space(),
            word("Second", 1.0, 1.3),
            space(),
            word("bit", 1.4, 1.6),
            space(),
            word("later", 3.0, 3.4),
        ];
        let segments = segments_from_words(&words);
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].text, "Hello there.");
        assert_eq!(segments[0].start_secs, Some(0.0));
        assert_eq!(segments[0].end_secs, Some(0.9));
        assert_eq!(segments[1].text, "Second bit");
        assert_eq!(segments[2].text, "later");
        assert_eq!(segments[2].start_secs, Some(3.0));
    }

    #[test]
    fn audio_events_are_dropped_from_segments() {
        let words = vec![
            WireWord {
                text: "(laughter)".into(),
                start: Some(0.0),
                end: Some(0.5),
                kind: Some("audio_event".into()),
            },
            word("Hi", 0.6, 0.8),
        ];
        let segments = segments_from_words(&words);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "Hi");
    }

    #[test]
    fn formats_and_voice_ids() {
        assert_eq!(
            speak_format(None).unwrap(),
            ("mp3_44100_128", "audio/mpeg", false)
        );
        assert_eq!(
            speak_format(Some("wav")).unwrap(),
            ("pcm_16000", "audio/wav", true)
        );
        assert_eq!(
            speak_format(Some("opus")).unwrap(),
            ("opus_48000_64", "audio/ogg", false)
        );
        assert_eq!(speak_format(Some("ogg")).unwrap().0, "opus_48000_64");
        assert!(speak_format(Some("aiff")).is_err());
        assert!(looks_like_voice_id("JBFqnCBsd6RMkjVDRZzb"));
        assert!(!looks_like_voice_id("George"));
        assert_eq!(extension_for("audio/webm;codecs=opus"), "webm");
        assert_eq!(api_url_or_default(None), DEFAULT_API_URL);
        assert_eq!(
            api_url_or_default(Some(" https://api.eu.residency.elevenlabs.io/v1/ ")),
            "https://api.eu.residency.elevenlabs.io/v1"
        );
    }

    #[test]
    fn wav_header_describes_the_pcm() {
        let wav = wav_from_pcm16(&[0u8; 32], 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 32);
        assert_eq!(wav.len(), 76);
    }

    #[test]
    fn scribe_reply_parses() {
        let raw = r#"{"language_code":"eng","language_probability":0.98,"text":"Hello there.","words":[{"text":"Hello","start":0.0,"end":0.4,"type":"word"},{"text":" ","type":"spacing"},{"text":"there.","start":0.5,"end":0.9,"type":"word"}]}"#;
        let wire: WireTranscript = serde_json::from_str(raw).unwrap();
        assert_eq!(wire.text, "Hello there.");
        assert_eq!(wire.words.len(), 3);
        assert_eq!(wire.language_code.as_deref(), Some("eng"));
    }
}
