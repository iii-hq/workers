//! Is a cleaned dictation still what the person said?
//!
//! A model that tidies a dictation may answer it, shorten it or change a word
//! that matters, and nobody asked it to. [`accept`] puts its reply beside the
//! words that were said and explains each difference: a filler, a repeat, a
//! word written right, something the speaker took back. When one stays
//! unexplained the words go as they were said. Portuguese, English and
//! Spanish have their words here, and [`german`] reads German with them; what
//! is right in another language may be refused more often.
//!
//! It compares words, so it does not see all of it: a name in place of one
//! that looks like it, a few words left out of a long text. Numbers are what
//! hurts most, so each one is compared as the number it is, with its fraction
//! and what it counts, and a day or a week with which one it is. The README
//! lists what is known to get through.

use std::collections::HashSet;

mod german;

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
/// Numbers in a row that may be written as one: a telephone, digit by digit.
const NUMBERS_IN_ONE: usize = 12;
/// Ways to read a few numbers in a row as one.
const MOST_READINGS: usize = 64;
/// Longer than any dictation; the words are compared two by two.
pub const MOST_WORDS: usize = 3_000;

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
    "may", "might", "said", "says", "say",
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
    "ta", "ha", "is", "are", "am", "be", "was", "were", "they", "them", "he", "she", "we", "i",
    "you", "my", "as", "by", "from", "if", "then", "there", "do", "does", "did", "will", "would",
    "have", "has", "el", "los", "las", "lo", "un", "unos", "unas", "del", "al", "y", "en", "con",
    "es", "son", "su", "eso", "ese", "esa", "yo", "s", "t", "m", "d", "re", "ll", "ve",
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
    &["pounds", "pound", "libras", "libra"], &["pesos", "peso"], &["francs", "franc"],
];
/// What is counted and when it is, by all its names: a word stands for another
/// one of its row, and for no other. Money, by [`MONEY`], and [`MONTHS`] too.
#[rustfmt::skip]
const SAME: &[&[&str]] = &[
    &["segundo", "segundos", "second", "seconds", "sec", "secs", "seg", "s"],
    &["minuto", "minutos", "minute", "minutes", "min", "mins", "m"],
    &["hora", "horas", "hour", "hours", "hr", "hrs", "h"],
    &["dia", "dias", "day", "days", "d"], &["semana", "semanas", "week", "weeks"],
    &["mes", "meses", "month", "months"], &["ano", "anos", "year", "years"],
    &["ms", "milissegundo", "milissegundos", "milisegundo", "milisegundos", "millisecond", "milliseconds"],
    &["kb", "kilobyte", "kilobytes", "quilobytes"], &["mb", "mega", "megas", "megs", "megabyte", "megabytes"],
    &["gb", "giga", "gigas", "gigs", "gigabyte", "gigabytes"], &["tb", "tera", "teras", "terabyte", "terabytes"],
    &["km", "quilometro", "quilometros", "kilometro", "kilometros", "kilometer", "kilometers", "kilometre", "kilometres"],
    &["m", "metro", "metros", "meter", "meters", "metre", "metres"],
    &["cm", "centimetro", "centimetros", "centimeter", "centimeters", "centimetre", "centimetres"],
    &["mm", "milimetro", "milimetros", "millimeter", "millimeters", "millimetre", "millimetres"],
    &["kg", "quilo", "quilos", "kilo", "kilos", "kilogram", "kilograms"], &["g", "grama", "gramas", "gram", "grams", "gramo", "gramos"],
    &["l", "litro", "litros", "liter", "liters", "litre", "litres"], &["percent"],
    &["segunda", "segundas", "monday", "mondays", "lunes"], &["terca", "tercas", "tuesday", "tuesdays", "martes"],
    &["quarta", "quartas", "wednesday", "wednesdays", "miercoles"], &["quinta", "quintas", "thursday", "thursdays", "jueves"],
    &["sexta", "sextas", "friday", "fridays", "viernes"], &["sabado", "sabados", "saturday", "saturdays"],
    &["domingo", "domingos", "sunday", "sundays"],
    &["weekend", "weekends"],
    &["ontem", "yesterday", "ayer"], &["hoje", "today", "hoy"], &["amanha", "tomorrow", "manana"], &["tonight"],
    // See [`with_days`].
    &["anteontem", "antes de ontem", "day before yesterday", "anteayer", "antes de ayer"],
    &["depois de amanha", "day after tomorrow", "pasado manana"],
    &["manha", "manhas", "morning", "mornings", "manana", "am"], &["madrugada", "madrugadas", "am"],
    &["tarde", "tardes", "afternoon", "afternoons", "pm"], &["noite", "noites", "night", "nights", "noche", "noches", "pm"],
    &["evening", "evenings", "pm"], &["noon", "midday", "mediodia", "pm"], &["midnight", "medianoche", "am"],
];
/// The first is 1: "23/12", for the 23rd of December.
#[rustfmt::skip]
const MONTHS: &[&[&str]] = &[
    &["janeiro", "january", "enero", "jan"], &["fevereiro", "february", "febrero", "fev", "feb"],
    &["marco", "march", "marzo"], &["abril", "april", "abr", "apr"], &["maio", "may", "mayo"],
    &["junho", "june", "junio", "jun"], &["julho", "july", "julio", "jul"], &["agosto", "august", "aug"],
    &["setembro", "september", "septiembre", "sep", "sept"], &["outubro", "october", "octubre", "oct"],
    &["novembro", "november", "noviembre", "nov"], &["dezembro", "december", "diciembre", "dec"],
];
/// Which day, week, month or year it is, by the words before it and those after
/// it: this one, the next, the last, and so long ago.
#[rustfmt::skip]
const WHICH: &[(&[&str], &[&str])] = &[
    (&["this", "these", "este", "esta", "estes", "estas", "neste", "nesta", "nestes", "nestas", "deste", "desta",
        "esse", "essa", "esses", "essas", "nesse", "nessa", "nesses", "nessas", "desse", "dessa",
        "estos", "ese", "esa", "esos", "esas"], &[]),
    (&["next", "proximo", "proxima", "proximos", "proximas"], &["vem", "viene", "proximo", "proxima"]),
    (&["last", "ultimo", "ultima", "ultimos", "ultimas"],
        &["passado", "passada", "passados", "passadas", "pasado", "pasada", "passou", "paso"]),
    (&["ha", "faz", "hace"], &["ago", "atras"]),
];
/// What [`WHICH`] tells of, by the first name of its row in [`SAME`], and the
/// months. Without "may", which is also a verb.
#[rustfmt::skip]
const SPANS: &[&str] = &[
    "dia", "semana", "weekend", "mes", "ano", "quarter", "trimestre", "manha", "tarde", "noite", "evening",
    "segunda", "terca", "quarta", "quinta", "sexta", "sabado", "domingo",
];
/// Between the two: "este fim de semana", "sexta-feira que vem".
const BETWEEN: &[&str] = &["fim", "final", "fin", "de", "few", "coming", "feira", "que"];
/// These go with a time or a date that says the same without them: "às oito
/// da manhã" is "8h", and "dia doze de maio" is "12/05". The minutes, only
/// with their hours.
#[rustfmt::skip]
const MAY_GO: &[&str] = &[
    "dia", "day", "hora", "horas", "hour", "hours", "segundo", "second",
    "manha", "morning", "manana", "madrugada", "tarde", "afternoon", "noite", "night", "noche", "evening",
    "noon", "midday", "mediodia", "midnight", "medianoche", "am", "pm",
];
/// "In a week" is "in 1 week". "A semana" is the week.
#[rustfmt::skip]
const AFTER_AN: &[&str] = &["second", "minute", "hour", "day", "week", "month", "year", "dollar", "pound", "third"];
/// "One hundred" is the hundred, with the word before it.
const ONES: &[&str] = &["one", "um", "un", "uno"];
/// The number before one says how many.
const THIRDS: &[&str] = &["terco", "tercos", "tercio", "tercios", "third", "thirds"];
const HOURS: &[&str] = &["hora", "horas", "hour", "hours"];
const MINUTES: &[&str] = &["minuto", "minutos", "minute", "minutes"];
/// Written after the digits, and says no more than they do: "8h", "1st".
const AFTER_DIGITS: &[&str] = &[
    "h", "hs", "o", "a", "\u{ba}", "\u{aa}", "st", "nd", "rd", "th",
];
/// Signs that are said by their names in an address or a path.
const SIGNS: &[(char, &[&str])] = &[
    ('@', &["arroba", "at"]),
    ('.', &["ponto", "punto", "dot", "point"]),
    ('/', &["barra", "slash"]),
    ('-', &["traco", "hifen", "guion", "dash", "hyphen"]),
    ('_', &["underline", "underscore"]),
];

/// Between a number and its fraction, said and written: "um vírgula cinco",
/// "1,5". [`words`] of both have [`POINT`] there.
const POINTS: &[&str] = &["virgula", "coma", "comma", "ponto", "punto", "point", "dot"];
const POINT: &str = ".";
/// Between the parts of a number: "vinte e um".
const JOINS: &[&str] = &["e", "y", "and"];
/// See [`half`].
const HALF: &[&str] = &["meia", "meio", "half", "media", "medio"];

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
    (0, &["oh"]), (1, &["um", "uma", "un", "una", "uno", "one", "a", "an", "primeiro", "primeira", "primero", "primera", "first"]),
    (2, &["dos", "segundo", "segunda", "second"]), (3, &["terceiro", "terceira", "tercero", "tercera"]), (3, THIRDS),
    (4, &["quarto", "quarta", "cuarto", "cuarta", "fourth"]), (5, &["quinto", "quinta", "fifth"]),
    (6, &["sexto", "sexta", "sixth"]), (7, &["setimo", "septimo", "seventh"]),
    (8, &["oitavo", "octavo", "eighth"]), (9, &["nono", "noveno", "ninth"]),
    (10, &["decimo", "tenth"]), (11, &["once"]), (12, &["doce", "noon", "mediodia"]),
    (15, &["quarter", "cuarto", "quarto"]), (24, &["midnight", "medianoche"]), (0, &["midnight", "medianoche"]),
];
const TIMES: &[(u64, &[&str])] = &[
    (100, &["hundred"]),
    (1_000, &["mil", "thousand"]),
    (
        1_000_000,
        &["milhao", "milhoes", "million", "millon", "millones"],
    ),
];

/// The words of `text` as [`accept`] compares them, with signs, amounts and
/// decimals spelled out. [`FEW_WORDS`] and [`MOST_WORDS`] are limits on these.
pub fn compared_words(text: &str) -> Vec<String> {
    with_days(with_points(words(&spoken(text))))
}

/// `cleaned` when every difference from `raw` has a reason. `hints` may stand
/// for words that were misheard.
pub fn accept(raw: &str, cleaned: &str, hints: &[String]) -> Option<String> {
    let cleaned = cleaned.trim();
    let holds = match german::is_german(raw) {
        false => holds(raw, cleaned, hints, false),
        // Read as the others are, a translation would be the same words.
        true if german::is_another(cleaned) || german::count(raw) < FEW_WORDS => false,
        true => {
            let hints: Vec<String> = hints.iter().map(|hint| german::read(hint)).collect();
            !german::changes_who(raw, cleaned)
                && holds(&german::read(raw), &german::read(cleaned), &hints, true)
        }
    };
    holds.then(|| cleaned.to_string())
}

/// Whether every difference between the two has a reason.
fn holds(raw: &str, cleaned: &str, hints: &[String], is_german: bool) -> bool {
    if cleaned.is_empty() {
        return false;
    }
    let ratio = cleaned.chars().count() as f64 / raw.chars().count().max(1) as f64;
    let said = compared_words(raw);
    let (text, markers) = without_markers(cleaned);
    let kept = compared_words(&text);
    if kept.is_empty()
        || ratio > MAX_LENGTH_RATIO
        || said.len() < FEW_WORDS
        || said.len().max(kept.len()) > MOST_WORDS
        || !share_is_enough(&said, &kept, hints)
    {
        return false;
    }
    let (there, was_said) = in_order(&said, &kept);
    let taken_back = taken_back(&said, &there, is_german);
    let left: Vec<String> = match is_german {
        true => (said.iter().zip(&taken_back))
            .map(|(word, taken)| if *taken { "-".into() } else { word.clone() })
            .collect(),
        false => Vec::new(),
    };
    let stands = |at: usize| !there[at] && !taken_back[at] && !is_again(&said, at);
    let lost_at: Vec<usize> = (0..said.len())
        .filter(|at| stands(*at) && !kept.contains(&said[*at]))
        .collect();
    let lost: Vec<&str> = lost_at.iter().map(|at| said[*at].as_str()).collect();
    let new_at: Vec<usize> = (0..kept.len())
        .filter(|at| !was_said[*at] && !said.contains(&kept[*at]))
        .collect();
    let new: Vec<&str> = new_at.iter().map(|at| kept[*at].as_str()).collect();
    let alike = if is_german { german::alike } else { alike };
    let hinted: HashSet<String> = hints.iter().flat_map(|hint| words(hint)).collect();
    let (was, is_now) = (numbers(&said), numbers(&kept));
    let in_a_number = |numbers: &[Number], at: usize| {
        let mut numbers = numbers.iter();
        numbers.any(|number| (number.from..=number.at).contains(&at))
    };
    // "Copy it before you delete it", said the other way round. With something
    // taken back a word may rightly come from there.
    let movable = match is_german {
        true => german::movable(&said, &kept),
        false => Vec::new(),
    };
    let changed_order = !taken_back.contains(&true)
        && (0..kept.len()).any(|at| {
            let word = kept[at].as_str();
            !was_said[at]
                && said.contains(&kept[at])
                && !is(word, &[SMALL, FILLERS, ORDER])
                && !is(word, MONEY)
                && word != "percent"
                && (!in_a_number(&is_now, at) || is_german && is(word, MONTHS))
                && !(is_german && (german::is_turned(&said, &kept, at) || movable[at]))
        });
    // "Tuesday at ten, no wait, Tuesday is a holiday": the day went with it.
    let went = |word: &str| (0..said.len()).any(|at| taken_back[at] && said[at] == word);
    let still_lost: Vec<&str> = lost.iter().copied().filter(|word| !went(word)).collect();
    if says_the_contrary(&said, &kept, &lost, &new)
        || !is_german && !taken_back.contains(&true) && lost_one_of_two(&said, &kept)
        || is_german
            && (german::says_another(&said, &kept, &lost, &new, cleaned)
                || german::is_of_another_part(&said, &kept, &taken_back)
                || !german::digits_hold(&left, &kept)
                || german::lost_a_denial(&said, &kept, &taken_back))
        || changed_order
        || lost.iter().any(|word| is(word, &[ASKS]))
        || !taken_back[0] && asks_no_more(&said[0], &kept[0], cleaned)
        || !names_hold(&said, &kept, &still_lost, &hinted)
        || !dates_hold(&said, &kept, &taken_back)
        || !numbers_hold(&said, &kept, &was, &is_now, markers, &taken_back)
        || !code_holds(raw, cleaned, &taken_back)
    {
        return false;
    }

    // What was said and is not there.
    let kept_names = names(&kept);
    let has_a_sign = |word: &str| {
        let mut signs = SIGNS.iter().filter(|(_, names)| names.contains(&word));
        signs.any(|(sign, _)| is_within_a_word(*sign, cleaned))
    };
    let hours = |numbers: &[Number]| -> Vec<u64> {
        let digits = numbers.iter().flat_map(|number| &number.digits);
        digits.filter_map(|hour| hour.parse().ok()).collect()
    };
    let (was_hours, is_hours) = (hours(&was), hours(&is_now));
    // "Viertel nach acht abends" is 20:15, and 8:15 is not.
    let mut early = was_hours
        .iter()
        .filter(|hour| (1..=11).contains(*hour))
        .peekable();
    let has_late_hour = match early.peek() {
        Some(_) => early.any(|hour| is_hours.contains(&(hour + 12))),
        None => is_hours.iter().any(|hour| (12..=24).contains(hour)),
    };
    let has_night_hour = is_hours.iter().any(|hour| (0..=5).contains(hour));
    let explained = |word: &str| {
        let may_go = match is_german {
            // "Acht Uhr abends" is 20:00, and it stays in "heute Abend".
            true => {
                german::may_go(word)
                    || is_later(word) && has_late_hour
                    || word == "madrugada" && has_night_hour
            }
            false => is(word, &[SMALL, FILLERS]),
        };
        may_go
            || markers > 0 && is(word, &[ORDER])
            || new.iter().any(|new| alike(new, word))
            || is_named(&kept_names, word)
            || has_a_sign(word)
    };
    // One that was heard as something else has nothing in common with it.
    let misheard = new.iter().filter(|word| hinted.contains(**word)).count();
    let unexplained = |at: &&usize| !in_a_number(&was, **at) && !explained(&said[**at]);
    let left_out = lost_at.iter().filter(unexplained).count();
    let without_a_reason = match is_german {
        true => 0,
        false => said.len() / WORDS_TO_ONE_LEFT_OUT,
    };
    if left_out > misheard + without_a_reason {
        return false;
    }

    // What is there and was not said.
    let explained = |at: usize| {
        let word = kept[at].as_str();
        in_a_number(&is_now, at)
            || is_german && german::may_come(word)
            || !is_german && is(word, &[SMALL])
            || hinted.contains(word)
            || word.chars().any(|c| c.is_ascii_digit())
            || is_a_sign(word)
            || is_the_same(word, &lost)
            || (0..said.len()).any(|at| !there[at] && alike(word, &said[at]))
    };
    new_at.iter().all(|at| explained(*at))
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
        (" minus ", " menos "),
        // "Para" alone is "for", and "deixa" is "let".
        ("para de ", "pare de "),
        ("deixa de ", "pare de "),
        ("deixe de ", "pare de "),
        ("deja de ", "pare de "),
    ] {
        spoken = spoken.replace(sign, word);
    }
    without_marks(&without_cents(&with_minus(&with_ta(&spoken))))
}

/// "Está" is "tá", as many say it. Without its accent it would be "esta", this
/// one: "tá dois dias atrasado" names no day.
fn with_ta(text: &str) -> String {
    let words = text.split_inclusive(|c: char| !c.is_alphanumeric());
    let said = words.map(|word| match word.strip_prefix("está") {
        Some(rest) if !rest.starts_with(char::is_alphanumeric) => format!("tá{rest}"),
        _ => word.to_string(),
    });
    said.collect()
}

/// "-2" is "menos 2".
fn with_minus(text: &str) -> String {
    let mut before = ' ';
    let mut chars = text.chars().peekable();
    let mut spoken = String::with_capacity(text.len());
    while let Some(c) = chars.next() {
        let is_minus = matches!(c, '-' | '\u{2212}')
            && (before.is_whitespace() || before == '(')
            && chars.peek().is_some_and(char::is_ascii_digit);
        match is_minus {
            true => spoken.push_str("menos "),
            false => spoken.push(c),
        }
        before = c;
    }
    spoken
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

/// The marks between the digits of a number, as they are said: "1,5" is
/// "1 point 5". Those of "1.250,50" and "1,200,000" between threes say nothing.
fn without_marks(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_digit = |at: usize| chars.get(at).is_some_and(char::is_ascii_digit);
    let mut spoken = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if !is_digit(at) {
            spoken.push(chars[at]);
            at += 1;
            continue;
        }
        // The digits, and the marks between them.
        let (mut parts, mut marks) = (vec![String::new()], Vec::new());
        while is_digit(at) || matches!(chars.get(at), Some('.' | ',')) && is_digit(at + 1) {
            match chars[at] {
                mark @ ('.' | ',') => {
                    marks.push(mark);
                    parts.push(String::new());
                }
                digit => parts.last_mut().expect("one at least").push(digit),
            }
            at += 1;
        }
        let threes = marks.iter().zip(&parts[1..]);
        let threes = threes.take_while(|(mark, part)| **mark == marks[0] && part.len() == 3);
        let threes = match threes.count() {
            some if parts[0].len() <= 3 && !parts[0].starts_with('0') => some,
            _ => 0,
        };
        // What follows them is a fraction, or they were no threes: "192.168.0.1".
        let fraction = marks.len() - threes;
        let has_threes = fraction == 0 || fraction == 1 && marks[threes] != marks[0];
        let whole = 1 + if has_threes { threes } else { 0 };
        spoken.push_str(&parts[..whole].concat());
        for part in &parts[whole..] {
            spoken.push_str(" point ");
            spoken.push_str(part);
        }
    }
    spoken
}

/// [`POINT`] for the word between a number and its fraction.
fn with_points(mut words: Vec<String>) -> Vec<String> {
    let is_number =
        |word: &str| word.contains(|c: char| c.is_ascii_digit()) || !number_words(word).is_empty();
    for at in 1..words.len().saturating_sub(1) {
        if is(&words[at], &[POINTS]) && is_number(&words[at - 1]) && is_number(&words[at + 1]) {
            words[at] = POINT.to_string();
        }
    }
    words
}

/// The last word of "depois de amanhã" is the whole of it: another day than
/// "amanhã".
fn with_days(mut words: Vec<String>) -> Vec<String> {
    for at in (1..words.len()).rev() {
        let ends_here = |name: &&&str| {
            let long = name.split(' ').count();
            long > 1 && at + 1 >= long && words[at + 1 - long..=at].join(" ") == **name
        };
        if let Some(name) = SAME.iter().copied().flatten().find(ends_here) {
            words[at] = name.to_string();
        }
    }
    words
}

/// Which of the words that were said the speaker took back.
fn taken_back(said: &[String], there: &[bool], is_german: bool) -> Vec<bool> {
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
        let starts_again = leaves || is(&said[at], &[STARTS_AGAIN]);
        let from = match starts_again {
            true => 0,
            false if is_german => at.saturating_sub(2 * TAKEN_BACK_WITHIN),
            false => at.saturating_sub(TAKEN_BACK_WITHIN),
        };
        let something = (from..at)
            .any(|i| !there[i] && !is(&said[i], &[SMALL, FILLERS, CORRECTS]) && !is_again(said, i));
        if something && is_german && !starts_again {
            for goes in german::takes_back_these(said, there, at, 2 * TAKEN_BACK_WITHIN) {
                taken[goes] = true;
            }
        } else if something {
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

/// "I won't come and he won't either": each "not" is there. Portuguese and
/// Spanish say theirs twice for once, "não sei não".
fn lost_one_of_two(said: &[String], kept: &[String]) -> bool {
    let count = |words: &[String], denial: &str| {
        let is_it = |at: &usize| words[*at] == denial && !is_said_again(words, *at);
        (0..words.len()).filter(is_it).count()
    };
    let denials = ["not", "never", "without", "nobody", "nothing"];
    denials
        .iter()
        .any(|denial| count(kept, denial) < count(said, denial))
}

/// A false start: the word at `at` and a few beside it come again right after,
/// "I don't, you know, I don't want to".
fn is_said_again(words: &[String], at: usize) -> bool {
    const MOST: usize = 6;
    let after_fillers = |mut at: usize| loop {
        let two = words.get(at..at + 2).unwrap_or_default();
        at += match two {
            [a, b] if a == "you" && b == "know" || a == "i" && b == "mean" => 2,
            _ if words.get(at).is_some_and(|word| is(word, &[AMID])) => 1,
            _ => return at,
        };
    };
    (1..=MOST).any(|long| {
        let first = (at + 1).saturating_sub(long);
        (first..=at).any(|from| {
            let end = from + long;
            let next = after_fillers(end);
            let said = words.get(from..end);
            said.is_some()
                && [end, next]
                    .iter()
                    .any(|next| words.get(*next..next + long) == said)
        })
    })
}

/// Said between a false start and what comes after it.
const AMID: &[&str] = &["uh", "um", "er", "erm", "like", "well", "so"];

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

/// "GB" for gigas, "R$" for reais, "PM" for the afternoon.
fn is_the_same(new: &str, lost: &[&str]) -> bool {
    rows(new).any(|row| lost.iter().any(|lost| row.contains(lost)))
}

/// The rows a name of what is counted is in.
fn rows(name: &str) -> impl Iterator<Item = &'static [&'static str]> + '_ {
    let all = SAME.iter().chain(MONEY).chain(MONTHS).copied();
    all.filter(move |row| row.contains(&name))
}

/// The names of what is counted in a text: the "gb" of "3GB" too.
fn names(words: &[String]) -> Vec<&str> {
    let is_digit = |c: char| c.is_ascii_digit();
    let mut names = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if let Some(first) = word.find(is_digit) {
            names.extend(
                word[first..]
                    .split(is_digit)
                    .filter(|part| !part.is_empty()),
            );
            continue;
        }
        // "9 am" and "5 m", and not "I am" nor what is left of "I'm".
        let after_a_number = at > 0
            && (words[at - 1].contains(is_digit) || !number_words(&words[at - 1]).is_empty());
        if after_a_number || word.len() > 1 && word != "am" {
            names.push(word);
        }
    }
    names
}

/// Whether one of `names` is `name`, or another one of its row.
fn is_named(names: &[&str], name: &str) -> bool {
    rows(name).any(|row| names.iter().any(|name| row.contains(name)))
}

/// What is counted, the days and the months are the ones that were said, and
/// no weeks are months now.
fn names_hold(said: &[String], kept: &[String], lost: &[&str], hinted: &HashSet<String>) -> bool {
    let (was, is_now) = (names(said), names(kept));
    // "12/05", for the twelfth of May.
    let by_number = |name: &str, other: &[String]| {
        let month = MONTHS.iter().position(|row| row.contains(&name));
        let is_it = |digits: &String| digits.parse() == Ok(month.unwrap_or_default() + 1);
        month.is_some() && numbers(other).iter().any(|n| n.digits.iter().any(is_it))
    };
    let all_said = is_now.iter().all(|name| {
        let named = rows(name).next().is_some();
        let after_digits = !kept.iter().any(|word| word == name);
        was.contains(name)
            || is_named(&was, name)
            || by_number(name, said)
            || hinted.contains(*name)
            || match after_digits {
                true => is(name, &[AFTER_DIGITS]) || said.iter().any(|word| word == name),
                // "Everyday", in two words.
                false => !named || said.iter().any(|word| word.ends_with(name)),
            }
    });
    let none_lost = lost.iter().all(|name| {
        // The "m" of "I'm" is no metre.
        name.len() == 1
            || rows(name).next().is_none()
            || is_named(&is_now, name)
            || by_number(name, kept)
            || is(name, &[MAY_GO])
            || is(name, &[MINUTES]) && was.iter().any(|name| is(name, &[HOURS]))
    });
    all_said && none_lost
}

/// "Next friday" and "a semana passada": where it is said which one it is, the
/// place of that in [`WHICH`] and what it is said of.
fn dates(words: &[String]) -> Vec<(usize, usize, usize)> {
    let span = |word: &str| {
        let month = MONTHS
            .iter()
            .position(|row| row.contains(&word) && word != "may");
        let is_it = |span: &str| span == word || rows(word).any(|row| row[0] == span);
        let day = SPANS.iter().position(|span| is_it(span));
        day.or(month.map(|month| SPANS.len() + month))
    };
    let is_between = |word: &str| {
        let is_number = word.parse::<u64>().is_ok() || !number_words(word).is_empty();
        is_number || is(word, &[BETWEEN, FILLERS])
    };
    let nearest = |words: &mut dyn Iterator<Item = &String>| {
        let mut words = words.take(4).map(String::as_str);
        words
            .find(|word| span(word).is_some() || !is_between(word))
            .and_then(span)
    };
    let mut dates = Vec::new();
    for (at, word) in words.iter().enumerate() {
        // "Tá dois dias fora do ar" and "está há dois dias" are the same.
        if word == "ha" && at > 0 && words[at - 1] == "ta" {
            continue;
        }
        for (which, (before, after)) in WHICH.iter().enumerate() {
            if is(word, &[before]) {
                let next = nearest(&mut words[at + 1..].iter());
                dates.extend(next.map(|span| (at, which, span)));
            }
            if is(word, &[after]) {
                let last = nearest(&mut words[..at].iter().rev());
                dates.extend(last.map(|span| (at, which, span)));
            }
        }
    }
    dates
}

/// The next week is no other one, and "the week" doesn't say which.
fn dates_hold(said: &[String], kept: &[String], taken_back: &[bool]) -> bool {
    let (was, is_now) = (dates(said), dates(kept));
    let has = |dates: &[(usize, usize, usize)], (_, which, span): (usize, usize, usize)| {
        dates.iter().any(|date| (date.1, date.2) == (which, span))
    };
    is_now.iter().all(|date| has(&was, *date))
        && was
            .iter()
            .all(|date| taken_back[date.0] || has(&is_now, *date))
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

/// A number of a text, or the [`POINT`] in one.
#[derive(Debug, Clone, PartialEq)]
struct Number {
    /// What it is, and what else it may be: midnight is 24 and 0.
    digits: Vec<String>,
    /// The words it begins and ends at.
    from: usize,
    at: usize,
    /// It is one, and has to be in the other text too.
    sure: bool,
    /// Right after the one before: the two may be one, "nineteen ninety".
    goes_on: bool,
}

impl Number {
    fn new(digits: String, at: usize, sure: bool) -> Self {
        Self {
            digits: vec![digits],
            from: at,
            at,
            sure,
            goes_on: false,
        }
    }

    fn is_point(&self) -> bool {
        self.digits[0] == POINT
    }
}

fn number_words(word: &str) -> Vec<(u64, bool)> {
    let of = |list: &[(u64, &[&str])], sure: bool| {
        list.iter()
            .filter(|(_, words)| words.contains(&word))
            .map(|(value, _)| (*value, sure))
            .collect::<Vec<_>>()
    };
    let months = (1..).zip(MONTHS);
    let month = months.filter(|(_, row)| row.contains(&word));
    let month = month.map(|(value, _)| (value, false)).collect();
    [
        of(NUMBERS, true),
        of(NOT_SURE, false),
        month,
        of(TIMES, true),
    ]
    .concat()
}

/// What "meia" is at `at`: the half of what was said before it, half an hour,
/// noon, midnight or, in a telephone, a six. `None` for "no meio da tela". And
/// the "quarter" beside an hour.
fn half(words: &[String], at: usize, after_a_number: bool) -> Option<Number> {
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    if !is(word(at), &[HALF, &["quarter"]]) {
        return None;
    }
    let of = |digits: &[&str], to: usize, sure: bool| {
        Some(Number {
            digits: digits.iter().map(ToString::to_string).collect(),
            from: at,
            at: to,
            sure,
            goes_on: false,
        })
    };
    // "Half an hour".
    let an = usize::from(matches!(word(at + 1), "a" | "an"));
    let counted = rows(word(at + 1 + an)).next().is_some();
    let joined = |at: usize| is(word(at), &[JOINS]);
    let after =
        after_a_number && at > 1 && (joined(at - 1) || word(at - 1) == "a" && joined(at - 2));
    match (word(at), word(at + 1)) {
        ("quarter", "past" | "after") => of(&["15"], at, true),
        ("quarter", "to" | "till" | "til") => of(&["45"], at, true),
        ("quarter", _) => None,
        ("meio" | "medio", "dia") => of(&["12"], at + 1, true),
        ("meia" | "media", "noite" | "noche") => of(&["24", "0"], at + 1, true),
        _ if after => of(&[".5", "30"], at, true),
        (_, "past") => of(&["30"], at, true),
        _ if counted => of(&["0.5", "30"], at, true),
        ("meia", _) => of(&["6"], at, false),
        _ => None,
    }
}

/// The numbers of a text, in digits and in words, as digits.
fn numbers(words: &[String]) -> Vec<Number> {
    let mut found: Vec<Number> = Vec::new();
    // One that is still being said, what may be added to it, and its words.
    let mut open: Option<(u64, u64, usize, usize)> = None;
    let close = |open: &mut Option<(u64, u64, usize, usize)>, found: &mut Vec<Number>| {
        if let Some((value, _, from, at)) = open.take() {
            let number = Number::new(value.to_string(), at, true);
            found.push(Number { from, ..number });
        }
    };
    let mut next = 0;
    for (at, word) in words.iter().enumerate() {
        if at < next {
            continue;
        }
        if word == POINT {
            close(&mut open, &mut found);
            found.push(Number::new(word.clone(), at, true));
            continue;
        }
        if word.chars().any(|c| c.is_ascii_digit()) {
            close(&mut open, &mut found);
            let runs: Vec<&str> = word
                .split(|c: char| !c.is_ascii_digit())
                .filter(|run| !run.is_empty())
                .collect();
            match runs.as_slice() {
                // As it was written, zeros at the start included.
                [only] if *only == word && only.len() < 10 && !only.starts_with('0') => {
                    open = only.parse().ok().map(|value| (value, 0, at, at));
                }
                runs => {
                    let runs = runs.iter();
                    found.extend(runs.map(|run| Number::new(run.to_string(), at, true)));
                }
            }
            continue;
        }
        let is_near = |last: &Number| at - last.at <= 4;
        if let Some(half) = half(
            words,
            at,
            open.is_some() || found.last().is_some_and(is_near),
        ) {
            close(&mut open, &mut found);
            next = half.at + 1;
            found.push(half);
            continue;
        }
        if let Some((times, _)) = TIMES
            .iter()
            .find(|(_, words)| words.contains(&word.as_str()))
        {
            open = match open.take() {
                Some((value, _, from, _)) => {
                    // "One million two hundred thousand" has a million already.
                    let more = if *times == 100 { 1_000 } else { times * 1_000 };
                    let (whole, last) = (value / more * more, value % more);
                    Some((whole + last.max(1) * times, *times, from, at))
                }
                None => {
                    let has_one = at > 0 && is(&words[at - 1], &[ONES]);
                    Some((*times, *times, at - usize::from(has_one), at))
                }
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
                Some((so_far, free, from, _)) if *value > 0 && *value < free => {
                    Some((so_far + value, room, from, at))
                }
                other => {
                    open = other;
                    close(&mut open, &mut found);
                    Some((*value, room, at, at))
                }
            };
            continue;
        }
        // "vinte e um", "twenty one".
        let is_article = matches!(word.as_str(), "a" | "an");
        let one = values.contains(&(1, false)) && !is_article;
        if let Some((so_far, free, from, _)) = open
            && one
            && free > 1
        {
            open = Some((so_far + 1, 1, from, at));
            continue;
        }
        if !is(word, &[JOINS]) {
            close(&mut open, &mut found);
        }
        let after = words.get(at + 1).map_or("", String::as_str);
        let of_times = || TIMES.iter().any(|(_, words)| words.contains(&after));
        let is_of = is(word, &[ONES]) && of_times();
        if values.is_empty() || is_of || is_article && !is(after, &[AFTER_AN]) {
            continue;
        }
        let ends = found.last().map(|number| (number.at + 1, number.sure));
        found.push(Number {
            digits: values.iter().map(|(value, _)| value.to_string()).collect(),
            // "Uma hora" counts, and so does the last of "três dois um".
            // Alone it may only be an article.
            sure: one
                && (after == POINT
                    || rows(after).next().is_some()
                    || is(after, &[THIRDS])
                    || ends == Some((at, true))),
            ..Number::new(String::new(), at, false)
        });
    }
    close(&mut open, &mut found);
    found.sort_by_key(|number| (number.from, number.at));
    for at in 1..found.len() {
        let part = found[at - 1].at;
        if found[at].from != part + 2 {
            continue;
        }
        // "Half past nine" is 9:30, and "quarter to nine" is 8:45.
        match (words[part].as_str(), words[part + 1].as_str()) {
            (_, "past") | ("quarter", "after") => found.swap(at - 1, at),
            ("quarter", "to" | "till" | "til") => {
                for hour in &mut found[at].digits {
                    *hour = match hour.parse::<u64>() {
                        Ok(0) => "23".to_string(),
                        Ok(1) => "12".to_string(),
                        Ok(next) => (next - 1).to_string(),
                        Err(_) => continue,
                    };
                }
                found.swap(at - 1, at);
            }
            _ => {}
        }
    }
    for at in 1..found.len() {
        let (last, from) = (found[at - 1].at, found[at].from);
        let joined = from == last + 2 && is(&words[last + 1], &[JOINS]);
        // "Dois quilos e meio".
        found[at].goes_on = (from <= last + 1 || joined || found[at].digits[0] == ".5")
            && !is(&words[from], &[THIRDS]);
    }
    found
}

/// Every number that was not taken back is in the text, in the same order, and
/// none that was not said.
fn numbers_hold(
    said: &[String],
    kept: &[String],
    was: &[Number],
    is_now: &[Number],
    markers: usize,
    taken_back: &[bool],
) -> bool {
    let mut is_now = is_now.to_vec();
    if said
        .iter()
        .any(|word| rows(word).any(|row| MONEY.contains(&row)))
    {
        without_price_points(&mut is_now, was);
    }
    // "Três da tarde" is "15h", and never "3h".
    let is_early =
        said_later(said, was, taken_back) && !kept.iter().any(|word| is_later(word)) && {
            let hour = |digits: &String| digits.parse::<u64>().unwrap_or(0);
            let mut hours = is_now.iter().flat_map(|number| &number.digits);
            !hours.any(|digits| (12..=24).contains(&hour(digits)))
        };
    if is_early || changed_places(was, &is_now) {
        return false;
    }
    is_now.extend((1..=markers).map(|n| Number::new(n.to_string(), usize::MAX, false)));
    let later = said.iter().any(|word| is_later(word));
    let (was, is_now) = (&compared(was, said, kept), &compared(&is_now, kept, said));
    let (was_written, is_written) = (written(was), written(is_now));
    let held = |numbers: &[Number], other: &HashSet<String>| {
        let mut held = vec![false; numbers.len()];
        for (range, digits) in together(numbers) {
            if other.contains(&digits) || later && in_the_afternoon(&digits, other) {
                held[range].fill(true);
            }
        }
        held
    };
    let was_kept = was.iter().zip(held(was, &is_written));
    let was_said = is_now.iter().zip(held(is_now, &was_written));
    was_kept
        .filter(|(number, _)| number.sure && !taken_back[number.at])
        .chain(was_said.filter(|(number, _)| number.sure))
        .all(|(_, held)| held)
}

/// The `numbers` of `words`, to be looked for in the `other` text. What may be a
/// number and is a word of both is none: the "dos" of "dois dos pedidos" is no
/// 2. One that is only here is a number, as in "o terceiro pedido", unless it
/// says nothing alone or [`rows`] knows it, as it does "segunda".
fn compared(numbers: &[Number], words: &[String], other: &[String]) -> Vec<Number> {
    let word = |number: &Number| words.get(number.at).map_or("", String::as_str);
    let in_both = |number: &&Number| {
        let is_it = |other: &String| other == word(number);
        !number.sure && other.iter().any(is_it)
    };
    let says = |word: &str| {
        !word.is_empty() && !is(word, &[SMALL, FILLERS]) && rows(word).next().is_none()
    };
    let numbers = numbers.iter().filter(|number| !in_both(number));
    let compared = numbers.map(|number| Number {
        sure: number.sure || says(word(number)),
        ..number.clone()
    });
    compared.collect()
}

/// "Dezenove e noventa" and "nine dollars and five cents" are written with a
/// point that nobody said.
fn without_price_points(is_now: &mut Vec<Number>, was: &[Number]) {
    let same = |a: &Number, b: &Number| {
        a.digits[0].trim_start_matches('0') == b.digits[0].trim_start_matches('0')
    };
    let mut at = 1;
    while at + 1 < is_now.len() {
        let (whole, cents) = (&is_now[at - 1], &is_now[at + 1]);
        let is_price = is_now[at].is_point()
            && cents.digits[0].len() == 2
            && was
                .windows(2)
                .any(|said| same(&said[0], whole) && same(&said[1], cents));
        if is_price {
            is_now.remove(at);
        }
        at += 1;
    }
}

/// An hour of the afternoon: "três da tarde", "seven in the evening".
fn said_later(said: &[String], was: &[Number], taken_back: &[bool]) -> bool {
    let ends = |at: usize| was.iter().any(|number| number.at == at);
    let midnight = |at: usize| was.iter().any(|n| n.from < at && n.at == at);
    (0..said.len()).any(|at| {
        let mut before = (0..at).rev();
        is_later(&said[at])
            && !midnight(at)
            && !taken_back[at]
            && before
                .find(|at| !is(&said[*at], &[AFTER_AN_HOUR]))
                .is_some_and(ends)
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

/// Each number, and each few in a row as one: "nineteen ninety", "1.5". One
/// with a point is that number whole, and no part of it.
fn together(
    numbers: &[Number],
) -> impl Iterator<Item = (std::ops::RangeInclusive<usize>, String)> + '_ {
    let is_point = |at: usize| numbers.get(at).is_some_and(Number::is_point);
    let begins = move |at: usize| !is_point(at) && (at == 0 || !is_point(at - 1));
    (0..numbers.len())
        .filter(move |from| begins(*from))
        .flat_map(move |from| {
            let mut so_far = vec![String::new()];
            let mut ranges = Vec::new();
            for (at, number) in numbers[from..].iter().enumerate().take(NUMBERS_IN_ONE) {
                if at > 0 && !number.goes_on {
                    break;
                }
                let more = |digits: &String| {
                    let also = number.digits.iter();
                    also.map(|more| format!("{digits}{more}"))
                        .collect::<Vec<_>>()
                };
                so_far = so_far.iter().flat_map(more).take(MOST_READINGS).collect();
                ranges.extend((so_far.iter()).map(|digits| (from..=from + at, bare(digits))));
            }
            ranges
        })
}

/// Without the zeros at its start: "09" is 9, and "0.5" stays.
fn bare(digits: &str) -> String {
    let bare = digits.trim_start_matches('0');
    match bare.starts_with(|c: char| c.is_ascii_digit()) {
        true => bare.to_string(),
        false => format!("0{bare}"),
    }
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
            let words = with_points(words(&spoken(text)));
            let sure = numbers(&words).into_iter().filter(|n| n.sure);
            sure.map(|n| n.digits.join("|")).collect::<Vec<_>>()
        };
        assert_eq!(of("vinte e cinco entregas"), ["25"]);
        assert_eq!(of("quatrocentos e oitenta e dois"), ["482"]);
        assert_eq!(of("dois mil e vinte e seis"), ["2026"]);
        assert_eq!(of("three hundred and five, twenty one"), ["305", "21"]);
        assert_eq!(of("cinco mil, 5 mil, 5000"), ["5000", "5000", "5000"]);
        assert_eq!(of("dez doze quinze"), ["10", "12", "15"]);
        assert_eq!(of("às 10h30 e 09"), ["10", "30", "09"]);
        assert_eq!(of("one of the second ones once"), Vec::<String>::new());
        assert_eq!(of("um vírgula zero cinco"), ["1", ".", "0", "5"]);
        for one in ["1,5", "um vírgula cinco", "one point five"] {
            assert_eq!(of(one), ["1", ".", "5"], "{one}");
        }
        assert_eq!(
            of("R$ 1.250,50 or $1,200,000"),
            ["1250", ".", "50", "1200000"]
        );
        assert_eq!(of("192.168.0.1"), ["192", ".", "168", ".", "0", ".", "1"]);
        assert_eq!(
            of("one million two hundred thousand and three"),
            ["1200003"]
        );
        assert_eq!(
            of("três dois um, uma hora e uma tela"),
            ["3", "2", "1", "1"]
        );
        assert_eq!(of("um giga e meio, no meio da tela"), ["1", ".5|30"]);
        assert_eq!(of("meia hora ao meio dia"), ["0.5|30", "12"]);
        assert_eq!(of("half past nine"), ["9", "30"]);
        assert_eq!(of("tres mil millones"), ["3000000000"]);
        assert_eq!(of("in a week, a semana, half a week"), ["0.5|30"]);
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
        // No words at all.
        assert!(!takes(raw, "..."));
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

    /// The kind that hurts: a rate ten times higher, another month.
    #[test]
    fn a_fraction_an_amount_a_date_and_a_time_are_the_ones_that_were_said() {
        for (raw, cleaned) in [
            (
                "a multa é de um vírgula cinco por cento",
                "A multa é de 1,5%.",
            ),
            (
                "a taxa subiu de dois vírgula cinco pra três por cento",
                "A taxa subiu de 2,5% para 3%.",
            ),
            (
                "the build takes seven point five minutes",
                "The build takes 7.5 minutes.",
            ),
            (
                "it takes two and a half hours to finish",
                "It takes 2.5 hours to finish.",
            ),
            (
                "usa o python três ponto doze no servidor",
                "Usa o Python 3.12 no servidor.",
            ),
            (
                "o ip é um nove dois ponto um meia oito ponto zero ponto um",
                "O IP é 192.168.0.1.",
            ),
            (
                "o ip é dez ponto zero ponto zero ponto sete",
                "O IP é 10.0.0.7.",
            ),
            (
                "a conta deu mil duzentos e cinquenta reais e cinquenta centavos",
                "A conta deu R$ 1.250,50.",
            ),
            (
                "it costs nine dollars and five cents each",
                "It costs $9.05 each.",
            ),
            (
                "the budget is one million two hundred thousand dollars",
                "The budget is $1,200,000.",
            ),
            (
                "o telefone é nove nove oito sete meia cinco",
                "O telefone é 998765.",
            ),
            (
                "o limite é de meia hora por ligação",
                "O limite é de meia hora por ligação.",
            ),
            (
                "a reunião vai durar uma hora e meia",
                "A reunião vai durar 1h30.",
            ),
            (
                "the standup is at half past nine every day",
                "The standup is at 9:30 every day.",
            ),
            (
                "o backup roda à meia noite todo dia",
                "O backup roda à 0h todo dia.",
            ),
            (
                "the demo is at three in the afternoon",
                "The demo is at 3 PM.",
            ),
            (
                "the timeout is thirty seconds by default",
                "The timeout is 30s by default.",
            ),
            (
                "in a week we will know the answer",
                "In 1 week we will know the answer.",
            ),
            (
                "a temperatura chegou a menos dois graus",
                "A temperatura chegou a -2 graus.",
            ),
            (
                "o evento é dia doze de maio no estúdio",
                "O evento é dia 12/05 no estúdio.",
            ),
            (
                "it may rain in may so bring the tent",
                "It may rain in May, so bring the tent.",
            ),
            (
                "a dose é de zero vírgula duzentos e cinquenta gramas",
                "A dose é de 0,250 g.",
            ),
            (
                "o voo dura três horas e quarenta minutos",
                "O voo dura 3h40.",
            ),
            (
                "we run the tests everyday at noon",
                "We run the tests every day at noon.",
            ),
            ("i'm free at nine tomorrow", "I am free at 9 tomorrow."),
            (
                "let's meet on tuesday no wait tuesday is a holiday let's meet on friday",
                "Let's meet on Friday.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "a multa é de um vírgula cinco por cento",
                "A multa é de 15%.",
            ),
            (
                "a multa é de um vírgula cinco por cento",
                "A multa é de 5%.",
            ),
            (
                "a multa é de quinze por cento ao mês",
                "A multa é de 1,5% ao mês.",
            ),
            (
                "the rate went from two point five to one point seven",
                "The rate went from 2.7 to 1.5.",
            ),
            (
                "the server is at ten dot zero dot zero dot seven",
                "The server is at 10.0.7.",
            ),
            (
                "it takes two and a half hours to finish",
                "It takes 2 hours to finish.",
            ),
            (
                "custa vinte e nove reais e noventa centavos",
                "Custa R$ 2.990.",
            ),
            (
                "it costs nine dollars and five cents each",
                "It costs $9.50 each.",
            ),
            (
                "a conta deu mil duzentos e cinquenta reais",
                "A conta deu R$ 12,50.",
            ),
            (
                "liga pro nove oito sete seis cinco quatro três dois um",
                "Liga pro 98765432.",
            ),
            (
                "o limite é de meia hora por ligação",
                "O limite é de uma hora por ligação.",
            ),
            (
                "o limite é de uma hora por ligação",
                "O limite é de meia hora por ligação.",
            ),
            (
                "o prazo é de uma semana pra equipe toda",
                "O prazo é de semana para a equipe toda.",
            ),
            (
                "a reunião vai durar uma hora e meia",
                "A reunião vai durar uma hora.",
            ),
            (
                "marca às oito da manhã com o bruno",
                "Marca às 8 da noite com o Bruno.",
            ),
            ("the demo is at nine in the morning", "The demo is at 9 PM."),
            (
                "o backup roda à meia noite todo dia",
                "O backup roda ao meio-dia todo dia.",
            ),
            (
                "a reunião é daqui a duas semanas na sala azul",
                "A reunião é daqui a dois meses na sala azul.",
            ),
            (
                "it costs nine dollars and five cents each",
                "It costs $9.5 each.",
            ),
            (
                "o backup roda à meia noite todo dia",
                "O backup roda todo dia.",
            ),
            (
                "espera cinco minutos antes de tentar de novo",
                "Espera 5 antes de tentar de novo.",
            ),
            (
                "o pedido tem quinze caixas de papel",
                "O pedido tem 15k caixas de papel.",
            ),
            (
                "the job runs every fifteen minutes on weekdays",
                "The job runs every 15s on weekdays.",
            ),
            (
                "o arquivo tem cinco megabytes no total",
                "O arquivo tem 5 gigabytes no total.",
            ),
            ("custa cinquenta libras por mês", "Custa R$ 50 por mês."),
            (
                "a temperatura chegou a dois graus ontem",
                "A temperatura chegou a -2 graus ontem.",
            ),
            (
                "a entrega ficou pra maio com a equipe da norte",
                "A entrega ficou para março com a equipe da Norte.",
            ),
            (
                "the meeting is in march with the studio",
                "The meeting is in May with the studio.",
            ),
            (
                "o evento é dia doze de maio no estúdio",
                "O evento é dia 12 no estúdio.",
            ),
            (
                "manda na quarta feira de manhã sem falta",
                "Manda na quinta-feira de manhã, sem falta.",
            ),
            (
                "send it tomorrow before the call starts",
                "Send it today before the call starts.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn which_day_which_week_and_which_of_them_are_as_they_were_said() {
        for (raw, cleaned) in [
            (
                "the meeting is at a quarter past nine tomorrow",
                "The meeting is at 9:15 tomorrow.",
            ),
            (
                "the meeting is at quarter to nine tomorrow",
                "The meeting is at 8:45 tomorrow.",
            ),
            (
                "the meeting is at quarter to one tomorrow",
                "The meeting is at 12:45 tomorrow.",
            ),
            (
                "the meeting is at quarter to nine in the evening",
                "The meeting is at 20:45.",
            ),
            (
                "half past nine or ten works for me tomorrow",
                "9:30 or 10 works for me tomorrow.",
            ),
            (
                "um a entrega é depois de amanhã na loja né",
                "A entrega é depois de amanhã na loja.",
            ),
            (
                "a entrega foi antes de ontem na loja do centro da cidade",
                "A entrega foi anteontem na loja do centro da cidade.",
            ),
            (
                "it's tomorrow no wait the day after tomorrow with the studio",
                "It's the day after tomorrow with the studio.",
            ),
            (
                "we ship it next uh friday to everyone",
                "We ship it next Friday to everyone.",
            ),
            (
                "we ship it next week no wait this week to everyone",
                "We ship it this week to everyone.",
            ),
            (
                "a gente entrega essa semana sem falta né",
                "A gente entrega esta semana, sem falta.",
            ),
            (
                "o relatório cobre os últimos três meses de vendas",
                "O relatório cobre os últimos 3 meses de vendas.",
            ),
            (
                "a gente assinou há duas semanas atrás com o estúdio",
                "A gente assinou há 2 semanas com o estúdio.",
            ),
            (
                "um this may be the wrong file for the client",
                "It may be the wrong file for the client.",
            ),
            (
                "dois terços dos pedidos atrasaram esta semana",
                "2/3 dos pedidos atrasaram esta semana.",
            ),
            (
                "one third of the orders were late this week",
                "A third of the orders were late this week.",
            ),
            (
                "dois dos pedidos atrasaram esta semana",
                "2 dos pedidos atrasaram esta semana.",
            ),
            (
                "the studio is on the third floor of the building",
                "The studio is on the 3rd floor of the building.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "the meeting is at quarter past nine tomorrow",
                "The meeting is at 9:45 tomorrow.",
            ),
            (
                "the meeting is at quarter past nine tomorrow",
                "The meeting is at nine tomorrow.",
            ),
            (
                "the meeting is at quarter to nine tomorrow",
                "The meeting is at 9:15 tomorrow.",
            ),
            (
                "the meeting is at quarter to nine tomorrow",
                "The meeting is at 9:45 tomorrow.",
            ),
            (
                "a entrega é depois de amanhã na loja",
                "A entrega é amanhã na loja.",
            ),
            (
                "a entrega é amanhã na loja do centro",
                "A entrega é depois de amanhã na loja do centro.",
            ),
            (
                "a entrega foi anteontem na loja do centro",
                "A entrega foi ontem na loja do centro.",
            ),
            (
                "the call is the day after tomorrow with the studio",
                "The call is tomorrow with the studio.",
            ),
            (
                "la entrega es pasado mañana en la tienda",
                "La entrega es mañana en la tienda.",
            ),
            (
                "we ship the new version next month to everyone",
                "We ship the new version this month to everyone.",
            ),
            (
                "we ship the new version next month to everyone",
                "We ship the new version in a month to everyone.",
            ),
            (
                "let's talk friday about the budget with mira",
                "Let's talk this Friday about the budget with Mira.",
            ),
            (
                "a gente entrega na semana que vem sem falta",
                "A gente entrega nesta semana sem falta.",
            ),
            (
                "a gente entregou na semana passada sem falta",
                "A gente entregou na semana sem falta.",
            ),
            (
                "a gente entrega na próxima sexta feira sem falta",
                "A gente entrega na sexta-feira sem falta.",
            ),
            (
                "o contrato vence no próximo ano sem multa",
                "O contrato vence neste ano sem multa.",
            ),
            (
                "the report covers the next three months of sales",
                "The report covers these three months of sales.",
            ),
            (
                "viajo no próximo fim de semana com a mira",
                "Viajo neste fim de semana com a Mira.",
            ),
            (
                "i travel next weekend with mira and bruno",
                "I travel this weekend with Mira and Bruno.",
            ),
            (
                "this week is full so let's talk next friday or next monday",
                "This week is full, so let's talk next Friday or this Monday.",
            ),
            (
                "let's meet next june with the whole team",
                "Let's meet this June with the whole team.",
            ),
            (
                "we signed the contract two weeks ago with the studio",
                "We signed the contract in two weeks with the studio.",
            ),
            (
                "um terço dos pedidos atrasou esta semana",
                "Dois terços dos pedidos atrasaram esta semana.",
            ),
            (
                "um terço dos pedidos atrasou esta semana",
                "O terço dos pedidos atrasou esta semana.",
            ),
            (
                "a third of the orders were late this week",
                "A quarter of the orders were late this week.",
            ),
            (
                "two thirds of the orders were late this week",
                "23 of the orders were late this week.",
            ),
            (
                "dois dos pedidos atrasaram esta semana",
                "Um dos pedidos atrasou esta semana.",
            ),
            (
                "o segundo pedido da norte atrasou de novo",
                "O terceiro pedido da Norte atrasou de novo.",
            ),
            (
                "o terceiro pedido da norte atrasou de novo",
                "O pedido da Norte atrasou de novo.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn what_is_said_short_is_written_whole_beside_a_day_too() {
        for (raw, cleaned) in [
            (
                "a loja fechada nesta semana pra reforma",
                "A loja está fechada nesta semana para reforma.",
            ),
            (
                "o prazo do projeto tá dois dias atrasado né",
                "O prazo do projeto está dois dias atrasado.",
            ),
            (
                "a obra do estúdio tá três semanas atrasada",
                "A obra do estúdio está três semanas atrasada.",
            ),
            (
                "o relatório tá um mês atrasado e ninguém viu",
                "O relatório está um mês atrasado e ninguém viu.",
            ),
            (
                "já tá de noite então eu mando isso amanhã",
                "Já está de noite, então eu mando isso amanhã.",
            ),
            (
                "já tá tarde pra mandar o contrato hoje",
                "Já está tarde para mandar o contrato hoje.",
            ),
            (
                "o servidor tá há dois dias fora do ar",
                "O servidor está há dois dias fora do ar.",
            ),
            (
                "o servidor tá dois dias fora do ar já",
                "O servidor está há dois dias fora do ar já.",
            ),
            (
                "o cliente tá segunda e terça no escritório",
                "O cliente está segunda e terça no escritório.",
            ),
            (
                "tô vendo que o plano tá cinco dias pra vencer",
                "Estou vendo que o plano está a cinco dias de vencer.",
            ),
            (
                "hoje tá um dia lindo pra gravar o vídeo do estúdio",
                "Hoje está um dia lindo para gravar o vídeo do estúdio.",
            ),
            (
                "ela tá de tarde no escritório e de manhã em casa",
                "Ela está de tarde no escritório e de manhã em casa.",
            ),
            (
                "o servidor tá uns três dias caindo toda noite",
                "O servidor está há uns três dias caindo toda noite.",
            ),
            (
                "o prazo tá dois dias atrasado de novo",
                "O prazo está dois dias atrasado de novo.",
            ),
            (
                "tá marcado pra sexta de manhã com a mira",
                "Está marcado para sexta de manhã com a Mira.",
            ),
            (
                "tá segunda a gente fala com o cliente novo",
                "Segunda a gente fala com o cliente novo.",
            ),
            (
                "tá semana que vem a gente entrega o layout",
                "Semana que vem a gente entrega o layout.",
            ),
            (
                "tá então na próxima semana a gente entrega o layout",
                "Então, na próxima semana a gente entrega o layout.",
            ),
            (
                "os pedidos tão três semanas atrasados na norte",
                "Os pedidos estão três semanas atrasados na Norte.",
            ),
            (
                "a loja tava um mês fechada pra reforma",
                "A loja estava um mês fechada para reforma.",
            ),
            (
                "tô de tarde no estúdio e de noite em casa",
                "Estou de tarde no estúdio e de noite em casa.",
            ),
            (
                "tô dois dias sem internet aqui no estúdio né",
                "Estou dois dias sem internet aqui no estúdio.",
            ),
            (
                "a entrega tá pra segunda né no estúdio",
                "A entrega está para segunda no estúdio.",
            ),
            (
                "tá de noite aí né e a loja já fechou",
                "Está de noite aí e a loja já fechou.",
            ),
            (
                "manda isso pro mês que vem tá sem falta",
                "Manda isso para o mês que vem, sem falta.",
            ),
            (
                "essa semana tá cheia então fica pra próxima",
                "Essa semana está cheia, então fica para a próxima.",
            ),
            (
                "o contrato tá este mês com a ana na norte",
                "O contrato está este mês com a Ana na Norte.",
            ),
            (
                "a agenda da ana está terça e quinta livre",
                "A agenda da Ana está terça e quinta livre.",
            ),
            (
                "la tienda está dos días cerrada por la obra",
                "La tienda está 2 días cerrada por la obra.",
            ),
            (
                "tá bom semana passada foi o joão essa semana sou eu",
                "Tá bom, semana passada foi o João, essa semana sou eu.",
            ),
            (
                "o tempo tá bom hoje mas tá noite já",
                "O tempo está bom hoje, mas já está noite.",
            ),
            (
                "o servidor tá um ano sem atualização pelo que vi",
                "O servidor está um ano sem atualização pelo que vi.",
            ),
            (
                "o relatório tava pra sexta mas tá segunda agora",
                "O relatório estava para sexta, mas está segunda agora.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "o prazo tá pra semana que vem na norte",
                "O prazo está para esta semana na Norte.",
            ),
            (
                "a entrega tá na semana que vem no estúdio",
                "A entrega está nesta semana no estúdio.",
            ),
            (
                "tá marcado pra sexta de manhã com a mira",
                "Está marcado para esta sexta de manhã com a Mira.",
            ),
            (
                "a gente entrega na sexta de manhã na loja",
                "A gente entrega esta sexta de manhã na loja.",
            ),
            (
                "o prazo tá dois dias atrasado de novo",
                "O prazo está três dias atrasado de novo.",
            ),
            (
                "o prazo tá dois dias atrasado de novo",
                "O prazo está dois meses atrasado de novo.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
        // A name that begins like it is that name.
        let raw = "fala com o time do estabile hoje de tarde";
        let hints = ["Estável".to_string()];
        let cleaned = "Fala com o time do Estável hoje de tarde.";
        assert!(accept(raw, cleaned, &hints).is_some());
    }

    #[test]
    fn one_hundred_with_its_cents_is_one_amount() {
        for (raw, cleaned) in [
            (
                "one hundred dollars and fifty cents is the total",
                "$100.50 is the total.",
            ),
            (
                "the invoice is one hundred dollars and fifty cents",
                "The invoice is $100.50.",
            ),
            (
                "the invoice is one thousand dollars and fifty cents",
                "The invoice is $1,000.50.",
            ),
            (
                "the invoice is one thousand two hundred dollars and fifty cents",
                "The invoice is $1,200.50.",
            ),
            (
                "the invoice is one million two hundred thousand dollars and ten cents",
                "The invoice is $1,200,000.10.",
            ),
            (
                "the invoice is a hundred dollars and fifty cents",
                "The invoice is $100.50.",
            ),
            (
                "the total is one hundred and five dollars and fifty cents",
                "The total is $105.50.",
            ),
            (
                "a nota deu um mil e duzentos reais e cinquenta centavos",
                "A nota deu R$ 1.200,50.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        for (raw, cleaned) in [
            (
                "the invoice is one hundred dollars and fifty cents",
                "The invoice is $101.50.",
            ),
            (
                "the invoice is one hundred dollars and fifty cents",
                "The invoice is $150.",
            ),
            (
                "the invoice is one hundred dollars and fifty cents",
                "The invoice is $200.50.",
            ),
            (
                "the invoice is one thousand two hundred dollars and fifty cents",
                "The invoice is $1,250.",
            ),
            (
                "the first hundred orders were late again this week",
                "The hundred orders were late again this week.",
            ),
        ] {
            assert!(!takes(raw, cleaned), "{raw}: {cleaned}");
        }
    }

    #[test]
    fn nothing_says_the_contrary_of_what_was_said() {
        for (raw, cleaned) in [
            (
                "we are not going to Bern and we are also not going to Basel",
                "We are going to Bern and we are also not going to Basel.",
            ),
            (
                "Paul said no to the contract and Anna wants to sign it",
                "Anna wants to sign it.",
            ),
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
        for (raw, cleaned) in [
            (
                "I don't I don't want to go there today",
                "I don't want to go there today.",
            ),
            (
                "please don't uh please don't send the email yet",
                "Please don't send the email yet.",
            ),
            ("I can't can't make it today", "I can't make it today."),
            (
                "I'm not you know I'm not ready for that",
                "I'm not ready for that.",
            ),
            (
                "I can't like I can't open the file",
                "I can't open the file.",
            ),
        ] {
            assert!(takes(raw, cleaned), "{raw}: {cleaned}");
        }
        assert!(!takes(
            "if you don't know don't guess the number",
            "If you know, don't guess the number."
        ));
        assert!(!takes(
            "I don't know and I don't care about it",
            "I know and I don't care about it."
        ));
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
