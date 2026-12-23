//! A file of the repository as it may be shown: each secret in it hidden in its line, the rest as it
//! is. A secret is told by the name before it (`password: …`), by where it stands (a Kubernetes
//! `Secret`, a private key) or by its look (a known kind of token). What only names one
//! (`${API_KEY}`, `os.environ["API_KEY"]`) is none. One pass over each line, no regular expression.

use crate::fold::sentence;
use crate::redact::HIDDEN;

/// Bytes of a value that are judged; one longer under the name of a secret is hidden unread.
const VALUE: usize = 1 << 10;
/// Bytes of a name looked at.
const NAME: usize = 80;

type Span = (usize, usize);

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

/// The words of a name, in small letters: `dbPassword`, `DB_PASSWORD`, `db.password`.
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
        "deploy",
        "encryption",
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
        "tokens",
        "webhook",
    ];
    if name.is_empty() || about_one(name) {
        return Says::Nothing;
    }
    let words = words(name);
    let last = words.last().map_or("", String::as_str);
    let before = words.len().checked_sub(2).map_or("", |i| words[i].as_str());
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
    let known = |w: &String| SECRET.binary_search(&w.as_str()).is_ok() || ends(w);
    if words.iter().any(known)
        || matches!(last, "key" | "keys") && KEYS.contains(&before)
        // A kubeconfig's `client-key-data`, npm's `_auth`.
        || last == "data" && before == "key"
        || name == "_auth"
    {
        Says::Secret
    } else if words.iter().any(|w| PERHAPS.contains(&w.as_str())) {
        Says::Perhaps
    } else {
        Says::Nothing
    }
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

/// A known kind of token, wherever it stands.
fn token(word: &str) -> bool {
    const KINDS: &[&str] = &[
        "AGE-SECRET-KEY-1",
        "AIza",
        "AKIA",
        "ASIA",
        "GOCSPX-",
        "dckr_pat_",
        "dop_v1_",
        "gho_",
        "ghp_",
        "ghr_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "glpat-",
        "hf_",
        "npm_",
        "pypi-",
        "rk_live_",
        "shpat_",
        "sk-",
        "sk_live_",
        "sk_test_",
        "tskey-",
        "whsec_",
        "xapp-",
        "xoxb-",
        "xoxp-",
    ];
    // iii cloud's own: `iii_<16 hex>_<64 hex>` of an environment, `iiia_<64 hex>` of a person. Not `iii_config_v2`.
    if word.starts_with("iii_") || word.starts_with("iiia_") {
        let last = word.rsplit('_').next().unwrap_or("");
        return last.len() >= 20 && random(last);
    }
    let Some(kind) = KINDS.iter().find(|k| word.starts_with(**k)) else {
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
        && (*kind != "sk-" || rest.split('-').any(mixed))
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

/// `text`, the file at `path`, with each secret in it hidden; `hide` is told each of them.
pub fn veil(path: &str, text: &str) -> String {
    let how = How {
        kind: kind(path),
        shell: shell(path),
        quotes: quotes(path) || kind(path) == Kind::Code,
    };
    let spans = spans(how, text);
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (start, end) in spans {
        out.push_str(&text[from..start]);
        out.push_str(HIDDEN);
        from = end;
    }
    out.push_str(&text[from..]);
    out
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
        block: None,
        next: None,
        // Set again for each document of the file.
        secret: false,
        data: None,
        machine: text.contains("machine "),
        flow: false,
    };
    veil.secret = document(text);
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("---") {
            veil.secret = document(&text[at + line.len()..]);
            veil.data = None;
        }
        veil.line(at, line.trim_end_matches(['\n', '\r']));
        at += line.len();
    }
    found.extend(veil.found);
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
            let base64 = |c: u8| c.is_ascii_alphanumeric() || b"+/=".contains(&c);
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

/// The private keys written in a text: between their two lines, which stay.
fn keys(text: &str) -> Vec<Span> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("-----BEGIN ") {
        let start = from + at + 11;
        from = start;
        let near = text.floor_char_boundary(start + 60);
        let Some(name) = text[start..near].find("-----") else {
            continue;
        };
        if !text[start..start + name].contains("PRIVATE KEY") {
            continue;
        }
        let start = start + name + 5;
        let rest = &text[start..];
        let Some((first, last)) = key(rest) else {
            continue;
        };
        // What isn't told as a key's before its last line is hidden too; one that is cut has no last line.
        let joins =
            |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '+' | ',' | '\\' | 'n');
        let next = rest.find("-----BEGIN ").unwrap_or(rest.len());
        let end = rest[..next].find("-----END ").unwrap_or(last);
        let end = rest[..end].trim_end_matches(joins).len().max(last);
        found.push((start + first, start + end));
        from = start + end;
    }
    // PuTTY's: how many lines there are, and the lines.
    for (at, name) in text.match_indices("Private-Lines:") {
        let start = at + name.len();
        let count = text[start..]
            .trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit())
            .as_ptr() as usize
            - text.as_ptr() as usize;
        if let Some((first, last)) = key(&text[count..]).filter(|_| count > start) {
            found.push((count + first, count + last));
        }
    }
    found
}

/// The first document of `text` is a Kubernetes `Secret`.
fn document(text: &str) -> bool {
    text.split("\n---").next().is_some_and(|d| {
        d.lines().any(|l| {
            let l = l.trim().trim_end_matches(',');
            matches!(
                l,
                "kind: Secret" | "kind: \"Secret\"" | "kind: 'Secret'" | "\"kind\": \"Secret\""
            )
        })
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
    /// The last `name:` was a secret's: its `value:` is one.
    named: bool,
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
}

/// A name and what comes after it.
struct Pair<'a> {
    name: &'a str,
    /// `define('NAME', 'value')`.
    call: bool,
}

impl Veil {
    fn hide(&mut self, start: usize, end: usize) {
        self.found.push((start, end));
    }

    fn line(&mut self, at: usize, line: &str) {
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
        }
        if let Some((says, name, above)) = self.next.take()
            && self.under(at, line, deep, says, &name, above)
        {
            return;
        }
        self.addresses(at, line);
        self.words(at, line);
        self.pairs(at, line, deep);
    }

    /// The value of a name on the line before: `const apiKey =`, then `"natal57";`. Whether it was one.
    fn under(
        &mut self,
        at: usize,
        line: &str,
        deep: usize,
        says: Says,
        name: &str,
        above: usize,
    ) -> bool {
        let bare = line.trim();
        let quote = |c: char| matches!(c, '"' | '\'' | '`');
        let (value, quoted) = match bare.strip_prefix(quote) {
            Some(rest) => (rest.split(quote).next().unwrap_or(""), true),
            // YAML's own, deeper than its name.
            None => (bare, false),
        };
        let one = quoted && !matches!(bare[value.len() + 1..].get(1..2), Some(":"))
            || self.kind == Kind::Settings
                && deep > above
                && !bare.starts_with(['-', '{', '[', '#', '|', '>'])
                && !bare.ends_with(':')
                && !bare.contains(": ");
        let found = one && self.is_one(says, value, quoted) && !same(name, value);
        if found {
            let start = at + deep + usize::from(quoted);
            self.hide(start, start + value.len());
        }
        found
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

    /// `https://57ab…@o1.test/2`, `https://hooks.test/T0/57ab…`.
    fn addresses(&mut self, at: usize, line: &str) {
        let mut from = 0;
        while let Some(n) = line[from..].find("://") {
            let start = from + n + 3;
            let end = line[start..]
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | ')')
                })
                .map_or(line.len(), |n| start + n);
            from = end;
            let address = &line[start..end];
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
        let env = line.trim_start().starts_with("ENV ");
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
            if word.starts_with("eyJ") && word.len() > 40 && word.matches('.').count() == 2 {
                self.hide(start, end);
            }
            for part in word.split(|c| !inner(c)).filter(|p| token(p)) {
                let start = at + (part.as_ptr() as usize - line.as_ptr() as usize);
                self.hide(start, start + part.len());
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
        if self.kind == Kind::Settings {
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
            b':' => {}
            b'>' if last == b'=' => return None,
            _ => {}
        }
        let back = to - to.min(NAME + 8);
        let back = line.ceil_char_boundary(back);
        let mut before = line[back..to].trim_end_matches([' ', '\t']);
        if b[i] == b'=' {
            before = self.before(before);
        }
        let quoted = before.ends_with(['"', '\'', '`']);
        let before = if quoted {
            &before[..before.len() - 1]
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
        Some((Pair { name, call }, from))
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
        let mut says = says(pair.name);
        let b = line.as_bytes();
        let mut start = from + (line[from..].len() - line[from..].trim_start().len());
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
        let quote = b
            .get(start)
            .copied()
            .filter(|c| matches!(c, b'"' | b'\'' | b'`') && Some(*c) != inside);
        let key = matches!(name, "name" | "key" | "Name" | "Key");
        let value = matches!(name, "value" | "Value" | "default");
        if says == Says::Nothing && !key && !value || key && quote.is_none() && inside.is_some() {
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
            // A program's own words.
            None if self.quotes && inside.is_none() => ("", start),
            None => {
                let (before, rest) = line.split_at(start);
                let len = self.bare(before, rest, inside, VALUE).or_else(|| {
                    let long = says == Says::Secret;
                    long.then(|| self.bare(before, rest, inside, rest.len()))?
                });
                let len = len?;
                (&rest[..len], start + len)
            }
        };
        if key {
            self.named = text.len() <= NAME && self::says(text) == Says::Secret;
            // `"Jwt": {"Key": "Zx81qmLeRcPa57Vb"}`.
            if text.len() <= VALUE && !text.contains(['/', ' ', '$']) && random(text) {
                self.hide(at + start, at + start + text.len());
            }
            return None;
        }
        if value {
            if !std::mem::take(&mut self.named) {
                return None;
            }
            says = Says::Secret;
        }
        let quoted = quote.is_some();
        // The items of a list, here or on the lines after.
        if !quoted && inside.is_none() {
            let rest = &line[start..line.floor_char_boundary(start + VALUE)];
            if matches!(rest.trim_end(), "" | "(") && b[from - 1] != b',' {
                self.next = Some((says, name.to_owned(), deep));
            }
            if rest.trim_end().is_empty() && self.kind == Kind::Settings {
                let holds = !matches!(name, "secrets" | "Secrets");
                self.list = Some((deep, if holds { says } else { Says::Perhaps }));
                return None;
            }
            if let Some(items) = rest.strip_prefix('[') {
                let mut from = start + 1;
                for (n, item) in items.split(['"', '\'']).enumerate() {
                    if n % 2 == 1 && self.listed(says, item) {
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
            let default = text
                .strip_prefix("${")
                .and_then(|t| t.strip_suffix('}').unwrap_or(t).split_once('-'))
                .map(|(_, default)| default)
                .filter(|d| !d.is_empty());
            let judged = default.unwrap_or(text);
            // Said in a text of a program: `"password: missing"`.
            let said = self.kind == Kind::Code
                && !quoted
                && b[from - 1] == b':'
                && judged.bytes().all(|c| c.is_ascii_alphabetic());
            if !word && !said && self.is_one(says, judged, quoted) && !same(name, judged) {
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
        if value.is_empty() || common(value) {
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
        match (says, self.kind) {
            (Says::Nothing, _) => false,
            // Base64 ends so.
            (Says::Perhaps, _) => {
                !spaced && (random(value) || value.len() >= 12 && value.ends_with('='))
            }
            // A sentence for people, or a pass phrase.
            (Says::Secret, Kind::Settings) => true,
            (Says::Secret, Kind::Code) => !spaced,
            (Says::Secret, Kind::Words) => {
                let value = value.trim_matches(|c: char| !c.is_alphanumeric() && c != '=');
                !spaced && value.bytes().any(|c| !c.is_ascii_alphabetic() && c != b'.')
            }
        }
    }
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
            // `KINDS`, `KEYS` and the like are looked through from their beginning.
            if words.len() > 25 {
                assert!(words.windows(2).all(|w| w[0] < w[1]), "{words:?}");
            }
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

    /// A text made to be slow takes no longer than its length, and is never cut in a character.
    #[test]
    fn a_text_made_to_be_slow_is_not() {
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
            "a@",
            "-----BEGIN ",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN PRIVATE KEY-----\nMIIE\n",
            "Private-Lines: 1\nMIIE\n",
            "token: a = ",
            "token[\"a",
            "token =\n",
            "name:",
            "{password:(",
            "-u a:",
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
        ] {
            for path in ["a.ts", "a.yaml", "a.md", "a.properties"] {
                let started = std::time::Instant::now();
                let text = unit.repeat((64 << 10) / unit.len());
                let _ = veil(path, &text);
                let _ = veil(path, &format!("kind: Secret\ndata:\n  {text}"));
                let took = started.elapsed();
                assert!(took.as_secs() < 2, "{path} {unit:?} {took:?}");
            }
        }
    }
}
