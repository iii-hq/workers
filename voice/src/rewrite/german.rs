//! German, written with the words that [`super::holds`] knows.
//!
//! Its lists are for all languages at once, and German spells too many words
//! like another one's ("was", "die", "um", "fast"), joins its numbers into one
//! ("einundzwanzig") and tells the time by the hour that comes: "halb zehn" is
//! 9:30. So what was said and the reply are both [`read`] first, and compared
//! after that. A word that is not here stays as it is. [`says_another`] has what
//! a German sentence turns on and the lists do not.

use super::{CORRECTS, DENIALS, MONEY, MONTHS, ORDER, STARTS_AGAIN, common, in_order, is, rows};

/// The words that become one the lists have. Without accents, and with "ss".
/// Two German words are one here only when they say the same: what the lists
/// let go or swap ("has" and "will", "for" and "from", "you" and "me") has its
/// German word here, and one that means something in a list by accident has
/// another ending.
#[rustfmt::skip]
const WORDS: &[(&str, &[&str])] = &[
    // Fillers. Each its own, or one that was said lets another one come.
    ("uh", &["ah", "ahm", "ahmm", "oh", "ohm", "eh", "ehm", "em", "hm", "hmm", "mhm", "tja", "naja", "na", "ne", "ach", "gell"]),
    ("well", &["also"]), ("basically", &["sozusagen"]), ("please", &["bitte"]),
    // What denies or doubts, and its opposites.
    ("no", &["nein", "nee", "no"]), ("kein", &["kein", "keine", "keinen", "keinem", "keiner", "keines", "keins"]),
    ("never", &["nie", "niemals", "keinesfalls", "keineswegs"]), ("none", &["nirgends", "nirgendwo"]), ("nobody", &["niemand", "niemanden", "niemandem"]), ("nothing", &["nichts", "nix"]),
    ("neither", &["weder"]), ("except", &["ausser"]), ("almost", &["fast", "beinahe", "beinah", "nahezu"]),
    ("maybe", &["vielleicht", "eventuell", "evtl", "moglicherweise", "womoglich"]),
    ("avoid", &["vermeide", "vermeiden", "vermeidet"]), ("stop", &["stopp", "stoppe", "stoppen", "stoppt"]),
    ("somebody", &["jemand", "jemanden", "jemandem"]), ("always", &["immer"]),
    // Questions. "Was" is in [`told`].
    ("who", &["wer", "wen", "wem"]), ("whose", &["wessen"]), ("when", &["wann"]), ("why", &["warum", "wieso", "weshalb"]),
    // What is and what was are near each other in their letters.
    ("wirdx", &["wird", "wirst", "werden", "werdet"]), ("became", &["wurde", "wurden", "wurdest"]),
    ("heldonce", &["hatte", "hatten", "hattest"]), ("hadto", &["musste", "mussten"]),
    ("wishedto", &["wollte", "wollten"]), ("oughtonce", &["sollte", "sollten"]),
    ("which", &["welche", "welcher", "welches", "welchen", "welchem"]),
    // Words that say nothing alone.
    ("the", &["der", "die", "das", "den", "dem", "des"]), ("a", &["ein", "eine", "einen", "einem", "einer", "eines"]),
    ("and", &["und"]), ("or", &["oder"]), ("but", &["aber"]), ("that", &["dass"]), ("if", &["wenn", "falls"]),
    ("because", &["weil"]), ("then", &["dann"]), ("it", &["es", "s"]), ("in", &["in", "im", "am", "ins"]),
    // Whatever its case is.
    ("mir", &["mich", "mir"]), ("dir", &["dich", "dir"]), ("mein", &["mein", "meine", "meinen", "meinem", "meiner", "meines"]),
    ("dein", &["dein", "deine", "deinen", "deinem", "deiner", "deines"]),
    ("unser", &["unser", "unsere", "unseren", "unserem", "unserer", "unseres"]),
    ("standing", &["an", "ans"]), ("von", &["von", "vom"]), ("bei", &["bei", "beim"]), ("zu", &["zu", "zum", "zur"]),
    ("fur", &["fur", "furs"]), ("vor", &["vor", "vorm"]), ("auf", &["auf", "aufs", "aufm"]), ("uber", &["uber", "ubers"]),
    // The lists have these for another language.
    ("umx", &["um", "ums"]), ("erx", &["er"]), ("wille", &["will", "willst", "wollen", "wollt"]),
    // What one may, must and wants to are near each other in their letters.
    ("sollx", &["soll", "sollst", "sollen", "sollt"]), ("mussx", &["muss", "musst", "mussen"]),
    ("darfx", &["darf", "darfst", "durfen", "durft"]), ("kannx", &["kann", "kannst", "konnen", "konnt"]), ("sox", &["so"]), ("dax", &["da"]),
    // Lists.
    ("first", &["erstens"]), ("second", &["zweitens"]), ("third", &["drittens"]), ("fourth", &["viertens"]),
    ("fifth", &["funftens"]), ("finally", &["schliesslich", "zuletzt"]), ("afterwards", &["danach"]), ("point", &["punkt"]),
    // Which day it is.
    ("this", &["dieser", "diese", "dieses", "diesen", "diesem"]),
    ("next", &["nachste", "nachster", "nachstes", "nachsten", "nachstem", "kommende", "kommender", "kommendes", "kommenden"]),
    ("last", &["letzte", "letzter", "letztes", "letzten", "letztem", "vergangene", "vergangener", "vergangenes",
        "vergangenen", "vorige", "voriger", "voriges", "vorigen"]),
    ("few", &["paar"]),
    ("today", &["heute", "heut"]), ("yesterday", &["gestern"]), ("day after tomorrow", &["ubermorgen"]),
    ("day before yesterday", &["vorgestern"]), ("morning", &["morgens", "vormittag", "vormittags"]),
    ("noon", &["mittag", "mittags"]), ("afternoon", &["nachmittag", "nachmittags"]), ("evening", &["abend", "abends"]),
    ("madrugada", &["nacht", "nachts"]), ("midnight", &["mitternacht"]),
    ("january", &["januar", "janner"]), ("february", &["februar"]), ("march", &["marz"]), ("april", &["april"]),
    ("may", &["mai"]), ("june", &["juni"]), ("july", &["juli"]), ("august", &["august"]), ("october", &["oktober"]),
    ("december", &["dezember"]),
    // What is counted. One of it is "an hour", and a "second" is also the next.
    ("secs", &["sekunde", "sekunden"]), ("minutes", &["minuten"]), ("hour", &["stunde"]), ("hours", &["stunden"]),
    ("day", &["tag"]), ("days", &["tage", "tagen"]), ("week", &["woche"]), ("weeks", &["wochen"]),
    ("weekend", &["wochenende", "wochenenden"]), ("month", &["monat"]), ("months", &["monate", "monaten"]),
    ("year", &["jahr"]), ("years", &["jahre", "jahren"]), ("trimestre", &["quartal", "quartals"]),
    ("percent", &["prozent"]), ("francs", &["franken", "chf", "sfr"]), ("comma", &["komma"]),
    ("centimeter", &["zentimeter"]), ("millimeter", &["millimeter"]), ("gram", &["gramm"]), ("kilogram", &["kilogramm"]),
    ("million", &["million", "millionen", "mio"]),
    ("half", &["halb", "halbe", "halben", "halber", "halbes"]),
    ("slash", &["schragstrich"]), ("dash", &["bindestrich"]), ("underscore", &["unterstrich"]),
    // Each says how often, and they look alike.
    ("taglich", &["taglich", "tagliche", "taglichen", "taglicher", "tagliches"]),
    ("wochentlich", &["wochentlich", "wochentliche", "wochentlichen", "wochentlicher", "wochentliches"]),
    ("monatlich", &["monatlich", "monatliche", "monatlichen", "monatlicher", "monatliches"]),
    ("jahrlich", &["jahrlich", "jahrliche", "jahrlichen", "jahrlicher", "jahrliches"]),
    ("stundlich", &["stundlich", "stundliche", "stundlichen", "stundlicher", "stundliches"]),
];
/// The days, which are also the start of "Montagabend".
const WEEK: &[(&str, &str)] = &[
    ("montag", "monday"),
    ("dienstag", "tuesday"),
    ("mittwoch", "wednesday"),
    ("donnerstag", "thursday"),
    ("freitag", "friday"),
    ("samstag", "saturday"),
    ("sonnabend", "saturday"),
    ("sonntag", "sunday"),
];
/// Before "morgen" that is the morning, and not tomorrow.
const BEFORE_A_MORNING: &[&str] = &[
    "am",
    "jeden",
    "guten",
    "heute",
    "gestern",
    "vorgestern",
    "ubermorgen",
    "diesen",
    "den",
    "der",
];
/// Before "Moment" and "Korrektur" that take back: "um drei Moment um vier". In
/// "im selben Moment" they are a thing.
const BEFORE_A_NEW_ONE: &[&str] = &["nein", "ah", "ach", "ahm", "halt", "oh", "ups"];
const SAYS: &[&str] = &[
    "leider",
    "sagt",
    "sagte",
    "sagen",
    "sag",
    "gesagt",
    "ja",
    "oder",
    "und",
    "heisst",
    "statt",
    "lautet",
    "ein",
    "klares",
    "meint",
    "meinte",
    "ist",
    "war",
    "sage",
    "findet",
    "antwortet",
    "antwortete",
    "schreibt",
    "schrieb",
];
/// Before "halt" it is an order: "bitte halt den Server an".
const BEFORE_AN_ORDER: &[&str] = &["bitte", "und", "oder", "aber", "nein", "dann", "jetzt"];
/// Spans that were so long ago: "vor zwei Wochen".
const AGO: &[&str] = &[
    "tag", "tage", "tagen", "woche", "wochen", "monat", "monate", "monaten", "jahr", "jahre",
    "jahren",
];
/// With a number before them they count, and tell no hour: "zehn vor acht Leuten"
/// is one of the few that is misread, on both sides alike.
const COUNTED: &[&str] = &[
    "sekunden", "minuten", "stunde", "stunden", "prozent", "euro", "franken", "chf", "uhren",
];

const UNITS: &[(u64, &[&str])] = &[
    (0, &["null"]),
    (1, &["ein", "eins"]),
    (2, &["zwei", "zwo"]),
    (3, &["drei"]),
    (4, &["vier"]),
    (5, &["funf"]),
    (6, &["sechs"]),
    (7, &["sieben"]),
    (8, &["acht"]),
    (9, &["neun"]),
    (10, &["zehn"]),
    (11, &["elf"]),
    (12, &["zwolf"]),
    (13, &["dreizehn"]),
    (14, &["vierzehn"]),
    (15, &["funfzehn"]),
    (16, &["sechzehn"]),
    (17, &["siebzehn"]),
    (18, &["achtzehn"]),
    (19, &["neunzehn"]),
];
const TENS: &[(u64, &str)] = &[
    (20, "zwanzig"),
    (30, "dreissig"),
    (40, "vierzig"),
    (50, "funfzig"),
    (60, "sechzig"),
    (70, "siebzig"),
    (80, "achtzig"),
    (90, "neunzig"),
];
/// What a number is joined with, and what it counts then: "zweimal",
/// "zehnjährig".
const AFTER_A_NUMBER: &[(&str, &str)] = &[
    ("mal", "times"),
    ("fach", "fach"),
    ("jahrig", "years"),
    ("tagig", "days"),
    ("stundig", "hours"),
    ("minutig", "minutes"),
    ("wochig", "weeks"),
    ("monatig", "months"),
    ("prozentig", "percent"),
    ("stellig", "stellig"),
    ("seitig", "seitig"),
    ("teilig", "teilig"),
];
const ENDINGS: &[&str] = &["en", "er", "es", "em", "e"];

/// Without one of these, or with one more, a German sentence says another
/// thing: "mach es an" and "mach es aus", "vor Freitag" and "nach Freitag",
/// "ruf mich an" and "ruf dich an". As [`read`] writes them.
#[rustfmt::skip]
const STAYS: &[&str] = &[
    "standing", "hinein", "umx", "mit", "bei", "aus", "auf", "zu", "ab", "vor", "nach", "bis", "von", "fur", "uber", "unter",
    "gegen", "durch", "seit", "statt", "zwischen", "wahrend", "trotz", "wegen", "or", "if", "because", "bevor", "nachdem",
    "kaum", "nur", "nochmal", "mindestens", "hochstens", "maximal", "minimal", "fruhestens", "spatestens", "wille", "sollx", "mussx", "darfx", "kannx", "wahrscheinlich",
    "taglich", "wochentlich", "monatlich", "jahrlich", "stundlich",
    "ich", "du", "erx", "wir", "sie", "ihr", "man", "mir", "dir", "uns", "euch", "ihm", "ihn", "ihnen", "mein", "dein", "unser",
];
/// After "ein" at the end of its sentence, where it is no article: "stell die
/// Produktion ein".
const AFTER_A_VERB: &[&str] = &[
    "und", "aber", "oder", "sondern", "bevor", "dann", "weil", "damit", "wenn", "nein",
];
/// These take something back only before what comes in its place.
const CORRECTIONS: &[(&str, &str)] = &[
    ("moment", "wait"),
    ("warte", "wait"),
    ("korrektur", "correction"),
    ("quatsch", "oops"),
    ("hoppla", "oops"),
    ("ups", "oops"),
    ("entschuldigung", "sorry"),
    ("sorry", "sorry"),
];
/// "Er hätte" and "er hatte" are not the same, and the accents are gone.
const MIGHT: &[(&str, &str)] = &[
    ("hätt", "mightown"),
    ("könnt", "mightbe"),
    ("würd", "supposing"),
    ("wär", "itis"),
    ("müsst", "oughtto"),
    ("dürft", "allowing"),
];
/// Two words said as one.
const WITH_AN_ES: &[&str] = &[
    "wenns", "gehts", "gibts", "hats", "wars", "machs", "ists", "nehms", "habs", "obs",
];
/// A question may begin with one of these: "ist der Server down".
#[rustfmt::skip]
const ASKS_FIRST: &[&str] = &[
    "sollx", "mussx", "darfx", "kannx", "wille", "wirdx", "became", "heldonce", "hadto", "wishedto", "oughtonce",
    "ist", "sind", "war", "waren", "hat", "haben", "habt", "konnte", "konnten", "gibt", "geht", "lauft", "kommt",
];
/// "Einschalten" and "ausschalten", "aktivieren" and "deaktivieren". One that
/// begins with another comes first.
#[rustfmt::skip]
const TURNS: &[&str] = &[
    "herunter", "herauf", "runter", "hinauf", "rauf", "hoch", "unter", "uber", "zuruck", "gegen", "vor", "nach", "ein",
    "aus", "auf", "ent", "ver", "miss", "weg", "los", "mit", "hin", "her", "um", "an", "ab", "zu", "be", "de", "un",
    "ge", "ex", "in", "im", "il", "ir", "off", "on", "frei",
];
/// The rest of such a word has as many letters or more.
const LETTERS_OF_A_REST: usize = 4;
/// Who does it, right after the verb of a question. As [`read`] writes them.
const WHO: &[&str] = &["ich", "du", "erx", "it", "wir", "sie", "ihr", "man"];

/// German, and nothing in another language here.
#[rustfmt::skip]
const GERMAN: &[&str] = &[
    "ich", "nicht", "und", "ist", "ein", "eine", "einen", "einem", "einer", "wir", "auf", "fur", "nein", "bitte", "heute",
    "gestern", "auch", "euch", "sie", "kein", "keine", "keinen", "habe", "haben", "kann", "konnen", "zum", "zur", "uhr",
    "oder", "aber", "wenn", "dann", "schon", "dir", "dich", "mich", "sind", "wird", "beim", "nur", "sich", "soll",
    "sollen", "muss", "mussen", "dass", "weil", "januar", "februar", "marz", "oktober", "dezember", "einfach", "alles",
    "vergiss", "schick", "schreib", "sag", "frag", "jetzt", "danke", "sehr", "diese", "dieser", "dieses", "diesen",
    "meine", "dein", "deine", "unser", "unsere", "warum", "welche", "etwas", "losch", "stell", "ruf", "treffen",
    "niemand", "jemand", "nichts", "nie", "niemals", "kommt", "kommen", "geht", "gehen", "macht", "machen", "nochmal",
    "vielleicht", "wurde", "wurden", "werden", "sollte", "sollten", "musst", "brauchen", "braucht", "gibt",
    "ohne", "sondern", "deshalb", "damit", "leider", "gerade", "taglich", "wochentlich", "monatlich", "woche", "monat",
    "jahr", "stunden", "minuten", "abend", "nachmittag", "lass", "gib", "hol", "nimm", "bestell", "trag", "erinnere",
    "mach", "schalte", "schalt", "stelle", "prufe", "pruf", "offne", "schliess", "bring", "bringt", "kauf", "wo", "wohin",
    "uberweis", "treffe", "fahrt", "fahre", "fahren", "steht", "liegt", "bleibt", "dauert", "kostet", "ob", "wieder",
];
/// Another one has them too, or a name.
#[rustfmt::skip]
const PERHAPS_GERMAN: &[&str] = &[
    "uns", "das", "die", "den", "dem", "des", "im", "am", "an", "um", "es", "du", "er", "was", "hat", "war", "der", "mit",
    "zu", "morgen", "noch", "wie", "von", "vom", "mir", "nach", "vor", "uber", "aus", "bei", "immer", "mein", "in",
];
/// Small words of the other languages, without those that German has too.
#[rustfmt::skip]
const OTHERS: &[&str] = &[
    "the", "and", "to", "of", "is", "it", "you", "we", "they", "that", "this", "for", "with", "my", "are", "be", "have",
    "not", "at", "on", "me", "by", "from", "or", "he", "she", "add", "about", "next", "please", "send", "tell", "call", "meet", "when", "if", "i", "o", "os", "que", "de", "para", "com", "uma", "nao", "eu", "ele", "por", "em", "el", "los", "las", "y",
    "en", "con", "una", "lo", "se", "le", "les", "et", "est", "pas", "het", "een", "van", "niet", "ik", "op", "ook", "voor", "naar", "pra", "ao", "ou", "mas", "il", "di", "che",
];

/// Whether a text is in German, by its small words, its days and its numbers.
/// One is not enough, nor are those that another language has too, and a few of
/// another one do not change it: "das ist the best of".
pub fn is_german(text: &str) -> bool {
    let (mut sure, mut perhaps, mut others, mut marks) = (0, 0, 0, 0);
    for word in &split(text).0 {
        let bare = word.bare.as_str();
        let has_marks = word.text.to_lowercase().contains(['ä', 'ö', 'ü', 'ß']);
        // A name has them in any language: "meet Jürgen in Zürich".
        marks += usize::from(has_marks && word.text.starts_with(char::is_lowercase));
        let is_number = bare.len() > 3
            && bare != "null"
            && !bare.contains(|c: char| c.is_ascii_digit())
            && number(bare).is_some();
        if GERMAN.contains(&bare) || day(bare).is_some() || is_number {
            sure += 1;
        } else if PERHAPS_GERMAN.contains(&bare) || has_marks {
            perhaps += 1;
        } else if OTHERS.contains(&bare) {
            others += 1;
        }
    }
    let is_one = sure > 0 && sure + perhaps > 1 || marks > 0 && perhaps > 2 && others == 0;
    is_one && 2 * sure + perhaps > 2 * others
}

/// How many words a text has: one here may be more as [`read`] writes it.
pub fn count(text: &str) -> usize {
    split(text).0.len()
}

/// Whether a text is in one of the other languages. A short German one may be
/// neither: "Paul anrufen".
pub fn is_another(text: &str) -> bool {
    let is_one = |word: &Word| OTHERS.contains(&word.bare.as_str());
    !is_german(text) && split(text).0.iter().any(is_one)
}

/// A German text with the words that the lists have. Paths, flags and
/// identifiers stay as they are.
pub fn read(text: &str) -> String {
    let (words, end) = split(text);
    let mut read = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(word) = words.get(at) {
        read.push_str(&word.before);
        let (many, said) = told(&words, at);
        read.push_str(&said);
        at += many;
    }
    read + &end
}

/// What the lists do not see: a word of [`STAYS`] that came or went, a verb
/// turned round by how it begins, and a question that is a statement now.
/// The words are as [`read`] writes them.
pub fn says_another(
    said: &[String],
    kept: &[String],
    lost: &[&str],
    new: &[&str],
    cleaned: &str,
) -> bool {
    // "Das brauchst du nicht machen", as many say it.
    let needs = said.iter().any(|word| word.starts_with("brauch"));
    let has_come = |word: &&str| STAYS.contains(word) && !(needs && *word == "zu");
    let stays = |word: &&str| STAYS.contains(word);
    let turned = |(a, (from, rest)): &(&str, (&str, &str)),
                  (b, (to, other)): &(&str, (&str, &str))| {
        let same = rest
            .chars()
            .zip(other.chars())
            .take_while(|(a, b)| a == b)
            .count();
        // "Bestellen" and "abbestellen".
        let one_more = |long: &str, short: &str| {
            let before = long
                .strip_suffix(short)
                .filter(|_| short.len() >= LETTERS_OF_A_REST);
            before.is_some_and(|before| TURNS.contains(&before))
        };
        // "Ich schicke" and "ich schickte".
        let was = |then: &str, now: &str| {
            [
                ("te", "e"),
                ("te", "t"),
                ("ten", "en"),
                ("test", "st"),
                ("tet", "t"),
            ]
            .iter()
            .any(|(past, present)| {
                let stem = then.strip_suffix(past).filter(|stem| stem.len() > 2);
                stem.is_some() && stem == now.strip_suffix(present)
            })
        };
        from != to && same >= LETTERS_OF_A_REST
            || one_more(a, b)
            || one_more(b, a)
            || was(a, b)
            || was(b, a)
    };
    let lost_turns: Vec<_> = lost.iter().map(|word| (*word, turn(word))).collect();
    let new_turns: Vec<_> = new.iter().map(|word| (*word, turn(word))).collect();
    let first = |words: &[String]| {
        let mut words = words.iter().filter(|word| *word != "uh").cloned();
        words.next().zip(words.next())
    };
    let is_who = |word: &String| WHO.contains(&word.as_str());
    // "Bis zum fünften März", and 5 is also May.
    let is_month = |word: &&str| is(word, MONTHS);
    let asks = cleaned.contains('?');
    // "Darf ich" is "ich darf" now, or the other way round.
    let asks_otherwise = first(said)
        .zip(first(kept))
        .is_some_and(|((a, b), (c, d))| {
            let is_turned = a == d && b == c;
            let is_question = !is_who(&a) && is_who(&b);
            is_turned && (is_question && !asks || is_who(&a) && !is_who(&b) && asks)
                || ASKS_FIRST.contains(&a.as_str()) && a != c && kept.contains(&a) && !asks
        });
    lost.iter().any(stays)
        || new.iter().any(has_come)
        || lost_turns
            .iter()
            .any(|lost| new_turns.iter().any(|new| turned(lost, new)))
        || asks_otherwise
        || lost.iter().any(is_month) && new.iter().any(is_month)
}

/// A "nicht" went or came. With one before a "nein" in the same part of the
/// sentence, "nicht am Montag nein Dienstag" or "wir gehen nicht hin nein wir
/// gehen hin", nobody can tell whether it still stands, unless the person began
/// again.
pub fn lost_a_denial(said: &[String], kept: &[String], taken_back: &[bool]) -> bool {
    let began_again = (0..said.len()).any(|at| taken_back[at] && is(&said[at], &[STARTS_AGAIN]));
    let denies = |word: &str| is(word, &[DENIALS]) && word != "no";
    let is_doubtful = |at: usize| {
        if !taken_back[at] || !is(&said[at], &[CORRECTS]) {
            return false;
        }
        let from = takes_back_from(said, at, 2 * super::TAKEN_BACK_WITHIN);
        // "Keinen Kaffee und Kuchen nein Tee": that "und" begins no other part.
        let begins = |word: &String| is(word, &[CLAUSES]) && word != "and" && word != "or";
        let part = said[..from].iter().rposition(begins);
        said[part.unwrap_or(0)..at].iter().any(|word| denies(word))
    };
    let stands = |at: &usize| {
        denies(&said[*at]) && !(began_again && taken_back[*at]) && !super::is_said_again(said, *at)
    };
    let was = (0..said.len()).filter(stands).count();
    was != kept.iter().filter(|word| denies(word)).count()
        || !began_again && (0..said.len()).any(is_doubtful)
}

/// "Der Lieferant schuldet dem Kunden" is not "der Kunde schuldet dem
/// Lieferanten": by its article one who had it done to them does it now.
pub fn changes_who(raw: &str, cleaned: &str) -> bool {
    let (raw, cleaned) = (split(raw).0, split(cleaned).0);
    let named = |words: &[Word], articles: &[&str]| -> Vec<String> {
        let pairs = words
            .windows(2)
            .filter(|pair| is(&pair[0].bare, &[articles]));
        let noun = |pair: &[Word]| {
            let noun = &pair[1].bare;
            let ends = ["en", "es", "e", "n", "s"]
                .iter()
                .find_map(|end| noun.strip_suffix(end));
            ends.filter(|stem| stem.len() > 2)
                .unwrap_or(noun)
                .to_string()
        };
        pairs.map(noun).collect()
    };
    let became = |was: &[&str], is_now: &[&str]| {
        let (was, still) = (named(&raw, was), named(&raw, is_now));
        named(&cleaned, is_now)
            .iter()
            .any(|noun| was.contains(noun) && !still.contains(noun))
    };
    // "Die Bank schuldet der Firma": both have to change.
    became(&["den", "dem"], &["der"]) || became(&["die"], &["der"]) && became(&["der"], &["die"])
}

/// What may go from a German sentence without a reason that is seen: it says
/// nothing alone. Any other word that is gone is one too many: a German word
/// that turns its sentence is no longer than these.
#[rustfmt::skip]
const MAY_GO: &[&str] = &[
    "uh", "well", "basically", "know", "please", "ok", "okay", "ja", "the", "a", "and", "that", "it", "in", "then",
    "irgendwie", "eben", "sox", "like", "dax",
];
/// What may come: German asks for them where one spoke without.
const MAY_COME: &[&str] = &["the", "a", "and", "that", "it", "in", "zu"];

/// One word may be the other, written right: two of three letters are the same.
/// With half of them "gestiegen" would be "gesunken".
pub fn alike(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    3 * usize::from(common(&a, &b)[0][0]) >= a.len() + b.len()
}

/// A day or a time that is the only one may be said first or last: "gemacht
/// heute" and "heute gemacht". Which words of `kept` are it, or are where they
/// were but for that.
pub fn movable(said: &[String], kept: &[String]) -> Vec<bool> {
    let is_time = |word: &String| !is(word, MONEY) && rows(word).next().is_some();
    let mut times = (0..said.len()).filter(|at| is_time(&said[*at]));
    let (Some(time), None) = (times.next(), times.next()) else {
        return vec![false; kept.len()];
    };
    // "Ich habe gestern versprochen, es abzuholen", and "wenn du heute kommst,
    // bring es mit": which part it is of, only its place tells. "Nur heute" is
    // not "heute nur".
    let is_part = |word: &String| {
        is(word, &[CLAUSES]) && !["and", "or", "but", "then"].contains(&word.as_str())
    };
    let is_to = |word: &String| {
        let mut rest = TURNS
            .iter()
            .filter_map(|turn| word.strip_prefix(turn)?.strip_prefix("zu"));
        word.ends_with('n') && rest.any(|rest| rest.len() > 3)
    };
    let stays = said[..time].iter().any(is_part)
        || said.iter().any(is_to)
        || time > 0 && is(&said[time - 1], &[&["nur", "erst", "schon", "auch"]])
        || said
            .windows(2)
            .any(|pair| pair[0] == "zu" && pair[1].ends_with('n'));
    if stays {
        return vec![false; kept.len()];
    }
    let without = |words: &[String]| -> Vec<String> {
        let others = words.iter().filter(|word| **word != said[time]);
        others.cloned().collect()
    };
    let (_, was_said) = in_order(&without(said), &without(kept));
    let mut was_said = was_said.into_iter();
    let is_movable = |word: &String| *word == said[time] || was_said.next().unwrap_or(false);
    kept.iter().map(is_movable).collect()
}

/// A telephone, digit by digit: none of them is gone, a zero at the start too.
pub fn digits_hold(said: &[String], kept: &[String]) -> bool {
    let is_digits = |word: &String| word.chars().all(|c| c.is_ascii_digit());
    let written = |words: &[String]| -> Vec<String> {
        let runs = words.split(|word| !is_digits(word));
        runs.map(<[String]>::concat)
            .filter(|run| !run.is_empty())
            .collect()
    };
    let there = written(kept);
    let runs = said.split(|word| !is_digits(word) || word.len() > 1);
    runs.filter(|run| run.len() > 3)
        .all(|run| there.contains(&run.concat()))
}

pub fn may_go(word: &str) -> bool {
    is(word, &[MAY_GO])
}

pub fn may_come(word: &str) -> bool {
    is(word, &[MAY_COME])
}

/// "Dann müssen wir" is "wir müssen dann": the verb and who it is of change
/// places when another word comes first or goes.
pub fn is_turned(said: &[String], kept: &[String], at: usize) -> bool {
    let is_who = |word: &str| is(word, &[WHO, &["uns", "mir", "dir"]]);
    let is_verb = |word: &str| {
        is(word, &[ASKS_FIRST])
            || ["t", "e", "en", "x"].iter().any(|end| word.ends_with(end))
            || is(
                word,
                &[&[
                    "bin", "hab", "ging", "kam", "fand", "sah", "nahm", "gab", "lag", "rief",
                ]],
            )
    };
    let is_pair = |from: usize| {
        let (Some(a), Some(b)) = (kept.get(from), kept.get(from + 1)) else {
            return false;
        };
        let (who, verb) = if is_who(a) { (a, b) } else { (b, a) };
        let is_it = |from: usize| {
            // With two of them, "er hat sie", the first is who does it.
            let has_another = said.get(from + 2).is_some_and(|word| is_who(word));
            let before = from.checked_sub(1).map(|at| said[at].as_str());
            // "Dass Robert sie mag": "sie" may be whom, and Robert is no verb.
            let is_clear = is(who, &[&["ich", "du", "erx", "wir", "man"]])
                || before.is_none_or(|word| is(word, &[MAY_GO, ORDER]) || is_when(word));
            said[from] == *b
                && said[from + 1] == *a
                && !(is_who(b) && has_another)
                && is_clear
                && !before.is_some_and(|word| is(word, &[CLAUSES]) && word != "and")
        };
        is_who(a) != is_who(b) && is_verb(verb) && (0..said.len().saturating_sub(1)).any(is_it)
    };
    is_pair(at) || at > 0 && is_pair(at - 1)
}

/// Where another part of a sentence begins.
#[rustfmt::skip]
const CLAUSES: &[&str] = &[
    "that", "if", "because", "and", "or", "but", "ob", "bevor", "nachdem", "damit", "sondern", "wahrend", "sobald", "bis",
    "seit", "who", "when", "why", "which", "what", "wo", "wie", "denn", "obwohl", "then",
];

/// A day, a time or a number: what says when.
fn is_when(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        || !is(word, MONEY) && rows(word).next().is_some()
}

/// "Schreib Tom morgen, dass ich krank bin", and not "dass ich morgen krank
/// bin": what says when went over the start of another part.
pub fn is_of_another_part(said: &[String], kept: &[String], taken_back: &[bool]) -> bool {
    let only = |words: &[String], word: &str| {
        let mut at = (0..words.len()).filter(|at| words[*at] == word);
        at.next().filter(|_| at.next().is_none())
    };
    let count =
        |words: &[&str], lists: &[&[&str]]| words.iter().filter(|word| is(word, lists)).count();
    let went_over = |word: &String| {
        let (Some(was), Some(is_now)) = (only(said, word), only(kept, word)) else {
            return false;
        };
        let said_there = |range: std::ops::Range<usize>| -> Vec<&str> {
            range
                .filter(|at| !taken_back[*at])
                .map(|at| said[at].as_str())
                .collect()
        };
        let there = |range: std::ops::Range<usize>| -> Vec<&str> {
            range.map(|at| kept[at].as_str()).collect()
        };
        let (before, after) = (said_there(0..was), said_there(was + 1..said.len()));
        let (before_now, after_now) = (there(0..is_now), there(is_now + 1..kept.len()));
        let over = |lists: &[&[&str]]| {
            count(&before, lists) != count(&before_now, lists)
                && count(&after, lists) != count(&after_now, lists)
        };
        // "Heute gehe ich" and "ich gehe heute" are one part.
        let is_first = |before: &[&str]| {
            before
                .iter()
                .all(|word| is(word, &[MAY_GO, CLAUSES, &["umx"]]))
        };
        !taken_back[was]
            && (over(&[CLAUSES])
                || is_when(word) && over(&[WHO]) && !is_first(&before) && !is_first(&before_now))
    };
    let is_denial = |word: &&String| is(word, &[DENIALS]) && *word != "no";
    kept.iter()
        .filter(|word| is_when(word) || is_denial(word))
        .any(went_over)
}

/// Where what the word at `at` takes back begins: with what comes in its place,
/// "um zehn nein um elf" or "am Montag nein Dienstag". Not said the same way it
/// is the last word: "hast du die Mail bekommen nein" is an answer.
fn takes_back_from(said: &[String], at: usize, within: usize) -> usize {
    let last = (0..at)
        .rev()
        .find(|at| !is(&said[*at], &[MAY_GO, CORRECTS]))
        .unwrap_or(at);
    let Some(next) = (at + 1..said.len()).find(|at| {
        !is(
            &said[*at],
            &[CORRECTS, &["uh", "know", "well", "i", "mean"]],
        )
    }) else {
        return last;
    };
    let kind = |at: usize| said.get(at).and_then(|word| kind(word));
    let before = || (at.saturating_sub(within)..at).rev();
    let same = |from: &usize| said[*from] == said[next];
    let from = match kind(next) {
        Some(of) => before().find(|from| kind(*from) == Some(of)),
        None => {
            let after = kind(next + 1);
            let alike = before()
                .filter(same)
                .find(|from| after.is_some() && kind(from + 1) == after);
            alike.or_else(|| before().find(same))
        }
    };
    from.unwrap_or(last)
}

/// A number is replaced by a number, and a day by a day.
fn kind(word: &str) -> Option<u8> {
    let is_day = WEEK.iter().any(|(_, day)| *day == word);
    match () {
        () if word.starts_with(|c: char| c.is_ascii_digit()) => Some(0),
        () if is_day || is(word, &[&["today", "tomorrow", "yesterday"]]) => Some(1),
        () => None,
    }
}

/// What the word at `at` takes back: "fünfzig Franken an Tom nein sechzig" takes
/// back the fifty, and Tom stays. A word goes when as many others come in its
/// place, before the next part of the sentence.
pub fn takes_back_these(said: &[String], there: &[bool], at: usize, within: usize) -> Vec<usize> {
    let from = takes_back_from(said, at, within);
    let says = |word: &str| {
        kind(word).is_none()
            && !is(
                word,
                &[MAY_GO, CORRECTS, STAYS, CLAUSES, &["i", "mean", "meant"]],
            )
    };
    let after = &said[at + 1..];
    let first = after
        .iter()
        .position(|word| says(word) || kind(word).is_some());
    let first = first.unwrap_or(after.len());
    let end = after[first..].iter().position(|word| is(word, &[CLAUSES]));
    let new = &after[..end.map_or(after.len(), |end| first + end)];
    let is_new = |word: &&String| says(word) && !said[from..at].contains(word);
    // "Die blaue Vorlage, ich meine die grüne Vorlage": that one is said again.
    let is_gone = |at: &usize| !there[*at] && says(&said[*at]) && !new.contains(&said[*at]);
    let gone = (from..at).filter(is_gone).count();
    let has_others = gone <= new.iter().filter(is_new).count();
    // "Fünfzig Franken an Tom nein sechzig vom Konto": only the amount is said
    // again, and Tom goes for another one after the same word, "an Eva".
    let is_by_kind = new.get(first).is_some_and(|word| kind(word).is_some());
    let has_another = |i: usize| !is_by_kind || i > 0 && new.contains(&said[i - 1]);
    let goes = |i: &usize| {
        there[*i]
            || match kind(&said[*i]) {
                Some(of) => new.iter().any(|word| kind(word) == Some(of)),
                None => !is_gone(i) || has_others && has_another(*i),
            }
    };
    (from..at).filter(goes).chain([at]).collect()
}

/// How a word begins, of [`TURNS`], and the rest of it.
fn turn(word: &str) -> (&str, &str) {
    let mut turns = TURNS
        .iter()
        .filter_map(|turn| Some((*turn, word.strip_prefix(turn)?)));
    turns
        .find(|(_, rest)| rest.len() >= LETTERS_OF_A_REST)
        .unwrap_or(("", word))
}

/// A word of a text, with what is between it and the one before.
struct Word {
    before: String,
    text: String,
    /// In lower case, without accents and with "ss". Empty for a path or a flag.
    bare: String,
}

impl Word {
    fn new(before: &mut String, text: String, is_code: bool) -> Self {
        let bare = match is_code {
            true => String::new(),
            false => super::words(&text).concat().replace('ß', "ss"),
        };
        Self {
            before: std::mem::take(before),
            text,
            bare,
        }
    }
}

/// The words of a text, and what comes after the last one.
fn split(text: &str) -> (Vec<Word>, String) {
    let (mut words, mut before) = (Vec::new(), String::new());
    for token in text.split_inclusive(char::is_whitespace) {
        let bare = token.trim();
        if is_code(bare) {
            words.push(Word::new(&mut before, bare.to_string(), true));
            before.push_str(&token[bare.len()..]);
            continue;
        }
        let chars: Vec<char> = token.chars().collect();
        let is_digit = |at: usize| chars.get(at).is_some_and(char::is_ascii_digit);
        let mut word = String::new();
        for (at, c) in chars.iter().copied().enumerate() {
            if c.is_alphanumeric() {
                word.push(c);
                continue;
            }
            // "1'250", as in Switzerland.
            let is_mark = matches!(c, '\'' | '’') && word.ends_with(|c: char| c.is_ascii_digit());
            if is_mark && (at + 1..at + 4).all(is_digit) && !is_digit(at + 4) {
                continue;
            }
            if !word.is_empty() {
                words.push(Word::new(&mut before, std::mem::take(&mut word), false));
            }
            before.push(c);
        }
        if !word.is_empty() {
            words.push(Word::new(&mut before, word, false));
        }
    }
    let mut at = 0;
    while at < words.len() {
        if is(&words[at].bare, &[WITH_AN_ES]) {
            let mut text = std::mem::take(&mut words[at].text);
            let es = text.split_off(text.len() - 1);
            let before = std::mem::take(&mut words[at].before);
            words[at] = Word::new(&mut before.clone(), text, false);
            words.insert(at + 1, Word::new(&mut "'".to_string(), es, false));
        }
        at += 1;
    }
    // "10.30 Uhr" is a time, and no fraction.
    for at in 2..words.len() {
        let is_time =
            words[at].bare == "uhr" && words[at - 1].before == "." && words[at - 1].text.len() == 2;
        if is_time && number(&words[at - 1].bare).is_some() {
            words[at - 1].before = ":".to_string();
        }
    }
    (words, before)
}

fn is_code(token: &str) -> bool {
    let bare = token.trim_matches(|c: char| !c.is_alphanumeric() && !"-_/~@".contains(c));
    bare.contains(char::is_alphabetic)
        && (bare.starts_with('-') || bare.contains(|c: char| "_/\\@.=".contains(c)))
}

/// The words at `at` as the lists have them, and how many they were.
fn told(words: &[Word], at: usize) -> (usize, String) {
    let word = &words[at];
    if word.bare.is_empty() {
        return (1, word.text.clone());
    }
    if let Some(told) = time(words, at)
        .or_else(|| in_parts(words, at))
        .or_else(|| together(words, at))
    {
        return told;
    }
    let before = at.checked_sub(1).map_or("", |at| words[at].bare.as_str());
    let bare = word.bare.as_str();
    let might = || {
        let text = word.text.to_lowercase();
        let found = MIGHT.iter().find(|(start, _)| {
            text.starts_with(start) && !text.starts_with("wärm") && text != "müsst"
        });
        found.map(|(_, told)| (*told).to_string())
    };
    if let Some(told) = might() {
        return (1, told);
    }
    let correction = CORRECTIONS.iter().find(|(german, _)| *german == bare);
    if let Some((_, told)) = correction {
        let is_one = word.text != "UPS" && takes_back(words, at, 1);
        return (
            1,
            if is_one {
                (*told).to_string()
            } else {
                word.text.clone()
            },
        );
    }
    let after = words.get(at + 1).map_or("", |word| word.bare.as_str());
    let one = match bare {
        // "Am Montag äh Dienstag".
        "ah" | "ahm" | "eh" | "ehm" if day(before).is_some() && day(after).is_some() => {
            "oops".into()
        }
        "millionen" if number(before).is_none() && before != "paar" => "millionen".into(),
        "uhr" if number(before).is_some() || before == "ein" => String::new(),
        "morgen" if BEFORE_A_MORNING.contains(&before) || day(before).is_some() => "morning".into(),
        "morgen" => "tomorrow".into(),
        // "Das dritte Mal" is one time.
        "mal" if cardinal(before).is_some() || before.parse::<u64>().is_ok() => "times".into(),
        "mal" if number(before).is_some() || word.text.starts_with('M') => "occasion".into(),
        "mal" => "like".into(),
        "ein" if ends_here(words, at) => "hinein".into(),
        // "Sag das nicht so" is not "sag das nicht".
        "so" if before == "nicht" => "thus".into(),
        // "Was" alone is also "etwas".
        "was" if at == 0 || before.starts_with("ah") => "what".into(),
        "was" => "etwas".into(),
        "ne" if takes_back(words, at, 1) => "no".into(),
        // "Paul sagt nein und geht": an answer, which stays.
        "nein" | "nee" if is_an_answer(words, at) => "nothing".into(),
        "halt" if at > 0 && word.before.trim().is_empty() && !BEFORE_AN_ORDER.contains(&before) => {
            "know".into()
        }
        "vor" if is_ago(words, at) => "ha".into(),
        _ => match day(bare)
            .or_else(|| number(bare))
            .or_else(|| with_a_number(bare))
        {
            Some(told) => told,
            None => WORDS
                .iter()
                .find(|(_, german)| german.contains(&bare))
                .map_or_else(|| word.text.clone(), |(told, _)| (*told).to_string()),
        },
    };
    (1, one)
}

/// After the `many` words at `at` comes what comes in place of the last: "um
/// drei Moment um vier". With another word there nobody can tell.
fn takes_back(words: &[Word], at: usize, many: usize) -> bool {
    let bare = |at: usize| words.get(at).map_or("", |word| word.bare.as_str());
    let before = at.checked_sub(1).map_or("", bare);
    let next = bare(at + many);
    let is_again = |back: usize| at.checked_sub(back).is_some_and(|from| bare(from) == next);
    at > 0
        && !next.is_empty()
        && (is(before, &[BEFORE_A_NEW_ONE]) || next == "nein" || (1..=5).any(is_again))
}

fn is_an_answer(words: &[Word], at: usize) -> bool {
    let next = words.get(at + 1).map_or("", |word| word.bare.as_str());
    let before = at.checked_sub(1).map_or("", |at| words[at].bare.as_str());
    let goes_on = [
        "und", "oder", "aber", "sagt", "sagte", "sagen", "gesagt", "danke",
    ];
    is(before, &[SAYS]) || goes_on.contains(&next) || next == "zu" && !takes_back(words, at, 1)
}

/// Whether a sentence may end with the word at `at`.
fn ends_here(words: &[Word], at: usize) -> bool {
    let next = words.get(at + 1);
    next.is_none_or(|next| !next.before.trim().is_empty() || is(&next.bare, &[AFTER_A_VERB]))
}

/// Whether the word at `at` follows the one before it, with no mark between.
fn follows(words: &[Word], at: usize, bare: &str) -> bool {
    words
        .get(at)
        .is_some_and(|word| word.bare == bare && word.before.trim().is_empty())
}

/// Words that take back only together: "meine" alone is "my".
#[rustfmt::skip]
const TOGETHER: &[(&str, &[&str], &str)] = &[
    ("ich", &["meine", "mein"], "i mean"), ("ich", &["meinte"], "i meant"), ("besser", &["gesagt"], "better"),
    ("doch", &["lieber"], "rather"), ("streich", &["das"], "scratch that"), ("streiche", &["das"], "scratch that"),
    ("vergiss", &["alles"], "forget all"), ("ein", &["uhr"], "1"), ("noch", &["mal"], "nochmal"),
    ("bis", &["zu", "zum", "zur"], "bis"),
];

fn together(words: &[Word], at: usize) -> Option<(usize, String)> {
    if words[at].bare == "vergiss"
        && follows(words, at + 1, "das")
        && follows(words, at + 2, "alles")
    {
        return Some((3, "forget".to_string()));
    }
    let (_, _, told) = TOGETHER.iter().find(|(first, next, _)| {
        words[at].bare == *first && next.iter().any(|next| follows(words, at + 1, next))
    })?;
    // "Streich das Meeting" is an order.
    let is_a_thing = |word: &Word| word.text.starts_with(char::is_uppercase);
    let starts_again = is(told.split(' ').next().unwrap_or(""), &[STARTS_AGAIN]);
    let is_order = starts_again && words.get(at + 2).is_some_and(is_a_thing);
    let corrects = ["i mean", "i meant", "better", "rather"].contains(told);
    (!is_order && (!corrects || takes_back(words, at, 2))).then(|| (2, (*told).to_string()))
}

/// "Fünf hundert zwanzig" is one number, however many words it was written as.
fn in_parts(words: &[Word], at: usize) -> Option<(usize, String)> {
    let mut whole = words[at].bare.clone();
    let mut found = None;
    for (many, word) in (2..=8).zip(&words[at + 1..]) {
        if !word.before.trim().is_empty() || word.bare.is_empty() {
            break;
        }
        whole.push_str(&word.bare);
        let is_long = whole.contains("hundert") || whole.contains("tausend");
        if let Some(value) = cardinal(&whole).filter(|_| is_long) {
            found = Some((many, value.to_string()));
        }
    }
    found
}

/// "Vor zwei Wochen", and not "vor zwei Uhr".
fn is_ago(words: &[Word], at: usize) -> bool {
    let bare = |at: usize| words.get(at).map_or("", |word| word.bare.as_str());
    let few = ["einem", "einer", "ein", "paar", "wenigen", "einigen"];
    let from = (at + 1..at + 4).find(|at| !few.contains(&bare(*at)) && number(bare(*at)).is_none());
    from.is_some_and(|from| from > at + 1 && AGO.contains(&bare(from)))
}

/// "Halb zehn" is 9:30, "Viertel vor acht" 7:45, and "fünf nach halb acht" 7:35.
fn time(words: &[Word], at: usize) -> Option<(usize, String)> {
    // Up to a mark: "1. Nach acht Uhr" begins a list.
    let has_no_mark = |to: usize| (at + 1..=to).all(|at| words[at].before.trim().is_empty());
    let bare = |to: usize| match words.get(to) {
        Some(word) if has_no_mark(to) => word.bare.as_str(),
        _ => "",
    };
    let value = |at: usize| number(bare(at))?.parse::<u64>().ok();
    let hour = |at: usize| {
        let is_hour = |hour: &u64| {
            (1..=24).contains(hour)
                && !COUNTED.contains(&bare(at + 1))
                && !AGO.contains(&bare(at + 1))
        };
        value(at).filter(is_hour)
    };
    let told = |to: usize, hour: u64, minutes: u64| {
        // "Halb eins nachts" is 0:30.
        let is_night = hour == 12 && bare(to + 1) == "nachts";
        Some((
            to + 1 - at,
            format!("{} {minutes:02}", if is_night { 0 } else { hour }),
        ))
    };
    let before = |hour: u64| if hour == 1 { 12 } else { hour - 1 };
    match bare(at) {
        "halb" => return told(at + 1, before(hour(at + 1)?), 30),
        "dreiviertel" => return told(at + 1, before(hour(at + 1)?), 45),
        _ => {}
    }
    let minutes = match bare(at) {
        "viertel" => 15,
        _ => value(at).filter(|minutes| (1..30).contains(minutes))?,
    };
    let next = at + 1 + usize::from(bare(at + 1) == "minuten");
    let is_before = match bare(next) {
        "vor" => true,
        "nach" => false,
        _ => return None,
    };
    if bare(next + 1) == "halb" {
        let half = if is_before {
            30 - minutes
        } else {
            30 + minutes
        };
        return told(next + 2, before(hour(next + 2)?), half);
    }
    // "Fünf vor acht Leuten" is no time.
    let counts =
        |word: &Word| word.before.trim().is_empty() && word.text.starts_with(char::is_uppercase);
    if words
        .get(next + 2)
        .is_some_and(|word| counts(word) && word.bare != "uhr")
    {
        return None;
    }
    let hour = hour(next + 1)?;
    match is_before {
        true => told(next + 1, before(hour), 60 - minutes),
        false => told(next + 1, hour, minutes),
    }
}

/// "Montag", "montags" and "Montagabend".
fn day(bare: &str) -> Option<String> {
    let (rest, day) = WEEK
        .iter()
        .find_map(|(german, day)| Some((bare.strip_prefix(german)?, *day)))?;
    let part = match rest.strip_suffix('s').unwrap_or(rest) {
        "" => return Some(day.to_string()),
        "morgen" | "vormittag" => "morning",
        "mittag" => "noon",
        "nachmittag" => "afternoon",
        "abend" => "evening",
        "nacht" => "madrugada",
        _ => return None,
    };
    Some(format!("{day} {part}"))
}

/// A number in one word, in digits: "einundzwanzig", "dritten", "zweieinhalb".
/// "Ein" alone is an article.
fn number(bare: &str) -> Option<String> {
    if !bare.is_empty() && bare.chars().all(|c| c.is_ascii_digit()) {
        return Some(bare.to_string());
    }
    if bare == "ein" {
        return None;
    }
    if let Some(whole) = bare
        .strip_suffix("einhalb")
        .or_else(|| (bare == "anderthalb").then_some("ein"))
    {
        return Some(format!("{} comma 5", cardinal(whole)?));
    }
    cardinal(bare)
        .or_else(|| ordinal(bare))
        .map(|value| value.to_string())
}

fn cardinal(word: &str) -> Option<u64> {
    match word.split_once("tausend") {
        Some((many, rest)) => Some(or(many, 1)? * 1_000 + or(rest, 0)?),
        None => hundreds(word),
    }
}

/// What is before or after a hundred or a thousand, or `alone` when nothing is.
fn or(part: &str, alone: u64) -> Option<u64> {
    match part.strip_prefix("und").unwrap_or(part) {
        "" => Some(alone),
        part => hundreds(part),
    }
}

/// Up to 1999: "neunzehnhundertvierundneunzig".
fn hundreds(word: &str) -> Option<u64> {
    let Some((many, rest)) = word.split_once("hundert") else {
        return small(word);
    };
    let many = if many.is_empty() { 1 } else { small(many)? };
    let rest = rest.strip_prefix("und").unwrap_or(rest);
    let rest = if rest.is_empty() { 0 } else { small(rest)? };
    Some(many * 100 + rest)
}

/// Up to 99.
fn small(word: &str) -> Option<u64> {
    let unit = |word: &str| {
        UNITS
            .iter()
            .find(|(_, words)| words.contains(&word))
            .map(|(value, _)| *value)
    };
    unit(word).or_else(|| {
        let (value, rest) = TENS
            .iter()
            .find_map(|(value, ten)| Some((*value, word.strip_suffix(ten)?)))?;
        match rest {
            "" => Some(value),
            rest => Some(
                value + unit(rest.strip_suffix("und")?).filter(|unit| (1..10).contains(unit))?,
            ),
        }
    })
}

fn ordinal(word: &str) -> Option<u64> {
    let stem = ENDINGS
        .iter()
        .find_map(|ending| word.strip_suffix(ending))?;
    match stem {
        "erst" => Some(1),
        "dritt" => Some(3),
        "siebt" => Some(7),
        "acht" => Some(8),
        _ => {
            let from_twenty = stem.strip_suffix("st").and_then(cardinal);
            from_twenty
                .or_else(|| cardinal(stem.strip_suffix('t')?))
                .filter(|value| *value > 1)
        }
    }
}

/// "Zweimal" is "2 times", and "zehnjährige" are of 10 years.
fn with_a_number(bare: &str) -> Option<String> {
    let bare = ENDINGS
        .iter()
        .find_map(|ending| bare.strip_suffix(ending))
        .unwrap_or(bare);
    let (many, counted) = AFTER_A_NUMBER
        .iter()
        .find_map(|(end, counted)| Some((bare.strip_suffix(end)?, *counted)))?;
    Some(format!("{} {counted}", number(many)?))
}

#[cfg(test)]
mod tests {
    use super::super::accept;
    use super::*;

    fn takes(raw: &str, cleaned: &str) -> bool {
        accept(raw, cleaned, &[]).is_some()
    }

    #[test]
    fn a_text_is_german_by_its_small_words_its_days_and_its_numbers() {
        for german in [
            "schick das heute an Paul",
            "Paul trifft Anna am Montag",
            "vergiss das alles ruf Paul an",
            "das Treffen dauert fünfzehn Minuten",
            "das Meeting ist the best of the week und ich komme",
        ] {
            assert!(is_german(german), "{german}");
        }
        for other in [
            "send it to Ana I mean to Paul today",
            "the batteries die fast in the cold",
            "manda o relatório das vendas pra Ana",
            "o resumo das reuniões dos dois dias",
            "quedamos el martes a las nueve",
            "ik kom morgen met de auto van het werk",
            "he was an intern when I was there",
            "vou passar uns dias em casa",
            "set the value to null",
            "budget 2026 final",
            "chama uber pra ana amanhã às nove",
            "add MIT license headers everywhere",
            "quando der manda relatório pra ana",
            "call Björn about invoice 42 tomorrow",
            "bel Paul morgen even terug",
            "meet Jürgen in Zürich um on Friday",
            "um tell Müller in Zürich about it",
            "Paul Berlin",
        ] {
            assert!(!is_german(other), "{other}");
        }
    }

    #[test]
    fn a_number_in_one_word_is_that_number() {
        for (word, digits) in [
            ("null", "0"),
            ("elf", "11"),
            ("einundzwanzig", "21"),
            ("siebenunddreissig", "37"),
            ("hundert", "100"),
            ("zweihundertfunfzig", "250"),
            ("eintausendzweihundert", "1200"),
            ("neunzehnhundertvierundneunzig", "1994"),
            ("zweitausendsechsundzwanzig", "2026"),
            ("dreihunderttausend", "300000"),
            ("ersten", "1"),
            ("dritte", "3"),
            ("zwolften", "12"),
            ("einundzwanzigsten", "21"),
            ("zweieinhalb", "2 comma 5"),
            ("anderthalb", "1 comma 5"),
        ] {
            assert_eq!(number(word).as_deref(), Some(digits), "{word}");
        }
        for word in [
            "ein",
            "beste",
            "rechte",
            "tausende",
            "hunderte",
            "viertel",
            "echte",
            "undzwanzig",
            "",
        ] {
            assert_eq!(number(word), None, "{word}");
        }
    }

    #[test]
    fn a_time_is_told_by_the_hour_that_comes() {
        for (said, time) in [
            ("halb zehn", "9 30"),
            ("halb eins", "12 30"),
            ("viertel vor acht", "7 45"),
            ("viertel nach acht", "8 15"),
            ("dreiviertel acht", "7 45"),
            ("zehn vor acht", "7 50"),
            ("fünf nach halb acht", "7 35"),
            ("fünf vor halb acht", "7 25"),
            ("zehn Uhr dreißig", "10  30"),
            ("ein Uhr", "1"),
        ] {
            assert_eq!(read(said), time, "{said}");
        }
        assert_eq!(read("vor zwei Wochen"), "ha 2 weeks");
        assert_eq!(read("vor zwei Uhr"), "vor 2 ");
        assert_eq!(
            read("morgen, heute Morgen, Montagabend"),
            "tomorrow, today morning, monday evening"
        );
        assert_eq!(
            read("öffne src/der_die.rs und --bitte"),
            "öffne src/der_die.rs and --bitte"
        );
    }

    #[test]
    fn what_was_said_may_be_written_right() {
        let mut wrong = Vec::new();
        for (raw, cleaned) in [
            (
                "ich komme nicht ich komme nicht mit nach Bern",
                "Ich komme nicht mit nach Bern.",
            ),
            (
                "das brauchen wir nicht äh das brauchen wir nicht mehr",
                "Das brauchen wir nicht mehr.",
            ),
            (
                "Tom kommt am Montag nein am Dienstag und Anna kommt nicht",
                "Tom kommt am Dienstag und Anna kommt nicht.",
            ),
            (
                "ich komme nicht mit und Tom kommt auch nicht mit",
                "Ich komme nicht mit, und Tom kommt auch nicht mit.",
            ),
            ("ich komme nicht nicht heute", "Ich komme nicht heute."),
            (
                "ich hab ein Termin mit dem Chef",
                "Ich habe einen Termin mit dem Chef.",
            ),
            (
                "wir sehen uns heute Abend um viertel nach acht vor dem Kino",
                "Wir sehen uns heute Abend um 20:15 Uhr vor dem Kino.",
            ),
            (
                "wir essen um viertel nach acht abends",
                "Wir essen um 20:15 Uhr.",
            ),
            (
                "überweis fünfzig Franken an Tom nein sechzig Franken an Eva",
                "Überweis 60 Franken an Eva.",
            ),
            (
                "überweis fünfzig Franken an Tom nein sechzig Franken vom Sparkonto",
                "Überweis 60 Franken an Tom vom Sparkonto.",
            ),
            (
                "überweis fünfzig Franken an Tom nein sechzig Franken bis Freitag",
                "Überweis 60 Franken an Tom bis Freitag.",
            ),
            (
                "der Termin ist um zehn bei Tom nein um elf",
                "Der Termin ist um elf bei Tom.",
            ),
            (
                "morgen bin ich nicht im Büro",
                "Ich bin morgen nicht im Büro.",
            ),
            (
                "heute habe ich keine Zeit weil ich arbeite",
                "Ich habe heute keine Zeit, weil ich arbeite.",
            ),
            (
                "wir haben das gemacht heute",
                "Wir haben das heute gemacht.",
            ),
            ("der Pin ist null vier sieben eins", "Der Pin ist 0471."),
            (
                "kauf Brot und Butter nein Margarine und noch Eier",
                "Kauf Brot und Margarine und noch Eier.",
            ),
            (
                "meine Nummer ist null sieben neun eins zwei drei vier fünf sechs sieben",
                "Meine Nummer ist 079 123 45 67.",
            ),
            (
                "der Bus kommt um halb eins nachts an",
                "Der Bus kommt um 0:30 Uhr an.",
            ),
            (
                "der Alarm geht um drei Uhr nachts los",
                "Der Alarm geht um 03:00 Uhr los.",
            ),
            (
                "das Meeting am Montag im Büro nein am Dienstag",
                "Das Meeting am Dienstag im Büro.",
            ),
            (
                "die Sitzung ist am Montag um zehn nein um elf im Raum Luzern",
                "Die Sitzung ist am Montag um 11 Uhr im Raum Luzern.",
            ),
            (
                "heute gehe ich nicht ins Büro",
                "Ich gehe heute nicht ins Büro.",
            ),
            (
                "wir treffen uns um acht Uhr abends am Bahnhof",
                "Wir treffen uns um 20:00 Uhr am Bahnhof.",
            ),
            (
                "ich fliege am Montag äh Dienstag nach Berlin",
                "Ich fliege am Dienstag nach Berlin.",
            ),
            (
                "das Büro ist bis zum fünften März zu",
                "Das Büro ist bis 5. März zu.",
            ),
            (
                "ruf mich am Donnerstag an wenns geht",
                "Ruf mich am Donnerstag an, wenn's geht.",
            ),
            (
                "wir haben zweitausenddreihundert Franken gemacht heute",
                "Wir haben heute 2'300 Franken gemacht.",
            ),
            (
                "das kostet fünf hundert Franken im Monat",
                "Das kostet 500 Franken im Monat.",
            ),
            (
                "ich fliege nach Bern Korrektur nach Basel am Montag",
                "Ich fliege am Montag nach Basel.",
            ),
            (
                "ich habe noch was vergessen",
                "Ich habe noch etwas vergessen.",
            ),
            (
                "das brauchst du heute nicht machen",
                "Das brauchst du heute nicht zu machen.",
            ),
            (
                "ruf mir bitte morgen früh an",
                "Ruf mich bitte morgen früh an.",
            ),
            (
                "bin ich beim Arzt oder im Büro",
                "Bin ich beim Arzt oder im Büro?",
            ),
            (
                "ähm ruf mich mal an wenn du da bist",
                "Ruf mich an, wenn du da bist.",
            ),
            (
                "wir treffen Anna am Montag nein am Dienstag",
                "Am Dienstag treffen wir Anna.",
            ),
            (
                "vergiss das alles ruf einfach Paul an",
                "Ruf einfach Paul an.",
            ),
            (
                "ich komme um drei warte nein erst um vier Uhr",
                "Ich komme erst um vier Uhr.",
            ),
            (
                "erstens müssen wir den Test reparieren zweitens die Doku schreiben",
                "1. Wir müssen den Test reparieren\n2. Die Doku schreiben",
            ),
            (
                "es gibt zwei Gründe erstens die Kosten und zweitens fehlt uns das Personal",
                "Es gibt zwei Gründe:\n1. Die Kosten\n2. Uns fehlt das Personal",
            ),
            (
                "ähm schick das bitte an Anna nein an Paul heute noch",
                "Schick das bitte heute noch an Paul.",
            ),
            (
                "ähm schick das bitte an Anna nein an Paul heute noch",
                "Schick das bitte an Paul, heute noch.",
            ),
            (
                "ich komme um drei Moment um vier Uhr",
                "Ich komme um vier Uhr.",
            ),
            (
                "nimm die blaue Vorlage ich meine die grüne Vorlage",
                "Nimm die grüne Vorlage.",
            ),
            (
                "wir brauchen fünfzehn Stühle für den Raum",
                "Wir brauchen 15 Stühle für den Raum.",
            ),
            (
                "wir treffen uns um halb zehn im Büro",
                "Wir treffen uns um 9:30 Uhr im Büro.",
            ),
            (
                "wir treffen uns um halb zehn im Büro",
                "Wir treffen uns um 9.30 Uhr im Büro.",
            ),
            (
                "wir treffen uns um halb zehn im Büro",
                "Wir treffen uns um halb zehn im Büro.",
            ),
            (
                "das kostet zweihundertfünfzig Franken im Monat",
                "Das kostet CHF 250 im Monat.",
            ),
            (
                "das kostet tausendzweihundertfünfzig Franken im Monat",
                "Das kostet CHF 1'250 im Monat.",
            ),
            (
                "der Rabatt ist zehn Prozent für alle",
                "Der Rabatt ist 10 % für alle.",
            ),
            (
                "das Paket wiegt zweieinhalb Kilo",
                "Das Paket wiegt 2,5 kg.",
            ),
            (
                "der Termin ist am dritten Mai in Bern",
                "Der Termin ist am 3. Mai in Bern.",
            ),
            (
                "ich komme um drei Uhr nachmittags zu euch ins Büro nach Bern",
                "Ich komme um 15 Uhr zu euch ins Büro nach Bern.",
            ),
            ("das ist halt so bei uns", "Das ist so bei uns."),
            (
                "kannst du mir die Zahlen schicken",
                "Kannst du mir die Zahlen schicken?",
            ),
            (
                "erstens die Kosten zweitens die Zeit und drittens das Personal",
                "1. Die Kosten\n2. Die Zeit\n3. Das Personal",
            ),
        ] {
            if !takes(raw, cleaned) {
                wrong.push(format!("{raw}: {cleaned}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_long_text_in_two_other_halves_takes_no_time() {
        let half =
            |letter: &str| -> String { (0..600).map(|n| format!("{letter}{n:03}x ")).collect() };
        let (one, two) = (half("wort"), half("satz"));
        let started = std::time::Instant::now();
        accept(
            &format!("ich habe heute {one}{two}"),
            &format!("ich habe heute {two}{one}"),
            &[],
        );
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }

    #[test]
    fn what_was_not_said_is_refused() {
        let mut wrong = Vec::new();
        for (raw, cleaned) in [
            (
                "schick die Rechnung bitte an Anna nein an Paul heute noch",
                "Schick die Rechnung bitte an Anna, heute noch.",
            ),
            (
                "wir treffen Anna am Montag nein am Dienstag",
                "Am Montag treffen wir Anna.",
            ),
            // What was taken back is no answer.
            (
                "ähm schick das bitte an Anna nein an Paul heute noch",
                "Schick das bitte heute noch an Anna.",
            ),
            (
                "ruf Anna an nein ruf Paul an und sag ihm Bescheid",
                "Ruf Anna an und sag ihm Bescheid.",
            ),
            (
                "der Server in Bern ist down nein der Server in Basel ist down seit gestern",
                "Der Server in Bern ist down seit gestern.",
            ),
            (
                "das Zimmer ist zu klein für uns",
                "Das Zimmer ist klein für uns.",
            ),
            (
                "der Vertrag ist bis Montag zu kündigen",
                "Der Vertrag ist bis Montag gekündigt.",
            ),
            (
                "wo treffen wir uns morgen Abend vor dem Konzert in Bern",
                "Wir treffen uns morgen Abend vor dem Konzert in Bern.",
            ),
            (
                "prüf bitte ob der Server in Bern heute noch läuft",
                "Prüf bitte, dass der Server in Bern heute noch läuft.",
            ),
            (
                "bring das Paket zu UPS und hol Anna vom Bahnhof ab",
                "Hol Anna vom Bahnhof ab.",
            ),
            (
                "Anna wollte gehen im selben Moment kam Paul rein",
                "Paul kam rein.",
            ),
            (
                "Paul liest heute Korrektur und Anna macht die Folien",
                "Anna macht die Folien.",
            ),
            (
                "Anna sagt ja Paul sagt nein und Mira kommt mit",
                "Anna sagt ja und Mira kommt mit.",
            ),
            (
                "das kostet fünf hundert Franken im Monat",
                "Das kostet 5100 Franken im Monat.",
            ),
            (
                "er hat nein gesagt und ist dann gegangen",
                "Gesagt und ist dann gegangen.",
            ),
            (
                "starte den Server neu warte eine Minute und prüf die Logs",
                "Eine Minute und prüf die Logs.",
            ),
            (
                "Paul findet das Angebot schlecht aber ich meine es ist gut",
                "Es ist gut.",
            ),
            (
                "Anna sagt das ist Quatsch und Paul glaubt ihr",
                "Paul glaubt ihr.",
            ),
            (
                "sollen wir am Montag fahren oder besser am Dienstag",
                "Sollen wir am Dienstag fahren?",
            ),
            ("schreib Paul eine Mail und vergiss es nicht", "Und nicht."),
            (
                "die Konferenz dauert bis zum fünften März",
                "Die Konferenz dauert bis zum 5. Mai.",
            ),
            (
                "ich konnte die Datei gestern öffnen",
                "Ich könnte die Datei gestern öffnen.",
            ),
            (
                "der Umsatz ist um fünf Prozent gestiegen",
                "Der Umsatz ist um fünf Prozent gesunken.",
            ),
            (
                "wir sollen das Haus heute noch verkaufen",
                "Wir wollen das Haus heute noch verkaufen.",
            ),
            (
                "die Lieferung kommt frühestens am Montag",
                "Die Lieferung kommt spätestens am Montag.",
            ),
            (
                "er hat sie gestern im Büro angerufen",
                "Sie hat er gestern im Büro angerufen.",
            ),
            (
                "der Laden hat zwölf Stunden offen heute",
                "Der Laden hat zwölf offen heute.",
            ),
            (
                "wir treffen uns heute Abend um acht vor dem Kino",
                "Wir treffen uns heute um acht vor dem Kino.",
            ),
            (
                "schreib Tom morgen dass ich krank bin",
                "Schreib Tom, dass ich morgen krank bin.",
            ),
            (
                "sag dem Kunden am Montag dass wir liefern",
                "Sag dem Kunden, dass wir am Montag liefern.",
            ),
            (
                "frag Tom am Freitag ob er Zeit hat",
                "Frag Tom, ob er am Freitag Zeit hat.",
            ),
            (
                "sag Tom um zehn dass ich komme",
                "Sag Tom, dass ich um zehn komme.",
            ),
            (
                "der Alarm geht um drei Uhr nachts los",
                "Der Alarm geht um 15 Uhr los.",
            ),
            (
                "der Bus kommt um halb eins nachts an",
                "Der Bus kommt um 12:30 Uhr an.",
            ),
            (
                "ich sage nein das wird zu teuer für uns",
                "Das wird zu teuer für uns.",
            ),
            (
                "ich glaube dass Tom sie mag",
                "Ich glaube, dass sie Tom mag.",
            ),
            (
                "ähm deploy das bitte nicht jetzt",
                "Deploy das bitte nicht.",
            ),
            (
                "wir kommen nicht mit nein wir kommen doch mit",
                "Wir kommen nicht mit.",
            ),
            (
                "die Sitzung ist am Montag um zehn nein um elf im Raum Luzern",
                "Die Sitzung ist um elf im Raum Luzern.",
            ),
            (
                "ähm das Konto ist wieder entsperrt",
                "Das Konto ist wieder gesperrt.",
            ),
            (
                "ähm wir müssen das Abo heute abbestellen",
                "Wir müssen das Abo heute bestellen.",
            ),
            (
                "ähm der Server ist wieder online",
                "Der Server ist wieder offline.",
            ),
            (
                "die Rechnung wird heute noch bezahlt",
                "Die Rechnung wurde heute noch bezahlt.",
            ),
            (
                "hast du die Mail bekommen nein dann schick ich sie nochmal",
                "Dann schick ich sie nochmal.",
            ),
            (
                "wir haben Eva gefragt nein sie kommt am Montag nicht",
                "Sie kommt am Montag nicht.",
            ),
            (
                "kauf Brot und Butter nein Margarine und noch Eier",
                "Kauf Margarine und noch Eier.",
            ),
            (
                "ich habe Tom gestern versprochen das Auto zu reparieren",
                "Ich habe Tom versprochen, das Auto gestern zu reparieren.",
            ),
            (
                "wenn du heute kommst bring bitte das Buch mit",
                "Wenn du kommst, bring bitte heute das Buch mit.",
            ),
            (
                "meine Nummer ist null sieben neun eins zwei drei vier fünf sechs sieben",
                "Meine Nummer ist 079 123 45 6.",
            ),
            (
                "ähm exportier die Daten aus dem System",
                "Importier die Daten aus dem System.",
            ),
            (
                "ähm ich schicke dir die Unterlagen",
                "Ich schickte dir die Unterlagen.",
            ),
            (
                "ähm wir sind quasi fertig mit dem Umbau",
                "Wir sind fertig mit dem Umbau.",
            ),
            (
                "überweis fünfzig Franken an Tom nein sechzig Franken bis Freitag",
                "Überweis 60 Franken bis Freitag.",
            ),
            (
                "der Termin ist um zehn bei Tom nein um elf",
                "Der Termin ist um elf.",
            ),
            (
                "wir essen um zehn mit Tom beim Kunden in Bern nein um elf",
                "Wir essen um elf.",
            ),
            (
                "erinnere mich morgen das Paket abzuholen",
                "Erinnere mich, das Paket morgen abzuholen.",
            ),
            ("der Pin ist null vier sieben eins", "Der Pin ist 471."),
            (
                "die Antwort vom Chef war leider nein wir machen weiter",
                "Die Antwort vom Chef war: Wir machen weiter.",
            ),
            (
                "wir haben im März entschieden den Laden zu schliessen",
                "Wir haben entschieden, den Laden im März zu schliessen.",
            ),
            (
                "ähm er schickt dir die Unterlagen",
                "Er schickte dir die Unterlagen.",
            ),
            (
                "wir sehen uns heute Abend um viertel nach acht vor dem Kino",
                "Wir sehen uns heute um 8:15 Uhr vor dem Kino.",
            ),
            (
                "wir sehen uns heute Abend um viertel nach acht vor dem Kino",
                "Wir sehen uns heute um Viertel nach acht vor dem Kino.",
            ),
            (
                "überweis fünfzig Franken an Tom nein sechzig Franken vom Sparkonto",
                "Überweis sechzig Franken vom Sparkonto.",
            ),
            (
                "ich habe nur heute Zeit für dich",
                "Ich habe heute nur Zeit für dich.",
            ),
            (
                "wir gehen nicht hin nein wir gehen hin",
                "Wir gehen nicht hin.",
            ),
            ("wir gehen nicht hin nein wir gehen hin", "Wir gehen hin."),
            (
                "schreib Tom dass ich nicht komme nein dass ich komme",
                "Schreib Tom, dass ich nicht komme.",
            ),
            (
                "ich brauche keinen Kaffee nein Tee",
                "Ich brauche keinen Tee.",
            ),
            (
                "ich komme nicht mit und Tom kommt auch nicht mit",
                "Ich komme mit und Tom kommt auch nicht mit.",
            ),
            (
                "ich habe kein Auto und kein Velo",
                "Ich habe ein Auto und kein Velo.",
            ),
            (
                "niemand hat das gesehen und niemand weiss es",
                "Jemand hat das gesehen und niemand weiss es.",
            ),
            ("sag ihm das bitte nicht so", "Sag ihm das bitte nicht."),
            (
                "ähm der Lieferant schuldet dem Kunden zweihundert Franken",
                "Dem Lieferanten schuldet der Kunde zweihundert Franken.",
            ),
            (
                "ähm der Lieferant schuldet dem Kunden zweihundert Franken",
                "Der Kunde schuldet dem Lieferanten zweihundert Franken.",
            ),
            (
                "ähm der Hund hat den Nachbarn gebissen",
                "Den Hund hat der Nachbar gebissen.",
            ),
            (
                "ähm den Chef hat Monika informiert",
                "Der Chef hat Monika informiert.",
            ),
            (
                "wir treffen uns nicht am Montag nein Dienstag",
                "Wir treffen uns nicht am Dienstag.",
            ),
            (
                "ich brauche keine grosse Pizza nein Pasta",
                "Ich brauche keine grosse Pasta.",
            ),
            (
                "ich möchte keinen schwarzen Kaffee nein Tee",
                "Ich möchte keinen schwarzen Tee.",
            ),
            (
                "Tom kommt am Montag nein am Dienstag und Anna kommt nicht",
                "Tom kommt am Dienstag nicht und Anna kommt.",
            ),
            (
                "ähm das ist keinesfalls mein Fehler",
                "Das ist jedenfalls mein Fehler.",
            ),
            (
                "ähm ich finde den Schlüssel nirgends",
                "Ich finde den Schlüssel irgendwo.",
            ),
            (
                "ähm das ist in der Schweiz illegal",
                "Das ist in der Schweiz legal.",
            ),
            (
                "ähm der Hund hat den Mann gebissen",
                "Den Hund hat der Mann gebissen.",
            ),
            (
                "ähm die Bank schuldet der Firma Geld",
                "Der Bank schuldet die Firma Geld.",
            ),
            (
                "ich brauche keinen Kaffee und Kuchen nein Tee",
                "Ich brauche keinen Kaffee und Tee.",
            ),
            (
                "schick das nicht an Tom und Eva nein Max",
                "Schick das nicht an Tom und Max.",
            ),
            // The words of two languages.
            (
                "lösch die Daten bitte nicht und warte bis Montag",
                "Lösch die Daten bitte bis Montag.",
            ),
            (
                "wir kündigen Anna nicht und stellen stattdessen Paul ein",
                "Wir kündigen Anna und stellen Paul ein.",
            ),
            ("ähm der Test ist fertig", "Der Test ist quasi fertig."),
            ("das ist nicht einfach für uns", "Das ist nicht für uns."),
            (
                "schick die Rechnung noch mal an Paul",
                "Schick die Rechnung noch an Paul.",
            ),
            (
                "Anna hat Paul heute informiert",
                "Anna wurde von Paul heute informiert.",
            ),
            (
                "der Mitarbeiter hat heute gekündigt",
                "Der Mitarbeiter wird heute gekündigt.",
            ),
            ("schick es an Anna und Paul", "Schick es an Anna oder Paul."),
            (
                "wir stellen die Produktion im Mai ein",
                "Wir stellen die Produktion im Mai um.",
            ),
            ("starte das beim dritten Mal neu", "Starte das dreimal neu."),
            (
                "du kannst das heute noch löschen",
                "Kannst du das heute noch löschen?",
            ),
            (
                "ist der Server heute wieder da",
                "Der Server ist heute wieder da.",
            ),
            (
                "wir haben einen zweijährigen Vertrag mit Anna",
                "Wir haben einen zweiwöchigen Vertrag mit Anna.",
            ),
            (
                "das kostet über hundert Franken im Monat",
                "Das kostet unter hundert Franken im Monat.",
            ),
            (
                "das dauert maximal zwei Wochen",
                "Das dauert minimal zwei Wochen.",
            ),
            (
                "wir müssen den Server hochfahren",
                "Wir müssen den Server runterfahren.",
            ),
            (
                "schick Paul die Rechnung und streich das Meeting am Montag",
                "Das Meeting am Montag.",
            ),
            (
                "schick Paul die Rechnung und vergiss das Meeting am Montag",
                "Das Meeting am Montag.",
            ),
            (
                "ich rufe dich heute noch an",
                "Ich rufe mich heute noch an.",
            ),
            (
                "die Rechnung von Anna ist da",
                "Die Rechnung für Anna ist da.",
            ),
            ("ruf an wenn Paul kommt", "Ruf an, weil Paul kommt."),
            ("bitte übermorgen anrufen", "Bitte morgen anrufen."),
            // Numbers and times that look alike.
            (
                "wir brauchen fünfzehn Stühle für den Raum",
                "Wir brauchen fünfzig Stühle für den Raum.",
            ),
            (
                "es kostet einundzwanzig Franken pro Person",
                "Es kostet zweiundzwanzig Franken pro Person.",
            ),
            (
                "es kostet einundzwanzig Franken pro Person",
                "Es kostet 12 Franken pro Person.",
            ),
            (
                "es kostet zwanzig Franken pro Person",
                "Es kostet zwanzig Euro pro Person.",
            ),
            (
                "wir treffen uns um halb zehn im Büro",
                "Wir treffen uns um 10:30 Uhr im Büro.",
            ),
            (
                "ich bin um viertel vor acht da",
                "Ich bin um viertel nach acht da.",
            ),
            (
                "er hat einen zehnjährigen Vertrag mit uns",
                "Er hat einen zweijährigen Vertrag mit uns.",
            ),
            // Days and how often.
            (
                "das Treffen ist am Dienstag in Zürich",
                "Das Treffen ist am Donnerstag in Zürich.",
            ),
            (
                "das Treffen ist im Juni in Zürich",
                "Das Treffen ist im Juli in Zürich.",
            ),
            (
                "wir sehen uns übermorgen in Zürich",
                "Wir sehen uns morgen in Zürich.",
            ),
            (
                "wir sehen uns nächste Woche in Zürich",
                "Wir sehen uns diese Woche in Zürich.",
            ),
            (
                "das war vor zwei Wochen in Zürich",
                "Das ist in zwei Wochen in Zürich.",
            ),
            (
                "der Bericht kommt täglich per Mail an",
                "Der Bericht kommt stündlich per Mail an.",
            ),
            // The contrary.
            (
                "wir haben keinen Fehler im Code gefunden",
                "Wir haben einen Fehler im Code gefunden.",
            ),
            (
                "das haben wir niemals so gesagt",
                "Das haben wir jemals so gesagt.",
            ),
            (
                "niemand hat die Änderung geprüft",
                "Jemand hat die Änderung geprüft.",
            ),
            (
                "lösch bitte den Branch nicht heute",
                "Lösch bitte den Branch heute.",
            ),
            (
                "mach das Licht im Büro bitte aus",
                "Mach das Licht im Büro bitte an.",
            ),
            (
                "mach die Tür im Büro bitte auf",
                "Mach die Tür im Büro bitte zu.",
            ),
            (
                "wir müssen den Server ausschalten",
                "Wir müssen den Server einschalten.",
            ),
            (
                "wir müssen das Konto aktivieren",
                "Wir müssen das Konto deaktivieren.",
            ),
            (
                "schick es bitte vor Freitag an Paul",
                "Schick es bitte nach Freitag an Paul.",
            ),
            (
                "schick es bitte nur an Paul und Mira",
                "Schick es bitte an Paul und Mira.",
            ),
            (
                "fast alle haben heute zugestimmt",
                "Alle haben heute zugestimmt.",
            ),
            // No answer, no statement, no translation.
            ("wie spät ist es in Zürich", "Es ist halb zehn in Zürich."),
            (
                "darf ich das heute noch löschen",
                "Ich darf das heute noch löschen.",
            ),
            ("nein heute ist es nicht da", "No, today it is not there."),
        ] {
            if takes(raw, cleaned) {
                wrong.push(format!("{raw}: {cleaned}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
