//! Which model writes a language, and which Piper voice reads it.
//!
//! A caller that names a language gets that language or a refusal it can act
//! on: a model that never learned Portuguese answers Portuguese speech with
//! invented English words, and a voice of another language reads it so that
//! nobody understands. Nothing here downloads: the refusal names the model
//! and its size, and the client offers `voice::models::download`.

use serde::Serialize;

use crate::config::{SttBackend, WorkerConfig};
use crate::models::{self, ModelKind, ModelSpec};

/// Whisper weights to use when several are installed, best trade first.
const WHISPER_ORDER: [&str; 5] = [
    "whisper-small",
    "whisper-large-v3-turbo",
    "whisper-medium",
    "whisper-base",
    "whisper-tiny",
];
/// What to offer for the languages Parakeet does not write.
const WHISPER_OFFER: &str = "whisper-small";
/// What to offer for the other languages of the second pass.
const FINAL_OFFER: &str = "parakeet-tdt-0.6b-v3";
const MAX_TAG_CHARS: usize = 35;

/// A model to install, as a refusal names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelOffer {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
}

impl From<&ModelSpec> for ModelOffer {
    fn from(spec: &ModelSpec) -> Self {
        Self {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            size_bytes: spec.size_bytes(),
        }
    }
}

/// Why a language cannot be served. [`Refusal::to_string`] is the error a
/// function answers: one JSON object, so a client reads `code` and offers
/// `model` for download, and an agent still reads the sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    /// `model_missing` when a download solves it, else `language_unsupported`.
    pub code: &'static str,
    pub message: String,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelOffer>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serde_json::to_string(self).unwrap_or_else(|_| self.message.clone()))
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.to_string()
    }
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

fn missing(what: &str, language: &str, spec: &ModelSpec) -> Refusal {
    let model = ModelOffer::from(spec);
    Refusal {
        code: "model_missing",
        message: format!(
            "no installed {what} `{language}`; download {} ({} MB) with voice::models::download \
             {{ \"id\": \"{}\" }}",
            model.name,
            megabytes(model.size_bytes),
            model.id
        ),
        language: language.to_string(),
        model: Some(model),
    }
}

fn unsupported(message: String, language: &str) -> Refusal {
    Refusal {
        code: "language_unsupported",
        message,
        language: language.to_string(),
        model: None,
    }
}

/// The caller's language as a BCP-47 tag (`pt-BR`, `en`), `None` when it
/// names none. An underscore reads as a hyphen; `auto` means none.
pub fn tag(language: Option<&str>) -> Result<Option<String>, String> {
    let tag = language.unwrap_or_default().trim().replace('_', "-");
    if tag.is_empty() || tag.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    let subtags: Vec<&str> = tag.split('-').collect();
    let well_formed = tag.len() <= MAX_TAG_CHARS
        && subtags
            .iter()
            .all(|s| (1..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()))
        && (2..=3).contains(&subtags[0].len())
        && subtags[0].chars().all(|c| c.is_ascii_alphabetic());
    if !well_formed {
        return Err(format!(
            "language must be a BCP-47 tag such as `en` or `pt-BR`, not `{tag}`"
        ));
    }
    Ok(Some(tag))
}

/// `pt` of `pt-BR`, in lower case: what the recognizers know a language by.
pub fn primary(tag: &str) -> String {
    tag.split('-').next().unwrap_or(tag).to_ascii_lowercase()
}

/// How well `languages` answers `tag`: 2 the same tag, 1 the same language.
fn closeness(languages: &[&str], tag: &str) -> u8 {
    if languages.iter().any(|l| l.eq_ignore_ascii_case(tag)) {
        return 2;
    }
    let wanted = primary(tag);
    u8::from(languages.iter().any(|l| primary(l) == wanted))
}

fn whisper_writes(language: &str) -> bool {
    whisper_rs::get_lang_id(&primary(language)).is_some()
}

/// Whether the configured live model produces words of `tag` as they are
/// said.
pub fn has_live_words(cfg: &WorkerConfig, tag: &str) -> bool {
    models::find(&cfg.stt.model).is_some_and(|m| {
        m.kind == ModelKind::StreamingTransducer && closeness(m.languages, tag) > 0
    })
}

/// The configuration that writes `tag`: the configured engine when it knows
/// the language, else another installed model that does.
pub fn writer(cfg: &WorkerConfig, tag: &str) -> Result<WorkerConfig, Refusal> {
    let dir = cfg.models_path();
    writer_among(cfg, tag, |spec| spec.is_installed(&dir))
}

fn writer_among(
    cfg: &WorkerConfig,
    tag: &str,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Result<WorkerConfig, Refusal> {
    const WHAT: &str = "speech model writes";
    match cfg.stt.backend {
        // The service knows its own languages.
        SttBackend::Router | SttBackend::Openai => Ok(cfg.clone()),
        SttBackend::WhisperCpp => {
            if !whisper_writes(tag) {
                return Err(unsupported(format!("Whisper does not write `{tag}`"), tag));
            }
            match models::find(&cfg.stt.whisper_cpp.model) {
                Some(spec) if !installed(spec) => Err(missing(WHAT, tag, spec)),
                // A custom file is checked when it loads.
                _ => Ok(cfg.clone()),
            }
        }
        SttBackend::Local => {
            let writes = |spec: &&ModelSpec| {
                spec.kind == ModelKind::OfflineNemoTransducer && closeness(spec.languages, tag) > 0
            };
            let configured = models::find(&cfg.stt.final_model).filter(writes);
            let second_pass = configured.filter(|spec| installed(spec)).or_else(|| {
                models::catalog()
                    .iter()
                    .filter(writes)
                    .find(|s| installed(s))
            });
            if let Some(spec) = second_pass {
                let mut cfg = cfg.clone();
                cfg.stt.final_model = spec.id.to_string();
                return Ok(cfg);
            }
            if whisper_writes(tag) {
                let preferred = std::iter::once(cfg.stt.whisper_cpp.model.as_str())
                    .chain(WHISPER_ORDER)
                    .filter_map(models::find)
                    .find(|spec| spec.kind == ModelKind::WhisperGgml && installed(spec));
                if let Some(spec) = preferred {
                    let mut cfg = cfg.clone();
                    cfg.stt.backend = SttBackend::WhisperCpp;
                    cfg.stt.whisper_cpp.model = spec.id.to_string();
                    return Ok(cfg);
                }
            }
            let offer = configured
                .or_else(|| models::find(FINAL_OFFER).filter(writes))
                .or_else(|| models::find(WHISPER_OFFER).filter(|_| whisper_writes(tag)));
            Err(match offer {
                Some(spec) => missing(WHAT, tag, spec),
                None => unsupported(format!("no local speech model writes `{tag}`"), tag),
            })
        }
    }
}

/// The configuration whose Piper voice answers `voice` and `language`.
///
/// A catalogue id picks that voice. Without one, `language` keeps the
/// configured voice when it speaks the language and picks an installed one
/// when it does not. Any other name keeps the configured voice, as before
/// Piper had more than one.
pub fn reader(
    cfg: &WorkerConfig,
    voice: Option<&str>,
    language: Option<&str>,
) -> Result<WorkerConfig, Refusal> {
    let dir = cfg.models_path();
    reader_among(cfg, voice, language, |spec| spec.is_installed(&dir))
}

fn reader_among(
    cfg: &WorkerConfig,
    voice: Option<&str>,
    language: Option<&str>,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Result<WorkerConfig, Refusal> {
    const WHAT: &str = "Piper voice reads";
    let with = |spec: &ModelSpec| {
        let mut cfg = cfg.clone();
        cfg.tts.piper.model = spec.id.to_string();
        cfg
    };
    let piper = |id: &str| models::find(id.trim()).filter(|m| m.kind == ModelKind::PiperOnnx);
    if let Some(spec) = voice.and_then(piper) {
        if installed(spec) {
            return Ok(with(spec));
        }
        let language = language.or(spec.languages.first().copied());
        return Err(Refusal {
            message: format!(
                "Piper voice {} is missing; download it ({} MB) with voice::models::download \
                 {{ \"id\": \"{}\" }}",
                spec.name,
                megabytes(spec.size_bytes()),
                spec.id
            ),
            ..missing(WHAT, language.unwrap_or_default(), spec)
        });
    }
    let Some(tag) = language else {
        return Ok(cfg.clone());
    };
    let configured = piper(&cfg.tts.piper.model);
    if configured.is_some_and(|spec| closeness(spec.languages, tag) > 0 && installed(spec)) {
        return Ok(cfg.clone());
    }
    // The nearest tag first, then the catalogue's order.
    let nearest = |only_installed: bool| {
        let voices = models::catalog()
            .iter()
            .filter(|m| m.kind == ModelKind::PiperOnnx);
        let mut best: Option<(&ModelSpec, (u8, bool))> = None;
        for spec in voices {
            let close = closeness(spec.languages, tag);
            if close == 0 || (only_installed && !installed(spec)) {
                continue;
            }
            // Medium voices are the size and speed a phone call wants.
            let rank = (close, spec.id.ends_with("-medium"));
            if best.is_none_or(|(_, held)| rank > held) {
                best = Some((spec, rank));
            }
        }
        best.map(|(spec, _)| spec)
    };
    if let Some(spec) = nearest(true) {
        return Ok(with(spec));
    }
    Err(
        match configured
            .filter(|s| closeness(s.languages, tag) > 0)
            .or_else(|| nearest(false))
        {
            Some(spec) => missing(WHAT, tag, spec),
            None => unsupported(format!("no Piper voice reads `{tag}`"), tag),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> WorkerConfig {
        WorkerConfig::default()
    }

    fn only(ids: &'static [&'static str]) -> impl Fn(&ModelSpec) -> bool {
        move |spec| ids.contains(&spec.id)
    }

    #[test]
    fn tags_are_checked_and_their_language_found() {
        assert_eq!(tag(None).unwrap(), None);
        assert_eq!(tag(Some(" auto ")).unwrap(), None);
        assert_eq!(tag(Some("pt_BR")).unwrap().as_deref(), Some("pt-BR"));
        assert_eq!(primary("pt-BR"), "pt");
        for bad in ["portuguese please", "p", "12", "pt--BR", "en; drop"] {
            assert!(tag(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_live_models_languages_have_live_words() {
        assert!(has_live_words(&cfg(), "en-US"));
        assert!(!has_live_words(&cfg(), "pt-BR"));
    }

    #[test]
    fn an_installed_model_of_the_language_writes_it() {
        let found = writer_among(&cfg(), "pt-BR", only(&["parakeet-tdt-0.6b-v3"])).unwrap();
        assert_eq!(found.stt.final_model, "parakeet-tdt-0.6b-v3");
        assert_eq!(found.stt.backend, SttBackend::Local);

        // The English model on disk does not write Portuguese; Whisper does.
        let found = writer_among(
            &cfg(),
            "pt",
            only(&["parakeet-tdt-0.6b-v2", "whisper-base", "whisper-tiny"]),
        )
        .unwrap();
        assert_eq!(found.stt.backend, SttBackend::WhisperCpp);
        assert_eq!(found.stt.whisper_cpp.model, "whisper-base");
    }

    #[test]
    fn a_missing_model_is_named_with_its_size() {
        let refusal = writer_among(&cfg(), "pt-BR", only(&["parakeet-tdt-0.6b-v2"])).unwrap_err();
        assert_eq!(refusal.code, "model_missing");
        let model = refusal.model.clone().unwrap();
        assert_eq!(model.id, "parakeet-tdt-0.6b-v3");
        assert_eq!(model.size_bytes, 670_576_784);
        let wire: serde_json::Value = serde_json::from_str(&refusal.to_string()).unwrap();
        assert_eq!(wire["code"], "model_missing");
        assert_eq!(wire["model"]["id"], "parakeet-tdt-0.6b-v3");
        assert!(wire["message"].as_str().unwrap().contains("671 MB"));

        // Japanese is not one of Parakeet's languages.
        let refusal = writer_among(&cfg(), "ja", only(&["parakeet-tdt-0.6b-v3"])).unwrap_err();
        assert_eq!(refusal.model.unwrap().id, "whisper-small");
        let refusal = writer_among(&cfg(), "tlh", only(&[])).unwrap_err();
        assert_eq!(refusal.code, "language_unsupported");
        assert!(refusal.model.is_none());
    }

    #[test]
    fn a_service_is_trusted_with_its_languages() {
        let mut cfg = cfg();
        cfg.stt.backend = SttBackend::Router;
        assert!(writer_among(&cfg, "ja", only(&[])).is_ok());
    }

    #[test]
    fn piper_reads_with_the_voice_asked_for() {
        let mut cfg = cfg();
        cfg.tts.piper.model = "piper-en-us-amy-medium".into();
        let both = only(&["piper-en-us-amy-medium", "piper-pt-br-faber-medium"]);
        let model = |cfg: Result<WorkerConfig, Refusal>| cfg.unwrap().tts.piper.model;

        assert_eq!(
            model(reader_among(
                &cfg,
                Some("piper-pt-br-faber-medium"),
                None,
                &both
            )),
            "piper-pt-br-faber-medium"
        );
        assert_eq!(
            model(reader_among(&cfg, None, Some("pt"), &both)),
            "piper-pt-br-faber-medium"
        );
        assert_eq!(
            model(reader_among(&cfg, None, Some("en"), &both)),
            "piper-en-us-amy-medium"
        );
        // A name of another backend's voice keeps the configured one.
        assert_eq!(
            model(reader_among(&cfg, Some("alloy"), None, &both)),
            "piper-en-us-amy-medium"
        );
    }

    #[test]
    fn a_missing_voice_is_named_with_its_size() {
        let refusal =
            reader_among(&cfg(), Some("piper-pt-br-faber-medium"), None, only(&[])).unwrap_err();
        assert_eq!(refusal.code, "model_missing");
        assert_eq!(refusal.language, "pt-BR");
        assert_eq!(refusal.model.unwrap().size_bytes, 63_206_428);

        let refusal = reader_among(
            &cfg(),
            None,
            Some("pt-BR"),
            only(&["piper-en-us-amy-medium"]),
        )
        .unwrap_err();
        assert!(refusal.model.unwrap().id.starts_with("piper-pt-br-"));
        let refusal = reader_among(&cfg(), None, Some("tlh"), only(&[])).unwrap_err();
        assert_eq!(refusal.code, "language_unsupported");
    }
}
