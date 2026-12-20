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

/// The candidate `text` is most likely written in, or `None` when the text
/// has no letters to go on or no candidate is a language the detector knows.
pub fn detect<'a>(text: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let known: Vec<(&str, Lang)> = candidates
        .into_iter()
        .filter_map(|tag| lang_of(tag).map(|lang| (tag, lang)))
        .collect();
    match known.as_slice() {
        [] => None,
        [(only, _)] => Some(*only),
        _ => {
            let mut allow: Vec<Lang> = known.iter().map(|(_, lang)| *lang).collect();
            allow.dedup();
            let found = Detector::with_allowlist(allow).detect_lang(text)?;
            known
                .iter()
                .find(|(_, lang)| *lang == found)
                .map(|(tag, _)| *tag)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_among_the_configured_languages() {
        let langs = ["de", "en"];
        assert_eq!(
            detect("The build finished and three tests failed.", langs),
            Some("en")
        );
        assert_eq!(
            detect(
                "Der Build ist fertig und drei Tests sind fehlgeschlagen.",
                langs
            ),
            Some("de")
        );
        assert_eq!(
            detect("Le build est terminé.", ["fr-CA", "en"]),
            Some("fr-CA")
        );
    }

    #[test]
    fn says_nothing_without_letters_or_known_candidates() {
        assert_eq!(detect("1234 5678", ["de", "en"]), None);
        assert_eq!(detect("hello", ["xx", "yy"]), None);
        assert_eq!(detect("hello", ["de"]), Some("de"));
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
