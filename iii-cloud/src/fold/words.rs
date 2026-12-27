//! What stays a word although it has digits, capitals or quotes: names of technologies, error
//! codes, HTTP statuses. The lists the sentence scanner (`sentence.rs`) asks.

/// Names with digits that say what a thing is, not which one.
const TECH: &[&str] = &[
    "2fa",
    "a11y",
    "aes128",
    "aes256",
    "amd64",
    "argon2",
    "argon2id",
    "arm64",
    "auth0",
    "b2b",
    "b2c",
    "b64",
    "base32",
    "base58",
    "base64",
    "base64url",
    "boto3",
    "bz2",
    "crc32",
    "d1",
    "e2e",
    "ec2",
    "ed25519",
    "es2015",
    "es2020",
    "es2022",
    "es256",
    "es6",
    "f32",
    "f64",
    "float32",
    "float32array",
    "float4",
    "float64",
    "float64array",
    "float8",
    "fp16",
    "gb2312",
    "h2",
    "h264",
    "h265",
    "h3",
    "hs256",
    "hs512",
    "html5",
    "http1",
    "http2",
    "http3",
    "i128",
    "i16",
    "i18n",
    "i32",
    "i64",
    "i8",
    "int16",
    "int2",
    "int32",
    "int32array",
    "int4",
    "int64",
    "int8",
    "io1",
    "ipv4",
    "ipv6",
    "jsonp2",
    "k3s",
    "k8s",
    "l10n",
    "latin1",
    "log4j",
    "log4j2",
    "lz4",
    "m3u8",
    "md5",
    "mp3",
    "mp4",
    "mysql2",
    "neo4j",
    "o11y",
    "oauth2",
    "p2p",
    "p50",
    "p75",
    "p90",
    "p95",
    "p99",
    "p999",
    "psycopg2",
    "psycopg3",
    "python2",
    "python3",
    "r2",
    "rs256",
    "rs512",
    "s2s",
    "s3",
    "sha1",
    "sha256",
    "sha384",
    "sha512",
    "socks5",
    "sqlite3",
    "tls1",
    "u128",
    "u16",
    "u32",
    "u64",
    "u8",
    "uint16",
    "uint16array",
    "uint32",
    "uint32array",
    "uint64",
    "uint8",
    "uint8array",
    "urllib3",
    "utf16",
    "utf32",
    "utf8",
    "utf8mb4",
    "web3",
    "win32",
    "win64",
    "woff2",
    "x25519",
    "x509",
    "x64",
    "x86",
];

/// `utf-8`, `sha-256`: the digits after the dash are part of the name.
const DASHED: &[&str] = &[
    "aes", "base", "es", "http", "iso", "ipv", "oauth", "p", "rfc", "sha", "utf",
];

/// `word` (letters and digits) names a technology.
pub fn tech(word: &str) -> bool {
    let mut low = [0u8; 14];
    let Some(low) = low.get_mut(..word.len()) else {
        return false;
    };
    low.copy_from_slice(word.as_bytes());
    low.make_ascii_lowercase();
    let rest = low.strip_prefix(b"v").unwrap_or(b"x");
    // `v2`, and `4xx`, `5xx`.
    (!rest.is_empty() && rest.len() <= 2 && rest.iter().all(u8::is_ascii_digit))
        || matches!(low, [b'1'..=b'5', b'x', b'x'])
        || std::str::from_utf8(low).is_ok_and(|w| TECH.binary_search(&w).is_ok())
}

pub fn dashed_tech(word: &str) -> bool {
    word.len() <= 5 && DASHED.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// The word before says that a code follows: `code`, `errorCode`, `PrismaError`, `errno`.
pub fn before_code(word: &str) -> bool {
    const ENDS: &[&str] = &[
        "code",
        "codes",
        "error",
        "errors",
        "err",
        "errno",
        "exception",
        "sqlstate",
        "prisma",
        "codigo",
        "código",
        "erro",
        "erreur",
        "fehler",
    ];
    ENDS.iter().any(|e| ends_with(word, e))
}

/// The word before says that a number is a status or a code, whatever the number.
pub fn before_number_code(word: &str) -> bool {
    const ENDS: &[&str] = &[
        "code",
        "codes",
        "status",
        "signal",
        "errno",
        "sqlstate",
        "exit",
        "grpc",
        "código",
        "codigo",
        "コード",
        "ステータス",
        "코드",
        "代码",
        "状态码",
        "错误码",
    ];
    ENDS.iter().any(|e| ends_with(word, e))
}

/// The word before names an error, and one error only: `MySQL error 1213`, `WinError 10061`; not `errors: 3`.
pub fn before_error_number(word: &str) -> bool {
    const ENDS: &[&str] = &[
        "error",
        "err",
        "erro",
        "erreur",
        "exception",
        "fault",
        "fehler",
        "エラー",
        "오류",
        "错误",
    ];
    ENDS.iter().any(|e| ends_with(word, e))
}

/// `código de retorno 404`, `code retour 1`: what the code before it is of.
pub fn of_a_program(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "erro", "erreur", "error", "estado", "retorno", "retour", "saida", "salida", "sortie",
        "saída",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// How a process or a connection ended: the number that follows says why (`exited with 137`, `closed: 1006`).
pub fn ended(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "aborted",
        "close",
        "closed",
        "crashed",
        "died",
        "disconnect",
        "disconnected",
        "exited",
        "exits",
        "failed",
        "falhou",
        "killed",
        "quit",
        "refused",
        "rejected",
        "saiu",
        "terminated",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// `process returned 137`; `the query returned 137` counts something.
pub fn program(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "child",
        "command",
        "container",
        "process",
        "processo",
        "program",
        "script",
        "subprocess",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// A `code` of these is one of many: a value.
pub fn code_of_a_thing(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "access",
        "activation",
        "area",
        "barcode",
        "confirmation",
        "country",
        "coupon",
        "device",
        "discount",
        "gift",
        "invite",
        "login",
        "otp",
        "pickup",
        "postal",
        "product",
        "promo",
        "promotion",
        "qr",
        "recovery",
        "referral",
        "reset",
        "security",
        "tracking",
        "user",
        "verification",
        "voucher",
        "zip",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// The word before says that a three-digit number is an HTTP status.
pub fn before_status(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "answered",
        "answers",
        "api",
        "backend",
        "completed",
        "failed",
        "falhou",
        "ftp",
        "gateway",
        "gave",
        "gives",
        "got",
        "http",
        "https",
        "imap",
        "origin",
        "proxy",
        "received",
        "recebeu",
        "replied",
        "responded",
        "respondeu",
        "response",
        "resposta",
        "respuesta",
        "retornou",
        "returned",
        "returning",
        "returns",
        "said",
        "says",
        "sc",
        "server",
        "smtp",
        "threw",
        "upstream",
        "error",
        "erro",
        "erreur",
        "estado",
        "fehler",
        "statut",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// An HTTP status that says something failed. The others from 400 to 599 only count.
pub fn failed_status(n: i64) -> bool {
    matches!(n, 400..=418 | 421..=426 | 428 | 429 | 431 | 444 | 451 | 499 | 500..=511 | 520..=530)
}

/// A protocol: a number of three digits after its name is an answer, whatever comes next.
pub fn protocol(word: &str) -> bool {
    ["ftp", "http", "https", "imap", "smtp"]
        .iter()
        .any(|w| w.eq_ignore_ascii_case(word))
}

/// Between a word and its number these say nothing: "replied with a 404".
pub fn article(word: &str) -> bool {
    matches!(
        word,
        "a" | "an" | "as" | "com" | "con" | "de" | "of" | "the" | "um" | "uma" | "un" | "with"
    )
}

/// Words that may stand between the two: "failed with 503", "status was 404".
pub fn link(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "a", "an", "as", "code", "com", "is", "of", "status", "the", "um", "was", "with",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// The words after a status that count nothing: "returned 503 after", not "returned 503 rows".
pub fn after_status(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "after",
        "and",
        "as",
        "at",
        "because",
        "but",
        "by",
        "error",
        "errors",
        "for",
        "from",
        "in",
        "instead",
        "on",
        "response",
        "responses",
        "retrying",
        "status",
        "to",
        "when",
        "while",
        "with",
        "em",
        "para",
        "ao",
        "na",
        "no",
        "de",
        "do",
        "da",
        "após",
        "depois",
        "al",
        "en",
        "por",
        "au",
        "dans",
        "lors",
        "pour",
        "sur",
        "bei",
        "beim",
        "für",
        "im",
        "mit",
        "von",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// The start of a standard reason phrase: `404 Not Found`. One of a single word needs `named`, that
/// the line speaks of a status: `Order 202 Accepted` doesn't.
pub fn reason(status: &str, after: &str, named: bool) -> bool {
    const PHRASES: &[(&str, &str)] = &[
        ("200", "OK"),
        ("201", "Created"),
        ("202", "Accepted"),
        ("204", "No Content"),
        ("206", "Partial Content"),
        ("301", "Moved Perm"),
        ("302", "Found"),
        ("304", "Not Modified"),
        ("307", "Temporary Redirect"),
        ("308", "Permanent Redirect"),
        ("400", "Bad Request"),
        ("401", "Unauthorized"),
        ("403", "Forbidden"),
        ("404", "Not Found"),
        ("404", "page not"),
        ("405", "Method Not"),
        ("406", "Not Acceptable"),
        ("408", "Request Time"),
        ("409", "Conflict"),
        ("410", "Gone"),
        ("412", "Precondition Failed"),
        ("413", "Payload Too"),
        ("413", "Content Too"),
        ("413", "Request Entity"),
        ("415", "Unsupported Media"),
        ("422", "Unprocessable "),
        ("425", "Too Early"),
        ("429", "Too Many"),
        ("499", "Client Closed"),
        ("500", "Internal Server"),
        ("501", "Not Implemented"),
        ("502", "Bad Gateway"),
        ("503", "Service Unavailable"),
        ("504", "Gateway Time"),
    ];
    PHRASES.iter().any(|(code, phrase)| {
        *code == status
            && after.starts_with(phrase)
            && (named || phrase == &"OK" || phrase.contains(' '))
    })
}

pub fn method(word: &str) -> bool {
    matches!(
        word,
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "CONNECT" | "TRACE"
    )
}

/// The text is about a failure: a code in it is a code.
pub fn errorish(text: &str) -> bool {
    const SIGNS: &[&[u8]] = &[
        b"abort",
        b"cannot",
        b"can't",
        b"constraint",
        b"could not",
        b"couldn't",
        b"crash",
        b"denied",
        b"duplicate key",
        b"erreur",
        b"erro ",
        b"erro:",
        b"error",
        b"exception",
        b"fail",
        b"falh",
        b"fehler",
        b"invalid",
        b"killed",
        b"lost",
        b"missing",
        b"no such",
        b"not found",
        b"panic",
        b"refused",
        b"rejected",
        b"reset by",
        b"timed out",
        b"timeout",
        b"unable",
        b"unavailable",
        b"uncaught",
        b"unexpected",
        b"unhandled",
        b"unreachable",
    ];
    const WIDE: [&str; 9] = [
        "エラー",
        "失敗",
        "拒否",
        "não ",
        "échec",
        "错误",
        "失败",
        "오류",
        "실패",
    ];
    let b = text.as_bytes();
    let found = (0..b.len()).any(|i| {
        // The first letters of the signs, before anything dearer.
        matches!(
            b[i] | 0x20,
            b'a' | b'c'
                | b'd'
                | b'e'
                | b'f'
                | b'i'
                | b'k'
                | b'l'
                | b'm'
                | b'n'
                | b'p'
                | b'r'
                | b't'
                | b'u'
        ) && SIGNS.iter().any(|s| {
            b[i] | 0x20 == s[0]
                && b.get(i..i + s.len())
                    .is_some_and(|w| w.eq_ignore_ascii_case(s))
        })
    });
    found || !text.is_ascii() && WIDE.iter().any(|w| text.contains(w))
}

/// A database's query, or a piece of one.
pub fn sql(text: &str) -> bool {
    const SIGNS: [&str; 5] = [
        "SELECT ",
        "INSERT INTO ",
        "DELETE FROM ",
        " SET ",
        "CREATE ",
    ];
    SIGNS.iter().any(|sign| text.contains(sign))
        && (text.contains("SELECT ")
            || text.contains(" INTO ")
            || text.contains(" FROM ")
            || text.contains("UPDATE ")
            || text.contains(" TABLE "))
}

/// `ECONNREFUSED`, `ERR_HTTP_HEADERS_SENT`, `INSUFFICIENT_STOCK`.
pub fn loud_code(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 5
        && b.len() <= 60
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || *c == b'_' || c.is_ascii_digit())
        && !b[0].is_ascii_digit()
        && ((b[0] == b'E' && b.iter().all(u8::is_ascii_uppercase))
            || (b.contains(&b'_') && b.iter().filter(|c| c.is_ascii_digit()).count() <= 2))
}

/// The shape of a coded error: letters then three to five digits (`P2002`, `E11000`, `TS2345`,
/// `PGRST116`), or a SQLSTATE (`22P02`, `42P01`, `HY000`).
pub fn code_shape(word: &str) -> bool {
    let b = word.as_bytes();
    let letters = b.iter().take_while(|c| c.is_ascii_uppercase()).count();
    let digits = b.len() - letters;
    let coded = (1..=8).contains(&letters)
        && (3..=5).contains(&digits)
        && b[letters..].iter().all(u8::is_ascii_digit);
    let sqlstate = b.len() == 5
        && b.iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        && b[..2].iter().all(u8::is_ascii_digit);
    coded || sqlstate
}

/// Prefixes that are codes wherever they stand.
pub fn known_code(word: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "PGRST", "SQLSTATE", "HTTP", "ORA", "TNS", "WSA", "HY", "TS", "CS", "MSB", "NU",
    ];
    code_shape(word)
        && PREFIXES.iter().any(|p| {
            word.strip_prefix(p)
                .is_some_and(|r| r.bytes().all(|c| c.is_ascii_digit()))
        })
}

/// A word that says why by itself: a code, or the name of an exception.
pub fn says_why(word: &str) -> bool {
    loud_code(word)
        || code_shape(word)
        || known_code(word)
        || word.len() > 5 && (word.ends_with("Error") || word.ends_with("Exception"))
}

/// `ORA-01555`, `CVE-2026-1234`, `RFC-7231`: the digits after the dash are the code.
pub fn dashed_code(word: &str) -> bool {
    matches!(
        word,
        "ORA" | "TNS" | "CVE" | "PLS" | "RUSTSEC" | "CWE" | "SQL" | "SP2"
    )
}

/// After these, a quoted text is what was said, not a value in it.
pub fn before_text(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "cause",
        "detail",
        "details",
        "err",
        "error",
        "exception",
        "message",
        "mensagem",
        "erro",
        "msg",
        "reason",
        "motivo",
    ];
    WORDS.iter().any(|w| ends_with(word, w))
}

/// After these, a quoted name is one the code has, not one a visitor gave: `column "weight"`, `check "database"`.
pub fn before_name(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "argument",
        "attribute",
        "bucket",
        "check",
        "class",
        "column",
        "command",
        "component",
        "constraint",
        "container",
        "database",
        "directory",
        "field",
        "function",
        "header",
        "index",
        "job",
        "key",
        "kind",
        "method",
        "module",
        "named",
        "operation",
        "option",
        "package",
        "parameter",
        "plugin",
        "property",
        "queue",
        "reading",
        "relation",
        "role",
        "route",
        "schema",
        "sequence",
        "service",
        "setting",
        "stage",
        "step",
        "table",
        "topic",
        "trigger",
        "type",
        "variable",
        "view",
        "worker",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// A name as code writes one: letters, `_`, `.` and `-`, and no digit.
pub fn name(text: &str) -> bool {
    let b = text.as_bytes();
    (2..=60).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b.iter()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'.' | b'-' | b'$'))
}

/// Letters of both cases put together as people do: `OrderId`, `parseJSON`, `iPhone`, `MySQL`,
/// `HTTPSConnection`; not `OjCEFBWX`.
pub fn cased(word: &str) -> bool {
    const SHORT: &[&str] = &[
        "Ab", "Ad", "Ai", "An", "As", "At", "Be", "By", "Co", "Cs", "Db", "De", "Do", "Ex", "Fs",
        "Go", "Id", "If", "In", "Io", "Ip", "Is", "It", "Js", "Mc", "Me", "My", "No", "Of", "Ok",
        "On", "Op", "Or", "Os", "Pg", "Qr", "Re", "So", "Sq", "To", "Ts", "Tx", "Ui", "Un", "Up",
        "Us", "Vm", "Vs", "We", "Ws",
    ];
    if !word.is_ascii() {
        return true;
    }
    let b = word.as_bytes();
    let small = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_lowercase()).count();
    // A part that can be said; `Xml` can't, and stands beside one that can: `XmlParser`.
    let (mut said, mut mute) = (false, false);
    let mut part = |i: usize, end: usize| {
        let voiced = !unspoken(&word[i..end], end - i - 1);
        said |= voiced && end - i >= 3 && !unspoken(&word[i..end], 4);
        mute |= !voiced && end - i >= 3;
    };
    let mut i = small(0);
    part(0, i.max(1).min(b.len()));
    while i < b.len() {
        let capitals = b[i..].iter().take_while(|c| c.is_ascii_uppercase()).count();
        if capitals == 0 {
            return false;
        }
        // The last capital begins the word after them: `HTTPServer`.
        let hump = i + capitals - 1;
        let lower = small(hump + 1);
        let end = hump + 1 + lower;
        // `URLs`, `KafkaJS`.
        let whole = lower == 0 || lower == 1 && b[hump + 1] == b's' && capitals > 1;
        if capitals - usize::from(!whole) > 6
            || !whole && lower < 2 && !SHORT.contains(&&word[hump..end])
        {
            return false;
        }
        if !whole {
            part(hump, end);
        }
        i = end;
    }
    said || !mute
}

/// `NotFound`, `LockTimeout`: `cased`, and every part is a word of its own that can be said.
pub fn named(word: &str) -> bool {
    let b = word.as_bytes();
    let capital = |i: &usize| *i == 0 || b[*i].is_ascii_uppercase();
    let mut parts: Vec<usize> = (0..b.len()).filter(capital).collect();
    parts.push(b.len());
    parts.windows(2).all(|p| {
        let part = &word[p[0]..p[1]];
        let vowels = part.bytes().filter(|c| b"aeiouyAEIOUY".contains(c)).count();
        // `cased` knows the short ones: `NoSuchKey`.
        part.len() == 2 || part.len() > 2 && (1..part.len()).contains(&vowels) && !unspoken(part, 3)
    })
}

/// More letters in a row that aren't vowels than a word has.
pub fn unspoken(word: &str, most: usize) -> bool {
    let vowel = |c: &u8| matches!(*c | 0x20, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
    word.as_bytes().split(vowel).any(|run| run.len() > most)
}

/// `AccessDenied`, `NoSuchKey`, `TimeoutError`: two words or more, each with its capital.
pub fn camel(text: &str) -> bool {
    let b = text.as_bytes();
    let capitals = b.iter().filter(|c| c.is_ascii_uppercase()).count();
    (6..=60).contains(&b.len())
        && b[0].is_ascii_uppercase()
        && b.iter().all(u8::is_ascii_alphabetic)
        && (2..=8).contains(&capitals)
        && b.windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
}

/// A word that says how something is.
pub fn state(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "aborted",
        "accepted",
        "active",
        "blocked",
        "cancelled",
        "canceled",
        "closed",
        "completed",
        "connected",
        "crashed",
        "degraded",
        "denied",
        "disabled",
        "disconnected",
        "done",
        "down",
        "draining",
        "enabled",
        "error",
        "expired",
        "fail",
        "failed",
        "failure",
        "false",
        "healthy",
        "idle",
        "inactive",
        "invalid",
        "killed",
        "lost",
        "missing",
        "no",
        "offline",
        "ok",
        "online",
        "open",
        "paused",
        "pending",
        "ready",
        "refused",
        "rejected",
        "running",
        "skipped",
        "started",
        "starting",
        "stopped",
        "stopping",
        "succeeded",
        "success",
        "timeout",
        "true",
        "unavailable",
        "unhealthy",
        "unknown",
        "up",
        "waiting",
        "yes",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(text))
}

/// The number after these says which one, or how much: never a status.
const THINGS: &[&str] = &[
    "account",
    "after",
    "aisle",
    "article",
    "at",
    "attempt",
    "batch",
    "before",
    "block",
    "box",
    "build",
    "by",
    "byte",
    "case",
    "channel",
    "chunk",
    "client",
    "column",
    "connection",
    "copy",
    "count",
    "customer",
    "cycle",
    "day",
    "delivery",
    "depth",
    "device",
    "document",
    "door",
    "driver",
    "duration",
    "elapsed",
    "em",
    "entrega",
    "entry",
    "event",
    "every",
    "file",
    "floor",
    "for",
    "from",
    "height",
    "hour",
    "in",
    "index",
    "invocation",
    "issue",
    "item",
    "iteration",
    "job",
    "lag",
    "lane",
    "latency",
    "length",
    "limit",
    "line",
    "linha",
    "load",
    "lot",
    "lote",
    "max",
    "member",
    "memory",
    "message",
    "min",
    "minute",
    "motorista",
    "n",
    "no",
    "node",
    "number",
    "of",
    "offset",
    "on",
    "order",
    "over",
    "page",
    "parcel",
    "part",
    "partition",
    "pedido",
    "per",
    "pickup",
    "pid",
    "pod",
    "port",
    "porta",
    "position",
    "process",
    "product",
    "project",
    "página",
    "query",
    "rate",
    "record",
    "replica",
    "request",
    "retry",
    "revision",
    "room",
    "route",
    "row",
    "run",
    "score",
    "second",
    "sequence",
    "session",
    "shard",
    "shelf",
    "shipment",
    "since",
    "size",
    "slot",
    "socket",
    "speed",
    "step",
    "stock",
    "stop",
    "store",
    "stream",
    "task",
    "team",
    "temperature",
    "than",
    "thread",
    "ticket",
    "to",
    "took",
    "total",
    "trip",
    "try",
    "unit",
    "until",
    "user",
    "usuário",
    "van",
    "version",
    "weight",
    "width",
    "within",
    "件",
    "注文",
    "行",
];

/// What a number right before it measures, though not told apart by size: `12kg`.
pub fn weight(unit: &str) -> bool {
    const UNITS: &[&str] = &[
        "kg", "g", "mg", "lb", "lbs", "oz", "km", "cm", "mm", "mi", "ft", "l", "ml", "pcs", "px",
        "rpm", "fps", "hz", "Hz", "kHz", "MHz", "GHz", "W", "kW", "kWh", "V", "mV", "mA", "mAh",
    ];
    UNITS.contains(&unit)
}

/// What a number before it counts: `orders`, `rows`; not `internal`, `access`, `status`.
pub fn counted(word: &str) -> bool {
    thing(word)
        || word.len() > 3
            && word.ends_with('s')
            && !["is", "ss", "us"].iter().any(|end| word.ends_with(end))
}

/// `order`, `Orders`: see `THINGS`.
pub fn thing(word: &str) -> bool {
    let mut low = [0u8; 16];
    let Some(low) = low.get_mut(..word.len()) else {
        return false;
    };
    low.copy_from_slice(word.as_bytes());
    low.make_ascii_lowercase();
    let listed = |w: &[u8]| std::str::from_utf8(w).is_ok_and(|w| THINGS.binary_search(&w).is_ok());
    listed(low) || low.strip_suffix(b"s").is_some_and(listed)
}

/// After these, one quoted word is the word that says what happened.
pub fn before_word(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "code", "event", "kind", "level", "method", "outcome", "reason", "result", "state",
        "status", "type",
    ];
    WORDS.iter().any(|w| ends_with(word, w))
}

/// `user=ana`: a bare word after these keys says who or which one.
pub fn names_one(key: &str) -> bool {
    const ENDS: &[&str] = &[
        "account",
        "client",
        "cookie",
        "customer",
        "email",
        "host",
        "hostname",
        "id",
        "ip",
        "jobid",
        "jti",
        "key",
        "login",
        "name",
        "node",
        "orderid",
        "owner",
        "pod",
        "recipient",
        "requestid",
        "sender",
        "session",
        "sessionid",
        "sid",
        "sku",
        "slug",
        "tenant",
        "token",
        "traceid",
        "uid",
        "user",
        "userid",
        "username",
        "uuid",
    ];
    ENDS.iter().any(|e| {
        ends_with(key, e)
            && key.len().checked_sub(e.len() + 1).is_none_or(|i| {
                let b = key.as_bytes();
                // `user_id`, `userId`, `user.name`; not `valid`.
                !b[i].is_ascii_alphabetic() || b[i + 1].is_ascii_uppercase()
            })
    })
}

fn ends_with(word: &str, end: &str) -> bool {
    word.len()
        .checked_sub(end.len())
        .and_then(|at| word.as_bytes().get(at..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(end.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sorted_for_the_search() {
        assert!(TECH.windows(2).all(|w| w[0] < w[1]), "TECH must be sorted");
        assert!(
            THINGS.windows(2).all(|w| w[0] < w[1]),
            "THINGS must be sorted"
        );
    }

    #[test]
    fn names_and_codes_are_told_from_ids() {
        for w in ["utf8", "SHA256", "S3", "v2", "5xx", "p99", "Uint8Array"] {
            assert!(tech(w), "{w}");
        }
        for w in ["v", "v123", "6xx", "worker1", "ab12", "v2a"] {
            assert!(!tech(w), "{w}");
        }
        for w in ["ECONNREFUSED", "ERR_HTTP2_ERROR", "INSUFFICIENT_STOCK"] {
            assert!(loud_code(w), "{w}");
        }
        for w in ["ANA", "SKU_20931_7", "BLUE", "Econnrefused"] {
            assert!(!loud_code(w), "{w}");
        }
        for w in ["P2002", "E11000", "TS2345", "PGRST116", "22P02", "HY000"] {
            assert!(code_shape(w), "{w}");
        }
        assert!(!code_shape("AB12") && !code_shape("ORDER123456") && !code_shape("12345678"));
        assert!(
            thing("Order") && thing("orders") && thing("行") && !thing("s") && !thing("carrier")
        );
        assert!(
            camel("AccessDenied") && !camel("Denied") && !camel("ACCESS") && !camel("Ana Souza")
        );
        for w in [
            "OrderId",
            "parseJSON",
            "iPhone",
            "MySQL",
            "HTTPSConnection",
            "PostgreSQL",
            "GraphQL",
            "OAuth",
            "XmlParser",
            "XMLHttpRequest",
            "KafkaJSError",
            "TypeORMError",
            "PrismaClientKnownRequestError",
            "gRPC",
            "GitHub",
            "URLs",
            "IllegalStateException",
            "getOrdersById",
            "OpenAI",
            "macOS",
            "WebRTC",
            "JwtError",
            "noSuchKey",
            "ZodError",
            "NSURLSession",
            "CreateLabelCmd",
            "SMTPDataError",
            "ReplyError",
            "AxiosError",
            "OutOfMemoryError",
            "OOMKilled",
            "CrashLoopBackOff",
            "ImagePullBackOff",
            "EntityNotFound",
            "DbUpdateException",
            "PDOException",
            "RpcException",
        ] {
            assert!(cased(w), "{w}");
        }
        for w in ["OjCEFBWX", "kWKcA", "bXSmgkTF", "wtfbgmGW", "RPPFNgfT"] {
            assert!(!cased(w), "{w}");
        }
        assert!(names_one("user_id") && names_one("userId") && names_one("id"));
        assert!(!names_one("valid") && !names_one("paid") && !names_one("monkey"));
    }
}
