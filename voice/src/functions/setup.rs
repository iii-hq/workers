//! Detect the language of a short microphone sample with embedded Whisper.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{AppState, catalog};
use crate::piper_program::Program;
use crate::problem::WayOut;
use crate::{audio, language_choice, memory, models, screens, whisper_cpp};

pub const ID: &str = "voice::setup::detect_language";
pub const DESC: &str = "Detect spoken language from a short 16 kHz mono PCM16 sample, with embedded \
                        Whisper tiny. Without that model it refuses with its size, unless download \
                        is true. Leaves settings alone.";

const MODEL: &str = "whisper-tiny";
const SAMPLE_RATE: usize = audio::TARGET_SAMPLE_RATE as usize;
const MAX_SAMPLE_BYTES: usize = 10 * SAMPLE_RATE * size_of::<i16>();

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Request {
    /// Two to ten seconds of little-endian 16 kHz mono PCM16, encoded as base64.
    pub pcm16_base64: String,
    /// The person's yes to downloading Whisper tiny when it is not there.
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Response {
    pub language: String,
    pub model: String,
    /// Whether the program that Piper's voices need is on the worker's computer.
    pub piper_available: bool,
}

pub async fn detect_language(state: &AppState, req: Request) -> Result<Response, String> {
    let mut cfg = state.cfg.read().await.as_ref().clone();
    let cap = MAX_SAMPLE_BYTES.min(cfg.max_audio_bytes);
    let samples = speech_sample(&req.pcm16_base64, cap)?;
    whisper_cpp::check_embedded_cpu()?;

    let model = models::find(MODEL).ok_or("Whisper tiny is missing from the model catalog")?;
    let dir = cfg.models_path();
    if !model.is_installed(&dir) {
        // Whoever else asks brings it with voice::models::download, which has
        // its size in the call.
        if !req.download || !screens::is_calling(&state.iii).await {
            let mut missing = language_choice::missing("auto", model);
            missing.message = format!(
                "Finding out your language takes {}, a download of {}.",
                model.name,
                memory::said(model.size_bytes())
            );
            missing.ways_out = vec![WayOut::Download];
            return Err(missing.into());
        }
        // A step may have given fp the name of a screen.
        state.steps.refuse(ID).await.map_err(|error| match error {
            Error::Handler(why) => why,
            other => other.to_string(),
        })?;
        let progress = catalog::progress_sink(state);
        state.engine.install(model, &cfg, &progress).await?;
    }
    cfg.stt.whisper_cpp.command.clear();
    cfg.stt.whisper_cpp.model = model.id.to_owned();
    let transcript = state
        .engine
        .whisper
        .transcribe(&cfg, samples, Some("auto"))
        .await?;
    let language = transcript
        .detected_language
        .filter(|_| transcript.text.chars().any(char::is_alphanumeric))
        .ok_or("No speech was recognized. Record a sentence and try again.")?;

    let piper_available = tokio::task::spawn_blocking(move || {
        matches!(Program::of(&cfg), Program::Own(_) | Program::Ours(_))
    })
    .await
    .map_err(|err| format!("Could not check for Piper: {err}"))?;
    Ok(Response {
        language,
        model: model.id.to_owned(),
        piper_available,
    })
}

fn speech_sample(encoded: &str, cap: usize) -> Result<Vec<f32>, String> {
    if encoded.trim().len() > cap.div_ceil(3) * 4 {
        return Err("The recording exceeds the audio size limit.".into());
    }
    let samples = audio::decode_pcm16_base64(encoded, cap)?;
    if samples.len() < 2 * SAMPLE_RATE {
        return Err("Record a sentence of at least two seconds.".into());
    }
    if samples
        .iter()
        .filter(|sample| sample.abs() > 0.002)
        .take(SAMPLE_RATE / 10)
        .count()
        < SAMPLE_RATE / 10
    {
        return Err("The recording is too quiet. Speak into the microphone and try again.".into());
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    use super::*;

    #[test]
    fn rejects_silence_before_asking_for_the_detection_model() {
        let silence = STANDARD.encode(vec![0_u8; MAX_SAMPLE_BYTES]);
        assert!(
            speech_sample(&silence, MAX_SAMPLE_BYTES)
                .unwrap_err()
                .contains("too quiet")
        );
    }

    #[test]
    fn rejects_short_and_oversize_samples() {
        let short = STANDARD.encode([100_u8; 32]);
        assert!(
            speech_sample(&short, MAX_SAMPLE_BYTES)
                .unwrap_err()
                .contains("two seconds")
        );
        let oversize = STANDARD.encode(vec![100_u8; MAX_SAMPLE_BYTES + 2]);
        assert!(speech_sample(&oversize, MAX_SAMPLE_BYTES).is_err());
    }
}
