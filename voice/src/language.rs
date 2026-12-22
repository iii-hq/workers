//! Which configured language a text is written in, so `voice::speak` can
//! pick that language's preset when the caller does not say. Detection runs
//! on character trigrams (whatlang), restricted to the configured languages,
//! with no model files and no network.

use whatlang::{Detector, Lang};

/// ISO 639-1 codes for every language the detector knows. Keys longer than
/// two letters are matched as ISO 639-3 codes directly.
const ISO_639_1: &[(&str, Lang)] = &[
    ("af", Lang::Afr),
    ("ak", Lang::Aka),
    ("am", Lang::Amh),
    ("ar", Lang::Ara),
    ("az", Lang::Aze),
    ("be", Lang::Bel),
    ("bg", Lang::Bul),
    ("bn", Lang::Ben),
    ("ca", Lang::Cat),
    ("cs", Lang::Ces),
    ("cy", Lang::Cym),
    ("da", Lang::Dan),
    ("de", Lang::Deu),
    ("el", Lang::Ell),
    ("en", Lang::Eng),
    ("eo", Lang::Epo),
    ("es", Lang::Spa),
    ("et", Lang::Est),
    ("fa", Lang::Pes),
    ("fi", Lang::Fin),
    ("fr", Lang::Fra),
    ("gu", Lang::Guj),
    ("he", Lang::Heb),
    ("hi", Lang::Hin),
    ("hr", Lang::Hrv),
    ("hu", Lang::Hun),
    ("hy", Lang::Hye),
    ("id", Lang::Ind),
    ("it", Lang::Ita),
    ("ja", Lang::Jpn),
    ("jv", Lang::Jav),
    ("ka", Lang::Kat),
    ("km", Lang::Khm),
    ("kn", Lang::Kan),
    ("ko", Lang::Kor),
    ("la", Lang::Lat),
    ("lt", Lang::Lit),
    ("lv", Lang::Lav),
    ("mk", Lang::Mkd),
    ("ml", Lang::Mal),
    ("mr", Lang::Mar),
    ("my", Lang::Mya),
    ("nb", Lang::Nob),
    ("ne", Lang::Nep),
    ("nl", Lang::Nld),
    ("no", Lang::Nob),
    ("or", Lang::Ori),
    ("pa", Lang::Pan),
    ("pl", Lang::Pol),
    ("pt", Lang::Por),
    ("ro", Lang::Ron),
    ("ru", Lang::Rus),
    ("si", Lang::Sin),
    ("sk", Lang::Slk),
    ("sl", Lang::Slv),
    ("sn", Lang::Sna),
    ("sr", Lang::Srp),
    ("sv", Lang::Swe),
    ("ta", Lang::Tam),
    ("te", Lang::Tel),
    ("th", Lang::Tha),
    ("tk", Lang::Tuk),
    ("tl", Lang::Tgl),
    ("tr", Lang::Tur),
    ("uk", Lang::Ukr),
    ("ur", Lang::Urd),
    ("uz", Lang::Uzb),
    ("vi", Lang::Vie),
    ("yi", Lang::Yid),
    ("zh", Lang::Cmn),
    ("zu", Lang::Zul),
];

/// The detector's language for a BCP-47 tag, by its primary subtag.
fn lang_of(tag: &str) -> Option<Lang> {
    let primary = tag.split('-').next()?.to_ascii_lowercase();
    ISO_639_1
        .iter()
        .find(|(code, _)| *code == primary)
        .map(|(_, lang)| *lang)
        .or_else(|| Lang::from_code(primary.as_str()))
}

/// What the detector made of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected<'a> {
    pub language: &'a str,
    /// Confidence in the language, never in a regional variant.
    pub reliable: bool,
}

impl<'a> Detected<'a> {
    /// A weak guess yields to any configured default. When the language
    /// is clear, only a default in that language breaks a regional tie.
    pub(crate) fn preferred_tag(self, default: Option<&'a str>) -> &'a str {
        default
            .filter(|tag| !self.reliable || lang_of(tag) == lang_of(self.language))
            .unwrap_or(self.language)
    }
}

/// The candidate `text` is most likely written in, or `None` when the text
/// has no letters to go on or no candidate is a language the detector knows.
/// A lone known candidate is reliable only when no other candidate was omitted.
pub fn detect<'a>(
    text: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<Detected<'a>> {
    if !text.chars().any(char::is_alphabetic) {
        return None;
    }
    let mut count = 0;
    let known: Vec<(&str, Lang)> = candidates
        .into_iter()
        .inspect(|_| count += 1)
        .filter_map(|tag| lang_of(tag).map(|lang| (tag, lang)))
        .collect();
    // A candidate the detector does not know might be the right one, so
    // nothing it picks while one is missing is certain.
    let complete = known.len() == count;
    match known.as_slice() {
        [] => None,
        [(only, _)] => Some(Detected {
            language: only,
            reliable: complete,
        }),
        _ => {
            // Tags such as en-US and en-GB are one detector language.
            // Confidence about English says nothing about which tag to use.
            let mut allow = Vec::new();
            for &(_, lang) in &known {
                if !allow.contains(&lang) {
                    allow.push(lang);
                }
            }
            if allow.len() == 1 {
                return Some(Detected {
                    language: known[0].0,
                    reliable: false,
                });
            }
            let info = Detector::with_allowlist(allow).detect(text)?;
            known
                .iter()
                .find(|(_, lang)| *lang == info.lang())
                .map(|(tag, _)| Detected {
                    language: tag,
                    reliable: complete && info.is_reliable(),
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang<'a>(text: &str, candidates: [&'a str; 2]) -> Option<&'a str> {
        detect(text, candidates).map(|d| d.language)
    }

    #[test]
    fn picks_among_the_configured_languages() {
        let langs = ["de", "en"];
        assert_eq!(
            lang("The build finished and three tests failed.", langs),
            Some("en")
        );
        assert_eq!(
            lang(
                "Der Build ist fertig und drei Tests sind fehlgeschlagen.",
                langs
            ),
            Some("de")
        );
        assert_eq!(
            lang("Le build est terminé, et tout va bien.", ["fr-CA", "en"]),
            Some("fr-CA")
        );
    }

    #[test]
    fn says_nothing_without_letters_or_known_candidates() {
        assert_eq!(detect("1234 5678", ["de", "en"]), None);
        assert_eq!(detect("1234", ["en", "xx"]), None);
        assert_eq!(detect("…", ["en"]), None);
        assert_eq!(detect("hello", ["xx", "yy"]), None);
        assert_eq!(
            detect("hello", ["de"]),
            Some(Detected {
                language: "de",
                reliable: true
            })
        );
    }

    #[test]
    fn a_pick_is_only_a_guess_while_a_candidate_is_unknown() {
        let found = detect("The build finished and three tests failed.", ["en", "xx"]).unwrap();
        assert_eq!(found.language, "en");
        assert!(!found.reliable);
    }

    #[test]
    fn language_detection_cannot_distinguish_regional_variants() {
        assert!(!detect("OK", ["en-GB", "en-US"]).unwrap().reliable);
        let english = Detected {
            language: "en-GB",
            reliable: true,
        };
        assert_eq!(english.preferred_tag(Some("en-US")), "en-US");
        assert_eq!(english.preferred_tag(Some("de")), "en-GB");
        assert_eq!(english.preferred_tag(None), "en-GB");
    }

    #[test]
    fn a_short_text_is_only_a_guess() {
        let guess = detect("OK", ["de", "en"]);
        assert!(guess.is_none_or(|d| !d.reliable), "{guess:?}");
    }

    #[test]
    fn every_two_letter_code_is_unique() {
        let mut codes: Vec<&str> = ISO_639_1.iter().map(|(c, _)| *c).collect();
        codes.sort_unstable();
        let before = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), before);
        assert_eq!(lang_of("deu"), Some(Lang::Deu));
        assert_eq!(lang_of("pt-BR"), Some(Lang::Por));
    }
}
