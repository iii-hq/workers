//! Which model writes a language, and which Piper voice reads it.
//!
//! A caller that names a language gets that language or a refusal it can act
//! on: a model that never learned Portuguese answers Portuguese speech with
//! invented English words, and a voice of another language reads it so that
//! nobody understands. Nothing here downloads, for a caller without a
//! language either: the refusal names the model and its size, and the client
//! offers `voice::models::download`.

use crate::config::{SttBackend, WorkerConfig};
use crate::host_voices::HostVoice;
use crate::memory;
use crate::models::{self, ModelKind, ModelSpec};
use crate::problem::{ModelOffer, Problem, WayOut};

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

impl From<&ModelSpec> for ModelOffer {
    fn from(spec: &ModelSpec) -> Self {
        Self {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            size_bytes: spec.size_bytes(),
        }
    }
}

/// `Portuguese` of `pt-BR`; a tag nobody here has a name for, as it is.
pub(crate) fn named(tag: &str) -> String {
    let id = whisper_rs::get_lang_id(&primary(tag));
    let Some(name) = id.and_then(whisper_rs::get_lang_str_full) else {
        return tag.to_string();
    };
    let words = name.split(' ').map(|word| {
        let (first, rest) = word.split_at(1);
        first.to_uppercase() + rest
    });
    words.collect::<Vec<_>>().join(" ")
}

/// Where a person with no button for it goes.
const WHERE: &str = "Say yes to it, or choose another, in Voice's setup.";

/// The refusal of `spec`, which is not here, in a sentence for a person: the
/// one who reads it may never have heard of a model. `size_bytes` is in it
/// once, as `memory::said` writes it.
pub(crate) fn missing(language: &str, spec: &ModelSpec) -> Problem {
    let model = ModelOffer::from(spec);
    Problem {
        language: language.to_string(),
        message: format!(
            "{} is not on this engine yet. It takes a download of {}. {WHERE}",
            model.name,
            memory::said(model.size_bytes)
        ),
        size_bytes: Some(model.size_bytes),
        model: Some(model),
        ..Problem::new("model_missing", "", &[WayOut::Download, WayOut::Choose])
    }
}

/// The same when nothing here does what is asked, and `spec` would.
fn nothing_does(what: &str, language: &str, spec: &ModelSpec) -> Problem {
    let mut problem = missing(language, spec);
    problem.message = format!(
        "Nothing on this engine {what} yet. {} would, with a download of {}. {WHERE}",
        spec.name,
        memory::said(spec.size_bytes())
    );
    problem
}

fn unsupported(message: String, language: &str) -> Problem {
    Problem {
        language: language.to_string(),
        ..Problem::new("language_unsupported", message, &[WayOut::Choose])
    }
}

/// Shared spelling for local models and provider routes. Providers may
/// also accept language identifiers outside the local models' tag set.
pub(crate) fn normalized(language: Option<&str>) -> Option<String> {
    let tag = language?.trim();
    (!tag.is_empty() && !tag.eq_ignore_ascii_case("auto")).then(|| tag.replace('_', "-"))
}

/// The caller's language as a BCP-47 tag (`pt-BR`, `en`), `None` when it
/// names none. An underscore reads as a hyphen; `auto` means none.
pub fn tag(language: Option<&str>) -> Result<Option<String>, String> {
    let Some(tag) = normalized(language) else {
        return Ok(None);
    };
    let subtags: Vec<&str> = tag.split('-').collect();
    let well_formed = tag.len() <= MAX_TAG_CHARS
        && subtags
            .iter()
            .all(|s| (1..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()))
        && (2..=3).contains(&subtags[0].len())
        && subtags[0].chars().all(|c| c.is_ascii_alphabetic());
    if !well_formed {
        return Err("`language` must be a BCP-47 tag such as `en` or `pt-BR`".to_string());
    }
    Ok(Some(tag))
}

/// `pt` of `pt-BR`, in lower case: what the recognizers know a language by.
pub fn primary(tag: &str) -> String {
    tag.split('-').next().unwrap_or(tag).to_ascii_lowercase()
}

/// `pt-BR` of `pt_br`, and `zh-TW` of `zh-Hant-TW`: a language and its region.
/// `None` for a tag without one.
pub fn with_region(asked: &str) -> Option<String> {
    let asked = tag(Some(asked)).ok()??;
    let is_region = |part: &&str| {
        let all = |is: fn(&char) -> bool| part.chars().all(|c| is(&c));
        (part.len() == 2 && all(char::is_ascii_alphabetic))
            || (part.len() == 3 && all(char::is_ascii_digit))
    };
    // No region stands behind a variant (`de-1901`) or behind a letter alone
    // (`en-u-ca-gregory`).
    let before = |part: &&str| match part.len() {
        1 | 5.. => false,
        4 => !part.starts_with(|c: char| c.is_ascii_digit()),
        _ => true,
    };
    let mut parts = asked.split('-').skip(1).take_while(before);
    let region = parts.find(is_region)?;
    Some(format!(
        "{}-{}",
        primary(&asked),
        region.to_ascii_uppercase()
    ))
}

/// Most countries a person may choose, one for each language.
const MOST_ACCENTS: usize = 12;

/// The countries as the settings keep them, or why they can't be.
pub fn accents(asked: &[String]) -> Result<Vec<String>, String> {
    if asked.len() > MOST_ACCENTS {
        return Err(format!("at most {MOST_ACCENTS} countries can be chosen"));
    }
    let mut kept: Vec<String> = Vec::with_capacity(asked.len());
    for it in asked {
        let accent = with_region(it)
            .ok_or("each one must be a language with its region, such as `pt-BR`")?;
        if let Some(other) = kept.iter().find(|other| primary(other) == primary(&accent)) {
            return Err(format!(
                "{other} and {accent} are two countries of one language; choose one"
            ));
        }
        kept.push(accent);
    }
    Ok(kept)
}

/// The country that was chosen for `language`, whatever region it came with.
pub fn accent_for(chosen: &[String], language: Option<&str>) -> Option<String> {
    let asked = tag(language).ok()??;
    let of_it = |accent: &&String| primary(accent) == primary(&asked);
    chosen.iter().find(of_it).and_then(|it| with_region(it))
}

/// Voices of macOS that a country doesn't bring: the jokes, those of long ago,
/// and the ones that every language has under the same name. Nobody finds
/// "Albert" where Samantha is.
const NOT_FOR_A_COUNTRY: [&str; 27] = [
    "Albert",
    "Bad News",
    "Bahh",
    "Bells",
    "Boing",
    "Bubbles",
    "Cellos",
    "Good News",
    "Jester",
    "Organ",
    "Superstar",
    "Trinoids",
    "Whisper",
    "Wobble",
    "Zarvox",
    "Fred",
    "Junior",
    "Kathy",
    "Ralph",
    "Eddy",
    "Flo",
    "Grandma",
    "Grandpa",
    "Reed",
    "Rocko",
    "Sandy",
    "Shelley",
];

/// Whether a country may bring `voice` in the place of another.
pub fn is_for_a_country(voice: &HostVoice) -> bool {
    let name = voice.name.split(" (").next().unwrap_or_default().trim();
    !NOT_FOR_A_COUNTRY.contains(&name)
}

/// The voice of the computer that is from `accent`, when the one that is set is
/// not: the best of them, as macOS names those that were downloaded. One that
/// speaks the language stays before another that only does too.
pub fn computers_voice(voices: &[HostVoice], set: &str, accent: &str) -> Option<String> {
    let close = |voice: &HostVoice| closeness(&[voice.language.as_str()], accent);
    let set = voices.iter().find(|voice| voice.id == set.trim());
    let held = set.map_or(0, close);
    let quality = |voice: &&HostVoice| {
        let better = ["(Premium)", "(Enhanced)"];
        better.iter().position(|it| voice.name.contains(it))
    };
    let best = |wanted: u8| {
        let there = voices.iter().filter(|voice| close(voice) == wanted);
        there
            .filter(|voice| is_for_a_country(voice))
            .min_by_key(|voice| quality(voice).unwrap_or(usize::MAX))
    };
    best(2)
        .or_else(|| best(1))
        .filter(|voice| close(voice) > held)
        .map(|voice| voice.id.clone())
}

/// The configuration with a voice of Piper that is on the engine and from
/// `accent`; `None` when none is, or the configured one is from there.
pub fn from_there(cfg: &WorkerConfig, accent: &str) -> Option<WorkerConfig> {
    let dir = cfg.models_path();
    from_there_among(cfg, accent, |spec| spec.is_installed(&dir))
}

fn from_there_among(
    cfg: &WorkerConfig,
    accent: &str,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Option<WorkerConfig> {
    let is = |spec: &&ModelSpec| closeness(spec.languages, accent) == 2 && installed(spec);
    let spec = voice_for(cfg, accent, &installed).filter(is)?;
    let mut cfg = cfg.clone();
    cfg.tts.piper.model = spec.id.to_string();
    Some(cfg)
}

/// How well `languages` answers `tag`: 2 the same tag, 1 the same language.
pub(crate) fn closeness(languages: &[&str], tag: &str) -> u8 {
    if languages.iter().any(|l| l.eq_ignore_ascii_case(tag)) {
        return 2;
    }
    let wanted = primary(tag);
    u8::from(languages.iter().any(|l| primary(l) == wanted))
}

/// What listens and what writes in one dictation.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The live model shows words as they are said.
    pub live: bool,
    /// The configuration whose engine writes the final text: another model
    /// than the configured one when only that one is here, and no second pass
    /// (`stt.final_model` empty) when the live model writes alone.
    pub cfg: WorkerConfig,
}

/// Who writes `language` with what is on disk; a caller without one speaks
/// what the default models know, English.
pub fn plan(cfg: &WorkerConfig, language: Option<&str>) -> Result<Plan, Problem> {
    let dir = cfg.models_path();
    plan_among(cfg, language, &|spec| spec.is_installed(&dir))
}

pub(crate) fn plan_among(
    cfg: &WorkerConfig,
    language: Option<&str>,
    installed: &dyn Fn(&ModelSpec) -> bool,
) -> Result<Plan, Problem> {
    const DETECTOR: &str = "whisper-tiny";
    let local = cfg.stt.backend == SttBackend::Local;
    let live_alone = local && cfg.stt.final_model.trim().is_empty();
    let live = (cfg.stt.live_words && cfg.live_service().is_none() || live_alone)
        && models::find(&cfg.stt.model)
            .is_some_and(|spec| spec.kind == ModelKind::StreamingTransducer && installed(spec))
        && language.is_none_or(|tag| has_live_words(cfg, tag));
    if !matches!(cfg.stt.backend, SttBackend::Local | SttBackend::WhisperCpp) || live && live_alone
    {
        return Ok(Plan {
            live,
            cfg: cfg.clone(),
        });
    }
    let tag = language.unwrap_or("en");
    let writer = writer_among(cfg, tag, installed).and_then(|writer| {
        // The smallest Whisper is here to tell languages apart. It writes what
        // nothing else can, never English in place of a model for it.
        let detector = local
            && writer.stt.backend == SttBackend::WhisperCpp
            && writer.stt.whisper_cpp.model == DETECTOR
            && primary(tag) == "en";
        if detector {
            writer_among(cfg, tag, |spec| spec.id != DETECTOR && installed(spec))
        } else {
            Ok(writer)
        }
    });
    match writer {
        Ok(cfg) => Ok(Plan { live, cfg }),
        Err(_) if live => {
            let mut cfg = cfg.clone();
            cfg.stt.backend = SttBackend::Local;
            cfg.stt.final_model.clear();
            Ok(Plan { live, cfg })
        }
        Err(mut problem) => {
            let nobody_chose = !listening_is_set(cfg)
                && (language.is_none() || plan_among(cfg, None, installed).is_err());
            if let Some(spec) = problem.model.as_ref().filter(|_| nobody_chose) {
                problem.ways_out = vec![WayOut::Choose];
                problem.message = format!(
                    "Nobody writes what you say on this engine yet. Choose who does in Voice's setup: \
                     {}, a download of {}, or another.",
                    spec.name,
                    memory::said(spec.size_bytes)
                );
            }
            Err(problem)
        }
    }
}

/// Somebody said which local model writes: here, in the setup of an older
/// version, or in the settings.
pub(crate) fn listening_is_set(cfg: &WorkerConfig) -> bool {
    cfg.stt.backend != SttBackend::Local
        || cfg.stt.chosen
        || cfg.set_up_as_one()
        || cfg.stt.model != models::DEFAULT_MODEL
        || cfg.stt.final_model != models::DEFAULT_FINAL_MODEL
}

pub(crate) fn whisper_writes(language: &str) -> bool {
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
pub fn writer(cfg: &WorkerConfig, tag: &str) -> Result<WorkerConfig, Problem> {
    let dir = cfg.models_path();
    writer_among(cfg, tag, |spec| spec.is_installed(&dir))
}

pub(crate) fn writer_among(
    cfg: &WorkerConfig,
    tag: &str,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Result<WorkerConfig, Problem> {
    match cfg.stt.backend {
        // The service knows its own languages; nobody writes for `off`.
        SttBackend::Router | SttBackend::Openai | SttBackend::Off => Ok(cfg.clone()),
        SttBackend::WhisperCpp => {
            if !whisper_writes(tag) {
                return Err(unsupported(
                    format!("Whisper does not write {}.", named(tag)),
                    tag,
                ));
            }
            match models::find(&cfg.stt.whisper_cpp.model) {
                Some(spec) if !installed(spec) => Err(missing(tag, spec)),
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
            // The default nobody picked is not what a chooser offers.
            let offer = configured
                .filter(|spec| cfg.stt.chosen || spec.id != models::DEFAULT_FINAL_MODEL)
                .or_else(|| models::find(FINAL_OFFER).filter(writes))
                .or_else(|| models::find(WHISPER_OFFER).filter(|_| whisper_writes(tag)));
            Err(match offer {
                Some(spec) => nothing_does(&format!("writes {}", named(tag)), tag, spec),
                None => unsupported(
                    format!(
                        "No model of the engine writes {}. A service may.",
                        named(tag)
                    ),
                    tag,
                ),
            })
        }
    }
}

/// Where the catalogue begins a language with another, the voice of Piper that
/// the iii app leads with too.
const LEADS: [&str; 3] = [
    "piper-en-us-amy-medium",
    "piper-de-de-thorsten-medium",
    "piper-fr-fr-siwis-medium",
];

/// The voice of Piper for `tag`: one that is there, the nearest tag, the
/// configured one, one that leads, then the catalogue's order.
pub(crate) fn voice_for(
    cfg: &WorkerConfig,
    tag: &str,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Option<&'static ModelSpec> {
    let configured = cfg.tts.piper.model.trim();
    let mut best = None;
    for spec in models::catalog() {
        let close = closeness(spec.languages, tag);
        if close == 0 || spec.kind != ModelKind::PiperOnnx {
            continue;
        }
        let rank = (
            installed(spec),
            close,
            spec.id == configured,
            LEADS.contains(&spec.id),
            // The size and speed a phone call wants.
            spec.id.ends_with("-medium"),
        );
        if best.is_none_or(|(_, held)| rank > held) {
            best = Some((spec, rank));
        }
    }
    best.map(|(spec, _)| spec)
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
) -> Result<WorkerConfig, Problem> {
    let dir = cfg.models_path();
    reader_among(cfg, voice, language, |spec| spec.is_installed(&dir))
}

fn reader_among(
    cfg: &WorkerConfig,
    voice: Option<&str>,
    language: Option<&str>,
    installed: impl Fn(&ModelSpec) -> bool,
) -> Result<WorkerConfig, Problem> {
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
        return Err(missing(language.unwrap_or_default(), spec));
    }
    let Some(tag) = language else {
        return Ok(cfg.clone());
    };
    let configured = piper(&cfg.tts.piper.model);
    if configured.is_some_and(|spec| closeness(spec.languages, tag) > 0 && installed(spec)) {
        return Ok(cfg.clone());
    }
    let nearest = voice_for(cfg, tag, &installed);
    if let Some(spec) = nearest.filter(|spec| installed(spec)) {
        return Ok(with(spec));
    }
    Err(
        match configured
            .filter(|s| closeness(s.languages, tag) > 0)
            .or(nearest)
        {
            Some(spec) => nothing_does(&format!("reads {}", named(tag)), tag, spec),
            None => unsupported(format!("No voice of Piper reads {}.", named(tag)), tag),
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
    fn a_country_is_a_language_with_its_region() {
        for (asked, accent) in [
            ("pt-BR", Some("pt-BR")),
            ("PT_br", Some("pt-BR")),
            ("zh-Hant-TW", Some("zh-TW")),
            ("es-419", Some("es-419")),
            ("en-u-ca-gregory", None),
            ("en-GB-u-ca-gregory", Some("en-GB")),
            ("en-x-us", None),
            ("de-1901-DE", None),
            ("sl-rozaj-SI", None),
            ("de-DE-1901", Some("de-DE")),
            ("pt", None),
            ("zh-Hant", None),
            ("nonsense", None),
            ("", None),
        ] {
            assert_eq!(with_region(asked).as_deref(), accent, "{asked}");
        }
        let kept =
            |asked: &[&str]| accents(&asked.iter().map(|it| it.to_string()).collect::<Vec<_>>());
        assert_eq!(kept(&["pt_br", "en-GB"]).unwrap(), ["pt-BR", "en-GB"]);
        assert!(kept(&[]).unwrap().is_empty());
        assert!(kept(&["pt"]).is_err());
        assert!(
            kept(&["pt-BR", "PT-pt"])
                .unwrap_err()
                .contains("one language")
        );
        let many: Vec<String> = ('a'..='m').map(|c| format!("a{c}-BR")).collect();
        assert!(accents(&many[..12]).is_ok() && accents(&many).is_err());
    }

    #[test]
    fn the_chosen_country_is_that_of_the_text_s_own_language() {
        let chosen = ["pt-BR".to_string(), "en-GB".into()];
        let accent = |language| accent_for(&chosen, language);
        for language in ["pt", "pt-PT", "pt-BR", "PT_pt"] {
            assert_eq!(
                accent(Some(language)).as_deref(),
                Some("pt-BR"),
                "{language}"
            );
        }
        assert_eq!(accent(Some("en")).as_deref(), Some("en-GB"));
        for language in [
            None,
            Some(""),
            Some("auto"),
            Some("es-MX"),
            Some("nonsense"),
        ] {
            assert_eq!(accent(language), None, "{language:?}");
        }
        assert_eq!(accent_for(&[], Some("pt-BR")), None);
    }

    #[test]
    fn the_computer_reads_with_a_voice_from_there() {
        let voice = host_voice;
        let voices = [
            voice("joana", "pt-PT"),
            voice("luciana", "pt-BR"),
            voice("samantha", "en-US"),
        ];
        let reads = |voices: &[HostVoice], set, accent| computers_voice(voices, set, accent);
        assert_eq!(reads(&voices, "", "pt-BR").as_deref(), Some("luciana"));
        assert_eq!(reads(&voices, "joana", "pt-BR").as_deref(), Some("luciana"));
        assert_eq!(reads(&voices, "luciana", "pt-BR"), None);
        // Nobody from there: one that speaks it, but never in place of another.
        assert_eq!(reads(&voices[..1], "", "pt-BR").as_deref(), Some("joana"));
        assert_eq!(reads(&voices[..1], "joana", "pt-BR"), None);
        assert_eq!(reads(&voices, "samantha", "fr-FR"), None);
    }

    fn host_voice(id: &str, language: &str) -> HostVoice {
        HostVoice {
            id: id.into(),
            name: id.into(),
            language: language.into(),
            gender: None,
        }
    }

    /// In the order in which `say -v ?` lists them.
    #[test]
    fn a_country_brings_no_joke_and_the_best_that_was_downloaded() {
        let mut voices = [
            ("Albert", "en-US"),
            ("Bad News", "en-US"),
            ("Eddy (English (US))", "en-US"),
            ("Eddy (Spanish (Mexico))", "es-MX"),
            ("Eddy (Portuguese (Brazil))", "pt-BR"),
            ("Eddy (Finnish (Finland))", "fi-FI"),
            ("Fred", "en-US"),
            ("Luciana (Portuguese (Brazil))", "pt-BR"),
            ("Paulina", "es-MX"),
            ("Samantha (English (US))", "en-US"),
        ]
        .map(|(name, language)| host_voice(name, language))
        .to_vec();
        for (accent, wanted) in [
            ("en-US", "Samantha (English (US))"),
            ("pt-BR", "Luciana (Portuguese (Brazil))"),
            ("es-MX", "Paulina"),
        ] {
            for set in ["", "Joana"] {
                let read = computers_voice(&voices, set, accent);
                assert_eq!(read.as_deref(), Some(wanted), "{accent}");
            }
        }
        // Only one of those is there: whoever was set stays, and one of them too.
        assert_eq!(computers_voice(&voices, "Paulina", "fi-FI"), None);
        let eddy = "Eddy (Portuguese (Brazil))";
        assert_eq!(computers_voice(&voices, eddy, "pt-BR"), None);

        for better in ["Ava (Enhanced)", "Zoe (Premium)"] {
            voices.push(host_voice(better, "en-US"));
            let read = computers_voice(&voices, "", "en-US");
            assert_eq!(read.as_deref(), Some(better));
        }
    }

    #[test]
    fn piper_reads_with_a_voice_from_there_when_one_is_here() {
        let mut cfg = cfg();
        cfg.tts.piper.model = "piper-en-us-amy-medium".into();
        let british = models::catalog()
            .iter()
            .find(|spec| spec.kind == ModelKind::PiperOnnx && spec.languages.contains(&"en-GB"))
            .expect("a British voice in the catalogue");
        let there = from_there_among(&cfg, "en-GB", |spec| spec.id == british.id);
        assert_eq!(there.unwrap().tts.piper.model, british.id);
        assert!(
            from_there_among(&cfg, "en-GB", |spec| spec.id != british.id
                && !spec.languages.contains(&"en-GB"))
            .is_none()
        );
    }

    #[test]
    fn only_the_live_models_languages_have_live_words() {
        assert!(has_live_words(&cfg(), "en-US"));
        assert!(!has_live_words(&cfg(), "pt-BR"));
    }

    #[test]
    fn an_engine_of_today_goes_on_with_what_it_has() {
        let with = |ids: &'static [&'static str], language| {
            let plan = plan_among(&cfg(), language, &only(ids))?;
            let stt = plan.cfg.stt;
            let writer = match stt.backend {
                SttBackend::WhisperCpp => stt.whisper_cpp.model,
                _ => stt.final_model,
            };
            Ok::<_, Problem>((plan.live, writer))
        };
        let all = &[
            "zipformer-en-20m",
            "parakeet-tdt-0.6b-v2",
            "parakeet-tdt-0.6b-v3",
        ];
        for (ids, language, live, writer) in [
            (&all[..], None, true, "parakeet-tdt-0.6b-v2"),
            (&all[..], Some("pt-BR"), false, "parakeet-tdt-0.6b-v3"),
            (&["zipformer-en-20m"], None, true, ""),
            (&["zipformer-en-20m"], Some("en"), true, ""),
            // A model that only tells languages apart does not take over.
            (&["zipformer-en-20m", "whisper-tiny"], None, true, ""),
            (
                &["parakeet-tdt-0.6b-v2"],
                None,
                false,
                "parakeet-tdt-0.6b-v2",
            ),
            (
                &["parakeet-tdt-0.6b-v3"],
                Some("en"),
                false,
                "parakeet-tdt-0.6b-v3",
            ),
            (&["whisper-small"], None, false, "whisper-small"),
            (&["whisper-tiny"], Some("pt"), false, "whisper-tiny"),
        ] {
            let plan = with(ids, language).unwrap();
            assert_eq!(plan, (live, writer.to_string()), "{ids:?} {language:?}");
        }

        // With nothing there nothing comes by itself, in English either.
        for language in [None, Some("en"), Some("pt-BR")] {
            let refusal = with(&[], language).unwrap_err();
            assert_eq!(refusal.code, "model_missing");
            assert_eq!(refusal.model.unwrap().id, "parakeet-tdt-0.6b-v3");
            assert_eq!(refusal.size_bytes, Some(670_576_784));
            assert_eq!(refusal.ways_out, [WayOut::Choose], "nobody chose yet");
        }
        assert_eq!(with(&["whisper-tiny"], None).unwrap_err().language, "en");
        // Somebody dictates in English here: Portuguese is one download away.
        let refusal = with(&["zipformer-en-20m"], Some("pt")).unwrap_err();
        assert_eq!(refusal.ways_out, [WayOut::Download, WayOut::Choose]);
    }

    #[test]
    fn a_service_needs_no_model_and_shows_live_words_only_when_left_on() {
        let live_model = &["zipformer-en-20m"];
        for (backend, live_words, ids, live) in [
            (SttBackend::Router, true, &live_model[..], true),
            (SttBackend::Router, false, &live_model[..], false),
            (SttBackend::Openai, true, &[], false),
        ] {
            let mut cfg = cfg();
            cfg.stt.backend = backend;
            cfg.stt.live_words = live_words;
            let plan = plan_among(&cfg, None, &only(ids)).unwrap();
            assert_eq!((plan.live, plan.cfg.stt.backend), (live, backend));
        }
        // The light model alone is live words: there is nothing to turn off.
        let mut cfg = cfg();
        cfg.stt.final_model.clear();
        cfg.stt.live_words = false;
        let plan = plan_among(
            &cfg,
            None,
            &only(&["zipformer-en-20m", "parakeet-tdt-0.6b-v3"]),
        );
        let plan = plan.unwrap();
        assert!(plan.live && plan.cfg.stt.final_model.is_empty());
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
        assert_eq!(
            wire["message"],
            "Nothing on this engine writes Portuguese yet. Parakeet TDT 0.6B v3 would, with a download of 671 MB. \
             Say yes to it, or choose another, in Voice's setup."
        );
        // Nobody chose yet, and nobody said what to do about it.
        for language in [None, Some("pt-BR")] {
            let refusal = plan_among(&cfg(), language, &only(&[])).unwrap_err();
            assert_eq!(refusal.ways_out, [WayOut::Choose]);
            assert_eq!(
                refusal.message,
                "Nobody writes what you say on this engine yet. Choose who does in Voice's setup: Parakeet TDT 0.6B v3, a download of 671 MB, or another."
            );
        }

        // Japanese is not one of Parakeet's languages.
        let refusal = writer_among(&cfg(), "ja", only(&["parakeet-tdt-0.6b-v3"])).unwrap_err();
        assert_eq!(refusal.model.unwrap().id, "whisper-small");
        assert_eq!(
            (named("pt-BR"), named("ht")),
            ("Portuguese".into(), "Haitian Creole".into())
        );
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
        let model = |cfg: Result<WorkerConfig, Problem>| cfg.unwrap().tts.piper.model;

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
        assert_eq!(refusal.model.unwrap().id, "piper-pt-br-faber-medium");
        let refusal = reader_among(&cfg(), None, Some("en"), only(&[])).unwrap_err();
        assert_eq!(refusal.model.unwrap().id, "piper-en-us-amy-medium");
        let refusal = reader_among(&cfg(), None, Some("tlh"), only(&[])).unwrap_err();
        assert_eq!(refusal.code, "language_unsupported");
    }
}
