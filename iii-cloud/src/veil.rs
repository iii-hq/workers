//! A file of the repository as it may be shown: each secret in it hidden in its line, the rest as it
//! is. A secret is told by the name before it (`password: …`), by where it stands (a Kubernetes
//! `Secret`, a private key) or by its look (a known kind of token). What only names one
//! (`${API_KEY}`, `os.environ["API_KEY"]`) is none. One pass over each line, no regular expression.
//! A line of a log is told in the same way, but for what is a word there: `token expired`, `auth.ts:57`.

use crate::fold::sentence;
use crate::redact::{HIDDEN, Veiled};

/// Bytes of a value that are judged; one longer under the name of a secret is hidden unread.
const VALUE: usize = 1 << 10;
/// Bytes of a name looked at.
const NAME: usize = 80;
/// Bytes of a value that is a secret by its look alone. A longer one is a text, or a file.
const LONG: usize = 512;

pub type Span = (usize, usize);

// ── What a name and a value say ─────────────────────────────────────────────────────────────────

/// How far a name says that its value is a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// `DB_PASSWORD`.
    Secret,
    /// `CACHE_KEY`: when the value looks like one.
    Perhaps,
    Nothing,
}

/// The words of a name, in small letters: `dbPassword`, `DB_PASSWORD`, `db.password`. Without the number of one of
/// several, `password2`.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in name.chars() {
        if !c.is_alphanumeric() {
            last = ' ';
            continue;
        }
        if last == ' ' || c.is_uppercase() && !last.is_uppercase() {
            out.push(String::new());
        }
        if let Some(word) = out.last_mut() {
            word.extend(c.to_lowercase());
        }
        last = c;
    }
    for word in out.iter_mut().filter(|w| !has(IDS, w)) {
        let bare = word.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        // `id-2` has a word of its own there.
        word.truncate(if bare == 0 { word.len() } else { bare });
    }
    out
}

/// The name of a setting about a secret, not of the secret: `SESSION_DRIVER`, `TOKEN_TTL`,
/// `PASSWORD_MIN_LENGTH`. Its value is one only by its look.
pub fn about_one(name: &str) -> bool {
    const LAST: &[&str] = &[
        "addr",
        "address",
        "alg",
        "algorithm",
        "arn",
        "at",
        "audience",
        "backend",
        "branch",
        "bucket",
        "class",
        "column",
        "cost",
        "count",
        "days",
        "dir",
        "domain",
        "driver",
        "enabled",
        "endpoint",
        "engine",
        "env",
        "expires",
        "expiry",
        "field",
        "file",
        "format",
        "header",
        "host",
        "hostname",
        "hours",
        "id",
        "ids",
        "image",
        "interval",
        "issuer",
        "label",
        "length",
        "level",
        "limit",
        "locale",
        "max",
        "method",
        "min",
        "minutes",
        "mode",
        "model",
        "name",
        "path",
        "port",
        "prefix",
        "provider",
        "queue",
        "realm",
        "ref",
        "region",
        "required",
        "rounds",
        "samesite",
        "scope",
        "scopes",
        "seconds",
        "secure",
        "size",
        "source",
        "stage",
        "store",
        "strategy",
        "table",
        "tag",
        "timeout",
        "ttl",
        "type",
        "uri",
        "url",
        "user",
        "username",
        "var",
        "version",
        "zone",
    ];
    words(name)
        .last()
        .is_some_and(|w| LAST.binary_search(&w.as_str()).is_ok())
}

/// What a name in a file says of the value after it.
pub fn says(name: &str) -> Says {
    const SECRET: &[&str] = &[
        "accesskey",
        "apikey",
        "authtoken",
        "cred",
        "credential",
        "credentials",
        "creds",
        "dsn",
        "masterauth",
        "otp",
        "pass",
        "passcode",
        "passphrase",
        "passwd",
        "password",
        "passwords",
        "pat",
        "pepper",
        "pin",
        "privatekey",
        "pw",
        "pwd",
        "requirepass",
        "salt",
        "secret",
        "secretkey",
        "secrets",
        "token",
    ];
    // What a key is of, when it is a secret.
    const KEYS: &[&str] = &[
        "access",
        "account",
        "admin",
        "api",
        "app",
        "auth",
        "client",
        "cookie",
        "deploy",
        "encryption",
        "jwt",
        "license",
        "master",
        "private",
        "secret",
        "service",
        "shared",
        "signing",
        "storage",
        "webhook",
    ];
    const PERHAPS: &[&str] = &[
        "auth",
        "authorization",
        "cookie",
        "hook",
        "jwt",
        "key",
        "license",
        "login",
        "seed",
        "session",
        "webhook",
    ];
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    let before = words.len().checked_sub(2).map_or("", |i| words[i].as_str());
    let inner = name.rsplit_once('.').map(|(_, inner)| inner);
    if about_one(name) || inner.is_some_and(beside) {
        // `apiKeys.stage` is the one of a stage, and `authHeader` may be the header.
        let part = |(of, _): (&str, &str)| !an_id(name) && says(of) == Says::Secret;
        return match last == "header" && has(PERHAPS, before)
            || name.rsplit_once('.').is_some_and(part)
        {
            true => Says::Perhaps,
            false => Says::Nothing,
        };
    }
    // `tokenKey`, `existingSecret`: what it is kept under.
    if last == "key" && before == "token" || words.first().is_some_and(|w| w == "existing") {
        return Says::Perhaps;
    }
    let ends = |w: &str| {
        [
            "password",
            "passwd",
            "secret",
            "token",
            "apikey",
            "passphrase",
        ]
        .iter()
        .any(|e| w.ends_with(e))
    };
    let known = |w: &String| has(SECRET, w) || ends(singular(w));
    // `signing_keys.current`, `signingkey`.
    let key = |(n, w): (usize, &String)| match singular(w).strip_suffix("key") {
        Some("") => n > 0 && has(KEYS, &words[n - 1]),
        Some(of) => has(KEYS, of),
        None => false,
    };
    if words.iter().any(known)
        || words.iter().enumerate().any(key)
        // A kubeconfig's `client-key-data`, npm's `_auth`.
        || last == "data" && before == "key"
        || name == "_auth"
    {
        Says::Secret
    } else if words.iter().any(|w| has(PERHAPS, w)) {
        Says::Perhaps
    } else {
        Says::Nothing
    }
}

/// `keys` as `key`.
fn singular(word: &str) -> &str {
    word.strip_suffix('s').unwrap_or(word)
}

/// The word is in a list of words in order, as it is or in the singular.
fn has(list: &[&str], word: &str) -> bool {
    [word, singular(word)]
        .iter()
        .any(|w| list.binary_search(w).is_ok())
}

/// A name for several secrets: `apiKeys`, `credentials`. What is in it has names that somebody chose.
fn many(name: &str) -> bool {
    let several = |w: &String| {
        let one = singular(w);
        one != w && (one.ends_with("key") || !one.ends_with('s') && says(one) == Says::Secret)
            || matches!(w.as_str(), "creds" | "credentials")
    };
    words(name).iter().any(several)
}

/// A number under it is how many there are: `max_tokens: 8000`, `api_keys=1200`.
fn how_many(name: &str) -> bool {
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    words.iter().any(|w| w == "tokens")
        || last.ends_with("keys")
        || matches!(last, "secrets" | "creds" | "credentials")
}

/// The same, or what became of so many: `tokens_in`, `secrets_loaded`, `otp_sent`, `password_expires_on`.
pub fn counted(name: &str) -> bool {
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    how_many(name) || matches!(last, "in" | "on" | "loaded" | "sent" | "total")
}

const IDS: &[&str] = &[
    "checksum",
    "commit",
    "cursor",
    "digest",
    "etag",
    "fingerprint",
    "h1",
    "hash",
    "id",
    "integrity",
    "md5",
    "revision",
    "sha",
    "sha1",
    "sha256",
    "sha512",
    "uuid",
];

/// The name of what is to be read as it is, however it looks: which one, or of what bytes.
fn an_id(name: &str) -> bool {
    words(name).iter().any(|w| has(IDS, w))
}

/// A key under a name that doesn't say so: long, and small letters, capitals and digits change too often in it.
/// `ip-10-0-3-57`, an UUID, a commit and a digest are none.
fn unnamed(value: &str) -> bool {
    let sign = |c: u8| c.is_ascii_alphanumeric() || b"+/_-=".contains(&c);
    // A certificate in Base64 is for everybody; a private key is told by itself.
    (24..=LONG).contains(&value.len())
        && !value.starts_with("LS0tLS1CRUdJTi")
        && value.bytes().all(sign)
        && value
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part.len() >= 12 && turning(part) && sentence::random(part.as_bytes()))
}

/// A value everybody has: to hide it would hide the word everywhere.
pub fn common(value: &str) -> bool {
    const WORDS: &[&str] = &[
        "aes-256-gcm",
        "apple",
        "argon2",
        "argon2id",
        "auth0",
        "auto",
        "basic",
        "bcrypt",
        "bearer",
        "bytes",
        "cognito",
        "cookie",
        "cookies",
        "database",
        "db",
        "debug",
        "default",
        "dev",
        "development",
        "digest",
        "disabled",
        "ed25519",
        "eddsa",
        "enabled",
        "error",
        "es256",
        "es384",
        "es512",
        "facebook",
        "false",
        "file",
        "files",
        "github",
        "gitlab",
        "google",
        "hs256",
        "hs384",
        "hs512",
        "include",
        "info",
        "inherit",
        "integer",
        "jwks",
        "jwt",
        "kafka",
        "keycloak",
        "lax",
        "local",
        "localhost",
        "md5",
        "memcached",
        "memory",
        "microsoft",
        "mongodb",
        "mysql",
        "nil",
        "no",
        "none",
        "null",
        "number",
        "oauth",
        "oauth2",
        "off",
        "oidc",
        "ok",
        "okta",
        "omit",
        "on",
        "optional",
        "pbkdf2",
        "postgres",
        "postgresql",
        "prod",
        "production",
        "rabbitmq",
        "read",
        "redis",
        "required",
        "rs256",
        "rs384",
        "rs512",
        "s3",
        "same-origin",
        "saml",
        "scrypt",
        "session",
        "sha1",
        "sha256",
        "sha384",
        "sha512",
        "smtp",
        "sqlite",
        "stage",
        "staging",
        "str",
        "strict",
        "string",
        "test",
        "testing",
        "text",
        "trace",
        "true",
        "undefined",
        "unknown",
        "warn",
        "write",
        "yes",
        "~",
    ];
    let value = value.trim();
    // `^9.0.0`, of a package named after what it does.
    let version = value.trim_start_matches(['^', '~', '>', '<', '=', 'v', ' ']);
    version.contains('.') && version.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        || value.len() <= 5 && value.bytes().all(|c| c.is_ascii_digit())
        || value.len() <= 12
            && WORDS
                .binary_search(&value.to_ascii_lowercase().as_str())
                .is_ok()
}

/// Nobody writes it by hand: letters and digits that change too often.
pub fn random(value: &str) -> bool {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| {
            let b = part.as_bytes();
            let digits = b.iter().filter(|c| c.is_ascii_digit()).count();
            let turns = b
                .windows(2)
                .filter(|w| w[0].is_ascii_digit() != w[1].is_ascii_digit())
                .count();
            let hex = b.len() >= 16 && b.iter().all(u8::is_ascii_hexdigit);
            let mixed = digits > 0 && digits < b.len();
            b.len() >= 8 && mixed && (turns >= 3 || hex) || sentence::random(b)
        })
}

/// An address, or a path, with no secret in it: `http://auth:3000/login`, `/run/secrets/db`.
pub fn plain_address(value: &str) -> bool {
    let path = ["/", "./", "../", "~/"]
        .iter()
        .any(|p| value.starts_with(p));
    let rest = match value.split_once("://") {
        Some((scheme, rest))
            if scheme
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'+') =>
        {
            rest
        }
        _ if path => value,
        _ => return false,
    };
    !rest.contains(['@', '?', '#', ' ']) && !rest.split('/').any(random)
}

/// What a signed link is good for, after its `://`: `?sig=…`, `&X-Amz-Signature=…`, `#access_token=…`, `?invite_code=…`.
/// Whoever has it has what it opens, whatever it is called where it stands. The screen has the same names, in its
/// `src/model/secret.ts`.
fn signed(link: &str) -> Vec<Span> {
    const NAMES: &[&str] = &[
        "sig",
        "signature",
        "token",
        "key",
        "code",
        "auth",
        "jwt",
        "hmac",
    ];
    // `design` and `assign` end in it too.
    let sign = |name: &str| {
        name.strip_suffix("sign")
            .is_some_and(|before| before.is_empty() || before.ends_with(['_', '.', '-']))
    };
    let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(n) = link[from..].find(['?', '&', '#', ';']) {
        let name = from + n + 1;
        let end = link[name..].find(|c| !named(c));
        from = end.map_or(link.len(), |n| name + n);
        let last = link[name..from].to_ascii_lowercase();
        if link[from..].starts_with('=') && (NAMES.iter().any(|w| last.ends_with(w)) || sign(&last))
        {
            let start = from + 1;
            let end = link[start..].find(['&', '#', ')']);
            from = end.map_or(link.len(), |n| start + n);
            if !stands_for_one(&link[start..from], false) {
                found.push((start, from));
            }
        }
    }
    found
}

/// A known kind of token, wherever it stands, by how it begins: one that is cut is told too. The kinds are those of
/// `iii-secret-shapes`, the one list.
fn token(word: &str) -> bool {
    // iii cloud's own: `iii_<16 hex>_<64 hex>` of an environment, `iiia_<64 hex>` of a person. Not `iii_config_v2`.
    if word.starts_with("iii_") || word.starts_with("iiia_") {
        let last = word.rsplit('_').next().unwrap_or("");
        return last.len() >= 20 && random(last);
    }
    let Some(kind) = iii_secret_shapes::begins(word) else {
        return false;
    };
    let rest = &word[kind.len()..];
    let mut seen = [false; 256];
    rest.bytes().for_each(|c| seen[usize::from(c)] = true);
    // `.sk-loading-spinner-size-24` is a class; `sk-0000000000` shows how one looks.
    let mixed = |part: &str| {
        part.len() >= 8
            && part.bytes().any(|c| c.is_ascii_digit())
            && part.bytes().any(|c| c.is_ascii_alphabetic())
    };
    word.len() >= 20
        && seen.iter().filter(|s| **s).count() >= 8
        && (kind != "sk-" || rest.split('-').any(mixed))
        && rest.bytes().any(|c| c.is_ascii_digit())
}

/// The value only names a secret, or shows where one goes.
fn stands_for_one(value: &str, quoted: bool) -> bool {
    const HOLDS: &[&str] = &[
        "...",
        "…",
        "****",
        "changeme",
        "change-me",
        "change_me",
        "example",
        "placeholder",
        "replace",
        "xxxx",
        "your-",
        "your_",
        "<your",
        "yours",
    ];
    let low = value.to_ascii_lowercase();
    let hashed = low.strip_prefix('$').is_some_and(|r| {
        // `$2b$10$…`, `$argon2id$…`.
        r.starts_with(|c: char| c.is_ascii_digit()) && r.contains('$') || r.starts_with("argon2")
    });
    let named = low.starts_with('$')
        || !quoted && low.starts_with(['!', '*', '&'])
        || low.starts_with('<') && low.ends_with('>')
        || [
            "{{",
            "{%",
            "<%",
            "%(",
            "%{",
            "#{",
            "secret://",
            "env://",
            "env.",
            "vault:",
            "op://",
        ]
        .iter()
        .any(|p| low.starts_with(p));
    named && !hashed || HOLDS.iter().any(|h| low.contains(h))
}

/// `${DB_PASSWORD:-natal57}`: the name, and what it is where nobody gave it a value. Also as `config_override` and
/// Spring write it, `${DB_PASSWORD:natal57}`.
pub fn fallback(text: &str) -> Option<(&str, &str)> {
    let inside = text.strip_prefix("${")?;
    let inside = inside.strip_suffix('}').unwrap_or(inside);
    let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
    let (name, rest) = inside.split_at(inside.find(|c| !named(c))?);
    let colon = rest.strip_prefix(':');
    let given = match colon.unwrap_or(rest).strip_prefix(['-', '+', '=']) {
        Some(given) => given,
        // `${NAME:?give it one}` says what is wrong, and `${self:custom.city}` where it is.
        None => colon
            .filter(|c| !c.starts_with('?') && !name.bytes().any(|c| c.is_ascii_lowercase()))?,
    };
    (!given.is_empty()).then_some((name, given))
}

// ── A file ──────────────────────────────────────────────────────────────────────────────────────

/// What isn't in quotes is no value there: `password = var.db_password`.
fn quotes(path: &str) -> bool {
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(ext, "tf" | "hcl" | "toml" | "gradle" | "groovy" | "nix")
}

/// How a file is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A program: what isn't in quotes is its own words.
    Code,
    /// Settings: what comes after a name is its value.
    Settings,
    /// Words for people: a value of several words is a sentence.
    Words,
    /// A log: settings and JSON among sentences.
    Log,
}

/// `NAME=value` ends at a space there: a shell's, a Dockerfile's, a compose file's own.
fn shell(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(ext, "" | "sh" | "bash" | "zsh" | "yml" | "yaml" | "json")
}

/// The names of programs' own files, by what comes after the last dot.
pub const CODE: &[&str] = &[
    "astro", "c", "cjs", "clj", "cpp", "cs", "css", "cts", "dart", "ex", "exs", "go", "gql",
    "graphql", "h", "hbs", "hpp", "hs", "html", "java", "js", "jsx", "kt", "kts", "less", "lua",
    "m", "md", "mdx", "mjs", "ml", "mm", "mts", "php", "png", "proto", "py", "rb", "rs", "scala",
    "scss", "sql", "svelte", "svg", "swift", "ts", "tsx", "vue", "zig",
];

fn kind(path: &str) -> Kind {
    const PEOPLE: &[&str] = &[
        "i18n",
        "l10n",
        "lang",
        "langs",
        "locale",
        "locales",
        "translations",
    ];
    let low = path.to_ascii_lowercase();
    let (dirs, name) = low.rsplit_once('/').unwrap_or(("", &low));
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    if matches!(ext, "md" | "mdx" | "adoc" | "rst" | "txt" | "html" | "hbs")
        || dirs.split('/').any(|d| PEOPLE.contains(&d))
    {
        Kind::Words
    } else if CODE.contains(&ext) {
        Kind::Code
    } else {
        Kind::Settings
    }
}

/// `text`, the file at `path`, with each secret in it hidden.
pub fn veil(path: &str, text: &str) -> String {
    veiled(path, text).text
}

/// The same, and where they were.
pub fn veiled(path: &str, text: &str) -> Veiled {
    let how = How {
        kind: kind(path),
        shell: shell(path),
        quotes: quotes(path) || kind(path) == Kind::Code,
    };
    Veiled::new(text, &spans(how, text))
}

/// The part of `text` that is `(from, to)`, with what of it is in `spans` hidden.
pub fn masked(text: &str, (mut from, to): Span, spans: &[Span]) -> String {
    let mut out = String::with_capacity(to - from);
    let first = spans.partition_point(|s| s.1 <= from);
    for &(start, end) in spans[first..].iter().take_while(|s| s.0 < to) {
        out.push_str(&text[from..start.max(from)]);
        out.push_str(HIDDEN);
        from = end.min(to);
    }
    out.push_str(&text[from..to]);
    out
}

/// Where the secrets of what a program wrote to its log are, in order and apart from each other.
pub fn logged(text: &str) -> Vec<Span> {
    let how = How {
        kind: Kind::Log,
        shell: true,
        quotes: false,
    };
    // JSON in a text of JSON: `\"password\":\"natal57\"`. Each byte stays where it is.
    let mut plain = text.as_bytes().to_vec();
    let mut at = 0;
    while at + 1 < plain.len() {
        let (quote, space) = match (plain[at], plain[at + 1]) {
            (b'\\', b'"') => (b'"', b' '),
            (b'\\', b'\\' | b'n' | b'r' | b't') => (b' ', b' '),
            _ => {
                at += 1;
                continue;
            }
        };
        (plain[at], plain[at + 1]) = (quote, space);
        at += 2;
    }
    let Ok(plain) = String::from_utf8(plain) else {
        return vec![(0, text.len())];
    };
    let mut found = spans(how, &plain);
    for (start, end) in &mut found {
        let inner = plain[*start..*end].trim_start();
        *start = *end - inner.len();
        *end = *start + inner.trim_end().len();
    }
    found.extend(keys(text));
    // One whose lines come one by one: nothing but Base64, as long as a line of it, also with a name glued to it.
    let line = |line: &&str| (60..=76).contains(&line.len()) && mixed(line);
    let lines = text.lines().map(str::trim).filter(line);
    found.extend(lines.map(|line| span(text, line)));
    apart(found)
}

/// A setting's value has a secret in it: a token, an address with a key, `-u ana:…`.
pub fn tells(value: &str) -> bool {
    let how = How {
        kind: Kind::Settings,
        shell: true,
        quotes: false,
    };
    !spans(how, value).is_empty()
}

/// Where the secrets of a text are, in order and apart from each other.
fn spans(how: How, text: &str) -> Vec<Span> {
    let mut found = keys(text);
    let mut veil = Veil {
        kind: how.kind,
        shell: how.shell,
        quotes: how.quotes,
        found: Vec::new(),
        list: None,
        named: false,
        many: false,
        block: None,
        next: None,
        // Set again for each document of the file.
        secret: false,
        data: None,
        machine: how.kind != Kind::Log && text.contains("machine "),
        flow: false,
        said: false,
        held: Vec::new(),
        section: None,
        brackets: 0,
    };
    veil.secret = document(text);
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("---") {
            veil.secret = document(&text[at + line.len()..]);
            veil.data = None;
            veil.held.clear();
        }
        veil.line(at, line.trim_end_matches(['\n', '\r']));
        at += line.len();
    }
    found.extend(veil.found);
    apart(found)
}

/// Where `part` is in the text it is a part of.
pub fn span(text: &str, part: &str) -> Span {
    let start = part.as_ptr() as usize - text.as_ptr() as usize;
    (start, start + part.len())
}

/// The spans in order, those that meet as one.
pub fn apart(mut found: Vec<Span>) -> Vec<Span> {
    found.sort_unstable();
    let mut apart: Vec<Span> = Vec::with_capacity(found.len());
    for span in found.into_iter().filter(|s| s.0 < s.1) {
        match apart.last_mut() {
            Some(last) if span.0 < last.1 => last.1 = last.1.max(span.1),
            _ => apart.push(span),
        }
    }
    apart
}

/// Where in `text`, which comes right after what a key begins with, the key is: it goes on with a line break (or
/// `\n`), then Base64 or a header. A program that only knows how one begins has something else there.
fn key(text: &str) -> Option<Span> {
    let broken = text.trim_start_matches([' ', '\r']);
    if !broken.starts_with('\n') && !broken.starts_with("\\n") && !broken.starts_with("\\r") {
        return None;
    }
    let mut found: Option<Span> = None;
    // A line of it: Base64, in the quotes and the joins of a program.
    for line in text.split_inclusive('\n') {
        for part in line.split("\\n") {
            let part = part.trim_matches(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '`' | '+' | ',' | '\\' | '|' | '>' | '#' | '*'
                    )
            });
            let part = part.strip_suffix("\\r").unwrap_or(part);
            let part = part.strip_prefix("// ").unwrap_or(part);
            let header = part.split_once(": ").is_some_and(|(name, _)| {
                matches!(
                    name,
                    "Proc-Type" | "DEK-Info" | "Version" | "Comment" | "Charset" | "Hash"
                )
            });
            let written = part.bytes().all(base64)
                && (part.len() >= 24 || part.bytes().any(|c| !c.is_ascii_lowercase()));
            if !part.is_empty() && !header && !written {
                return found;
            }
            if !part.is_empty() {
                let start = part.as_ptr() as usize - text.as_ptr() as usize;
                found = Some((found.map_or(start, |f| f.0), start + part.len()));
            }
        }
    }
    found
}

/// A private key is no longer than this: one of 16,384 bits has 200 lines.
const KEY_LINES: usize = 200;
const KEY: usize = 64 << 10;

/// Base64 of some length, as nobody writes words: `x509CertificateFromPemText` has a number in one place.
fn mixed(run: &str) -> bool {
    run.len() >= 24 && run.bytes().all(base64) && turning(run)
}

/// Letters of both cases, and numbers in more than one place.
fn turning(run: &str) -> bool {
    let has = |of: fn(&u8) -> bool| run.as_bytes().iter().any(of);
    let number = |w: &&[u8]| !w[0].is_ascii_digit() && w[1].is_ascii_digit();
    run.as_bytes().windows(2).filter(number).count() >= 2
        && has(u8::is_ascii_uppercase)
        && has(u8::is_ascii_lowercase)
}

fn base64(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"+/=".contains(&c)
}

/// Where `word` comes after dashes: a hyphen each, or what an editor makes of them.
fn dashed<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let after = |at: &usize| {
        // As JSON may write a dash.
        let coded = text[..*at].strip_suffix("\\u002d");
        if coded
            .or_else(|| text[..*at].strip_suffix("\\u002D"))
            .is_some()
        {
            return true;
        }
        let before = text[..*at].chars().rev().take(6);
        let mut before = before.filter(|c| !matches!(c, ' ' | '\\'));
        match before.next() {
            Some('-') => before.next() == Some('-'),
            other => matches!(other, Some('–' | '—' | '―' | '−')),
        }
    };
    text.match_indices(word).map(|(at, _)| at).filter(after)
}

/// Where `PRIVATE KEY` ends in the beginning of `text`, whatever is between its letters: `%20`, `+`, `" + "`, a line
/// break. Dashes end the name.
fn private(text: &str) -> Option<usize> {
    const NAME: &[u8] = b"PRIVATEKEY";
    let mut known = 0;
    for (at, c) in text.bytes().enumerate().take(100) {
        if text.as_bytes()[at..].starts_with(b"---") {
            return None;
        }
        if c.is_ascii_uppercase() {
            known = match c == NAME[known] {
                true => known + 1,
                false => usize::from(c == NAME[0]),
            };
        }
        if known == NAME.len() {
            return Some(at + 1);
        }
    }
    None
}

/// The private keys written in a text: between their two lines, which stay. Everything there is one, however it is
/// written: with spaces, in strings that are joined, behind `--`, with `<br>` or `%0A` in it. A program that only names
/// the two lines loses what is between them. Only of one that has no last line it is told by its look where it ends.
fn keys(text: &str) -> Vec<Span> {
    let mut found = Vec::new();
    let all: Vec<usize> = dashed(text, "END").collect();
    let own = |at: &usize| private(&text[at + 3..]).is_some();
    let own: Vec<usize> = all.iter().copied().filter(own).collect();
    let next = |of: &[usize], from: usize| of.get(of.partition_point(|at| *at < from)).copied();
    let mut breaks: Option<Vec<usize>> = None;
    let mut longest = |start: usize| {
        let breaks =
            breaks.get_or_insert_with(|| text.match_indices('\n').map(|(at, _)| at).collect());
        let line = breaks.get(breaks.partition_point(|at| *at < start) + KEY_LINES);
        let most = text.floor_char_boundary(start + KEY);
        line.map_or(most, |line| most.min(*line))
    };
    let mut begins = Vec::new();
    for at in dashed(text, "BEGIN") {
        let Some(name) = private(&text[at + 5..]) else {
            continue;
        };
        let start = at + 5 + name;
        let rest = &text[start..];
        let rest = rest.strip_prefix(" BLOCK").unwrap_or(rest);
        let rest = rest.trim_start_matches(['-', '–', '—', '―', '−']);
        let start = text.len() - rest.len();
        begins.push(start);
        let most = longest(start);
        let end = next(&own, start).or_else(|| next(&all, start).filter(|at| *at <= most));
        let Some(end) = end else {
            found.extend(endless(text, start));
            continue;
        };
        let to = most.min(end);
        found.extend(within(text, start, to));
        if to < end {
            let more = looks(&text[to..]);
            found.extend(more.map(|(first, last)| (to + first, to + last)));
        }
    }
    // The end of one whose beginning was cut: the lines above it.
    let mut last = 0;
    for end in own {
        if next(&begins, last).is_none_or(|at| at > end) {
            found.extend(above(text, last, end));
        }
        last = end;
    }
    // PuTTY's: how many lines there are, and the lines.
    let mut macs: Vec<usize> = Vec::new();
    for name in ["Private-MAC", "Private-Hash"] {
        macs.extend(text.match_indices(name).map(|(at, _)| at));
    }
    macs.sort_unstable();
    for (at, name) in text.match_indices("Private-Lines:") {
        let start = at + name.len();
        let digits = text[start..].trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
        let count = text.len() - digits.len();
        if count == start {
            continue;
        }
        match next(&macs, count).filter(|end| *end <= longest(count)) {
            Some(end) => found.extend(within(text, count, end)),
            None => found.extend(endless(text, count)),
        }
    }
    // A whole one in Base64, as a cluster's settings have it, or a service account's: what is before it in there (a line
    // break, other settings) moves its letters by one or two.
    let mut coded: Vec<(usize, usize)> = Vec::new();
    for (begin, lost) in [
        ("LS0tLS1CRUdJTi", 0),
        ("0tLS0tQkVHSU4g", 2),
        ("tLS0tLUJFR0lO", 3),
    ] {
        coded.extend(text.match_indices(begin).map(|(at, _)| (at, lost)));
    }
    coded.sort_unstable();
    let other = |c: char| !c.is_ascii() || !base64(c as u8) && !matches!(c, '-' | '_');
    let mut read = 0;
    for (at, lost) in coded {
        if at < read {
            continue;
        }
        let line = text[..at]
            .rfind(other)
            .map_or(0, |to| text.ceil_char_boundary(to + 1));
        let start = at.saturating_sub(lost).max(line);
        let rest = &text[start..];
        let end = rest.find(other).unwrap_or(rest.len());
        read = start + end;
        let named = |name| rest[..end.min(100)].contains(name);
        if ["UFJJVkFURSBLRV", "BSSVZBVEUgS0VZ", "QUklWQVRFIEtFW"]
            .into_iter()
            .any(named)
        {
            // In lines of 64 or 76.
            let more = key(&rest[end..]).filter(|_| matches!(read - line, 64 | 76));
            found.push((start, read + more.map_or(0, |m| m.1)));
        }
    }
    found
}

/// What in `text` may be Base64, no longer than a line of a key.
pub fn runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii() || !base64(c as u8))
        .map(|run| uncoloured(text, run))
        .flat_map(|run| {
            // Only its end has a `=`: what comes after one is another (`msg=MIIE…`).
            let mut rest = run;
            std::iter::from_fn(move || {
                let sign = rest.find('=').unwrap_or(rest.len());
                let end = rest[sign..].find(|c| c != '=');
                let (one, more) = rest.split_at(end.map_or(rest.len(), |end| sign + end));
                rest = more;
                (!one.is_empty()).then_some(one)
            })
        })
        .filter(|run| (4..=76).contains(&run.len()))
}

/// A run of `text` without the end of a colour before it, `\x1b[1;32m`, whose letters and numbers may be Base64 too.
fn uncoloured<'a>(text: &'a str, run: &'a str) -> &'a str {
    // The sign itself, and as JSON and Python write it.
    const ESCAPE: [&str; 5] = ["\u{1b}[", r"\u001b[", r"\u001B[", r"\x1b[", r"\x1B["];
    let number = |c: char| c.is_ascii_digit();
    let Some(rest) = run.trim_start_matches(number).strip_prefix('m') else {
        return run;
    };
    // No further back than to another `m`: a line full of them is read once.
    let before = text[..span(text, run).0].trim_end_matches(|c| number(c) || c == ';');
    match ESCAPE.iter().any(|escape| before.ends_with(escape)) {
        true => rest,
        false => run,
    }
}

/// What in `text` is Base64 as a line of a key is; its last one is short.
fn key_lines(text: &str) -> impl Iterator<Item = &str> {
    runs(text).filter(|run| mixed(run))
}

/// What of a key is in `lines`, all that a program wrote between its first and its last line, however short they are.
/// The program's own words are in many of them, or have few turns from one kind of letter to another.
fn between<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    use std::collections::{HashMap, HashSet};
    let mut times: HashMap<&str, usize> = HashMap::new();
    for line in lines {
        for run in runs(line).collect::<HashSet<_>>() {
            *times.entry(run).or_default() += 1;
        }
    }
    let once = || lines.iter().flat_map(|l| runs(l)).filter(|r| times[r] == 1);
    let kind = |c: &u8| {
        (
            c.is_ascii_lowercase(),
            c.is_ascii_uppercase(),
            c.is_ascii_digit(),
        )
    };
    let turns = |run: &str| {
        let pairs = run.as_bytes().windows(2);
        pairs.filter(|w| kind(&w[0]) != kind(&w[1])).count()
    };
    let is = |run: &&str| run.len() >= 8 && turns(run) * 3 > run.len();
    let mut found: Vec<&str> = once().filter(is).collect();
    // All but the last are as long as each other: one of letters alone is told by that.
    let mut long: HashMap<usize, usize> = HashMap::new();
    for run in &found {
        *long.entry(run.len()).or_default() += 1;
    }
    let long = long.into_iter().max_by_key(|(len, times)| (*times, *len));
    if let Some((long, _)) = long.filter(|(_, times)| *times > 2) {
        found.extend(once().filter(|run| run.len() == long));
    }
    found.extend(once().filter(|run| run.len() % 4 == 0 && run.ends_with('=')));
    found
}

/// Where the first and the last line of a private key are in a text, the last of each.
fn edges(text: &str) -> (Option<usize>, Option<usize>) {
    let edge = |word: &str| {
        let own = |at: &usize| private(&text[at + word.len()..]).is_some();
        dashed(text, word).filter(own).last()
    };
    match text.contains("PRIVATE") {
        true => (edge("BEGIN"), edge("END")),
        false => (None, None),
    }
}

/// The lines of the private keys that were logged one by one, each in a record of its own with something before it.
/// `of` tells who wrote a record, and what. Only between the first and the last line of a key are they told from what
/// else looks like that, such as the long ids of some clouds.
pub fn logged_keys<'a, T>(
    records: &'a [T],
    of: impl Fn(&'a T) -> (Option<&'a str>, &'a str),
) -> Vec<&'a str> {
    const NEAR: usize = 5_000;
    let edges = |record| edges(of(record).1);
    let mut found = Vec::new();
    // What `who` wrote from a record on, up to another edge, and whether a key ends there.
    let walk = |who: Option<&str>, records: &mut dyn Iterator<Item = &'a T>| {
        let own = records.take(NEAR).filter(|r| of(r).0 == who);
        let mut lines = Vec::new();
        for record in own.take(KEY_LINES + 1) {
            match edges(record) {
                (None, None) => lines.push(of(record).1),
                (_, end) => return (lines, end.is_some()),
            }
        }
        (lines, false)
    };
    for (n, record) in records.iter().enumerate() {
        let who = of(record).0;
        let (lines, whole) = match edges(record) {
            (begin @ Some(_), end) if begin > end => walk(who, &mut records[n + 1..].iter()),
            (None, Some(_)) => (walk(who, &mut records[..n].iter().rev()).0, false),
            _ => continue,
        };
        found.extend(lines.iter().flat_map(|l| key_lines(l)));
        if whole {
            found.extend(between(&lines));
        }
    }
    found
}

/// `logged_keys` of a part of a log, oldest first: what of a key is in it when its first or its last line is not. For who
/// may not read one: here an id can be taken for a line of a key. One is when it is as long as those are and is the first
/// that somebody wrote here, and the only one, or others as long come with the same words around them, before any first or
/// last line.
pub fn cut_keys<'a, T>(
    records: &'a [T],
    of: impl Fn(&'a T) -> (Option<&'a str>, &'a str),
) -> Vec<&'a str> {
    use std::collections::{BTreeMap, HashMap, HashSet};
    // The one of a line that is as long as PEM's, OpenSSH's and MIME's are, and where it is.
    let alone = |text: &'a str| {
        let mut all = key_lines(text).filter(|run| matches!(run.len(), 64 | 70 | 76));
        all.next().filter(|_| all.next().is_none())
    };
    let mut found = logged_keys(records, &of);
    let mut own: BTreeMap<Option<&str>, Vec<&'a str>> = BTreeMap::new();
    for record in records {
        let (who, text) = of(record);
        own.entry(who).or_default().push(text);
    }
    for lines in own.values() {
        let first = lines.iter().take(KEY_LINES);
        let first = first.take_while(|text| edges(text) == (None, None));
        let first = first.enumerate();
        let first: Vec<(usize, &str, &str)> = first
            .filter_map(|(n, text)| Some((n, *text, alone(text)?)))
            .collect();
        let mut alike: HashMap<(String, usize), Vec<(usize, &str)>> = HashMap::new();
        for (n, text, run) in first {
            let (start, end) = span(text, run);
            let words = [&text[..start], &text[end..]].map(without_numbers);
            let words = (words.join("\n"), run.len());
            alike.entry(words).or_default().push((n, run));
        }
        // Two replicas, or two loggers, write each line of a key twice: they are still others beside each other. One that
        // comes again and has no other is an id.
        let once = |run: &str| {
            let all = lines.iter().flat_map(|text| runs(text));
            all.filter(|other| *other == run).count() == 1
        };
        let cut = alike.values().filter(|all| {
            let (n, run) = all[0];
            all.iter().any(|(_, other)| *other != run) || n == 0 && once(run)
        });
        found.extend(cut.flatten().map(|(_, run)| *run));
        // The last one is short: it comes right after another, or right before the end.
        let known: HashSet<&str> = found.iter().copied().collect();
        // Each once more, by another replica or logger: with that one between them.
        let pairs = |apart: usize| lines.iter().zip(lines.iter().skip(apart));
        for (above, below) in pairs(1).chain(pairs(2)) {
            if !known.is_empty()
                && let Some(run) = runs(above).find(|run| known.contains(run))
            {
                found.extend(short(below, above, span(above, run)));
            }
            if let (_, Some(end)) = edges(below) {
                let start = below[..end].trim_end_matches('-').len();
                let name = below[end..].find("KEY").map_or(end, |at| end + at + 3);
                let rest = below[name..].trim_start_matches(" BLOCK");
                let rest = rest.trim_start_matches('-');
                found.extend(short(above, below, (start, below.len() - rest.len())));
            }
        }
    }
    found
}

/// What `text` has in the place of `part` of another line, when it is the short last line of a key: the words around both
/// are the same.
fn short<'a>(text: &'a str, line: &str, part: Span) -> Option<&'a str> {
    let rest = after(text, &line[..part.0])?;
    let other = |c: char| !c.is_ascii() || !base64(c as u8);
    let (run, rest) = rest.split_at(rest.find(other).unwrap_or(rest.len()));
    let same = after(rest, &line[part.1..]).is_some_and(str::is_empty);
    // `Done`, `2048`.
    let word = run.bytes().skip(1).all(|c| c.is_ascii_lowercase());
    let word = word || run.bytes().all(|c| c.is_ascii_digit());
    (same && !word && run.len() >= 4 && run.len().is_multiple_of(4)).then_some(run)
}

/// What comes in `text` after `words`, whatever the numbers in both are: a time, a count.
fn after<'a>(mut text: &'a str, mut words: &str) -> Option<&'a str> {
    let number = |c: char| c.is_ascii_digit();
    while let Some(next) = words.chars().next() {
        if number(next) {
            words = words.trim_start_matches(number);
            text = text.strip_prefix(number)?.trim_start_matches(number);
        } else {
            words = &words[next.len_utf8()..];
            text = text.strip_prefix(next)?;
        }
    }
    Some(text)
}

/// A text with a 0 for each number in it.
fn without_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c.is_ascii_digit() {
            true if out.ends_with('0') => {}
            true => out.push('0'),
            false => out.push(c),
        }
    }
    out
}

/// What there is of a key from `start` to `end`: without the quotes, breaks and signs around it.
fn within(text: &str, start: usize, end: usize) -> Option<Span> {
    let b = text.as_bytes();
    let escaped =
        |at: usize| at > start && b[at - 1] == b'\\' && matches!(b[at], b'n' | b'r' | b't');
    let word = |at: &usize| b[*at].is_ascii_alphanumeric() && !escaped(*at);
    let mut first = (start..end).find(word)?;
    let mut last = (first..end).rev().find(word)? + 1;
    let sign = |at: usize| b"+/=".contains(&b[at]);
    while first > start && sign(first - 1) {
        first -= 1;
    }
    while last < end && sign(last) {
        last += 1;
    }
    // Hidden already.
    if text[..first].ends_with('[') && text[first..].starts_with("redacted]") {
        first -= 1;
    }
    if text[last..].starts_with(']') && text[..last].ends_with("[redacted") {
        last += 1;
    }
    (&text[first..last] != HIDDEN).then_some((first, last))
}

/// What looks like the lines of a key after `start`, when nothing says where it ends.
fn endless(text: &str, start: usize) -> impl Iterator<Item = Span> {
    let rest = &text[start..];
    let parts = [key(rest), looks(rest)].into_iter().flatten();
    parts.map(move |(first, last)| (start + first, start + last))
}

/// How far what comes after a key's first line is Base64 of some length, whatever is between.
fn looks(text: &str) -> Option<Span> {
    let b = text.as_bytes();
    let mut found: Option<Span> = None;
    let mut at = 0;
    loop {
        // Before it there may be how it is locked; between its lines there is little.
        let (since, most) = found.map_or((0, 400), |f| (f.1, 100));
        while at < b.len() && at - since <= most && !base64(b[at]) {
            at += 1;
        }
        let start = at;
        while at < b.len() && base64(b[at]) {
            at += 1;
        }
        if start == at || start - since > most {
            return found;
        }
        let run = &text[start..at];
        if mixed(run) {
            found = Some((found.map_or(start, |f| f.0), at));
        } else if let Some(key) = &mut found
            && run.len() > 3
            && run.bytes().any(|c| !c.is_ascii_lowercase())
        {
            // Its last line is shorter.
            key.1 = at;
            return found;
        }
    }
}

/// What there is above a key's last line that looks like one, not before `start`.
fn above(text: &str, start: usize, end: usize) -> Option<Span> {
    let b = text.as_bytes();
    let mut first: Option<usize> = None;
    let mut at = end;
    loop {
        // Its last lines may be short ones.
        let (since, most) = first.map_or((end, 200), |f| (f, 100));
        while at > start && since - at <= most && !base64(b[at - 1]) {
            at -= 1;
        }
        let last = at;
        while at > start && base64(b[at - 1]) {
            at -= 1;
        }
        if at == last || since - last > most {
            return within(text, first?, end);
        }
        if mixed(&text[at..last]) {
            first = Some(at);
        }
    }
}

/// The first document of `text` is a Kubernetes `Secret`.
fn document(text: &str) -> bool {
    text.split("\n---").next().is_some_and(|d| {
        d.lines().any(|l| {
            let l = l.trim().trim_start_matches("- ");
            match l.starts_with('{') {
                true => l.split(['{', '}', ',']).any(is_secrets),
                false => is_secrets(l.trim_end_matches(',')),
            }
        })
    })
}

/// `kind: Secret`, with quotes, spaces, a type and a comment wherever YAML takes them.
fn is_secrets(line: &str) -> bool {
    let bare = |s: &str| s.trim().trim_matches(['"', '\'']) == "Secret";
    line.split_once(':').is_some_and(|(name, value)| {
        let comment = value
            .match_indices('#')
            .find(|(n, _)| value[..*n].ends_with([' ', '\t']));
        let value = comment.map_or(value, |(n, _)| &value[..n]).trim();
        let value = value.trim_start_matches("!!str ").trim_end_matches(',');
        name.trim().trim_matches(['"', '\'']) == "kind" && bare(value)
    })
}

/// What a file's name tells of how it is written.
struct How {
    kind: Kind,
    shell: bool,
    quotes: bool,
}

struct Veil {
    kind: Kind,
    shell: bool,
    quotes: bool,
    found: Vec<Span>,
    /// The last `name:` was a secret's: its `value:` is one. And a number there is how many there are.
    named: bool,
    many: bool,
    /// The lines deeper than this are a secret's: `password: |`.
    block: Option<usize>,
    /// The last line ended with a name and its separator, so its value is on this one: what the name says, the
    /// name, and how deep it is.
    next: Option<(Says, String, usize)>,
    /// How deep the name of a list of secrets is, and what it says: `tokens:`, then `- natal`.
    list: Option<(usize, Says)>,
    /// The document is a Kubernetes `Secret`, and how deep its `data:` is while in it.
    secret: bool,
    data: Option<usize>,
    /// Lines of `machine … login … password …`.
    machine: bool,
    /// The value looked at is in `{…}` or in a tag of its line.
    flow: bool,
    /// It comes after a colon with no quotes, in a log: it may be a word of a sentence.
    said: bool,
    /// The names of secrets that what is read now is in: `apiKeys: { acme: … }`.
    held: Vec<Held>,
    /// The same of a `[section]`.
    section: Option<Of>,
    /// How many brackets are open.
    brackets: usize,
}

/// What the name of a secret says of the names in it.
#[derive(Clone, Copy)]
struct Of {
    /// It is of several: each name in it is one's. Else they are of what is known about it: `password: { hint: … }`.
    many: bool,
    /// The numbers in it are how many.
    count: bool,
}

/// What comes after the name of a secret, in brackets or deeper than it.
struct Held {
    /// None: what is in it is told by its own names.
    of: Option<Of>,
    /// `containers:`: the names right in it are those of the containers, and say nothing of what is in them.
    things: bool,
    /// How deep the first line in it is.
    first: Option<usize>,
    /// How deep the line of the name is.
    deep: usize,
    /// Where its bracket is, and how many were open before it. Without one it is by how deep the lines are.
    bracket: Option<(usize, usize)>,
    /// A line of it was deeper than its name.
    deeper: bool,
}

/// A name and what comes after it.
struct Pair<'a> {
    name: &'a str,
    /// `define('NAME', 'value')`.
    call: bool,
    /// What it is a part of: `apiKeys['acme']`.
    of: &'a str,
}

impl Veil {
    fn hide(&mut self, start: usize, end: usize) {
        self.found.push((start, end));
    }

    fn line(&mut self, at: usize, line: &str) {
        self.said = false;
        let bare = line.trim_start();
        if bare.is_empty() {
            return;
        }
        let deep = line.len() - bare.len();
        if let Some(above) = self.block {
            if deep > above {
                return self.hide(at + deep, at + line.trim_end().len());
            }
            self.block = None;
        }
        if self.data.is_some_and(|above| deep <= above) {
            self.data = None;
        }
        self.leave(bare, deep);
        if let Some((above, says)) = self.list {
            match bare.strip_prefix("- ") {
                Some(item) if deep >= above => {
                    let item = item.trim();
                    let inner = item.trim_matches(['"', '\'']);
                    if !item.contains(": ") && self.listed(says, inner) {
                        let from = at + line.find(inner).unwrap_or(0);
                        self.hide(from, from + inner.len());
                    }
                }
                _ => self.list = None,
            }
        }
        if self.secret {
            let key = bare.trim_end_matches([' ', '{']).trim_matches('"');
            if self.data.is_some() {
                return self.datum(at, line, deep);
            }
            if matches!(key, "data:" | "stringData:" | "data\":" | "stringData\":") {
                self.data = Some(deep);
                return;
            }
            if !self.flows(at, line) {
                self.data = Some(deep);
            }
        }
        // What comes after it on its line is told by itself.
        let (mut at, mut line) = (at, line);
        if let Some((says, name, above)) = self.next.take()
            && let Some(end) = self.under(at, line, deep, says, &name, above)
        {
            at += end;
            line = &line[end..];
        }
        self.addresses(at, line);
        self.words(at, line);
        self.pairs(at, line, deep);
    }

    /// Leaves what ended before this line.
    fn leave(&mut self, bare: &str, deep: usize) {
        let comment = bare.starts_with('#') || bare.starts_with("//");
        while let Some(held) = self.held.last_mut().filter(|_| !comment) {
            let item = held.bracket.is_none() && bare.starts_with("- ");
            let ends = held.deeper || held.bracket.is_none() && !item;
            if deep > held.deep || deep == held.deep && !ends {
                held.deeper |= deep > held.deep;
                held.first.get_or_insert(deep);
                // A Pod's are a list.
                held.things &= !bare.starts_with("- ");
                break;
            }
            if let Some((_, open)) = held.bracket {
                // The one that closes it may be on this line, to be read yet.
                self.brackets = open + usize::from(bare.starts_with(['}', ']']));
            }
            self.held.pop();
        }
        // `[auth.signing_keys]`, `[[tokens]]`.
        if self.kind == Kind::Settings
            && let Some(name) = bare
                .strip_prefix('[')
                .and_then(|b| b.trim_end().strip_suffix(']'))
            && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '[')
            && name.len() <= NAME
        {
            self.section = self.of(name);
        }
    }

    /// What a name says of the names in it, when it is a secret's.
    fn of(&self, name: &str) -> Option<Of> {
        // `tokens: { acme: … }` is several, and `tokens=the` is a word.
        let secret = match self.kind {
            Kind::Log => says_in_a_log(name) != Says::Nothing && says(name) == Says::Secret,
            _ => self.told(name) == Says::Secret,
        };
        secret.then(|| Of {
            many: many(name),
            count: words(name).iter().any(|w| w == "tokens"),
        })
    }

    /// What a name says by itself.
    fn told(&self, name: &str) -> Says {
        match self.kind {
            Kind::Log => says_in_a_log(name),
            // The ones of a design: `tokens.color = 'red'`.
            Kind::Code | Kind::Words if words(name).iter().any(|w| w == "tokens") => Says::Perhaps,
            _ => says(name),
        }
    }

    /// What is in the brackets that come after the name of a secret, or on the lines under it, is its own.
    fn hold(&mut self, at: usize, line: &str, deep: usize, pair: &Pair<'_>, from: usize) {
        let rest = line[from..].trim_start();
        // Go's `map[string]string{`.
        let typed = |c: char| c.is_ascii_alphanumeric() || b"_.:<>[]&*, ".contains(&(c as u8));
        let start = match rest.find('{') {
            _ if rest.starts_with(['{', '[']) => Some(0),
            Some(n) if self.kind == Kind::Code && n <= NAME && rest[..n].chars().all(typed) => {
                Some(n)
            }
            _ => None,
        };
        let under =
            self.kind == Kind::Settings && (rest.is_empty() || rest.starts_with(['#', '&']));
        if start.is_none() && !under {
            return;
        }
        let own = self.of(pair.name);
        let above = self.around(pair);
        let things = self.kind == Kind::Settings
            && above.is_none()
            && matches!(pair.name, "containers" | "services");
        // A container may be called `secrets`: that is the name of the worker in it.
        let thing = self.held.last().is_some_and(|held| {
            let right_in = match (held.first, held.bracket) {
                (Some(first), _) => first == deep,
                (None, Some((_, open))) => self.brackets == open + 1,
                (None, None) => false,
            };
            held.things && right_in
        });
        // `apiKeys: { support: { value: … } }`.
        let of = own.filter(|own| own.many).or(above).or(own);
        let of = of.filter(|_| !thing);
        if of.is_none() && !things && !thing {
            return;
        }
        self.held.push(Held {
            of,
            things,
            first: None,
            deep,
            bracket: start.map(|n| (at + line.len() - rest.len() + n, self.brackets)),
            deeper: false,
        });
    }

    /// The name of a secret that a name is in.
    fn around(&self, pair: &Pair<'_>) -> Option<Of> {
        let outer = (!pair.of.is_empty()).then(|| self.of(pair.of)).flatten();
        outer
            .or_else(|| self.held.last().and_then(|held| held.of))
            .or(self.section)
    }

    /// A bracket at `at`.
    fn bracket(&mut self, at: usize, open: bool) {
        if open {
            self.brackets += 1;
            return;
        }
        self.brackets = self.brackets.saturating_sub(1);
        let ended = |held: &Held| {
            (held.bracket).is_some_and(|(start, open)| start < at && self.brackets <= open)
        };
        while self.held.last().is_some_and(ended) {
            self.held.pop();
        }
    }

    /// The value of a name on the line before: `const apiKey =`, then `"natal57";`. How far it goes, when it is one.
    fn under(
        &mut self,
        at: usize,
        line: &str,
        deep: usize,
        says: Says,
        name: &str,
        above: usize,
    ) -> Option<usize> {
        let bare = line.trim();
        let quote = |c: char| matches!(c, '"' | '\'' | '`');
        let (value, quoted) = match bare.strip_prefix(quote) {
            Some(rest) => (rest.split(quote).next().unwrap_or(""), true),
            // YAML's own, deeper than its name.
            None => (bare, false),
        };
        let start = deep + usize::from(quoted);
        let end = (start + value.len() + usize::from(quoted)).min(line.len());
        if self.kind == Kind::Log && quoted && cookie(name) {
            // Node writes one on each line.
            self.next = Some((says, name.to_owned(), above));
            return self.cookies(at + start, value, true).map(|_| end);
        }
        let one = quoted && !matches!(bare[value.len() + 1..].get(1..2), Some(":"))
            || self.kind == Kind::Settings
                && deep > above
                && !bare.starts_with(['-', '{', '[', '#', '|', '>'])
                && !bare.ends_with(':')
                && !bare.contains(": ");
        let found = one && self.is_one(says, value, quoted) && !same(name, value);
        if found {
            self.hide(at + start, at + start + value.len());
        }
        found.then_some(end)
    }

    /// Hides the value of each cookie at the beginning of `text`, and not what is said of them: how far they go.
    fn cookies(&mut self, at: usize, text: &str, quoted: bool) -> Option<usize> {
        const ABOUT: &[&str] = &[
            "domain",
            "expires",
            "max-age",
            "partitioned",
            "path",
            "priority",
            "samesite",
        ];
        let named = |c: u8| c.is_ascii_graphic() && !b"\"'{}()[]<>:".contains(&c);
        let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '}' | ')' | '\\');
        let mut read = None;
        for part in text.split(|c| c == ';' || quoted && c == ',') {
            let pair = part.split_once('=');
            let Some((name, value)) = pair.filter(|(n, _)| n.trim().bytes().all(named)) else {
                match quoted {
                    // `; HttpOnly`, the day of `Expires`.
                    true => continue,
                    false => break,
                }
            };
            let last = value.find(ends).filter(|_| !quoted);
            let (start, end) = span(text, value[..last.unwrap_or(value.len())].trim());
            if !ABOUT.contains(&name.trim().to_ascii_lowercase().as_str()) {
                self.hide(at + start, at + end);
            }
            read = Some(end);
            if last.is_some() {
                break;
            }
        }
        read
    }

    /// An item of a list is one: `secrets: [db_password]` only names them.
    fn listed(&self, says: Says, item: &str) -> bool {
        let digit = item.bytes().any(|c| c.is_ascii_digit());
        random(item) && !item.contains(['/', ' '])
            || says == Says::Secret
                && self.kind != Kind::Code
                && digit
                && self.is_one(says, item, true)
    }

    /// `DB_PASSWORD: bmF0YWw=` under a `Secret`'s `data:`.
    fn datum(&mut self, at: usize, line: &str, deep: usize) {
        let Some((key, value)) = line.split_once(':') else {
            return;
        };
        let start = at + key.len() + 1;
        let inner = value.trim_matches([' ', ',', '"', '\'', '\t', '{', '}']);
        if matches!(inner.bytes().next(), None | Some(b'|' | b'>')) {
            self.block = (!inner.is_empty()).then_some(deep);
            return;
        }
        let from = start + value.find(inner).unwrap_or(0);
        self.hide(from, from + inner.len());
    }

    /// `data: {DB_PASSWORD: bmF0YWw=, "KEY": "natal"}` of a `Secret`: each value. Whether they end on this line.
    fn flows(&mut self, at: usize, line: &str) -> bool {
        let b = line.as_bytes();
        let mut read = 0;
        for name in ["data", "stringData"] {
            for (n, _) in line.match_indices(name) {
                let before = n.checked_sub(1).map_or(b' ', |n| b[n]);
                if n < read || before.is_ascii_alphanumeric() || b"_-./".contains(&before) {
                    continue;
                }
                let rest = line[n + name.len()..].trim_start_matches(['\\', '"', '\'', ' ']);
                let Some(rest) = rest.strip_prefix(':').map(str::trim_start) else {
                    continue;
                };
                let Some(rest) = rest.strip_prefix('{') else {
                    continue;
                };
                let Some(end) = self.flow(at, line, line.len() - rest.len()) else {
                    return false;
                };
                read = end;
            }
        }
        true
    }

    /// The values of `{…}`, from what comes after its beginning: where it ends.
    fn flow(&mut self, at: usize, line: &str, from: usize) -> Option<usize> {
        let b = line.as_bytes();
        let upto = |from: usize, ends: &dyn Fn(usize) -> bool| {
            (from..b.len()).find(|i| ends(*i)).unwrap_or(b.len())
        };
        let mut value = false;
        let mut i = from;
        while i < b.len() {
            match b[i] {
                b'}' => return Some(i + 1),
                b',' => value = false,
                b':' if !value => value = true,
                c if !value || c.is_ascii_whitespace() => {}
                quote @ (b'"' | b'\'') => {
                    let end = upto(i + 1, &|n| b[n] == quote && b[n - 1] != b'\\');
                    self.hide(at + i + 1, at + end);
                    i = end;
                }
                _ => {
                    let end = upto(i, &|n| matches!(b[n], b',' | b'}'));
                    self.hide(at + i, at + i + line[i..end].trim_end().len());
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
        None
    }

    /// `https://57ab…@o1.test/2`, `https://hooks.test/T0/57ab…`.
    fn addresses(&mut self, at: usize, line: &str) {
        let (mut from, mut end) = (0, 0);
        while let Some(n) = line[from..].find("://") {
            let start = from + n + 3;
            // Up to where no address goes on: `a(1).png?sig=…` has a `)` in it.
            if start >= end {
                end = line[start..]
                    .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>'))
                    .map_or(line.len(), |n| start + n);
                for (from, to) in signed(&line[start..end]) {
                    self.hide(at + start + from, at + start + to);
                }
            }
            let address = line[start..end].split(')').next().unwrap_or("");
            from = start + address.len();
            let host = address.find(['/', '?']).unwrap_or(address.len());
            // One with a password is hidden with the project's own.
            if let Some(n) = address[..host].rfind('@')
                && !address[..n].contains(':')
                && random(&address[..n])
            {
                self.hide(at + start, at + start + n);
            }
            if address[..address.floor_char_boundary(200)]
                .to_ascii_lowercase()
                .contains("hook")
            {
                let mut part = start + host;
                for text in address[host..].split(['/', '?']).skip(1) {
                    part += 1;
                    if random(text) {
                        self.hide(at + part, at + part + text.len());
                    }
                    part += text.len();
                }
            }
        }
    }

    /// What is told by itself, or by the word before it: a token, `Bearer …`, `-u ana:…`.
    fn words(&mut self, at: usize, line: &str) {
        let mut last = "";
        let mut before = "";
        // `ENV DB_PASSWORD natal`.
        let env = match self.kind {
            // `Step 5/9 : ENV DB_PASSWORD natal`.
            Kind::Log => line.contains("ENV "),
            _ => line.trim_start().starts_with("ENV "),
        };
        // A client's own short flags: `mysql -pnatal`, `redis-cli -a natal`, `sshpass -p natal`.
        let mysql = ["mysql ", "mysqldump ", "mysqladmin "]
            .iter()
            .any(|m| line.contains(m));
        let short = if line.contains("redis-cli ") {
            "-a"
        } else if line.contains("sshpass ") {
            "-p"
        } else {
            " "
        };
        // `Bearer oauth2` is a sentence's.
        let mixed = |w: &str| {
            w.len() >= 6
                && !common(w)
                && w.bytes().any(|c| c.is_ascii_digit())
                && w.bytes().any(|c| c.is_ascii_alphabetic())
                && !stands_for_one(w, false)
        };
        let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | '[' | ']');
        for word in line.split(ends).filter(|w| !w.is_empty()) {
            // `split` gives parts of `line`.
            let start = at + (word.as_ptr() as usize - line.as_ptr() as usize);
            let end = start + word.len();
            let low = last.trim_end_matches(':');
            let sign_in = before.trim_end_matches(':').ends_with("uthorization");
            if (matches!(low, "Bearer" | "Basic" | "bearer" | "basic")
                || sign_in && matches!(low, "token" | "Token" | "ApiKey"))
                && mixed(word)
                || matches!(last, "-u" | "--user")
                    && word
                        .split_once(':')
                        .is_some_and(|(_, p)| self.is_one(Says::Secret, p, false))
            {
                let from = match last {
                    "-u" | "--user" => start + word.find(':').map_or(0, |n| n + 1),
                    _ => start,
                };
                self.hide(from, end);
            } else if let Some(flag) = last.strip_prefix("--").or(match last {
                "requirepass" | "masterauth" => Some("password"),
                // SQL's own.
                "PASSWORD" if line[..start - at].ends_with('\'') => Some("password"),
                "BY" if before == "IDENTIFIED" => Some("password"),
                flag if flag == short => Some("password"),
                "password" if self.machine => Some("password"),
                name if env && !name.contains('=') => Some(name),
                _ => None,
            }) && says(flag) == Says::Secret
                && !word.starts_with(['-', '='])
                && self.is_one(Says::Secret, word, false)
            {
                self.hide(start, end);
            }
            if mysql
                && let Some(p) = word.strip_prefix("-p")
                && self.is_one(Says::Secret, p, false)
            {
                self.hide(start + 2, end);
            }
            // A password already mixed up is one to guess from: `$2b$10$…`.
            if word.len() >= 50
                && ["$2a$", "$2b$", "$2y$", "$argon2"]
                    .iter()
                    .any(|h| word.starts_with(h))
            {
                self.hide(start, end);
            }
            let inner = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
            // A value of a log may be cut.
            let parts = word.matches('.').count();
            if word.starts_with("eyJ")
                && word.len() > 40
                && (parts == 2 || self.kind == Kind::Log && parts == 1)
            {
                self.hide(start, end);
            }
            for part in word.split(|c| !inner(c)).filter(|p| token(p)) {
                let start = at + (part.as_ptr() as usize - line.as_ptr() as usize);
                self.hide(start, start + part.len());
            }
            // `SG.….…`, `123456789:AA…`: the ones that no beginning tells.
            if word.len() >= 20 {
                for span in iii_secret_shapes::whole(word) {
                    self.hide(start + span.start, start + span.end);
                }
            }
            before = last;
            last = word;
        }
    }

    /// `name = value` in all the ways it is written.
    fn pairs(&mut self, at: usize, line: &str, deep: usize) {
        let b = line.as_bytes();
        let flow = line.find(['{', '<']).unwrap_or(line.len());
        // The quote the text is in.
        let mut inside: Option<u8> = None;
        let mut i = 0;
        // `variable "db_password" { default = "natal" }`.
        if let Some(name) = line.trim_start().strip_prefix("variable \"") {
            let name = name.split('"').next().unwrap_or("");
            self.named = name.len() <= NAME && says(name) == Says::Secret;
        }
        // Gradle's and a recipe's own: `storePassword "natal57"`.
        if self.quotes
            && let Some((name, value)) = line.trim().split_once(' ')
            && says(name) == Says::Secret
            && let value = value.split_once("?: ").map_or(value, |(_, value)| value)
            && let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\''))
            && let Some((value, "" | " do")) = value[1..].split_once(quote)
            && self.is_one(Says::Secret, value, true)
        {
            let start = at + (value.as_ptr() as usize - line.as_ptr() as usize);
            return self.hide(start, start + value.len());
        }
        while i < b.len() {
            let c = b[i];
            if matches!(c, b'"' | b'\'' | b'`') && (i == 0 || b[i - 1] != b'\\') {
                inside = match inside {
                    None => Some(c),
                    Some(open) if open == c => None,
                    open => open,
                };
            }
            // A log has JSON in a text of JSON.
            let plain = inside.is_none() || self.kind == Kind::Log;
            if plain && matches!(c, b'{' | b'[' | b'}' | b']') {
                self.bracket(at + i, matches!(c, b'{' | b'['));
            }
            if !matches!(c, b'=' | b':' | b',' | b'>') {
                i += 1;
                continue;
            }
            // `<property name="password">natal</property>`.
            if c == b'>'
                && self.named
                && inside.is_none()
                && i > 0
                && matches!(b[i - 1], b'"' | b'\'')
            {
                let end = line[i..].find('<').map_or(line.len(), |n| i + n);
                self.named = false;
                if self.is_one(Says::Secret, &line[i + 1..end], true) {
                    self.hide(at + i + 1, at + end);
                }
                i = end.max(i + 1);
                continue;
            }
            let Some((pair, value)) = self.pair(line, i) else {
                i += 1;
                continue;
            };
            self.flow = flow < value;
            let next = self.value(at, line, deep, &pair, value, inside);
            if next.is_none() && plain && !pair.call {
                self.hold(at, line, deep, &pair, value);
            }
            i = next.unwrap_or(i + 1).max(i + 1);
        }
    }

    /// The name in what comes before a `=`, when something stands between them: a type (`API_KEY: &str`,
    /// `const apiKey string`), or brackets (`config["SECRET_KEY"]`, `password[64]`).
    fn before<'a>(&self, before: &'a str) -> &'a str {
        let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '$');
        if let Some((name, inner)) = before.strip_suffix(']').and_then(|b| b.rsplit_once('[')) {
            let quote = |c| matches!(c, '"' | '\'' | '`');
            let key = inner.trim_start_matches(':');
            return match key.strip_prefix(quote).and_then(|k| k.strip_suffix(quote)) {
                Some(key) => key,
                None if inner.bytes().all(|c| c.is_ascii_digit()) => name,
                None => before,
            };
        }
        if matches!(self.kind, Kind::Settings | Kind::Log) {
            return before;
        }
        if let Some((name, kind)) = before
            .rsplit_once(": ")
            .filter(|(name, _)| !name.ends_with(':'))
        {
            let typed = |c: char| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        '_' | '.' | '<' | '>' | '&' | '?' | '\'' | ' ' | '|' | '[' | ']' | '!'
                    )
            };
            return match kind.len() <= NAME && kind.chars().all(typed) {
                true => name.trim_end_matches(['?', '!', ' ']),
                false => before,
            };
        }
        // Go's.
        match before.rsplit_once(' ') {
            Some((name, "string" | "[]byte")) if name.ends_with(named) => name,
            _ => before,
        }
    }

    /// The name before the separator at `i`, and where the value after it begins.
    fn pair<'a>(&self, line: &'a str, i: usize) -> Option<(Pair<'a>, usize)> {
        let b = line.as_bytes();
        let next = b.get(i + 1).copied().unwrap_or(0);
        let last = i.checked_sub(1).map_or(0, |i| b[i]);
        let mut from = i + 1;
        let mut to = i;
        match b[i] {
            b'=' if matches!(next, b'=' | b'~') || matches!(last, b'=' | b'!' | b'<' | b'>') => {
                return None;
            }
            // `'password' => 'x'`.
            b'=' if next == b'>' => from = i + 2,
            // `password := "x"`.
            b'=' if last == b':' => to = i - 1,
            b'=' => {}
            b':' if matches!(next, b':' | b'=') || last == b':' => return None,
            // `${DB_PASSWORD:?give it one}`: what is said when there is none.
            b':' if next == b'?' && line[..i].contains("${") => return None,
            b':' => {}
            b'>' if last == b'=' => return None,
            _ => {}
        }
        let back = to - to.min(NAME + 8);
        let back = line.ceil_char_boundary(back);
        let mut before = line[back..to].trim_end_matches([' ', '\t']);
        let mut of = "";
        if b[i] == b'=' {
            let whole = before;
            before = self.before(before);
            // `config['apiKeys']['acme']`.
            if whole.ends_with(']') && !whole.starts_with(before) {
                let outer = whole.rsplit_once('[').map_or("", |(outer, _)| outer);
                let part = |c: char| c.is_ascii_alphanumeric() || b"_-.$[]\"'".contains(&(c as u8));
                of = outer.trim_start_matches(|c| !part(c));
                of = of.rsplit(|c| !part(c)).next().unwrap_or("");
            }
        }
        let quoted = before.ends_with(['"', '\'', '`']);
        let before = if quoted {
            before[..before.len() - 1].trim_end_matches(' ')
        } else {
            before.trim_end_matches('?')
        };
        let start = before
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '$')))
            .map_or(0, |n| {
                n + before[n..].chars().next().map_or(1, char::len_utf8)
            });
        let name = &before[start..];
        let open = &before[..start];
        let call = b[i] == b',';
        let tag = b[i] == b'>';
        if name.is_empty()
            || call && !(quoted && open.trim_end_matches(['"', '\'', ' ']).ends_with('('))
            || tag && !open.ends_with('<')
        {
            return None;
        }
        Some((Pair { name, call, of }, from))
    }

    /// Hides the value at `from` when it is a secret: where to go on, past it.
    fn value(
        &mut self,
        at: usize,
        line: &str,
        deep: usize,
        pair: &Pair<'_>,
        from: usize,
        inside: Option<u8>,
    ) -> Option<usize> {
        let name = pair.name.rsplit(['.', '$']).find(|n| !n.is_empty())?;
        // A text of a program is about its own.
        let of = match inside {
            Some(_) if self.kind != Kind::Log => None,
            _ => self.around(pair),
        };
        let mut says = self.told(pair.name);
        // `tokens: { input: 8000 }`.
        let mut counts = says != Says::Secret && of.is_some_and(|of| of.count);
        if let Some(of) = of
            && says != Says::Secret
            && !an_id(pair.name)
        {
            says = match of.many && !about_one(pair.name) && !beside(pair.name) {
                true => Says::Secret,
                false => Says::Perhaps,
            };
        }
        let b = line.as_bytes();
        let mut start = from + (line[from..].len() - line[from..].trim_start().len());
        // `DB_PASSWORD= DB_USER=shop`: an empty one. The next is read by itself.
        if self.kind == Kind::Log
            && start > from
            && b[from - 1] == b'='
            && from
                .checked_sub(2)
                .is_some_and(|i| !b[i].is_ascii_whitespace())
            && a_setting(&line[start..])
        {
            return None;
        }
        // `password: &shop natal`, `!!str natal`.
        if self.kind == Kind::Settings
            && let Some((mark, _)) = line[start..].split_once(' ').filter(|(mark, _)| {
                mark.len() > 1
                    && mark.len() <= NAME
                    && (mark.starts_with('&') || mark.starts_with("!!"))
            })
        {
            start += mark.len() + 1;
        }
        // `b"…"`, `f"…"`.
        let letter = b.get(start).is_some_and(u8::is_ascii_alphabetic)
            && matches!(b.get(start + 1), Some(b'"' | b'\''));
        start += usize::from(letter);
        let quote = b.get(start).copied().filter(|c| {
            matches!(c, b'"' | b'\'' | b'`')
                    // `can't sign in: password='natal57'`: what looks open isn't.
                    && (Some(*c) != inside || self.kind == Kind::Log && opens(&line[start..]))
        });
        let key = matches!(name, "name" | "key" | "Name" | "Key");
        let value = matches!(name, "value" | "Value" | "default");
        if says == Says::Nothing && !key && !value {
            return self.unnamed(at, line, pair, start, quote);
        }
        if key && quote.is_none() && inside.is_some() {
            return None;
        }
        let (text, end) = match quote {
            Some(quote) => {
                let from = start + 1;
                let near = line.floor_char_boundary(from + VALUE);
                let close =
                    (from..near).find(|i| b[*i] == quote && (b[*i - 1] != b'\\' || *i == from));
                let close = close.unwrap_or(if near < line.len() { line.len() } else { near });
                start = from;
                (&line[from..close], close)
            }
            // A program's own words, but for a number: it has no quotes in TOML either.
            None if self.quotes && inside.is_none() => {
                let rest = &line[start..];
                let end = rest.find(|c: char| !c.is_ascii_digit());
                let text = &rest[..end.unwrap_or(rest.len())];
                let alone = matches!(
                    rest[text.len()..].trim_start().bytes().next(),
                    None | Some(b'#')
                );
                if self.kind == Kind::Settings
                    && says == Says::Secret
                    && alone
                    && numbered(name, text)
                {
                    self.hide(at + start, at + start + text.len());
                }
                ("", start)
            }
            None => {
                let (before, rest) = line.split_at(start);
                let len = self.bare(before, rest, inside, VALUE).or_else(|| {
                    // The items of a list are read one by one.
                    let list = inside.is_none() && rest.starts_with('[');
                    let long = says == Says::Secret && !list;
                    long.then(|| self.bare(before, rest, inside, rest.len()))?
                });
                let mut len = len?;
                // JSON's own, after a number.
                if b[from - 1] == b':' && line[..from - 1].ends_with('"') {
                    len -= usize::from(rest[..len].ends_with(','));
                }
                (&rest[..len], start + len)
            }
        };
        if key {
            self.named = text.len() <= NAME && self::says(text) == Says::Secret;
            self.many = self.named && counted(text);
            // `"Jwt": {"Key": "Zx81qmLeRcPa57Vb"}`. A log's is the name of a pod, or what a thing is kept under.
            if self.kind != Kind::Log
                && text.len() <= VALUE
                && !text.contains(['/', ' ', '$'])
                && random(text)
            {
                self.hide(at + start, at + start + text.len());
            }
            return None;
        }
        if value {
            counts |= std::mem::take(&mut self.many);
            if !std::mem::take(&mut self.named) && of.is_none() {
                return None;
            }
            says = Says::Secret;
        }
        let quoted = quote.is_some();
        // The items of a list, here or on the lines after.
        if !quoted && inside.is_none() {
            let rest = &line[start..line.floor_char_boundary(start + VALUE)];
            let list = self.kind == Kind::Log && cookie(name) && rest.trim_end() == "[";
            if (list || matches!(rest.trim_end(), "" | "(")) && b[from - 1] != b',' {
                self.next = Some((says, name.to_owned(), deep));
            }
            if rest.trim_end().is_empty() && self.kind == Kind::Settings {
                let holds = !matches!(name, "secrets" | "Secrets");
                self.list = Some((deep, if holds { says } else { Says::Perhaps }));
                return None;
            }
            if let Some(items) = rest.strip_prefix('[') {
                // What is in `[{ id: … }]` has names of its own.
                if items.trim_start().starts_with('{') {
                    return None;
                }
                let mut from = start + 1;
                for (n, item) in items.split(['"', '\'']).enumerate() {
                    if n % 2 == 1 && self.kind == Kind::Log && cookie(name) {
                        self.cookies(at + from, item, true);
                    } else if n % 2 == 1 && self.listed(says, item) {
                        self.hide(at + from, at + from + item.len());
                    }
                    from += item.len() + 1;
                    if n % 2 == 0 && item.contains(']') {
                        break;
                    }
                }
                return None;
            }
        }
        if self.kind == Kind::Log && cookie(name) {
            // Without quotes it goes on past its first `;`.
            let all = if quoted { text } else { &line[start..] };
            if let Some(read) = self.cookies(at + start, all, quoted) {
                return Some(start + read);
            }
        }
        if quoted || !self.quotes || inside.is_some() {
            // `password: |`, and the lines under it.
            let open = text.trim_end();
            if says == Says::Secret
                && !quoted
                && matches!(open, "|" | ">" | "|-" | ">-" | "|+" | ">+")
            {
                self.block = Some(deep);
                return None;
            }
            // Of a call, only what no word is: `t("password", "Password")`.
            let word = pair.call && text.bytes().all(|c| c.is_ascii_alphabetic());
            // `${DB_PASSWORD:-natal}`.
            let judged = fallback(text).map_or(text, |(_, given)| given);
            self.said = self.kind == Kind::Log && !quoted && b[from - 1] == b':';
            // Said in a text of a program: `"password: missing"`.
            let said = (self.kind == Kind::Code || inside.is_some() && how_many(pair.name))
                && !quoted
                && b[from - 1] == b':'
                && judged.bytes().all(|c| c.is_ascii_alphabetic());
            // `secret=S3_SECRET_KEY status=missing`.
            let near = line.floor_char_boundary(from.saturating_sub(100))
                ..line.floor_char_boundary(end + 100);
            let named = self.kind == Kind::Log && a_name(judged) && absent(&line[near.clone()]);
            // `pass=1570 fail=3`: how many did.
            let count = name.eq_ignore_ascii_case("pass") && number(judged) && {
                let near = line[near].to_ascii_lowercase();
                ["fail", "skip", "test"].iter().any(|w| near.contains(w))
            } || (counted(pair.name) || counts) && a_count(judged);
            // In several secrets, a sentence is about one of them, and `SHOP_KEY` where it comes from.
            let inner = self.told(pair.name) != Says::Secret
                && (judged.trim().contains(' ') || a_name(judged));
            let not = word || said || named || count || inner;
            if !not && self.is_one(says, judged, quoted) && !same(name, judged) {
                self.hide(at + start, at + start + text.len());
                // Past the quote that closes it.
                return Some(end + usize::from(quoted));
            }
            return None;
        }
        // `process.env.SECRET || "natal57"`.
        let rest = &line[start..line.floor_char_boundary(start + 200)];
        for or in ["|| ", "?? ", "?: ", " or "] {
            let Some(n) = rest.find(or) else { continue };
            let from = start + n + or.len();
            let Some(quote) = b.get(from).copied().filter(|c| matches!(c, b'"' | b'\'')) else {
                continue;
            };
            let text = line[from + 1..]
                .split(char::from(quote))
                .next()
                .unwrap_or("");
            if says == Says::Secret && self.is_one(says, text, true) {
                self.hide(at + from + 1, at + from + 1 + text.len());
                return Some(from + 1 + text.len());
            }
        }
        None
    }

    /// Hides the value at `start` when it is a key by its look alone: how far it goes.
    fn unnamed(
        &mut self,
        at: usize,
        line: &str,
        pair: &Pair<'_>,
        start: usize,
        quote: Option<u8>,
    ) -> Option<usize> {
        if quote.is_none() && self.quotes {
            return None;
        }
        let start = start + usize::from(quote.is_some());
        let rest = &line.as_bytes()[start..];
        let ends = |c: &u8| c.is_ascii_whitespace() || b"\"'`,;&}])<\\".contains(c);
        let len = rest.iter().take(LONG + 1).position(ends);
        let len = len.or((rest.len() <= LONG).then_some(rest.len()))?;
        let value = line.get(start..start + len)?;
        // A log is full of `req_…`, `msg_…` and `evt_…`: which one it was. The keys that begin so are known.
        let kind = value.split_once('_').map_or("", |(kind, _)| kind);
        let id = self.kind == Kind::Log
            && (2..=8).contains(&kind.len())
            && kind.bytes().all(|c| c.is_ascii_lowercase());
        if id || !unnamed(value) || an_id(pair.name) {
            return None;
        }
        self.hide(at + start, at + start + len);
        Some(start + len + usize::from(quote.is_some()))
    }

    /// How far a value without quotes goes, looked for in the first `most` bytes of `rest`.
    fn bare(&self, before: &str, rest: &str, inside: Option<u8>, most: usize) -> Option<usize> {
        let shell = self.shell && before.ends_with('=');
        let words = self.kind == Kind::Settings && !self.flow && !shell && inside.is_none();
        let mut last = ' ';
        let near = &rest[..rest.floor_char_boundary(most)];
        let end = near.find(|c: char| {
            let ends = match c {
                '"' | '\'' | '`' => inside.map(char::from) == Some(c) || !words,
                ';' | ',' | '&' | '}' | ')' | '<' | '\\' => !words,
                '#' => last.is_whitespace(),
                c => c.is_whitespace() && !words,
            };
            last = c;
            ends
        });
        end.or((near.len() == rest.len()).then_some(near.len()))
            .map(|end| rest[..end].trim_end().len())
    }

    /// The value after a name that `says` so is a secret.
    fn is_one(&self, says: Says, value: &str, quoted: bool) -> bool {
        let value = value.trim();
        // Under any other name a short number is a port, a year or how many there are.
        let number = says == Says::Secret && number(value);
        if value.is_empty()
            || common(value) && !number
            || self.kind == Kind::Log && how_it_is(value)
        {
            return false;
        }
        if value.len() > VALUE {
            return says == Says::Secret;
        }
        let spaced = value.contains(char::is_whitespace);
        if stands_for_one(value, quoted)
            || plain_address(value)
            // A program's own words: `getToken()`, `opts["token"]`.
            || !quoted && value.contains(['(', '[', '{'])
        {
            return false;
        }
        // `Missing required secret: S3_SECRET_KEY`: which one it is.
        if self.kind == Kind::Log
            && a_name(value)
            && (self.said || quoted && self::says(value) != Says::Nothing)
        {
            return false;
        }
        match (says, self.kind) {
            (Says::Nothing, _) => false,
            // Base64 ends so.
            (Says::Perhaps, _) => {
                !spaced && (random(value) || value.len() >= 12 && value.ends_with('='))
            }
            // A sentence for people, or a pass phrase.
            (Says::Secret, Kind::Settings) => true,
            (Says::Secret, Kind::Code) => !spaced,
            (Says::Secret, Kind::Log) => !spaced && (number || !(self.said && a_word(value))),
            (Says::Secret, Kind::Words) => {
                let value = value.trim_matches(|c: char| !c.is_alphanumeric() && c != '=');
                !spaced && value.bytes().any(|c| !c.is_ascii_alphabetic() && c != b'.')
            }
        }
    }
}

/// What a name in a log says of the value after it. There an id and a key that something is kept under are to be
/// read, and `auth.ts:57` is a place.
fn says_in_a_log(name: &str) -> Says {
    const KEPT_UNDER: &[&str] = &[
        "cache",
        "group",
        "idempotency",
        "lock",
        "message",
        "object",
        "partition",
        "primary",
        "routing",
        "sort",
    ];
    const SESSION: &[&str] = &["auth", "authorization", "cookie", "jwt", "session"];
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    let before = words.len().checked_sub(2).map_or("", |i| words[i].as_str());
    let place = name
        .rsplit_once('.')
        .is_some_and(|(_, e)| CODE.contains(&e));
    if place || matches!(last, "error" | "exception" | "warning") {
        return Says::Nothing;
    }
    let key = singular(last) == "key";
    match says(name) {
        Says::Perhaps
            if !words.iter().any(|w| has(SESSION, w))
                && (!key || before.is_empty() || KEPT_UNDER.contains(&before)) =>
        {
            Says::Nothing
        }
        Says::Secret if last == "tokens" => Says::Perhaps,
        says => says,
    }
}

/// What is known of a secret, beside it: `apiKeys: { acme: { status: … } }`.
fn beside(name: &str) -> bool {
    const BESIDE: &[&str] = &[
        "comment",
        "created",
        "description",
        "error",
        "from",
        "hint",
        "kind",
        "message",
        "note",
        "owner",
        "placeholder",
        "reason",
        "state",
        "status",
        "title",
        "updated",
    ];
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    BESIDE.binary_search(&last).is_ok() || words.first().is_some_and(|w| w == "existing")
}

/// `token=expired`: how a secret is, not the secret.
fn how_it_is(value: &str) -> bool {
    const HOW: &[&str] = &[
        "absent",
        "accepted",
        "active",
        "changed",
        "created",
        "denied",
        "empty",
        "expired",
        "failed",
        "found",
        "generated",
        "given",
        "ignored",
        "incorrect",
        "invalid",
        "issued",
        "loaded",
        "malformed",
        "mismatch",
        "missing",
        "new",
        "present",
        "provided",
        "ready",
        "redacted",
        "refreshed",
        "refused",
        "rejected",
        "removed",
        "renewed",
        "reset",
        "revoked",
        "rotated",
        "saved",
        "sent",
        "set",
        "skipped",
        "unset",
        "updated",
        "used",
        "valid",
        "verified",
        "wrong",
    ];
    let value = value.trim_end_matches(['.', '!', '?', ':']);
    value.len() <= 9
        && HOW
            .binary_search(&value.to_ascii_lowercase().as_str())
            .is_ok()
}

/// `4829`: a PIN, or a password of digits. Of fewer it is a place, or how many.
fn number(value: &str) -> bool {
    value.len() >= 4 && value.bytes().all(|c| c.is_ascii_digit())
}

/// `8000`, `1.5k`, `1532/8000`.
fn a_count(value: &str) -> bool {
    let unit =
        value.trim_start_matches(|c: char| c.is_ascii_digit() || b".,_-%/".contains(&(c as u8)));
    value.starts_with(|c: char| c.is_ascii_digit()) && unit.len() <= 3
}

/// `pin: 4829`: a number that is a secret by its name alone. As one of the values that are hidden wherever they are,
/// it would hide a port and a year too.
pub fn numbered(name: &str, value: &str) -> bool {
    says(name) == Says::Secret && number(value.trim()) && !counted(name)
}

/// `token: expected`, `pass: 1500ms`, `auth: 12:57`: a word after a colon, a time or a size.
fn a_word(value: &str) -> bool {
    let value = value.trim_matches(|c: char| !c.is_alphanumeric());
    let digits = value.bytes().filter(u8::is_ascii_digit).count();
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let number = value
        .bytes()
        .all(|c| c.is_ascii_digit() || b":.,-%/".contains(&c));
    value.len() < 5
        || !value
            .bytes()
            .any(|c| c.is_ascii_digit() || b"!@#$%^&*+=~".contains(&c))
        || digits < value.len() && (number || unit.len() <= 3 && !unit.contains(['-', '_']))
}

/// `S3_SECRET_KEY`: the name of a setting.
fn a_name(value: &str) -> bool {
    let value = value.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    value.starts_with(|c: char| c.is_ascii_uppercase())
        && value.contains('_')
        && value
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        && !random(value)
}

/// What is said near by of a name: that it isn't there.
fn absent(near: &str) -> bool {
    const ABSENT: &[&str] = &[
        "missing",
        "not found",
        "not set",
        "required",
        "undefined",
        "unset",
    ];
    let near = near.to_ascii_lowercase();
    ABSENT.iter().any(|word| near.contains(word))
}

/// `DB_USER=shop`, right after `DB_PASSWORD= `: that one is empty. `print("token=", token)` writes a space there too.
fn a_setting(text: &str) -> bool {
    let word = text.split_whitespace().next().unwrap_or("");
    word.split_once('=').is_some_and(|(name, value)| {
        let own = |c: u8| c.is_ascii_alphanumeric() || b"_-.".contains(&c);
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.bytes().all(own)
            && !random(name)
            // Base64 ends so.
            && !value.starts_with('=')
            && (!value.is_empty() || name == name.to_ascii_uppercase())
    })
}

/// A header with cookies: `Cookie`, `set-cookie`.
fn cookie(name: &str) -> bool {
    matches!(
        words(name).last().map(String::as_str),
        Some("cookie" | "cookies")
    )
}

/// A quote that is closed again, with a value in it.
fn opens(text: &str) -> bool {
    let quote = text.chars().next().unwrap_or(' ');
    let inner = text[quote.len_utf8()..].split(quote).next().unwrap_or("");
    inner.len() + 1 < text.len()
        && !inner.trim().is_empty()
        && !inner.starts_with([',', '}', ']', ':'])
}

/// `token: "token"`, `newPassword: 'new-password'`: the name again.
fn same(name: &str, value: &str) -> bool {
    let plain = |s: &str| -> String {
        let letters = s.chars().filter(char::is_ascii_alphanumeric);
        letters.map(|c| c.to_ascii_lowercase()).collect()
    };
    const WHICH: &[&str] = &[
        "access", "auth", "bearer", "confirm", "csrf", "current", "id", "new", "old", "refresh",
        "repeat", "reset",
    ];
    let (name, value) = (plain(name), plain(value));
    let which = |w: &&str| value.strip_prefix(*w).is_some_and(|v| v == name);
    value.len() >= 4
        && value.bytes().all(|c| c.is_ascii_alphabetic())
        && (name.contains(&value) || WHICH.iter().any(which))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounded::{alone, worked};

    #[test]
    fn the_lists_are_sorted_for_the_search() {
        let source = include_str!("veil.rs");
        for list in source.split("&[&str] = &[").skip(1) {
            let words: Vec<&str> = list
                .split("];")
                .next()
                .unwrap()
                .split('"')
                .skip(1)
                .step_by(2)
                .collect();
            // `KEYS` and the like are looked through from their beginning.
            if words.len() > 25 {
                assert!(words.windows(2).all(|w| w[0] < w[1]), "{words:?}");
            }
        }
    }

    /// A provider's key is hidden wherever it stands: in a log, in a commit, in a program and in a setting that has
    /// another name. The kinds are those of `iii-secret-shapes`; a word that only looks like one stays.
    #[test]
    fn a_key_of_each_known_provider_is_hidden_wherever_it_stands() {
        let of = |letters: &str, n: usize| letters.chars().cycle().take(n).collect::<String>();
        let run = |n| of("a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0u1V2w3X4y5Z6", n);
        let hex = |n| of("0a1b2c3d4e5f60718293a4b5c6d7e8f9", n);
        let keys = [
            format!("sk-ant-{}", run(30)),
            format!("sk-proj-{}", run(30)),
            format!("AIza{}", run(35)),
            format!("ya29.{}", run(30)),
            format!("xai-{}", run(60)),
            format!("gsk_{}", run(40)),
            format!("r8_{}", run(37)),
            format!("pplx-{}", run(48)),
            format!("dapi{}", hex(32)),
            format!("ghp_{}", run(36)),
            format!("rk_test_{}", run(24)),
            format!("sq0atp-{}", run(22)),
            format!("xoxs-{}", run(30)),
            format!("SG.{}.{}", run(22), run(43)),
            format!("M{}.{}.{}", run(23), run(6), run(27)),
            format!("123456789:{}", run(35)),
            format!("AGE-SECRET-KEY-1{}", run(58).to_uppercase()),
            format!("dckr_pat_{}", run(27)),
            format!("tskey-auth-{}", run(30)),
            format!("iiia_{}", hex(64)),
        ];
        for key in &keys {
            let log = format!("Reads the thing {key} from there");
            let told = masked(&log, (0, log.len()), &logged(&log));
            assert_eq!(told, "Reads the thing [redacted] from there", "{key}");
            for (path, before, after) in [
                ("commit.md", "Uses ", " for now"),
                ("a.ts", "const thing = '", "'"),
                ("a.yaml", "thing: ", ""),
            ] {
                let told = veil(path, &format!("{before}{key}{after}\n"));
                assert_eq!(
                    told,
                    format!("{before}[redacted]{after}\n"),
                    "{path}: {key}"
                );
            }
        }
        for line in [
            "xai-grok-4-fast-2026-reasoning",
            "dapi-gateway-connector-2",
            "10:30:00:building-the-app-again",
        ] {
            assert_eq!(veil("commit.md", line), line);
        }
    }

    /// What a person opens after a bad deploy is shown, and each secret is hidden in its line. The
    /// cases are in `tests/fixtures/files.txt`.
    #[test]
    fn a_file_is_shown_with_its_secrets_hidden_in_their_lines() {
        let cases = include_str!("../tests/fixtures/files.txt");
        let mut wrong = String::new();
        let mut files = 0;
        for case in cases.split("\n@ ").skip(1) {
            let (path, lines) = case.split_once('\n').unwrap();
            let (mut text, mut want) = (String::new(), String::new());
            for line in lines.lines() {
                let rest = line.get(1..).unwrap_or("");
                let hidden = rest.replace('X', HIDDEN);
                match line.bytes().next() {
                    Some(b'-') => text += &format!("{rest}\n"),
                    Some(b'+') => want += &format!("{hidden}\n"),
                    _ => {
                        text += &format!("{rest}\n");
                        want += &format!("{rest}\n");
                    }
                }
            }
            files += 1;
            let got = veil(path, &text);
            if got != want {
                wrong += &format!("── {path}, got:\n{got}wanted:\n{want}");
            }
        }
        assert!(files > 70 && wrong.is_empty(), "{files} files\n{wrong}");
    }

    /// Between a key's two lines all is hidden, as far as a key is long. Nothing is where one is only named.
    #[test]
    fn what_is_between_the_two_lines_of_a_key_is_hidden_up_to_a_keys_length() {
        const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
        const END: &str = "-----END PRIVATE KEY-----";
        let far = |lines: usize| {
            let lines: String = (0..lines)
                .map(|n| format!("let van_{n} = {n};\n"))
                .collect();
            format!("let a = \"{BEGIN}\";\n{lines}let z = \"{END}\";\n")
        };
        let near = veil("a.rs", &far(150));
        assert_eq!(
            near,
            format!("let a = \"{BEGIN}\";\n[redacted] = \"{END}\";\n")
        );
        let long = veil("a.rs", &far(500));
        let lines: Vec<&str> = long.lines().collect();
        assert_eq!(lines.len(), 1 + 1 + 300 + 1, "{long}");
        assert_eq!(lines[2], "let van_200 = 200;");
        // One that is longer is still told by its look.
        let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj\n";
        let huge = format!("{BEGIN}\n{}{END}\n", line.repeat(300));
        assert!(!veil("a.pem", &huge).contains("MIIE"));
        // One with no last line ends with its short one.
        let cut = format!("{BEGIN} {} aB3xK9== and then\n", line.trim_end());
        assert_eq!(
            veil("a.txt", &cut),
            format!("{BEGIN} [redacted] and then\n")
        );
        for named in [
            format!("let is_key = text.contains(\"{BEGIN}\");\nlet city = \"Natal57Rio\";\n"),
            format!("let ends = text.contains(\"{END}\");\nlet city = \"Natal57Rio\";\n"),
            format!("let city = \"Natal57Rio\";\nlet ends = text.contains(\"{END}\");\n"),
            format!("let two = [\"{END}\", \"{BEGIN}\"];\nlet city = \"Natal\";\n"),
            "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A\n-----END PUBLIC KEY-----\n".into(),
            "a: LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0tCk1JSUI=\n".into(),
            format!("let x509CertificateFromPemText = split(\"{BEGIN}\");\n"),
            format!("x509CertificateFromPemText(k, \"{END}\");\n"),
            format!("-----BEGIN PRIVATE KEY-----\n...\n{END}\n"),
        ] {
            assert_eq!(veil("a.rs", &named), named);
            assert_eq!(logged(&named), [], "{named}");
        }
    }

    /// The cases are in `tests/fixtures/logged.txt`: a line to be hidden in, as it is told, and the lines that stay.
    #[test]
    fn a_line_of_a_log_is_told_without_its_secrets_and_an_ordinary_one_as_it_is() {
        let cases = include_str!("../tests/fixtures/logged.txt");
        let lines: Vec<&str> = cases.lines().filter(|l| !l.starts_with('#')).collect();
        let told = |line: &str| {
            let line = line.replace("⏎", "\n");
            let told = masked(&line, (0, line.len()), &logged(&line));
            told.replace('\n', "⏎")
        };
        let mut wrong = String::new();
        let mut hidden = 0;
        for (n, line) in lines.iter().enumerate() {
            let want = match line.strip_prefix("- ") {
                Some(_) => {
                    hidden += 1;
                    lines[n + 1].strip_prefix("+ ").unwrap()
                }
                None if line.starts_with("+ ") => continue,
                None => line,
            };
            let got = told(line.strip_prefix("- ").unwrap_or(line));
            // `[*]` is what was hidden.
            let want = want.replace("[*]", HIDDEN);
            if got != want {
                wrong += &format!("got:    {got}\nwanted: {want}\n");
            }
            assert_eq!(told(&got), got, "it stays as it is");
        }
        assert!(
            hidden > 40 && lines.len() > 150 && wrong.is_empty(),
            "{}\n{wrong}",
            lines.len()
        );
    }

    /// The names of a link that open it, as the screen has them.
    #[test]
    fn what_opens_a_link_is_hidden() {
        let told = |line: &str| masked(line, (0, line.len()), &logged(line));
        for name in [
            "sig",
            "token",
            "key",
            "api_key",
            "apikey",
            "X-Api-Key",
            "code",
            "invite_code",
            "inviteCode",
            "auth",
            "x-auth",
            "oauth",
            "jwt",
            "id.jwt",
            "hmac",
            "x-hmac",
            "sign",
            "x_sign",
        ] {
            let link = |of: &str| format!("https://acme.example/in?a=1&{name}={of}&b=2");
            assert_eq!(told(&link("plainwords")), link(HIDDEN), "{name}");
        }
        for rest in [
            "in?assign=me",
            "in?campaign=spring",
            "in?codes=2",
            "in?design-size=2",
            "in?keyword=shoes",
            "in?author=ana",
            "in?signed=yes",
            "in?size=2&design=flat",
            "in?code=&key=&auth=&jwt=&hmac=&sign=",
            "code=1/key=2",
            "in?token=${TOKEN}",
        ] {
            let link = format!("https://acme.example/{rest}");
            assert_eq!(told(&link), link);
        }
    }

    /// Two lines of a key that is cut at both ends, with other lines of the same worker between them, one id alone, and a
    /// word or a number where a key's short last line would be.
    #[test]
    fn a_cut_key_is_told_with_its_own_words_between() {
        const ONE: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
        const TWO: &str = "MzEfYyjiWA4R4/M2bS1GB4t7NXp98C3supV7wE9qZ0hT5bRkYtGfDsAqLmNoPcVx";
        const ID: &str = "9Gjjt1m7cjU4OPvX9O9/8RuvnG41MRb/18Oux2o5H5MY7ISNTlXN2Dz9IG62/ILV";
        let lines = [
            "took order 57".to_string(),
            format!("10:05:03 shop: {ONE}"),
            "took order 58".into(),
            format!("10:05:04 shop: {TWO}"),
            "10:05:04 shop: Done".into(),
            "10:05:04 shop: 2048".into(),
            "took order 59".into(),
            format!("the store said {ID}"),
        ];
        let mut found = cut_keys(&lines, |line| (Some("orders"), line));
        found.sort_unstable();
        found.dedup();
        assert_eq!(found, [ONE, TWO]);
    }

    /// A line that is nothing but Base64, as long as one of a key, is hidden whole, with a name glued to it or not.
    #[test]
    fn a_line_of_nothing_but_base64_is_hidden_with_the_name_before_it() {
        const LINE: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
        for name in ["", "key=", "id=", "hash=", "value=", "cursor="] {
            for long in [56, 60, 64] {
                let line = format!("{name}{}", &LINE[..long]);
                let all = match line.len() {
                    60.. => vec![(0, line.len())],
                    _ => vec![],
                };
                assert_eq!(logged(&line), all, "{line}");
                let text = format!("shop started\n  {line}\r\nasked for {line}");
                let all: Vec<Span> = all.iter().map(|(_, end)| (15, 15 + end)).collect();
                assert_eq!(logged(&text), all, "{text}");
            }
        }
        for longer in [format!("cursor={LINE}q8Z7tR2x"), format!("{LINE}{LINE}")] {
            assert_eq!(logged(&longer), [], "{longer}");
        }
    }

    /// A colour before a line of a key is no part of it, however the log has it.
    #[test]
    fn a_cut_key_is_told_in_colour() {
        const ONE: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
        const TWO: &str = "MzEfYyjiWA4R4/M2bS1GB4t7NXp98C3supV7wE9qZ0hT5bRkYtGfDsAqLmNoPcVx";
        const LAST: &str = "q81mzx57naL9d2Q=";
        for (before, after) in [
            // As NestJS has it.
            (
                "\u{1b}[32m[Nest] 57  - \u{1b}[39m12/24/2026, 10:05:03 AM \u{1b}[32m    LOG\u{1b}[39m \u{1b}[38;5;3m[Keys] \u{1b}[39m\u{1b}[32m",
                "\u{1b}[39m",
            ),
            ("\u{1b}[1;32m", "\u{1b}[0m"),
            ("\u{1b}[m", ""),
            ("\u{1b}[32mkey=", "\u{1b}[39m"),
            (r#"{"msg":"\u001b[32m"#, r#"\u001b[39m"}"#),
            (r#"{"msg":"\u001B[1;32m"#, r#"\u001B[39m"}"#),
            (r"b'\x1b[32m", r"\x1b[0m'"),
        ] {
            let lines = [ONE, TWO, LAST].map(|line| format!("{before}{line}{after}"));
            for from in 0..2 {
                let mut found = cut_keys(&lines[from..], |line| (Some("orders"), line));
                found.dedup();
                assert_eq!(found, [ONE, TWO, LAST][from..], "{before}");
            }
        }
        // What only looks like the end of a colour is its own.
        for line in ["12mAb/9x", "[32mAb/9x", "1;32mAb/9x", "x1b[32mAb/9x"] {
            let whole = line.rsplit(['[', ';']).next();
            assert_eq!(runs(line).last(), whole, "{line}");
        }
    }

    /// Two replicas, or two loggers, write each line of a key twice. An id that comes twice is alone with its words.
    #[test]
    fn a_cut_key_is_told_when_its_lines_come_twice() {
        const ONE: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
        const TWO: &str = "MzEfYyjiWA4R4/M2bS1GB4t7NXp98C3supV7wE9qZ0hT5bRkYtGfDsAqLmNoPcVx";
        const LAST: &str = "q81mzx57naL9d2Q=";
        const ID: &str = "9Gjjt1m7cjU4OPvX9O9/8RuvnG41MRb/18Oux2o5H5MY7ISNTlXN2Dz9IG62/ILV";
        let told = |lines: &[String]| -> Vec<String> {
            let found = cut_keys(lines, |line| (Some("orders"), line));
            let mut found: Vec<String> = found.into_iter().map(str::to_owned).collect();
            found.sort_unstable();
            found.dedup();
            found
        };
        for (one, other) in [
            ("key=", "key="),
            ("[app] ", "[app] "),
            ("INFO shop: ", "[app] "),
        ] {
            let mut lines = vec![format!("asked for {ID}")];
            for line in [ONE, TWO, LAST] {
                lines.extend([format!("{one}{line}"), format!("{other}{line}")]);
            }
            lines.push(format!("asked for {ID}"));
            assert_eq!(told(&lines), [ONE, TWO, LAST], "{one}{other}");
            // Without its first line, and with one of its two copies cut off.
            assert_eq!(told(&lines[2..]), [ONE, TWO, LAST], "{one}{other}");
        }
        let id = format!("asked for {ID}");
        assert_eq!(told(&[id.clone(), "took order 57".into(), id]), [""; 0]);
    }

    /// A line made of what comes before a colour is read once, not once for each piece of it.
    #[test]
    fn the_pieces_of_a_line_cost_what_it_is_long() {
        let _alone = alone();
        for unit in [
            "1;",
            ";",
            "1m;",
            "m;",
            "1;1;1;1;1;1;1;1m;",
            "\u{1b}[1;1m",
            "a=",
            "=",
        ] {
            let line = unit.repeat((256 << 10) / unit.len());
            let started = worked();
            let found = runs(&line).count();
            let took = worked() - started;
            println!("{unit:?}: {found} in {took} s");
            assert!(took < 2.0, "{unit:?}: {took} s");
        }
    }

    /// Whoever writes to a log may write what looks like keys, as much as a page holds: it is read once, not once for each.
    #[test]
    fn the_keys_of_a_page_cost_what_the_page_is_long() {
        let _alone = crate::bounded::alone();
        let run = |n: usize| {
            let all = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut n = n as u64 + 1;
            let signs = (0..64).map(|_| {
                n = n
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                char::from(all[(n >> 58) as usize])
            });
            signs.collect::<String>()
        };
        let page = |size: usize, each: usize| -> Vec<String> {
            let line = |n: usize| {
                (0..each)
                    .map(|k| format!("id {} ", run(n * each + k)))
                    .collect()
            };
            (0..size).map(line).collect()
        };
        let cost = |page: &[String]| {
            let started = crate::bounded::worked();
            let found = cut_keys(page, |line| (Some("orders"), line));
            let found: std::collections::HashSet<_> = found.into_iter().collect();
            (crate::bounded::worked() - started, found.len())
        };
        // The same signs in all, in lines of one and of many.
        let (one, found) = cost(&page(1_000, 1));
        assert_eq!(
            found,
            KEY_LINES + 2,
            "the first ones, and the two after them"
        );
        let (many, found) = cost(&page(1_000, 50));
        assert_eq!(found, 0, "no line of a key has two");
        println!("1,000 lines of one: {one} s, of 50: {many} s");
        assert!(
            many < 200.0 * one.max(0.001),
            "{many} s, and {one} s for lines of one"
        );
    }

    /// A text made to be slow takes no longer than its length, and is never cut in a character.
    #[test]
    fn a_text_made_to_be_slow_is_not() {
        let _alone = alone();
        // A build without optimization takes some seconds.
        let most = if cfg!(debug_assertions) { 10.0 } else { 2.0 };
        for unit in [
            "password=",
            "password='",
            "password=\"a",
            "password: (",
            "password,",
            "é=",
            "\"",
            "://",
            "://hook/",
            "://?sig=a;",
            "://)",
            "a@",
            "-----BEGIN ",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN PRIVATE KEY-----\nMIIE\n",
            "-----BEGIN PRIVATE KEY----------END PUBLIC KEY-----",
            "-----END PRIVATE KEY-----\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----",
            "LS0tLS1CRUdJTi",
            "Private-Lines: 1\nPrivate-MAC",
            "Private-Lines: 1\nMIIE\n",
            "token: a = ",
            "token[\"a",
            "token =\n",
            "name:",
            "{password:(",
            "-u a:",
            "{\"kind\":\"Secret\",\"data\":{",
            "{\"kind\":\"Secret\",\"data\":{\"a\":\"b\"},",
            "{\"kind\":\"Secret\",\"data\":{\"a\":\"",
            "kind: Secret\ndata: {a: b,\n",
            "token:é",
            "<a>",
            "data:\n",
            "password: |\n ",
            "---=",
            "---\n",
            "kind: Secret\n",
            "key='",
            "|| \"",
            "$",
            "apiKeys:{",
            "{tokens:[",
            "apiKeys:{a:b}",
            "apiKeys:\n ",
            "secrets:\n",
            "[secrets]\n",
            "a['b']=",
            "secrets.a.id=",
            "a=",
            "a=Zq8",
            "a: \"",
            "${CITY:-",
            "${DB_PASSWORD:-",
            "password: ${A:-",
            "a=${B:-c}",
        ] {
            for path in ["a.ts", "a.yaml", "a.md", "a.properties"] {
                let started = worked();
                let text = unit.repeat((64 << 10) / unit.len());
                let _ = veil(path, &text);
                let _ = veil(path, &format!("kind: Secret\ndata:\n  {text}"));
                let took = worked() - started;
                assert!(took < most, "{path} {unit:?} {took:?}");
            }
            let started = worked();
            let text = unit.repeat((64 << 10) / unit.len());
            let _ = logged(&text);
            let _ = logged(&format!("{text}-----END PRIVATE KEY-----"));
            let _ = tells(&text);
            let took = worked() - started;
            assert!(took < most, "a log {unit:?} {took:?}");
        }
    }
}
