//! The letters of a project's icon: one or two, counted as the console counts
//! them (`ade/web/src/lib/project-monogram.ts`), which shows nothing else. The
//! tests of both read `tests/fixtures/project-letters.json`. The two can differ
//! on what nobody writes, as signs of one script below a letter of another.

use std::sync::LazyLock;

use icu_normalizer::ComposingNormalizerBorrowed;
use regex::Regex;

/// Two letters, each with all its signs, as the console measures a text.
const MAX_UNITS: usize = 32;
/// A sign that ends a consonant, and the consonants of its script that then are
/// a part of the same letter: "क्ष" is one. The console's `INDIC_CONJUNCTS` and
/// `STACKED_CONJUNCT`, and the vowels of Thai and Lao that are two characters
/// once they are normalized.
const JOINS: [&str; 19] = [
    r"\x{094D}\x{200D}?[\x{0915}-\x{0939}\x{0958}-\x{095F}\x{0978}-\x{097F}]",
    r"(?:\x{09CD}\x{200D}?|\x{200D}\x{09CD})[\x{0995}-\x{09B9}\x{09DC}-\x{09DF}\x{09F0}\x{09F1}]",
    r"\x{0A4D}\x{200D}?[\x{0A15}-\x{0A39}\x{0A59}-\x{0A5E}]",
    r"\x{0ACD}\x{200D}?[\x{0A95}-\x{0AB9}\x{0AF9}]",
    r"\x{0B4D}\x{200D}?[\x{0B15}-\x{0B39}\x{0B5C}-\x{0B5F}\x{0B71}]",
    r"\x{0C4D}\x{200D}?[\x{0C15}-\x{0C39}\x{0C58}-\x{0C5A}\x{0C5D}]",
    r"\x{0CCD}\x{200D}?[\x{0C95}-\x{0CB9}\x{0CDD}\x{0CDE}]",
    r"\x{0D4D}[\x{0D15}-\x{0D3A}]",
    r"(?:\x{0DCA}\x{200D}|\x{200D}\x{0DCA})[\x{0D9A}-\x{0DC6}]",
    r"[\x{0E4D}\x{0ECD}][\x{0E32}\x{0EB2}]",
    r"\x{1039}[\x{1000}-\x{1021}]",
    r"\x{17D2}[\x{1780}-\x{17A2}]",
    r"\x{1B44}[\x{1B0B}\x{1B0C}\x{1B13}-\x{1B33}\x{1B45}-\x{1B4C}]",
    r"\x{1BAB}\x{200D}?[\x{1B8A}-\x{1BA0}\x{1BAE}\x{1BAF}\x{1BBB}-\x{1BBD}]",
    r"\x{A9C0}[\x{A989}-\x{A98B}\x{A98F}-\x{A9B2}]",
    r"\x{AAF6}\x{200D}?[\x{AAE0}-\x{AAEA}\x{ABC0}-\x{ABDA}]",
    r"\x{11046}\x{200D}?[\x{11013}-\x{11037}]",
    r"\x{1134D}\x{200D}?[\x{11315}-\x{11339}]",
    r"\x{115BF}\x{200D}?[\x{1158E}-\x{115AE}]",
];
/// Four more, which join only below a letter of their own script.
const JOINS_OF_THEIR_OWN: [(&str, &str); 4] = [
    (
        r"\x{1A20}-\x{1A54}",
        r"\x{1A60}[\x{1A56}\x{1A58}-\x{1A5E}\x{1A62}\x{1A65}-\x{1A6C}\x{1A73}-\x{1A7C}\x{1A7F}\x{200D}]*[\x{1A20}-\x{1A54}]",
    ),
    (
        r"\x{11100}-\x{1114F}",
        r"\x{11133}\x{200D}?[\x{11107}-\x{11126}\x{11144}\x{11147}]",
    ),
    (
        r"\x{11400}-\x{1147F}",
        r"\x{11442}\x{200D}?[\x{1140E}-\x{11434}]",
    ),
    (
        r"\x{11F00}-\x{11F5F}",
        r"\x{11F42}\x{200D}?[\x{11F12}-\x{11F33}]",
    ),
];

static LETTERS: LazyLock<Regex> = LazyLock::new(|| {
    let letter = |first: &str, joins: &str| {
        format!(r"{first}\p{{M}}*(?:(?:{joins})\p{{M}}*)*[\p{{M}}\x{{200C}}\x{{200D}}]*")
    };
    let mut kinds = vec![letter(r"[\p{L}\p{N}]", &JOINS.join("|"))];
    kinds.extend(
        JOINS_OF_THEIR_OWN
            .map(|(block, join)| letter(&format!(r"[{block}&&[\p{{L}}\p{{N}}]]"), join)),
    );
    Regex::new(&format!("^(?:{}){{1,2}}$", kinds.join("|"))).expect("static pattern")
});

/// As the console shows them: "ß" is "SS" there, and so "ßA" three letters.
pub fn is_letters(text: &str) -> bool {
    let text = ComposingNormalizerBorrowed::new_nfkc().normalize(text);
    let text = text.to_uppercase();
    text.encode_utf16().count() <= MAX_UNITS && LETTERS.is_match(&text)
}

#[cfg(test)]
mod tests {
    use super::is_letters;

    /// The console's `project-monogram.test.ts` reads the same cases.
    #[test]
    fn counts_as_the_console_does() {
        let cases = include_str!("../../tests/fixtures/project-letters.json");
        let cases: serde_json::Value = serde_json::from_str(cases).unwrap();
        for (kind, is_one) in [("accepted", true), ("refused", false)] {
            for case in cases[kind].as_array().unwrap() {
                let text = case["text"].as_str().unwrap();
                assert_eq!(is_letters(text), is_one, "{case}");
            }
        }
    }
}
