//! `voice::voices::*` — the voices of one option of reading, and how each
//! sounds.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::choices::{Sound, facts, with_address};
use super::{AppState, speak};
use crate::address::{ID as ADDRESS, OPENAI_VOICES, Server};
use crate::choices::{self, Named, Pick, Wish};
use crate::config::WorkerConfig;
use crate::language_choice::{self, closeness, primary};
use crate::memory;
use crate::models::{self, ModelKind};
use crate::problem::Side;
use crate::router;

pub const LIST_ID: &str = "voice::voices::list";
pub const LIST_DESC: &str = "The voices of one option of reading (voice::choices::list), the person's own first, in pages. search \
     looks in the name, the description and the language.";

pub const SAMPLE_ID: &str = "voice::voices::sample";
pub const SAMPLE_DESC: &str = "Say one short sentence with a voice and return its sound and the sentence, for a voice without a sample address. With a \
     service it uses the person's account. Nothing is chosen by it.";

const PAGE: usize = 50;
const MOST: usize = 100;
/// Longest text looked for.
const MAX_SEARCH_CHARS: usize = 100;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// The id of an option of reading.
    pub option: String,
    /// One of its models: the voices it can speak with.
    #[serde(default)]
    pub model: Option<String>,
    /// Only voices that speak it, and those that do not say. With a region, as
    /// `pt-BR`, those from there come first.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    /// next_cursor of the page before.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Voices of one page, 1 to 100; 50 when omitted.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub voices: Vec<VoiceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// The service has more voices than it listed: `search` looks through all
    /// of them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct VoiceEntry {
    /// What voice::choices::set takes.
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    /// The country the voice itself is from, as `pt-BR`. Absent when nobody
    /// says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The person made it.
    pub own: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// It reads now.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
    /// Piper: it is on the engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Piper: what it takes while it reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Absent: there is no way to hear it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<SampleOffer>,
}

/// How to hear a voice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SampleOffer {
    /// Play it from there; nothing is spent. Absent: voice::voices::sample.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Hearing it uses the person's account: `says` goes on the screen first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spends: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
}

impl SampleOffer {
    fn paid(service: &str) -> Self {
        Self {
            url: None,
            spends: true,
            says: Some(format!("Hearing it uses your {service} account.")),
        }
    }
}

pub async fn list(state: &AppState, req: ListRequest) -> Result<ListResponse, String> {
    let limit = req.limit.unwrap_or(PAGE);
    if !(1..=MOST).contains(&limit) {
        return Err(format!("`limit` must be between 1 and {MOST}"));
    }
    let from = match req.cursor.as_deref() {
        None | Some("") => 0,
        Some(cursor) => cursor
            .parse()
            .map_err(|_| "`cursor` must be the next_cursor of the page before")?,
    };
    let search = req.search.as_deref().map(str::trim).unwrap_or_default();
    if search.chars().count() > MAX_SEARCH_CHARS {
        return Err(format!(
            "`search` must be at most {MAX_SEARCH_CHARS} characters"
        ));
    }
    let language = language_choice::tag(req.language.as_deref())?;
    let pick = Pick::parse(req.option.trim()).ok_or(NOT_READING)?;
    let cfg = state.cfg.read().await.clone();
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());

    let mut more = false;
    let mut voices = match &pick {
        Pick::Service(provider) => {
            let wanted = Some(search).filter(|text| !text.is_empty());
            let listed = router::voices(&state.iii, provider, model, wanted).await?;
            state.desk.remember(provider, &listed.0);
            more = listed.1;
            let name = crate::problem::Service::of(provider).name;
            let says = says_from(router::accents(&state.iii, provider, &[]).await.is_some());
            listed
                .0
                .into_iter()
                .map(|v| VoiceEntry {
                    from: says(&v.languages),
                    ..of_a_service(v, &name)
                })
                .collect()
        }
        Pick::Address => {
            let server = Server::of(&cfg, Side::Reading);
            if !server.is_openai() {
                return Err("this server does not list its voices; type the id of one".into());
            }
            OPENAI_VOICES.iter().map(|id| of_openai(id)).collect()
        }
        Pick::Engine(what) if what == choices::PIPER => piper(&cfg),
        Pick::Engine(what) if what == choices::HOST => {
            let voices = state.desk.host_voices().await;
            voices.into_iter().map(of_the_computer).collect()
        }
        Pick::Engine(_) | Pick::Off => return Err(NOT_READING.into()),
    };
    if !matches!(pick, Pick::Service(_)) {
        voices.retain(|voice: &VoiceEntry| found(voice, search));
    }
    if let Some(tag) = &language {
        voices.retain(|voice| speaks(voice, tag));
    }
    let chosen = choices::reading_voice(&cfg, &pick);
    for voice in &mut voices {
        voice.chosen = chosen.as_deref() == Some(voice.id.as_str());
    }
    // Those from the country that was asked for, and the person's own first; the
    // rest in the order it came.
    let there = language.as_deref().and_then(language_choice::with_region);
    voices.sort_by_key(|voice| (there.is_some() && voice.from != there, !voice.own));
    let total = voices.len();
    let voices: Vec<VoiceEntry> = voices.into_iter().skip(from).take(limit).collect();
    let next = from + voices.len();
    Ok(ListResponse {
        next_cursor: (next < total && !voices.is_empty()).then(|| next.to_string()),
        voices,
        more,
    })
}

/// Where a voice is from, by the languages it lists. A provider that knows
/// countries puts its own first; of another only a voice of one country tells.
fn says_from(knows: bool) -> impl Fn(&[String]) -> Option<String> {
    move |languages| {
        let mut countries = languages
            .iter()
            .map(|tag| language_choice::with_region(tag));
        let first = countries.next()??;
        (knows || countries.all(|it| it.as_ref() == Some(&first))).then_some(first)
    }
}

const NOT_READING: &str = "`option` is not an option of reading with voices to list";

fn found(voice: &VoiceEntry, search: &str) -> bool {
    let search = search.to_lowercase();
    let about = voice.about.as_deref().unwrap_or_default();
    let mut texts = [voice.name.as_str(), about]
        .into_iter()
        .chain(voice.languages.iter().map(String::as_str));
    search.is_empty() || texts.any(|text| text.to_lowercase().contains(&search))
}

fn speaks(voice: &VoiceEntry, tag: &str) -> bool {
    let languages: Vec<&str> = voice.languages.iter().map(String::as_str).collect();
    languages.is_empty() || closeness(&languages, tag) > 0
}

fn of_a_service(voice: router::RouterVoice, service: &str) -> VoiceEntry {
    let url = voice.preview_url.filter(|url| url.starts_with("https://"));
    VoiceEntry {
        sample: Some(match url {
            Some(url) => SampleOffer {
                url: Some(url),
                ..SampleOffer::default()
            },
            None => SampleOffer::paid(service),
        }),
        id: voice.id,
        name: voice.name,
        languages: voice.languages,
        gender: voice.gender,
        about: voice.description,
        own: voice.own.unwrap_or_default(),
        category: voice.category,
        ..VoiceEntry::default()
    }
}

fn of_openai(id: &str) -> VoiceEntry {
    let mut name = id.to_string();
    name[..1].make_ascii_uppercase();
    VoiceEntry {
        id: id.to_string(),
        name,
        sample: Some(SampleOffer::paid("OpenAI")),
        ..VoiceEntry::default()
    }
}

fn of_the_computer(voice: crate::host_voices::HostVoice) -> VoiceEntry {
    VoiceEntry {
        id: voice.id,
        name: voice.name,
        from: language_choice::with_region(&voice.language),
        languages: vec![voice.language],
        gender: voice.gender.map(str::to_string),
        sample: Some(SampleOffer::default()),
        ..VoiceEntry::default()
    }
}

fn piper(cfg: &WorkerConfig) -> Vec<VoiceEntry> {
    let dir = cfg.models_path();
    let program = which::which(&cfg.tts.piper.command).is_ok();
    models::catalog()
        .iter()
        .filter(|spec| spec.kind == ModelKind::PiperOnnx)
        .map(|spec| {
            let installed = spec.is_installed(&dir);
            VoiceEntry {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                languages: spec.languages.iter().map(|l| l.to_string()).collect(),
                from: spec
                    .languages
                    .first()
                    .and_then(|tag| language_choice::with_region(tag)),
                installed: Some(installed),
                size_bytes: Some(spec.size_bytes()),
                memory_bytes: memory::taken_by(spec.id),
                sample: (installed && program).then(SampleOffer::default),
                ..VoiceEntry::default()
            }
        })
        .collect()
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SampleRequest {
    /// The id of an option of reading.
    pub option: String,
    /// The id of the voice; empty for the option's own.
    #[serde(default)]
    pub voice: String,
    #[serde(default)]
    pub model: Option<String>,
    /// The language of the sentence; the voice's own, else English, when
    /// omitted. A region in it is the country to read with, whatever was
    /// chosen; without one it is the chosen one's.
    #[serde(default)]
    pub language: Option<String>,
    /// Only for `address`: try a server before it is chosen.
    #[serde(default)]
    pub address: Option<String>,
    /// Only for `address`: secret://NAME or env://NAME, never a key.
    #[serde(default)]
    pub key_ref: Option<String>,
}

/// The sound of a voice, and the sentence it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SampleResponse {
    #[serde(flatten)]
    pub sound: Sound,
    /// What is read, in the language it is read in: for a screen that lights up
    /// the words as they are said.
    pub text: String,
}

pub async fn sample(state: &AppState, req: SampleRequest) -> Result<SampleResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let pick = Pick::parse(req.option.trim()).ok_or(NOT_READING)?;
    let language = language_choice::tag(req.language.as_deref())?;
    if req.option.trim() != ADDRESS && (req.address.is_some() || req.key_ref.is_some()) {
        return Err("`address` and `key_ref` are only for the option `address`".into());
    }
    let facts = facts(state, &cfg).await;
    let choice = choices::option(&cfg, &facts, Side::Reading, &pick).ok_or(NOT_READING)?;
    if choice.kind == choices::Kind::Off {
        return Err(NOT_READING.into());
    }
    if let Some(problem) = choices::refusal(&facts, Side::Reading, &choice) {
        return Err(problem.into());
    }
    let language = language.or_else(|| match &pick {
        // One language each: its own sentence tells more.
        Pick::Engine(what) if what == choices::PIPER => models::find(req.voice.trim())
            .and_then(|spec| spec.languages.first())
            .map(|tag| tag.to_string()),
        Pick::Engine(_) => facts
            .host_voices
            .iter()
            .find(|voice| voice.id == req.voice.trim())
            .map(|voice| voice.language.clone()),
        _ => None,
    });
    let wish = Wish {
        model: req.model.filter(|model| !model.trim().is_empty()),
        voice: Some(Named {
            id: req.voice.trim().to_string(),
            name: String::new(),
        })
        .filter(|voice| !voice.id.is_empty()),
        ..Wish::default()
    };
    // The settings as they would be with it, kept nowhere.
    let mut tried = cfg.to_json();
    choices::apply(&mut tried, &cfg, Side::Reading, &pick, &choice, &wish);
    let tried = WorkerConfig::from_json(&tried)?;
    let tried = with_address(
        &tried,
        Side::Reading,
        req.address.as_deref(),
        req.key_ref.as_deref(),
    )?;
    let own_voice = req.voice.trim().is_empty();
    let text = sentence(language.as_deref());
    // The person hears the country they ask about before they choose it.
    let asked = language.as_deref().and_then(language_choice::with_region);
    let accent =
        asked.or_else(|| language_choice::accent_for(&cfg.tts.accents, language.as_deref()));
    let spoken = speak::say_with(
        state,
        &tried,
        speak::Say {
            text,
            voice: None,
            language: accent.as_deref().or(language.as_deref()),
            // A voice that was named is the one to hear, wherever it is from.
            accent: accent
                .as_deref()
                .filter(|_| own_voice || !matches!(pick, Pick::Engine(_))),
            speed: None,
            rate_wpm: None,
            words: false,
        },
    )
    .await?;
    match (spoken.audio_base64, spoken.mime) {
        (Some(audio_base64), Some(mime)) => Ok(SampleResponse {
            sound: Sound { audio_base64, mime },
            text: text.to_string(),
        }),
        _ => Err("the voice answered no sound".into()),
    }
}

/// One short sentence, so that it costs little and still tells how a voice
/// reads.
fn sentence(tag: Option<&str>) -> &'static str {
    match tag.map(primary).as_deref() {
        Some("pt") => "Olá! É assim que eu leio as respostas para você.",
        Some("es") => "¡Hola! Así te leo las respuestas.",
        Some("fr") => "Bonjour ! Voici comment je vous lis les réponses.",
        Some("de") => "Hallo! So lese ich dir die Antworten vor.",
        Some("it") => "Ciao! Ecco come ti leggo le risposte.",
        Some("nl") => "Hallo! Zo lees ik je de antwoorden voor.",
        Some("pl") => "Cześć! Tak czytam ci odpowiedzi.",
        Some("ru") => "Привет! Вот так я читаю ответы.",
        Some("uk") => "Привіт! Ось так я читаю відповіді.",
        Some("tr") => "Merhaba! Yanıtları sana böyle okuyorum.",
        Some("zh") => "你好！我就是这样为你朗读回答的。",
        Some("ja") => "こんにちは。回答はこのように読み上げます。",
        Some("ko") => "안녕하세요! 답변을 이렇게 읽어 드려요.",
        Some("hi") => "नमस्ते! मैं आपको जवाब ऐसे पढ़कर सुनाऊँगा।",
        Some("ar") => "مرحبًا! هكذا أقرأ لك الإجابات.",
        _ => "Hello! This is how I read the answers to you.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_without_an_address_says_that_hearing_it_costs() {
        let voice = |preview_url: Option<&str>| router::RouterVoice {
            id: "Demo0Voice0Id0000001".into(),
            name: "Mira".into(),
            preview_url: preview_url.map(str::to_string),
            own: Some(true),
            ..router::RouterVoice::default()
        };
        let free = of_a_service(voice(Some("https://example.com/a.mp3")), "ElevenLabs");
        assert_eq!(
            serde_json::to_value(free.sample).unwrap(),
            serde_json::json!({ "url": "https://example.com/a.mp3" })
        );
        for paid in [None, Some("http://example.com/a.mp3")] {
            let paid = of_a_service(voice(paid), "ElevenLabs");
            assert_eq!(
                serde_json::to_value(paid.sample).unwrap(),
                serde_json::json!({ "spends": true, "says": "Hearing it uses your ElevenLabs account." })
            );
        }
    }

    #[test]
    fn a_search_looks_in_the_name_the_words_and_the_language() {
        let voice = VoiceEntry {
            name: "Mira".into(),
            about: Some("Calm, for narration".into()),
            languages: vec!["pt-BR".into()],
            ..VoiceEntry::default()
        };
        for text in ["", "mir", "CALM", "pt"] {
            assert!(found(&voice, text), "{text}");
        }
        assert!(!found(&voice, "milo"));
        assert!(speaks(&voice, "pt-PT") && !speaks(&voice, "en"));
        assert!(speaks(&VoiceEntry::default(), "en"), "it does not say");
    }

    #[test]
    fn a_voice_is_heard_in_its_own_language() {
        assert!(sentence(Some("pt-BR")).starts_with("Olá"));
        assert!(sentence(Some("xx")).starts_with("Hello"));
        assert!(sentence(None).starts_with("Hello"));
    }
}
