//! The country a text is read with: `pt-BR` and not `pt-PT`.
//!
//! ElevenLabs refuses a region in `language_code`. Its models that read audio
//! tags take the accent as one, before the text; the others have nothing but
//! the voice. `provider::elevenlabs::accents` says which countries have a tag
//! and which models read it, and `speak` puts it there when it is asked to, by
//! `voice_settings.accent`: a region that merely came in `language` is no wish
//! for a tag, which is charged as text on each request.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::alignment::reads_audio_tags;

/// A country, and how a tag names its accent.
const ACCENTS: [(&str, &str); 38] = [
    ("pt-BR", "Brazilian Portuguese"),
    ("pt-PT", "European Portuguese"),
    ("en-US", "American English"),
    ("en-GB", "British English"),
    ("en-AU", "Australian English"),
    ("en-CA", "Canadian English"),
    ("en-IN", "Indian English"),
    ("en-IE", "Irish English"),
    ("en-ZA", "South African English"),
    ("en-NZ", "New Zealand English"),
    ("es-ES", "Castilian Spanish"),
    ("es-MX", "Mexican Spanish"),
    ("es-AR", "Argentinian Spanish"),
    ("es-CO", "Colombian Spanish"),
    ("es-CL", "Chilean Spanish"),
    ("es-PE", "Peruvian Spanish"),
    ("fr-FR", "Parisian French"),
    ("fr-CA", "Canadian French"),
    ("fr-BE", "Belgian French"),
    ("fr-CH", "Swiss French"),
    ("de-DE", "Standard German"),
    ("de-AT", "Austrian German"),
    ("de-CH", "Swiss German"),
    ("zh-CN", "Mainland Mandarin Chinese"),
    ("zh-TW", "Taiwanese Mandarin"),
    ("ar-EG", "Egyptian Arabic"),
    ("ar-SA", "Saudi Arabic"),
    ("ar-MA", "Moroccan Arabic"),
    ("ar-AE", "Emirati Arabic"),
    ("ar-LB", "Lebanese Arabic"),
    ("nl-NL", "Netherlands Dutch"),
    ("nl-BE", "Flemish Dutch"),
    ("it-IT", "Standard Italian"),
    ("it-CH", "Swiss Italian"),
    ("ko-KR", "Seoul Korean"),
    ("ja-JP", "Tokyo Japanese"),
    ("hi-IN", "Standard Hindi"),
    ("ru-RU", "Moscow Russian"),
];

/// What ElevenLabs writes in the `accent` of a voice, for those that name a
/// country of its `language`. "standard" and "latin american" name none.
const LABELS: [(&str, &str, &str); 37] = [
    ("pt", "brazilian", "BR"),
    ("pt", "european", "PT"),
    ("pt", "portuguese", "PT"),
    ("en", "american", "US"),
    ("en", "us", "US"),
    ("en", "british", "GB"),
    ("en", "english", "GB"),
    ("en", "australian", "AU"),
    ("en", "canadian", "CA"),
    ("en", "indian", "IN"),
    ("en", "irish", "IE"),
    ("en", "south african", "ZA"),
    ("en", "new zealand", "NZ"),
    ("es", "peninsular", "ES"),
    ("es", "castilian", "ES"),
    ("es", "mexican", "MX"),
    ("es", "argentine", "AR"),
    ("es", "argentinian", "AR"),
    ("es", "colombian", "CO"),
    ("es", "chilean", "CL"),
    ("es", "peruvian", "PE"),
    ("fr", "parisian", "FR"),
    ("fr", "canadian", "CA"),
    ("fr", "quebec", "CA"),
    ("fr", "belgian", "BE"),
    ("fr", "swiss", "CH"),
    ("de", "austrian", "AT"),
    ("de", "swiss", "CH"),
    ("zh", "beijing mandarin", "CN"),
    ("zh", "taiwan mandarin", "TW"),
    ("ar", "egyptian", "EG"),
    ("ar", "saudi", "SA"),
    ("ar", "moroccan", "MA"),
    ("ar", "lebanese", "LB"),
    ("nl", "flemish", "BE"),
    ("nl", "belgian", "BE"),
    ("it", "swiss", "CH"),
];

/// The language and the country of a BCP-47 tag, as `pt` and `BR`.
pub(crate) fn country(tag: &str) -> Option<(String, String)> {
    let mut parts = tag.trim().split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    let letters = |part: &str| part.chars().all(|c| c.is_ascii_alphabetic());
    let digits = |part: &str| part.chars().all(|c| c.is_ascii_digit());
    let region = parts
        .find(|part| (part.len() == 2 && letters(part)) || (part.len() == 3 && digits(part)))?;
    let named = (2..=3).contains(&language.len()) && letters(&language);
    named.then(|| (language, region.to_ascii_uppercase()))
}

/// The tag that is read before the text, for `accent` (`pt-BR`); none for a
/// country without one here.
pub(crate) fn tag_of(accent: &str) -> Option<String> {
    let (language, region) = country(accent)?;
    let wanted = format!("{language}-{region}");
    let (_, words) = ACCENTS.iter().find(|(tag, _)| *tag == wanted)?;
    Some(format!("[{words} accent]"))
}

/// The country that the labels of a voice name, as `pt-BR`.
pub(crate) fn labelled(language: &str, accent: &str) -> Option<String> {
    let language = language.trim().to_ascii_lowercase();
    let language = language.split(['-', '_']).next()?;
    let accent = accent.trim().to_lowercase().replace(['_', '-'], " ");
    let known = |(of, label, _): &&(&str, &str, &str)| *of == language && *label == accent;
    let (_, _, region) = LABELS.iter().find(known)?;
    Some(format!("{language}-{region}"))
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AccentsRequest {
    /// Text-to-speech models to tell of; none when omitted.
    #[serde(default)]
    pub models: Vec<String>,
}

/// A country whose accent can be asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Accent {
    /// BCP-47: what `voice_settings.accent` of `speak` takes.
    pub tag: String,
    /// How the models are told, in English.
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AccentsResponse {
    /// The countries, those of one language together.
    pub accents: Vec<Accent>,
    /// Of the `models` asked about, those that are told the accent. With the
    /// others the voice alone decides, and `speak` leaves it out.
    pub told: Vec<String>,
}

pub fn accents(req: AccentsRequest) -> AccentsResponse {
    AccentsResponse {
        accents: ACCENTS
            .iter()
            .map(|(tag, words)| Accent {
                tag: tag.to_string(),
                words: words.to_string(),
            })
            .collect(),
        told: req
            .models
            .into_iter()
            .filter(|model| reads_audio_tags(model))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_country_has_its_tag_and_the_others_have_none() {
        let tag = |accent| tag_of(accent);
        assert_eq!(
            tag("pt-BR").as_deref(),
            Some("[Brazilian Portuguese accent]")
        );
        assert_eq!(tag("PT_br"), tag("pt-BR"));
        assert_eq!(
            tag("zh-Hant-TW").as_deref(),
            Some("[Taiwanese Mandarin accent]")
        );
        for none in ["pt", "pt-AO", "tlh-QO", "", "-BR", "pt-"] {
            assert_eq!(tag(none), None, "{none}");
        }
    }

    #[test]
    fn every_country_is_there_once_and_can_be_a_tag() {
        for (at, (tag, words)) in ACCENTS.iter().enumerate() {
            assert!(ACCENTS[..at].iter().all(|(other, _)| other != tag), "{tag}");
            let (language, region) = country(tag).unwrap();
            assert_eq!(format!("{language}-{region}"), *tag);
            assert!(!words.contains(['[', ']']), "{words}");
        }
        for (language, label, region) in LABELS {
            assert_eq!(label, label.to_lowercase());
            assert!(
                tag_of(&format!("{language}-{region}")).is_some(),
                "a voice from {language}-{region} is told from the others"
            );
        }
    }

    #[test]
    fn the_labels_of_a_voice_name_its_country() {
        let from = |language, accent| labelled(language, accent);
        assert_eq!(from("pt", "Brazilian").as_deref(), Some("pt-BR"));
        assert_eq!(from("en", "south_african").as_deref(), Some("en-ZA"));
        assert_eq!(from("fr", "canadian").as_deref(), Some("fr-CA"));
        for (language, accent) in [("pt", "standard"), ("pt", ""), ("en", "brazilian")] {
            assert_eq!(from(language, accent), None, "{language} {accent}");
        }
    }

    #[test]
    fn only_models_that_read_tags_are_told() {
        let models = [
            "eleven_multilingual_v2",
            "eleven_flash_v2_5",
            "eleven_turbo_v2_5",
            "eleven_v3",
            "eleven_v4",
            "eleven_v4_turbo",
        ];
        let answer = accents(AccentsRequest {
            models: models.map(String::from).to_vec(),
        });
        assert_eq!(answer.told, ["eleven_v3", "eleven_v4", "eleven_v4_turbo"]);
        assert_eq!(answer.accents[0].tag, "pt-BR");
        assert!(accents(AccentsRequest::default()).told.is_empty());
    }
}
