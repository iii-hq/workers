//! The variables and the configuration of an environment as an agent reads them: iii cloud never tells what was saved as
//! a secret, but an address with its password, or a key saved as an ordinary variable, it does. Each is told by its
//! name or by its look, and hidden; of an address the machine it is on stays.

use serde_json::Value;

use crate::ctx::Ctx;
use crate::place::{ordinary, secret_name};
use crate::power::{Caller, persons_call};
use crate::redact::{HIDDEN, unescaped};
use crate::veil::{Says, about_one, counted, plain_address, says};

/// Whoever may call `api::write` reads the same values there, whole: the person's screens, which save what they read,
/// and their CLI.
pub async fn are_open(ctx: &Ctx) -> bool {
    let caller = Caller::asking(ctx).await;
    persons_call(ctx, crate::functions::API_WRITE_ID, &caller)
        .await
        .is_ok()
}

/// Hides what is a secret in an answer of iii cloud about variables or configuration: how many values.
pub fn hide(answer: &mut Value) -> u32 {
    let mut hidden = 0;
    entries(answer, &mut hidden);
    hidden
}

/// Where an entry has its values: a variable's, a field's, a change's.
const VALUES: [&str; 5] = ["value", "default", "draft", "before", "after"];

fn label(entry: &serde_json::Map<String, Value>) -> Option<String> {
    let name = ["name", "key"].iter().find_map(|k| entry.get(*k)?.as_str());
    name.map(str::to_owned)
}

/// What is around the values (a commit, a time, a state) is iii cloud's own.
fn entries(answer: &mut Value, hidden: &mut u32) {
    match answer {
        Value::Array(all) => all.iter_mut().for_each(|v| entries(v, hidden)),
        Value::Object(entry) => {
            let name = label(entry).unwrap_or_default();
            for (field, inner) in entry.iter_mut() {
                match VALUES.contains(&field.as_str()) {
                    true => value(&name, inner, hidden),
                    false => entries(inner, hidden),
                }
            }
        }
        _ => {}
    }
}

/// A setting's value, whatever it is made of.
fn value(name: &str, of: &mut Value, hidden: &mut u32) {
    let shown = match of {
        Value::String(text) => shown(name, text),
        Value::Number(_) => is_number(name).then(|| HIDDEN.to_string()),
        Value::Array(all) => return all.iter_mut().for_each(|v| value(name, v, hidden)),
        Value::Object(inner) => {
            let own = label(inner);
            for (field, v) in inner.iter_mut() {
                let part = match &own {
                    Some(own) if VALUES.contains(&field.as_str()) => own,
                    _ => field,
                };
                value(&format!("{name}.{part}"), v, hidden);
            }
            return;
        }
        _ => None,
    };
    if let Some(shown) = shown {
        *of = Value::String(shown);
        *hidden += 1;
    }
}

/// `text`, the value of `name`, without the secret in it. None: there is none.
pub fn shown(name: &str, text: &str) -> Option<String> {
    let bare = text.trim();
    let switch = ["true", "false", "on", "off", "yes", "no", "null", "none"];
    if bare.is_empty()
        || switch.contains(&bare.to_ascii_lowercase().as_str())
        || crate::console::reference(bare)
    {
        return None;
    }
    let own = match bare.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        true => is_number(name),
        false => !about_one(name) && (says(name) == Says::Secret || secret_name(name)),
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = String::new();
    let mut from = 0;
    for (start, end) in addresses(text) {
        rest.push_str(&text[from..start]);
        out.push_str(&text[from..start]);
        match address(&text[start..end], own || hook(name)) {
            Some(shown) => out.push_str(&shown),
            None => return Some(HIDDEN.into()),
        }
        from = end;
    }
    rest.push_str(&text[from..]);
    out.push_str(&text[from..]);
    // What is not an address is hidden with all that is around it.
    let rest =
        rest.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''));
    if !rest.is_empty() && (own || !ordinary(name, rest)) {
        return Some(HIDDEN.into());
    }
    (out != text).then_some(out)
}

/// The name of a number that is a secret, `ADMIN_PIN`. `MAX_TOKENS` is how many.
fn is_number(name: &str) -> bool {
    says(name) == Says::Secret && !counted(name)
}

fn hook(text: &str) -> bool {
    text.to_ascii_lowercase().contains("hook")
}

/// Where the addresses of a text are. One ends at a space or a quote, or where the next of a list begins.
fn addresses(text: &str) -> Vec<(usize, usize)> {
    let scheme = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    let start_of = |mark: usize| text[..mark].trim_end_matches(scheme).len();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(mark) = text[from..].find("://").map(|n| from + n) {
        let start = start_of(mark).max(from);
        let inner = mark + 3;
        let mut end = text[inner..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
            .map_or(text.len(), |n| inner + n);
        if let Some(next) = text[inner..end].find("://").map(|n| start_of(inner + n))
            && next > inner
            && text[..next].ends_with(',')
        {
            end = next - 1;
        }
        found.push((start, end));
        from = end;
    }
    found
}

/// An address without what lets somebody in. `closed`: the name says that it is a secret, so only where it goes stays.
/// None: it can't be told where its password ends.
fn address(text: &str, closed: bool) -> Option<String> {
    let (scheme, all) = text.split_once("://")?;
    let ends = ['/', '?', '#'];
    let first = all.split(ends).next().unwrap_or_default();
    // `[::1]:5432` has more of them.
    let port = |host: &str| {
        let after = host.rsplit_once(']').map_or(host, |(_, port)| port);
        let port = after.split_once(':').map(|(_, port)| port);
        port.is_none_or(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    };
    let mut out = format!("{scheme}://");
    let mut rest = all;
    // `ana:1234/5@db` begins as a machine and its port do.
    let signs_in = first.contains('@') || first.contains(':') && all.contains('@');
    if signs_in || !first.split(',').all(port) {
        // A password may have a `/` or an `@` of its own: it goes on to the last one there is.
        let (who, host) = all.rsplit_once('@')?;
        let (user, password) = who.split_once(':').unwrap_or((who, ""));
        out.push_str(if ordinary("", user) { user } else { HIDDEN });
        if !password.is_empty() {
            out.push(':');
            out.push_str(HIDDEN);
        }
        out.push('@');
        rest = host;
    }
    let host = rest.find(ends).unwrap_or(rest.len());
    let closed = closed || hook(rest);
    out.push_str(&rest[..host]);
    let (rest, fragment) = match rest[host..].split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (&rest[host..], None),
    };
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (rest, None),
    };
    let safe = |name: &str, part: &str| {
        let plain = unescaped(part);
        match plain.contains("://") {
            true => plain_address(&plain),
            false => ordinary("", &plain) && (part.is_empty() || !tells(name, &plain)),
        }
    };
    let part = |name: &str, part: &str| match part.is_empty() || !closed && safe(name, part) {
        true => part.to_string(),
        false => HIDDEN.to_string(),
    };
    let path: Vec<String> = path.split('/').map(|p| part("", p)).collect();
    out.push_str(&path.join("/"));
    if let Some(query) = query {
        let all = query.split('&').map(|pair| match pair.split_once('=') {
            Some((name, value)) => format!("{name}={}", part(name, value)),
            None => part("", pair),
        });
        out.push('?');
        out.push_str(&all.collect::<Vec<_>>().join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(&part("", fragment));
    }
    Some(out)
}

/// The name of a part of an address says that it is a secret.
fn tells(name: &str, value: &str) -> bool {
    let name = unescaped(name);
    !name.is_empty() && shown(&name, value).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_told_by_its_name_or_its_look_and_an_address_keeps_its_machine() {
        const KEY: &str = "k3y5f9c2ab17d8";
        for (name, value, told) in [
            // By the look.
            (
                "DATABASE_URL",
                "postgres://ana:natal@db.acme.test:5432/shop?sslmode=require",
                "postgres://ana:[redacted]@db.acme.test:5432/shop?sslmode=require",
            ),
            (
                "MAIN_DB",
                "mongodb+srv://ana:na/t@l@a.acme.test,b.acme.test/shop",
                "mongodb+srv://ana:[redacted]@a.acme.test,b.acme.test/shop",
            ),
            // What comes before the `/` could be a machine and its port.
            (
                "MAIN_DB",
                "postgres://ana:1234/natal@db.acme.test/shop",
                "postgres://ana:[redacted]@db.acme.test/shop",
            ),
            (
                "CACHE",
                "redis://:natal@cache:6379",
                "redis://:[redacted]@cache:6379",
            ),
            (
                "QUEUES",
                "amqp://a:natal@h1,amqp://b:natal@h2:5672",
                "amqp://a:[redacted]@h1,amqp://b:[redacted]@h2:5672",
            ),
            (
                "ERRORS_TO",
                "https://57ab9c03de4f1122@o1.acme.test/2",
                "https://[redacted]@o1.acme.test/2",
            ),
            (
                "MAPS",
                "https://maps.acme.test/v1?key=natal&lang=pt#top",
                "https://maps.acme.test/v1?key=[redacted]&lang=pt#top",
            ),
            (
                "BACK",
                "https://acme.test/in?next=https%3A%2F%2Fana%3Anatal%40db.acme.test",
                "https://acme.test/in?next=[redacted]",
            ),
            (
                "CHAT",
                "https://hooks.acme.test/services/T00/natal",
                "https://hooks.acme.test/[redacted]/[redacted]/[redacted]",
            ),
            ("SEND_WITH", KEY, "[redacted]"),
            ("PAYMENTS", "sk_live_51HnatalNATAL0099xyz", "[redacted]"),
            ("CONN", "host=db user=ana password=natal", "[redacted]"),
            ("SETTINGS", r#"{"smtp":{"password":"natal"}}"#, "[redacted]"),
            // A space in it: nobody can say where it ends.
            (
                "DATABASE_URL",
                "postgres://ana:na tal@db/shop",
                "[redacted]",
            ),
            // By the name, however it looks.
            ("DB_PASSWORD", "postgres", "[redacted]"),
            ("ADMIN_PIN", "1234", "[redacted]"),
            ("STRIPE_KEY", "natal", "[redacted]"),
            ("API_TOKEN", "${OTHER:-natal}", "[redacted]"),
            (
                "ORDERS_WEBHOOK",
                "https://acme.test/in/natal",
                "https://acme.test/[redacted]/[redacted]",
            ),
        ] {
            assert_eq!(shown(name, value).as_deref(), Some(told), "{name}={value}");
        }
        for (name, value) in [
            ("LOG_LEVEL", "info"),
            ("POOL_SIZE", "10"),
            ("MAX_TOKENS", "4096"),
            ("API_KEYS_TOTAL", "3"),
            ("TOKEN_TTL", "3600"),
            ("AUTH", "true"),
            ("API_TOKEN", "${API_TOKEN}"),
            ("SESSION_DRIVER", "redis"),
            ("PUBLIC_URL", "https://courier.acme.test/orders?page=2"),
            ("AUTH_URL", "http://auth:3000/login"),
            ("DATABASE_URL", "postgres://db.acme.test/shop"),
            ("REPO", "ssh://git@github.com/acme/courier"),
            ("LOCAL_DB", "postgres://[::1]:5432/shop"),
            ("BLOG", "https://acme.test/@ana"),
            ("ORIGINS", "https://acme.test,https://courier.acme.test"),
            ("GREETING", "Hello, your order is on its way"),
            ("EMPTY", ""),
        ] {
            assert_eq!(shown(name, value), None, "{name}={value}");
        }
    }

    #[test]
    fn no_shape_of_an_address_panics_or_shows_its_password() {
        let parts = [
            "a", ":", "@", "/", "?", "#", ",", "://", "%40", " ", "=", "é", "[", "&",
        ];
        for a in parts {
            for b in parts {
                for c in parts {
                    let _ = shown("NOTE", &format!("{a}{b}{c}"));
                    for text in [
                        format!("pg://ana:1234{a}{b}{c}natal2026x9@db/shop"),
                        format!("pg://ana:natal2026x9{a}{b}{c}@db/shop"),
                        format!("pg://ana:{a}{b}{c}natal2026x9@db/shop"),
                    ] {
                        let told = shown("DATABASE_URL", &text);
                        let told = told.as_deref().unwrap_or(&text);
                        assert!(!told.contains("natal2026x9"), "{text}: {told}");
                    }
                }
            }
        }
    }
}
