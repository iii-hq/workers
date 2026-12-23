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
        "código",
        "codigo",
        "コード",
    ];
    ENDS.iter().any(|e| ends_with(word, e))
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
        "completed",
        "failed",
        "falhou",
        "got",
        "http",
        "https",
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
        "error",
        "erro",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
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
        b"error",
        b"fail",
        b"exception",
        b"invalid",
        b"denied",
        b"refused",
        b"rejected",
        b"constraint",
        b"duplicate key",
        b"timed out",
        b"timeout",
        b"panic",
        b"erro ",
        b"erro:",
        b"falh",
        b"unhandled",
        b"uncaught",
        b"unavailable",
    ];
    let b = text.as_bytes();
    (0..b.len()).any(|i| {
        // The first letters of the signs, before anything dearer.
        matches!(
            b[i] | 0x20,
            b'e' | b'f' | b'i' | b'd' | b'r' | b'c' | b't' | b'p' | b'u'
        ) && SIGNS.iter().any(|s| {
            b.get(i..i + s.len())
                .is_some_and(|w| w.eq_ignore_ascii_case(s))
        })
    })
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
    const PREFIXES: &[&str] = &["PGRST", "SQLSTATE", "HTTP", "ORA", "TNS", "WSA", "HY"];
    code_shape(word)
        && PREFIXES.iter().any(|p| {
            word.strip_prefix(p)
                .is_some_and(|r| r.bytes().all(|c| c.is_ascii_digit()))
        })
}

/// `ORA-01555`, `CVE-2026-1234`, `RFC-7231`: the digits after the dash are the code.
pub fn dashed_code(word: &str) -> bool {
    matches!(
        word,
        "ORA" | "TNS" | "CVE" | "PLS" | "RUSTSEC" | "CWE" | "SQL"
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

/// After these, one quoted word is the word that says what happened.
pub fn before_word(word: &str) -> bool {
    const WORDS: &[&str] = &[
        "code", "event", "kind", "level", "method", "reason", "status", "type",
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
        "key",
        "login",
        "name",
        "node",
        "owner",
        "pod",
        "recipient",
        "sender",
        "session",
        "sku",
        "slug",
        "tenant",
        "token",
        "user",
        "username",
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
        assert!(names_one("user_id") && names_one("userId") && names_one("id"));
        assert!(!names_one("valid") && !names_one("paid") && !names_one("monkey"));
    }
}
