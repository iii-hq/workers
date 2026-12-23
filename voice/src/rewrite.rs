//! Is a cleaned dictation still what the person said?
//!
//! A model that tidies a dictation may answer it, shorten it or change a word
//! that matters, and nobody asked it to. [`accept`] puts its reply beside the
//! words that were said and explains each difference: a filler, a repeat, a
//! word written right, something the speaker took back. When one stays
//! unexplained the words go as they were said. Portuguese, English and
//! Spanish have their words here; what is right in another language may be
//! refused more often, never the other way round.
//!
//! It compares words, so it does not see all of it: a name in place of one
//! that looks like it, a few words left out of a long text.

use std::collections::HashSet;

/// Longest reasonable rewrite, as a share of the input length.
const MAX_LENGTH_RATIO: f64 = 2.5;
/// The share of a rewrite's words that were said: for the scripts without
/// spaces, whose words are single characters.
const MIN_SAID: f64 = 0.4;
/// With fewer words than this there is nothing to compare a rewrite with: one
/// more or less is another sentence.
pub const FEW_WORDS: usize = 4;
/// One word in so many may be left out without a reason that is seen here.
const WORDS_TO_ONE_LEFT_OUT: usize = 8;
/// What is taken back was said this many words before.
const TAKEN_BACK_WITHIN: usize = 8;
/// Numbers in a row that may be written as one.
const NUMBERS_IN_ONE: usize = 6;
/// Longer than any dictation; the words are compared two by two.
const MOST_WORDS: usize = 3_000;

/// Words that deny, stop or doubt: without one, or with one more, the sentence
/// says another thing. English contractions are opened first.
const DENIALS: &[&str] = &[
    "nao", "nunca", "jamais", "nem", "sem", "no", "not", "never", "nor", "without", "sin",
    "tampouco", "tampoco", "nicht", "kein", "keine", "ohne", "pas", "sans", "non", "senza",
    "ninguem", "nenhum", "nenhuma", "nada", "nadie", "ningun", "ninguno", "ninguna", "nobody",
    "nothing", "none", "neither", "menos", "exceto", "excepto", "except", "pare", "stop", "avoid",
    "evita", "evite", "evitar", "acho", "talvez", "quase", "maybe", "perhaps", "almost", "quizas",
    "quiza", "casi",
];
/// Their opposites: one of a group may stand for another of it.
const NOT_DENIALS: &[&[&str]] = &[
    &[
        "alguem", "alguien", "somebody", "someone", "anybody", "anyone",
    ],
    &[
        "algum", "alguma", "alguns", "algumas", "algun", "alguna", "algunos", "algunas",
    ],
    &["sempre", "siempre", "always"],
];
/// "unstable", "desativa", "disable": without them the word says the contrary.
const TURNS_ROUND: &[&str] = &["des", "dis", "un", "in", "im", "re"];
/// The model's own when nobody said it: who speaks, and another day.
#[rustfmt::skip]
const NEVER_NEW: &[&str] = &[
    "i", "eu", "yo",
    "segunda", "terca", "quarta", "quinta", "sexta", "sabado", "domingo",
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
    "lunes", "martes", "miercoles", "jueves", "viernes",
    // Without "may" and "marco", which are also a verb and a name.
    "janeiro", "fevereiro", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro",
    "novembro", "dezembro", "january", "february", "april", "june", "july", "august", "september",
    "october", "november", "december", "enero", "febrero", "mayo", "junio", "julio",
    "septiembre", "octubre", "noviembre", "diciembre",
    "percent", "second", "seconds", "segundo", "segundos", "minute", "minutes", "hour", "hours",
];
/// Of those, the ones that also take back what was just said.
const TAKES_BACK: &[&str] = &["nao", "no", "not"];
/// Of the words below, those that take back all that was said before.
const STARTS_AGAIN: &[&str] = &[
    "scratch", "forget", "esquece", "esqueca", "olvida", "olvidalo",
];
/// Words that take back what was just said. One that is still in the reply
/// took nothing back.
const CORRECTS: &[&str] = &[
    "nao",
    "no",
    "not",
    "wait",
    "espera",
    "espere",
    "pera",
    "ops",
    "oops",
    "opa",
    "melhor",
    "better",
    "mejor",
    "dizer",
    "digo",
    "mean",
    "meant",
    "actually",
    "verdade",
    "sorry",
    "desculpa",
    "perdao",
    "perdon",
    "scratch",
    "forget",
    "esquece",
    "esqueca",
    "olvida",
    "olvidalo",
    "alias",
    "rather",
    "instead",
    "corrigindo",
    "correction",
    "correccion",
];
/// After one of these a "no" denies.
const BEFORE_A_DENIAL: &[&str] = &[
    "e", "mas", "que", "se", "porque", "eu", "ele", "ela", "eles", "elas", "voce", "voces", "isso",
    "isto", "ainda", "y", "pero", "yo", "el", "ellos", "usted", "todavia", "and", "but", "that",
    "if", "because", "i", "you", "he", "she", "it", "we", "they", "do", "does", "did", "is", "are",
    "was", "were", "can", "could", "will", "would", "should", "must", "has", "have", "had", "am",
    "may", "might",
];
/// The first word of a question.
const ASKS: &[&str] = &[
    "qual", "quais", "quem", "quando", "onde", "quanto", "quanta", "quantos", "quantas", "what",
    "which", "who", "whose", "when", "where", "why", "how", "cual", "cuales", "quien", "cuando",
    "donde", "cuanto", "cuanta", "cuantos", "cuantas", "sera",
];
/// They ask when they come first, and state in another place.
const ASKS_FIRST: &[&str] = &[
    "is", "are", "was", "were", "am", "can", "could", "do", "does", "did", "will", "would",
    "should", "has", "have", "had", "may",
];
/// Fillers, and the words around a correction.
const FILLERS: &[&str] = &[
    "um",
    "uh",
    "uhm",
    "umm",
    "er",
    "erm",
    "ah",
    "eh",
    "ha",
    "hm",
    "hmm",
    "hum",
    "oh",
    "ne",
    "tipo",
    "assim",
    "entao",
    "bom",
    "bem",
    "ai",
    "tá",
    "ta",
    "cara",
    "sabe",
    "olha",
    "ok",
    "okay",
    "so",
    "well",
    "like",
    "know",
    "basically",
    "basicamente",
    "just",
    "really",
    "right",
    "sort",
    "kind",
    "please",
    "este",
    "esta",
    "sea",
    "pues",
    "bueno",
    "vale",
    "entonces",
    "digamos",
    "quer",
    "quero",
    "na",
    "all",
    "tudo",
    "todo",
    "espera",
    "wait",
    "la",
    "ja",
    "now",
];
/// Words that say nothing alone.
const SMALL: &[&str] = &[
    "o", "a", "os", "as", "um", "uma", "uns", "umas", "de", "do", "da", "dos", "das", "em", "no",
    "na", "nos", "nas", "ao", "aos", "e", "ou", "que", "se", "com", "para", "pra", "pro", "pras",
    "pros", "por", "pelo", "pela", "isso", "isto", "esse", "essa", "este", "esta", "ele", "ela",
    "eles", "elas", "eu", "me", "sao", "esta", "estao", "foi", "ser", "the", "an", "and", "or",
    "of", "to", "in", "on", "at", "for", "with", "that", "this", "these", "those", "it", "its",
    "is", "are", "am", "be", "was", "were", "they", "them", "he", "she", "we", "i", "you", "my",
    "as", "by", "from", "if", "then", "there", "do", "does", "did", "will", "would", "have", "has",
    "el", "los", "las", "lo", "un", "unos", "unas", "del", "al", "y", "en", "con", "es", "son",
    "su", "eso", "ese", "esa", "yo", "s", "t", "m", "d", "re", "ll", "ve",
];
/// Said around the items of a list, and written as its numbers.
const ORDER: &[&str] = &[
    "primeiro",
    "segundo",
    "terceiro",
    "quarto",
    "quinto",
    "depois",
    "ultimo",
    "fim",
    "final",
    "finalmente",
    "passo",
    "item",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "next",
    "after",
    "afterwards",
    "last",
    "lastly",
    "finally",
    "step",
    "primero",
    "tercero",
    "cuarto",
    "despues",
    "luego",
    "paso",
];
/// Said with an hour that is written in the afternoon.
const AFTERNOON: &[&str] = &[
    "tarde",
    "noite",
    "noche",
    "pm",
    "p",
    "afternoon",
    "evening",
    "night",
    "tonight",
];

/// Said right after one of the words above, everything before it goes:
/// "actually let me do it".
const LEAVES_IT: &[&str] = &["deixa", "deixe", "deja", "let"];
/// Money, by any of its names: "250 reais" and "R$ 250".
#[rustfmt::skip]
const MONEY: &[&[&str]] = &[
    &["reais", "real"], &["dollars", "dollar", "bucks", "dolares", "dolar"], &["euros", "euro"],
    &["pounds", "pound", "libras", "libra"], &["pesos", "peso"],
];
/// What is measured, and how it is written after a number.
#[rustfmt::skip]
const UNITS: &[(&str, &[&str])] = &[
    ("kb", &["kilobytes"]), ("mb", &["mega", "megas", "megabytes"]),
    ("gb", &["giga", "gigas", "gigabytes", "gigs"]), ("tb", &["tera", "teras", "terabytes"]),
    ("ms", &["milissegundos", "milliseconds", "milisegundos"]),
    ("km", &["quilometros", "kilometros", "kilometers", "kilometres"]),
    ("kg", &["quilos", "quilo", "kilos", "kilo", "kilograms"]),
    ("cm", &["centimetros", "centimeters"]),
];
/// Signs that are said by their names in an address or a path.
const SIGNS: &[(char, &[&str])] = &[
    ('@', &["arroba", "at"]),
    ('.', &["ponto", "punto", "dot", "point"]),
    ('/', &["barra", "slash"]),
    ('-', &["traco", "hifen", "guion", "dash", "hyphen"]),
    ('_', &["underline", "underscore"]),
];

/// Between it and the hour.
const AFTER_AN_HOUR: &[&str] = &["da", "de", "la", "in", "the", "at", "horas", "hours"];

/// Numbers in words. What also means something else is not `sure`.
#[rustfmt::skip]
const NUMBERS: &[(u64, &[&str])] = &[
    (0, &["zero", "cero"]),
    (2, &["dois", "duas", "two"]), (3, &["tres", "three"]), (4, &["quatro", "cuatro", "four"]),
    (5, &["cinco", "five"]), (6, &["seis", "six"]), (7, &["sete", "siete", "seven"]),
    (8, &["oito", "ocho", "eight"]), (9, &["nove", "nueve", "nine"]), (10, &["dez", "diez", "ten"]),
    (11, &["onze", "eleven"]), (12, &["doze", "twelve"]), (13, &["treze", "trece", "thirteen"]),
    (14, &["quatorze", "catorze", "catorce", "fourteen"]), (15, &["quinze", "quince", "fifteen"]),
    (16, &["dezesseis", "dezasseis", "dieciseis", "sixteen"]),
    (17, &["dezessete", "dezassete", "diecisiete", "seventeen"]),
    (18, &["dezoito", "dieciocho", "eighteen"]),
    (19, &["dezenove", "dezanove", "diecinueve", "nineteen"]),
    (20, &["vinte", "veinte", "twenty"]), (30, &["trinta", "treinta", "thirty"]),
    (40, &["quarenta", "cuarenta", "forty"]), (50, &["cinquenta", "cincuenta", "fifty"]),
    (60, &["sessenta", "sesenta", "sixty"]), (70, &["setenta", "seventy"]),
    (80, &["oitenta", "ochenta", "eighty"]), (90, &["noventa", "ninety"]),
    (100, &["cem", "cento", "cien", "ciento"]), (200, &["duzentos", "duzentas", "doscientos"]),
    (300, &["trezentos", "trezentas", "trescientos"]),
    (400, &["quatrocentos", "quatrocentas", "cuatrocientos"]),
    (500, &["quinhentos", "quinhentas", "quinientos"]),
    (600, &["seiscentos", "seiscentas", "seiscientos"]),
    (700, &["setecentos", "setecentas", "setecientos"]),
    (800, &["oitocentos", "oitocentas", "ochocientos"]),
    (900, &["novecentos", "novecentas", "novecientos"]),
];
#[rustfmt::skip]
const NOT_SURE: &[(u64, &[&str])] = &[
    (0, &["oh"]), (1, &["um", "uma", "un", "una", "uno", "one", "a", "primeiro", "primeira", "primero", "primera", "first"]),
    (2, &["dos", "segundo", "segunda", "second"]), (3, &["terceiro", "terceira", "tercero", "tercera", "third"]),
    (4, &["quarto", "quarta", "cuarto", "cuarta", "fourth"]), (5, &["quinto", "quinta", "fifth"]),
    (6, &["sexto", "sexta", "sixth", "meia"]), (7, &["setimo", "septimo", "seventh"]),
    (8, &["oitavo", "octavo", "eighth"]), (9, &["nono", "noveno", "ninth"]),
    (10, &["decimo", "tenth"]), (11, &["once"]), (12, &["doce", "noon", "meio", "mediodia"]),
    (15, &["quarter", "cuarto", "quarto"]), (24, &["midnight", "medianoche"]),
    (5, &["meio", "meia", "half", "medio", "media"]),
    (30, &["meia", "half", "media"]), (45, &["quarter"]),
    // "23/12", for the 23rd of December.
    (1, &["janeiro", "enero", "january"]), (2, &["fevereiro", "febrero", "february"]),
    (3, &["marco", "marzo", "march"]), (4, &["abril", "april"]), (5, &["maio", "mayo", "may"]),
    (6, &["junho", "junio", "june"]), (7, &["julho", "julio", "july"]), (8, &["agosto", "august"]),
    (9, &["setembro", "septiembre", "september"]), (10, &["outubro", "octubre", "october"]),
    (11, &["novembro", "noviembre", "november"]), (12, &["dezembro", "diciembre", "december"]),
];
const TIMES: &[(u64, &[&str])] = &[
    (100, &["hundred"]),
    (1_000, &["mil", "thousand"]),
    (
        1_000_000,
        &["milhao", "milhoes", "million", "millon", "millones"],
    ),
];

/// `cleaned` when every difference from `raw` has a reason. `hints` may stand
/// for words that were misheard.
pub fn accept(raw: &str, cleaned: &str, hints: &[String]) -> Option<String> {
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    let ratio = cleaned.chars().count() as f64 / raw.chars().count().max(1) as f64;
    let said = words(&spoken(raw));
    let (text, markers) = without_markers(cleaned);
    let kept = words(&spoken(&text));
    if ratio > MAX_LENGTH_RATIO
        || said.len() < FEW_WORDS
        || said.len().max(kept.len()) > MOST_WORDS
        || !share_is_enough(&said, &kept, hints)
    {
        return None;
    }
    let (there, was_said) = in_order(&said, &kept);
    let taken_back = taken_back(&said, &there);
    let stands = |at: usize| !there[at] && !taken_back[at] && !is_again(&said, at);
    let lost: Vec<&str> = (0..said.len())
        .filter(|at| stands(*at) && !kept.contains(&said[*at]))
        .map(|at| said[at].as_str())
        .collect();
    let new: Vec<&str> = (0..kept.len())
        .filter(|at| !was_said[*at] && !said.contains(&kept[*at]))
        .map(|at| kept[at].as_str())
        .collect();
    // "Copy it before you delete it", said the other way round. With something
    // taken back a word may rightly come from there.
    let changed_order = !taken_back.contains(&true)
        && (0..kept.len()).any(|at| {
            let word = kept[at].as_str();
            !was_said[at]
                && said.contains(&kept[at])
                && !is(word, &[SMALL, FILLERS, ORDER])
                && !is(word, MONEY)
                && number_words(word).is_empty()
                && !word.contains(|c: char| c.is_ascii_digit())
        });
    if says_the_contrary(&said, &kept, &lost, &new)
        || changed_order
        || lost.iter().any(|word| is(word, &[ASKS]))
        || !taken_back[0] && asks_no_more(&said[0], &kept[0], cleaned)
        || !numbers_hold(&said, &kept, markers, &taken_back)
        || !code_holds(raw, cleaned, &taken_back)
    {
        return None;
    }

    // What was said and is not there.
    let has_a_sign = |word: &str| {
        let mut signs = SIGNS.iter().filter(|(_, names)| names.contains(&word));
        signs.any(|(sign, _)| is_within_a_word(*sign, cleaned))
    };
    let explained = |word: &str| {
        is(word, &[SMALL, FILLERS])
            || markers > 0 && is(word, &[ORDER])
            || new.iter().any(|new| alike(new, word))
            || !number_words(word).is_empty()
            || has_a_sign(word)
    };
    let hinted: HashSet<String> = hints.iter().flat_map(|hint| words(hint)).collect();
    // One that was heard as something else has nothing in common with it.
    let misheard = new.iter().filter(|word| hinted.contains(**word)).count();
    let left_out = lost.iter().filter(|word| !explained(word)).count();
    if left_out > misheard + said.len() / WORDS_TO_ONE_LEFT_OUT {
        return None;
    }

    // What is there and was not said.
    let explained = |word: &str| {
        is(word, &[SMALL])
            || hinted.contains(word)
            || !number_words(word).is_empty()
            || word.chars().any(|c| c.is_ascii_digit())
            || is_a_sign(word)
            || is_the_same(word, &lost)
            || (0..said.len()).any(|at| !there[at] && alike(word, &said[at]))
    };
    let is_said = new.iter().all(|word| explained(word));
    is_said.then(|| cleaned.to_string())
}

/// A text with its signs as they are said: "R$ 250,00" is "reais 250", and
/// "9:00" says no more than "9".
fn spoken(text: &str) -> String {
    let mut spoken = text.to_lowercase();
    for (sign, word) in [
        ("r$", " reais "),
        ("us$", " dollars "),
        ("$", " dollars "),
        ("€", " euros "),
        ("£", " pounds "),
        ("%", " percent "),
        ("por cento", "percent"),
        ("por ciento", "percent"),
        ("per cent", "percent"),
        ("pour cent", "percent"),
        (":00", " "),
        ("h00", "h "),
        // "Para" alone is "for", and "deixa" is "let".
        ("para de ", "pare de "),
        ("deixa de ", "pare de "),
        ("deixe de ", "pare de "),
        ("deja de ", "pare de "),
    ] {
        spoken = spoken.replace(sign, word);
    }
    without_cents(&spoken)
}

/// "250,00" is "250".
fn without_cents(text: &str) -> String {
    let mut parts = text.split_inclusive([',', '.']).peekable();
    let mut whole = String::with_capacity(text.len());
    let mut cents = false;
    while let Some(part) = parts.next() {
        let after = part.strip_prefix("00").filter(|_| cents);
        let is_cents = after.is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric()));
        whole.push_str(if is_cents { &part[2..] } else { part });
        let digits = part.trim_end_matches([',', '.']);
        cents = parts.peek().is_some() && digits.ends_with(|c: char| c.is_ascii_digit());
    }
    whole
}

/// Which of the words that were said the speaker took back.
fn taken_back(said: &[String], there: &[bool]) -> Vec<bool> {
    let denies = |at: usize| {
        let word = said[at].as_str();
        // The word before, past others that take back: "no not Ana".
        let before = (0..at)
            .rev()
            .map(|i| said[i].as_str())
            .find(|word| !TAKES_BACK.contains(word));
        DENIALS.contains(&word)
            && (!TAKES_BACK.contains(&word)
                || before.is_none_or(|word| BEFORE_A_DENIAL.contains(&word)))
    };
    let mut taken = vec![false; said.len()];
    // "No no I meant": it answers what was said before the dictation.
    let first = said.iter().position(|word| !is(word, &[SMALL, TAKES_BACK]));
    if let Some(first) = first.filter(|at| !there[*at] && is(&said[*at], &[CORRECTS])) {
        taken[..=first].fill(true);
    }
    for at in 0..said.len() {
        if there[at] || !CORRECTS.contains(&said[at].as_str()) || denies(at) {
            continue;
        }
        let leaves = said.get(at + 1).is_some_and(|next| is(next, &[LEAVES_IT]));
        let from = match leaves || is(&said[at], &[STARTS_AGAIN]) {
            true => 0,
            false => at.saturating_sub(TAKEN_BACK_WITHIN),
        };
        let something = (from..at)
            .any(|i| !there[i] && !is(&said[i], &[SMALL, FILLERS, CORRECTS]) && !is_again(said, i));
        if something {
            taken[from..=at].fill(true);
        }
    }
    taken
}

/// A "no" that came or went, "nobody" for "somebody", "enable" for "disable".
fn says_the_contrary(said: &[String], kept: &[String], lost: &[&str], new: &[&str]) -> bool {
    let has = |words: &[String], group: &[&str]| words.iter().any(|word| is(word, &[group]));
    let without = |words: &[&str], other: &[String]| {
        words.iter().any(|word| {
            is(word, &[DENIALS])
                || NOT_DENIALS
                    .iter()
                    .any(|group| group.contains(word) && !has(other, group))
        })
    };
    let round = |a: &str, b: &str| {
        TURNS_ROUND.iter().any(|turns| {
            let rest = a.strip_prefix(turns).filter(|rest| rest.len() > 2);
            // "Disable" and "enable", "increase" and "decrease".
            rest.is_some_and(|rest| {
                b == rest
                    || ["en", "de"]
                        .iter()
                        .any(|to| b.strip_prefix(to) == Some(rest))
            })
        })
    };
    without(lost, kept)
        || without(new, said)
        || new.iter().any(|new| {
            is(new, &[NEVER_NEW]) || lost.iter().any(|lost| round(new, lost) || round(lost, new))
        })
}

/// "Is the server down" is a statement now.
fn asks_no_more(said: &str, kept: &str, cleaned: &str) -> bool {
    is(said, &[ASKS_FIRST]) && kept != said && !cleaned.contains('?')
}

/// `sign` between two letters or digits: "norte.com".
fn is_within_a_word(sign: char, text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(3)
        .any(|c| c[1] == sign && c[0].is_alphanumeric() && c[2].is_alphanumeric())
}

/// "GB" for gigas, "R$" for reais.
fn is_the_same(new: &str, lost: &[&str]) -> bool {
    let units = UNITS.iter().filter(|(short, _)| *short == new);
    let mut names = units
        .map(|(_, names)| *names)
        .chain(MONEY.iter().filter(|names| names.contains(&new)).copied());
    names.any(|names| lost.iter().any(|lost| names.contains(lost)))
}

fn is(word: &str, lists: &[&[&str]]) -> bool {
    lists.iter().any(|list| list.contains(&word))
}

/// Paths, flags and identifiers that were not taken back are there as they
/// were.
fn code_holds(raw: &str, cleaned: &str, taken_back: &[bool]) -> bool {
    let cleaned = cleaned.replace('`', "").to_lowercase();
    let mut end = 0;
    raw.split_whitespace().all(|token| {
        end += raw[end..].find(token).unwrap_or(0) + token.len();
        let bare = token.trim_matches(|c: char| !c.is_alphanumeric() && !"-_/~@".contains(c));
        let is_code = bare.contains(|c: char| c.is_alphabetic())
            && (bare.starts_with('-') || bare.contains(|c: char| "_/\\@.=".contains(c)));
        if !is_code || cleaned.contains(&bare.to_lowercase()) {
            return true;
        }
        let last = words(&spoken(&raw[..end])).len().saturating_sub(1);
        taken_back.get(last) == Some(&true)
    })
}

/// Said twice in a row: "the the page", "não não".
fn is_again(said: &[String], at: usize) -> bool {
    said.get(at + 1) == Some(&said[at])
}

fn share_is_enough(said: &[String], kept: &[String], hints: &[String]) -> bool {
    let mut known: HashSet<&str> = said.iter().map(String::as_str).collect();
    let hinted: Vec<String> = hints.iter().flat_map(|hint| words(hint)).collect();
    known.extend(hinted.iter().map(String::as_str));
    let found = kept.iter().filter(|word| known.contains(word.as_str()));
    found.count() as f64 >= MIN_SAID * kept.len() as f64
}

/// The text without the numbers of its lists, and how many there were.
fn without_markers(text: &str) -> (String, usize) {
    let mut markers = 0;
    let lines = text.lines().map(|line| {
        let body = line.trim_start();
        let digits = body.trim_start_matches(|c: char| c.is_ascii_digit());
        match digits.strip_prefix(". ") {
            Some(rest) if digits.len() < body.len() && body.len() - digits.len() <= 2 => {
                markers += 1;
                rest
            }
            _ => line,
        }
    });
    (lines.collect::<Vec<_>>().join("\n"), markers)
}

/// The words of a text, in lower case and without accents, so that a fixed
/// spelling is the same word. A script without spaces gives its characters.
pub fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        let alone = is_a_sign_char(c);
        if c.is_alphanumeric() && !alone {
            word.push(without_accent(c));
            continue;
        }
        if matches!(c, '\'' | '’') && word.ends_with('n') {
            // "don't" is a "do" and a "not".
            word.push('\'');
            continue;
        }
        push(&mut words, &mut word);
        if alone {
            words.push(c.to_string());
        }
    }
    push(&mut words, &mut word);
    words
}

fn push(words: &mut Vec<String>, word: &mut String) {
    let whole = std::mem::take(word);
    let whole = whole.trim_end_matches('\'');
    if whole.is_empty() {
        return;
    }
    let bare = whole.replace('\'', "");
    let opened = match bare.as_str() {
        "cannot" | "cant" => Some("can"),
        "wont" => Some("will"),
        "dont" | "doesnt" | "didnt" | "isnt" | "arent" | "wasnt" | "werent" | "couldnt"
        | "wouldnt" | "shouldnt" | "hasnt" | "havent" | "hadnt" | "mustnt" | "aint" => {
            Some(bare.trim_end_matches("nt"))
        }
        _ => None,
    };
    match opened {
        Some(verb) => words.extend([verb.to_string(), "not".to_string()]),
        None => words.extend(
            whole
                .split('\'')
                .filter(|part| !part.is_empty())
                .map(String::from),
        ),
    }
}

/// Han, kana and Thai.
fn is_a_sign_char(c: char) -> bool {
    matches!(c as u32, 0x0E00..=0x0E7F | 0x3040..=0x30FF | 0x3400..=0x9FFF)
}

fn is_a_sign(word: &str) -> bool {
    word.chars().all(is_a_sign_char)
}

fn without_accent(c: char) -> char {
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        _ => c,
    }
}

/// How long the longest text in both is, by lines of the usual table.
fn common<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Vec<u16>> {
    let mut table = vec![vec![0_u16; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

/// Which words of each are in the other, in the same order. Of what was said
/// twice the last counts: it is the one that stands.
fn in_order(said: &[String], kept: &[String]) -> (Vec<bool>, Vec<bool>) {
    let table = common(said, kept);
    let (mut there, mut was_said) = (vec![false; said.len()], vec![false; kept.len()]);
    let (mut i, mut j) = (0, 0);
    while i < said.len() && j < kept.len() {
        if table[i + 1][j] == table[i][j] {
            i += 1;
        } else if said[i] == kept[j] {
            (there[i], was_said[j]) = (true, true);
            (i, j) = (i + 1, j + 1);
        } else {
            j += 1;
        }
    }
    (there, was_said)
}

/// One word may be the other, written right: half of their letters or more
/// are the same, in the same order.
fn alike(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    4 * usize::from(common(&a, &b)[0][0]) >= a.len() + b.len()
}

/// A number of a text.
#[derive(Debug, Clone, PartialEq)]
struct Number {
    digits: String,
    /// The word it ends at.
    at: usize,
    /// It is one, and has to be in the other text too.
    sure: bool,
}

fn number_words(word: &str) -> Vec<(u64, bool)> {
    let of = |list: &[(u64, &[&str])], sure: bool| {
        list.iter()
            .filter(|(_, words)| words.contains(&word))
            .map(|(value, _)| (*value, sure))
            .collect::<Vec<_>>()
    };
    [of(NUMBERS, true), of(NOT_SURE, false), of(TIMES, true)].concat()
}

/// The numbers of a text, in digits and in words, as digits.
fn numbers(words: &[String]) -> Vec<Number> {
    let mut found: Vec<Number> = Vec::new();
    // One that is still being said, and what may be added to it.
    let mut open: Option<(u64, u64, usize)> = None;
    let close = |open: &mut Option<(u64, u64, usize)>, found: &mut Vec<Number>| {
        if let Some((value, _, at)) = open.take() {
            let digits = value.to_string();
            found.push(Number {
                digits,
                at,
                sure: true,
            });
        }
    };
    for (at, word) in words.iter().enumerate() {
        if word.chars().any(|c| c.is_ascii_digit()) {
            close(&mut open, &mut found);
            let runs: Vec<&str> = word
                .split(|c: char| !c.is_ascii_digit())
                .filter(|run| !run.is_empty())
                .collect();
            match runs.as_slice() {
                [only] if *only == word && only.len() < 10 => {
                    open = only.parse().ok().map(|value| (value, 0, at));
                    // As it was written, zeros at the start included.
                    if only.starts_with('0') {
                        open = None;
                        found.push(Number {
                            digits: only.to_string(),
                            at,
                            sure: true,
                        });
                    }
                }
                runs => found.extend(runs.iter().map(|run| Number {
                    digits: run.to_string(),
                    at,
                    sure: true,
                })),
            }
            continue;
        }
        if let Some((times, _)) = TIMES
            .iter()
            .find(|(_, words)| words.contains(&word.as_str()))
        {
            open = match open.take() {
                Some((value, _, _)) => {
                    let (whole, last) = if *times > 100 {
                        (0, value)
                    } else {
                        (value / 1_000 * 1_000, value % 1_000)
                    };
                    Some((whole + last.max(1) * times, *times, at))
                }
                None => Some((*times, *times, at)),
            };
            continue;
        }
        let values = number_words(word);
        if let Some((value, _)) = values.iter().find(|(_, sure)| *sure) {
            let room = match value {
                0..20 => 1,
                20..100 => 10,
                _ => 100,
            };
            open = match open.take() {
                Some((so_far, free, _)) if *value > 0 && *value < free => {
                    Some((so_far + value, room, at))
                }
                other => {
                    open = other;
                    close(&mut open, &mut found);
                    Some((*value, room, at))
                }
            };
            continue;
        }
        // "vinte e um", "twenty one".
        let one = values.contains(&(1, false));
        if let Some((so_far, free, _)) = open
            && one
            && free > 1
            && word != "a"
        {
            open = Some((so_far + 1, 1, at));
            continue;
        }
        let joins = matches!(word.as_str(), "e" | "y" | "and");
        if !joins {
            close(&mut open, &mut found);
        }
        found.extend(values.iter().map(|(value, _)| Number {
            digits: value.to_string(),
            at,
            sure: false,
        }));
    }
    close(&mut open, &mut found);
    found.sort_by_key(|number| number.at);
    found
}

/// Every number that was not taken back is in the text, in the same order, and
/// none that was not said.
fn numbers_hold(said: &[String], kept: &[String], markers: usize, taken_back: &[bool]) -> bool {
    let (was, mut is) = (numbers(said), numbers(kept));
    // "Três da tarde" is "15h", and never "3h".
    let is_early = said_later(said, taken_back) && !kept.iter().any(|word| is_later(word)) && {
        let hour = |number: &Number| number.digits.parse::<u64>().unwrap_or(0);
        !is.iter().any(|number| (12..=24).contains(&hour(number)))
    };
    if is_early || changed_places(&was, &is) {
        return false;
    }
    is.extend((1..=markers).map(|n| Number {
        digits: n.to_string(),
        at: usize::MAX,
        sure: false,
    }));
    let later = said.iter().any(|word| is_later(word));
    let (was_written, is_written) = (written(&was), written(&is));
    let held = |numbers: &[Number], at: usize, other: &HashSet<String>| {
        together(numbers)
            .filter(|(range, _)| range.contains(&at))
            .any(|(_, digits)| other.contains(&digits) || later && in_the_afternoon(&digits, other))
    };
    let all_there = (0..was.len())
        .filter(|at| was[*at].sure && !taken_back[was[*at].at])
        .all(|at| held(&was, at, &is_written));
    let none_new = (0..is.len())
        .filter(|at| is[*at].sure)
        .all(|at| held(&is, at, &was_written));
    all_there && none_new
}

/// An hour of the afternoon: "três da tarde", "seven in the evening".
fn said_later(said: &[String], taken_back: &[bool]) -> bool {
    (0..said.len()).any(|at| {
        let mut before = said[..at].iter().rev();
        is_later(&said[at])
            && !taken_back[at]
            && before
                .find(|word| !is(word, &[AFTER_AN_HOUR]))
                .is_some_and(|word| !number_words(word).is_empty() || word.parse::<u64>().is_ok())
    })
}

fn is_later(word: &str) -> bool {
    AFTERNOON.contains(&word)
}

/// The same numbers, in another order: "15 boxes of 50" and "50 boxes of 15".
fn changed_places(was: &[Number], is: &[Number]) -> bool {
    let of = |numbers: &[Number]| {
        let sure = numbers.iter().filter(|number| number.sure);
        sure.map(|number| number.digits.clone()).collect::<Vec<_>>()
    };
    let (mut was, mut is) = (of(was), of(is));
    let same_place = was == is;
    was.sort();
    is.sort();
    !same_place && was == is
}

/// Each number, and each few in a row as one: "nineteen ninety", "1.000".
fn together(
    numbers: &[Number],
) -> impl Iterator<Item = (std::ops::RangeInclusive<usize>, String)> + '_ {
    (0..numbers.len()).flat_map(move |from| {
        let last = (from + NUMBERS_IN_ONE).min(numbers.len());
        (from..last).map(move |to| {
            let digits: String = numbers[from..=to]
                .iter()
                .map(|n| n.digits.as_str())
                .collect();
            let bare = digits.trim_start_matches('0');
            let digits = if bare.is_empty() { "0" } else { bare }.to_string();
            (from..=to, digits)
        })
    })
}

fn written(numbers: &[Number]) -> HashSet<String> {
    together(numbers).map(|(_, digits)| digits).collect()
}

/// "três da tarde" is 15h.
fn in_the_afternoon(digits: &str, other: &HashSet<String>) -> bool {
    let Ok(hour) = digits.parse::<u64>() else {
        return false;
    };
    let same = match hour {
        1..=11 => hour + 12,
        13..=23 => hour - 12,
        _ => return false,
    };
    other.contains(&same.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn takes(raw: &str, cleaned: &str) -> bool {
        accept(raw, cleaned, &[]).is_some()
    }

    #[test]
    fn words_are_the_same_with_their_accents_and_a_contraction_denies() {
        assert_eq!(words("Não, às 10h!"), ["nao", "as", "10h"]);
        assert_eq!(words("東京へ go"), ["東", "京", "へ", "go"]);
        assert_eq!(
            words("Don't, can’t, cannot"),
            ["do", "not", "can", "not", "can", "not"]
        );
        assert_eq!(words("it's Mira's"), ["it", "s", "mira", "s"]);
    }

    #[test]
    fn numbers_are_the_same_in_digits_and_in_words() {
        let of = |text: &str| {
            let sure = numbers(&words(text)).into_iter().filter(|n| n.sure);
            sure.map(|n| n.digits).collect::<Vec<_>>()
        };
        assert_eq!(of("vinte e cinco entregas"), ["25"]);
        assert_eq!(of("quatrocentos e oitenta e dois"), ["482"]);
        assert_eq!(of("dois mil e vinte e seis"), ["2026"]);
        assert_eq!(of("three hundred and five, twenty one"), ["305", "21"]);
        assert_eq!(of("cinco mil, 5 mil, 5000"), ["5000", "5000", "5000"]);
        assert_eq!(of("dez doze quinze"), ["10", "12", "15"]);
        assert_eq!(of("às 10h30 e 09"), ["10", "30", "09"]);
        assert_eq!(of("one of the second ones once"), Vec::<String>::new());
    }

    #[test]
    fn in_a_long_text_too_a_no_a_path_and_the_first_word_are_the_persons() {
        let raw = "please open src/sync.ts and change the retry count from five to three and \
                   then run the tests again and tell me what breaks before you commit it";
        let good = "Please open src/sync.ts and change the retry count from five to three, and \
                    then run the tests again and tell me what breaks before you commit it.";
        assert!(takes(raw, good));
        assert!(takes(raw, &good.replace("breaks", "breaks there")));
        assert!(!takes(raw, &good.replace("breaks", "still breaks")));
        assert!(!takes(raw, &good.replace("before you", "but never")));
        assert!(!takes(raw, &good.replace("and tell me", "and not tell me")));
        assert!(!takes(raw, &good.replace("src/sync.ts", "src/async.ts")));
        assert!(!takes(raw, &format!("Sure! {good}")));
    }

    #[test]
    fn a_number_that_was_said_is_there_and_no_other_is() {
        for (raw, cleaned) in [
            ("o pedido é o 482 da norte", "O pedido é o 482 da Norte."),
            (
                "a conta deu cinco mil reais no total",
                "A conta deu 5.000 reais no total.",
            ),
            ("começa às 9h na sala dois", "Começa às 9:00 na sala 2."),
            (
                "the train leaves at three forty five",
                "The train leaves at 3:45.",
            ),
            (
                "it was built in nineteen ninety four",
                "It was built in 1994.",
            ),
            (
                "a reunião é às três e meia da tarde",
                "A reunião é às 15h30.",
            ),
            (
                "a reunião é no dia primeiro de março",
                "A reunião é no dia 1º de março.",
            ),
            (
                "custa quatrocentos e oitenta e dois reais",
                "Custa 482 reais.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}");
        }
        for (raw, cleaned) in [
            ("o pedido é o 482 da norte", "O pedido é o 428 da Norte."),
            ("o pedido é o 482 da norte", "O pedido é o da Norte."),
            (
                "o pedido da norte é o maior",
                "O pedido 12 da Norte é o maior.",
            ),
            (
                "custa quatrocentos e oitenta e dois reais",
                "Custa 428 reais.",
            ),
            (
                "a reunião é às três com o time da norte",
                "A reunião é às 15h com o time da Norte.",
            ),
            (
                "são quinze caixas de cinquenta unidades",
                "São 50 caixas de 15 unidades.",
            ),
            (
                "são três da tarde e ele não chegou",
                "São 3h e ele não chegou.",
            ),
            // The first was taken back, and the reply kept it.
            ("agenda para as 10h não pra as 12h", "Agenda para as 10h."),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn a_number_may_be_written_with_its_sign_and_no_other() {
        for (raw, cleaned) in [
            (
                "a fatura ficou em duzentos e cinquenta reais",
                "A fatura ficou em R$ 250.",
            ),
            (
                "a fatura ficou em mil duzentos e cinquenta reais",
                "A fatura ficou em R$ 1.250,00.",
            ),
            (
                "a fatura ficou em 250 reais esse mês",
                "A fatura ficou em R$ 250 esse mês.",
            ),
            (
                "it went from fifty to sixty five dollars",
                "It went from $50 to $65.",
            ),
            (
                "o desconto é de dez por cento pra todos",
                "O desconto é de 10% pra todos.",
            ),
            (
                "el descuento es del diez por ciento",
                "El descuento es del 10%.",
            ),
            (
                "marca a reunião às dez horas de amanhã",
                "Marca a reunião às 10h de amanhã.",
            ),
            (
                "the call is at twelve thirty on friday",
                "The call is at 12:30 on Friday.",
            ),
            (
                "o arquivo tem um giga e meio agora",
                "O arquivo tem 1,5 GB agora.",
            ),
            ("o prazo é dia vinte e três de dezembro", "O prazo é 23/12."),
            (
                "o email é contato arroba norte ponto com",
                "O e-mail é contato@norte.com.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "a fatura ficou em duzentos e cinquenta reais",
                "A fatura ficou em R$ 205.",
            ),
            (
                "a fatura ficou em duzentos e cinquenta reais",
                "A fatura ficou em US$ 250.",
            ),
            (
                "a fatura ficou em duzentos e cinquenta reais",
                "A fatura ficou em 250%.",
            ),
            (
                "the limit is two hundred requests per minute",
                "The limit is 200 requests per second.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn nothing_says_the_contrary_of_what_was_said() {
        for (raw, cleaned) in [
            (
                "ninguém autorizou o pagamento",
                "Alguém autorizou o pagamento.",
            ),
            (
                "alguém autorizou o pagamento",
                "Ninguém autorizou o pagamento.",
            ),
            ("alguém autorizou o pagamento", "Autorizou o pagamento."),
            (
                "nobody approved the refund yet",
                "Everybody approved the refund yet.",
            ),
            (
                "nenhum cliente reclamou da cor",
                "Algum cliente reclamou da cor.",
            ),
            (
                "none of the tests passed today",
                "Some of the tests passed today.",
            ),
            ("nunca apaga a pasta antiga", "Sempre apaga a pasta antiga."),
            ("sempre avisa antes de apagar", "Avisa antes de apagar."),
            (
                "stop sending the report to the client",
                "Send the report to the client.",
            ),
            (
                "para de enviar o relatório pro cliente",
                "Envia o relatório para o cliente.",
            ),
            (
                "deixa de cobrar a taxa dos clientes antigos",
                "Cobrar a taxa dos clientes antigos.",
            ),
            (
                "evita falar do preço na reunião de hoje",
                "Falar do preço na reunião de hoje.",
            ),
            (
                "increase the budget for the next quarter",
                "Decrease the budget for the next quarter.",
            ),
            (
                "talvez a gente cancele o contrato da norte",
                "A gente cancela o contrato da Norte.",
            ),
            (
                "maybe we should cancel the contract",
                "We should cancel the contract.",
            ),
            (
                "paga a parcela do dia vinte e três de março",
                "Paga a parcela do dia 23 de maio.",
            ),
            ("jamais apaga a pasta antiga", "Apaga a pasta antiga."),
            (
                "sobe a versão com os testes",
                "Sobe a versão sem os testes.",
            ),
            ("manda tudo menos o preço", "Manda tudo, o preço."),
            (
                "disable the export for guests",
                "Enable the export for guests.",
            ),
            (
                "desativa as notificações do projeto",
                "Ativa as notificações do projeto.",
            ),
            (
                "manda a proposta na sexta feira",
                "Manda a proposta na quinta-feira.",
            ),
            // Long enough for a word to go, but not this one, and one written
            // right, but not into this one.
            (
                "ninguém da equipe autorizou o pagamento da fatura de ontem",
                "A equipe autorizou o pagamento da fatura de ontem.",
            ),
            (
                "manda a proposta inteira pra ana menos a parte do preço",
                "Manda a proposta inteira pra Ana, a parte do preço.",
            ),
            (
                "onde fica o arquivo de preços da norte na pasta nova",
                "Fica o arquivo de preços da Norte na pasta nova.",
            ),
            (
                "bem pode apagar o arquivo antigo",
                "Nem pode apagar o arquivo antigo.",
            ),
            // The same words, and another thing said.
            (
                "copy it before you delete it",
                "Delete it before you copy it.",
            ),
            (
                "não gostou da cor mas gostou do texto",
                "Gostou da cor, mas não gostou do texto.",
            ),
            // The question is an answer, or a statement.
            (
                "can you open a ticket for this",
                "I can open a ticket for this.",
            ),
            ("is the server down again", "The server is down again."),
            (
                "será que o servidor caiu de novo",
                "O servidor caiu de novo.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "ninguem autorizou o pagamento né",
                "Ninguém autorizou o pagamento.",
            ),
            ("is the server down again", "Is the server down again?"),
            (
                "o cliente sempre pede desconto",
                "O cliente sempre pede desconto.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn a_correction_takes_back_what_is_near_it_and_no_more() {
        for (raw, cleaned) in [
            (
                "liga pro joão às nove e fala do contrato depois manda o relatório pra ana às \
                 dez não às onze",
                "Manda o relatório pra Ana às 11h.",
            ),
            (
                "fala com a ana ou melhor com a mira sobre isso",
                "Fala com a Ana sobre isso.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "abre um ticket do erro com os passos os prints e o log de ontem à noite na \
                 verdade deixa que eu abro só me lembra às cinco",
                "Deixa que eu abro. Só me lembra às cinco.",
            ),
            (
                "no no i meant the other branch merge that one",
                "The other branch, merge that one.",
            ),
            (
                "fala com a ana ou melhor com a mira sobre isso",
                "Fala com a Mira sobre isso.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn a_no_goes_only_with_what_it_took_back() {
        for (raw, cleaned) in [
            (
                "não precisa mudar a cor do botão",
                "Precisa mudar a cor do botão.",
            ),
            (
                "don't delete the old folder today",
                "Delete the old folder today.",
            ),
            (
                "roda os testes sem a rede ligada",
                "Roda os testes com a rede ligada.",
            ),
            (
                "pode apagar o arquivo antigo",
                "Não pode apagar o arquivo antigo.",
            ),
            // What came before it was left out too, and it still denies.
            (
                "a entrega atrasou por causa da chuva e não precisa avisar a mira porque ela já sabe",
                "A entrega atrasou e precisa avisar a Mira porque ela já sabe.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            ("não não precisa mudar a cor", "Não precisa mudar a cor."),
            (
                "we can not ship it on friday",
                "We can't ship it on Friday.",
            ),
            (
                "dont touch the old folder yet",
                "Don't touch the old folder yet.",
            ),
            ("manda pra ana não pro joão hoje", "Manda pro João hoje."),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn an_answer_a_summary_and_a_word_of_the_models_own_are_refused() {
        for (raw, cleaned) in [
            (
                "qual é a capital da austrália",
                "A capital da Austrália é Camberra.",
            ),
            (
                "posso apagar o arquivo antigo",
                "Pode apagar o arquivo antigo.",
            ),
            (
                "roda git reset soft no repositório",
                "Roda git reset --hard no repositório.",
            ),
            (
                "refund the order of norte deliveries",
                "Here is the cleaned text: Refund the order of Norte Deliveries.",
            ),
            (
                "liga pra mira agora mesmo",
                "Claro! Ligando pra Mira agora mesmo.",
            ),
            (
                "the delivery of yesterday was late because of the rain and the driver called \
                 every client to say so and nobody complained",
                "The delivery was late and nobody complained.",
            ),
            (
                "open src/main.rs and read it",
                "Open src/main.py and read it.",
            ),
            (
                "run the build with --release now",
                "Run the build with --debug now.",
            ),
            // Too short to tell.
            ("liga pra mira", "Liga pra Mira."),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn a_word_written_right_is_not_a_new_one() {
        assert!(takes(
            "right an email to the teem about there order",
            "Write an email to the team about their order."
        ));
        assert!(alike("right", "write") && alike("ta", "esta") && alike("roda", "rode"));
        assert!(!alike("camberra", "capital") && !alike("hard", "soft"));
        let raw = "ask me raw and jaw how about the north delivery ease";
        let hints = ["Mira".to_string(), "João".into(), "Norte Deliveries".into()];
        let cleaned = "Ask Mira and João how about the Norte Deliveries.";
        assert!(accept(raw, cleaned, &hints).is_some());
        // Nothing like what was heard, it stands only when it was given.
        let (raw, cleaned) = ("ask sen it about the order", "Ask Zenith about the order.");
        assert!(accept(raw, cleaned, &["Zenith".to_string()]).is_some());
        assert!(accept("ask them about the order", cleaned, &[]).is_none());
    }
}
