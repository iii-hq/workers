//! An `iii://` address: what it opens, and the one way to write it. It is read
//! here and nowhere else; `vectors/addresses.json` has what the apps read the
//! same way.

use std::fmt;

use serde::Serialize;

use crate::dashboard::words;

/// Bytes, as it is written.
const MAX: usize = 32 * 1024;
/// Bytes of what a new conversation begins with.
const MAX_TEXT: usize = 8 * 1024;
const MAX_PATH: usize = 4096;
/// Bytes of anything else that it names.
const MAX_NAME: usize = 256;

const SCHEME: &str = "iii://";

/// What the refusals and the description of `cockpit::open` say.
macro_rules! forms {
    () => {
        "iii://app/settings (the app's own), iii://app/settings/<worker>, iii://app/worker/<worker> (its page in the \
         registry), iii://app/dashboard/<view>, iii://app/chat/<conversation>, \
         iii://app/chat/new?folder=&model=&account=&text= (each may be left out; nothing is sent), iii://app/widget/<id> \
         (one that an agent wrote), iii://app/file?path=</whole/path>, iii://storage/<bucket>/<key>, \
         iii://<worker>/<place in its own page>. Percent-encode what is not a letter, a digit or one of - . _ ~"
    };
}
pub(crate) use forms;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Address {
    /// A worker's, or the app's own.
    Settings {
        #[serde(skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
    },
    /// Its page in the registry.
    Worker {
        worker: String,
    },
    /// A view, by its id or its name.
    Dashboard {
        view: String,
    },
    Chat {
        session: String,
    },
    /// The page of a conversation that is not there yet.
    NewChat(NewChat),
    Widget {
        widget: String,
    },
    /// A file or a folder on the engine's computer.
    File {
        path: String,
    },
    /// `key` is empty for the bucket, and ends in `/` for a folder.
    Storage {
        bucket: String,
        key: String,
    },
    /// `rest` is the worker's to read: as it was written, but for what a URI
    /// can't have.
    Page {
        worker: String,
        rest: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NewChat {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Why it is none. It never has what the address said: that may be long, and
/// not for a log.
type Read<T> = Result<T, String>;

impl Address {
    pub fn read(address: &str) -> Read<Self> {
        if address.len() > MAX {
            return Err(format!("it has more than {MAX} bytes"));
        }
        if address.chars().any(char::is_control) {
            return Err("it has a line break or another control character".to_string());
        }
        let scheme = address.get(..SCHEME.len()).unwrap_or_default();
        if !scheme.eq_ignore_ascii_case(SCHEME) {
            return Err(match address.split_once("://") {
                Some(("http" | "https", _)) => {
                    "the web is not opened from here: give the person the link in your answer"
                }
                _ => "it does not begin with iii://",
            }
            .to_string());
        }
        let rest = &address[SCHEME.len()..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (host, rest) = rest.split_at(end);
        let read = match host {
            "app" => of_the_app(rest),
            "storage" => of_storage(rest),
            _ => of_a_worker(host, rest),
        }?;
        // An app reads it as it is sent, with the same limit.
        if read.to_string().len() > MAX {
            return Err(format!(
                "it has more than {MAX} bytes once it is percent-encoded"
            ));
        }
        Ok(read)
    }

    /// The names of what an app can open, as it says them in `opens`.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Settings { .. } => Kind::Settings,
            Self::Worker { .. } => Kind::Worker,
            Self::Dashboard { .. } => Kind::Dashboard,
            Self::Chat { .. } => Kind::Chat,
            Self::NewChat(_) => Kind::NewChat,
            Self::Widget { .. } => Kind::Widget,
            Self::File { .. } => Kind::File,
            Self::Storage { .. } => Kind::Storage,
            Self::Page { .. } => Kind::Page,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Settings,
    Worker,
    Dashboard,
    Chat,
    NewChat,
    Widget,
    File,
    Storage,
    Page,
}

impl Kind {
    pub const ALL: [(Self, &'static str); 9] = [
        (Self::Settings, "settings"),
        (Self::Worker, "worker"),
        (Self::Dashboard, "dashboard"),
        (Self::Chat, "chat"),
        (Self::NewChat, "new-chat"),
        (Self::Widget, "widget"),
        (Self::File, "file"),
        (Self::Storage, "storage"),
        (Self::Page, "page"),
    ];

    /// `None`: a later app opens more than this worker knows.
    pub fn of(name: &str) -> Option<Self> {
        let mut all = Self::ALL.iter();
        all.find(|(_, known)| *known == name).map(|(kind, _)| *kind)
    }
}

fn of_the_app(rest: &str) -> Read<Address> {
    if rest.contains('#') {
        return Err("it has a # that is not written %23".to_string());
    }
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (rest, None),
    };
    let path = path.strip_prefix('/').unwrap_or_default();
    let parts = path
        .split('/')
        .map(|part| name(part, "a part of it"))
        .collect::<Read<Vec<_>>>()?;
    let parts: Vec<_> = parts.iter().map(String::as_str).collect();
    let takes_a_query = matches!(parts[..], ["chat", "new"] | ["file"]);
    if query.is_some() && !takes_a_query {
        return Err("it has a ? where nothing is asked for".to_string());
    }
    let query = query.unwrap_or_default();
    Ok(match parts[..] {
        ["settings"] => Address::Settings { worker: None },
        ["settings", worker] => Address::Settings {
            worker: Some(worker_name(worker)?),
        },
        ["worker", worker] => Address::Worker {
            worker: worker_name(worker)?,
        },
        ["dashboard", view] => Address::Dashboard {
            view: view.to_string(),
        },
        ["chat", "new"] => Address::NewChat(new_chat(query)?),
        ["chat", session] => Address::Chat {
            session: session.to_string(),
        },
        ["widget", widget] => Address::Widget {
            widget: widget.to_string(),
        },
        ["file"] => {
            let [path] = values(query, ["path"])?;
            Address::File {
                path: whole_path(path.ok_or("it has no path")?)?,
            }
        }
        _ => return Err("iii://app has no such place".to_string()),
    })
}

fn new_chat(query: &str) -> Read<NewChat> {
    let [folder, model, account, text] = values(query, ["folder", "model", "account", "text"])?;
    if let Some(text) = &text {
        if text.len() > MAX_TEXT {
            return Err(format!("its text has more than {MAX_TEXT} bytes"));
        }
        // The person reads it before they send it, and has to see all of it.
        if !words::shows_all(text) {
            return Err("its text has characters that show nothing".to_string());
        }
    }
    let short = |value: Option<String>, what: &str| match value {
        Some(value) if value.len() > MAX_NAME => {
            Err(format!("its {what} has more than {MAX_NAME} bytes"))
        }
        value => Ok(value),
    };
    Ok(NewChat {
        folder: folder.map(whole_path).transpose()?,
        model: short(model, "model")?,
        account: short(account, "account")?,
        text,
    })
}

/// The value of each of `names`; one that is empty is not given.
fn values<const N: usize>(query: &str, names: [&str; N]) -> Read<[Option<String>; N]> {
    let mut values = [const { None }; N];
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let Some(at) = names.iter().position(|name| *name == key) else {
            let takes = names.join(", ");
            return Err(format!(
                "after the ? it takes {takes}, once each, and no other"
            ));
        };
        let value = decoded(value)?;
        let text = key == "text";
        if value
            .chars()
            .any(|c| c.is_control() && !(text && matches!(c, '\n' | '\t')))
        {
            return Err(format!("its {key} has a control character"));
        }
        if values[at].replace(value).is_some() {
            return Err(format!("it has {key} twice"));
        }
    }
    Ok(values.map(|value| value.filter(|value| !value.is_empty())))
}

fn of_storage(rest: &str) -> Read<Address> {
    // Storage's links are read so: what comes after a ? or a # names nothing.
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let path = path.strip_prefix('/').unwrap_or_default();
    let (bucket, key) = path.split_once('/').unwrap_or((path, ""));
    let bucket = name(bucket, "its bucket")?;
    if bucket.contains('/') {
        return Err("its bucket has a /".to_string());
    }
    let key = decoded(key)?;
    if key.chars().any(char::is_control) {
        return Err("its key has a control character".to_string());
    }
    steps(&key, &['/'])?;
    Ok(Address::Storage { bucket, key })
}

fn of_a_worker(host: &str, rest: &str) -> Read<Address> {
    let worker = worker_name(host)?;
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let Some(path) = path.strip_prefix('/') else {
        return Err("it names no place: a worker's own page is iii://<worker>/".to_string());
    };
    steps(&decoded(path)?, &['/'])?;
    if decoded(rest)?.chars().any(char::is_control) {
        return Err("it has a control character".to_string());
    }
    Ok(Address::Page {
        worker,
        rest: escaped(&rest[1..], may_be_in_a_uri),
    })
}

/// A file or a folder of any system, from its root.
fn whole_path(path: String) -> Read<String> {
    if path.len() > MAX_PATH {
        return Err(format!("its path has more than {MAX_PATH} bytes"));
    }
    if let Some(rest) = path.strip_prefix('/') {
        steps(rest, &['/'])?;
        return Ok(path);
    }
    let mut start = path.chars();
    let drive = start.next().is_some_and(|c| c.is_ascii_alphabetic())
        && start.next() == Some(':')
        && matches!(start.next(), Some('\\' | '/'));
    if !drive {
        return Err(
            "its path is not whole: it begins with / (or with C:\\ on Windows)".to_string(),
        );
    }
    steps(&path[3..], &['\\', '/'])?;
    Ok(path)
}

/// The parts of a decoded path; the last is empty for a folder.
fn steps(path: &str, between: &[char]) -> Read<()> {
    let mut parts: Vec<_> = path.split(between).collect();
    if parts.last().is_some_and(|last| last.is_empty()) {
        parts.pop();
    }
    match parts.iter().find(|part| matches!(**part, "" | "." | "..")) {
        Some(&"") => Err("it has two slashes together".to_string()),
        Some(_) => Err("it has a . or .. for a part".to_string()),
        None => Ok(()),
    }
}

/// One part, decoded.
fn name(part: &str, what: &str) -> Read<String> {
    let name = decoded(part)?;
    if name.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if name.len() > MAX_NAME {
        return Err(format!("{what} has more than {MAX_NAME} bytes"));
    }
    if matches!(name.as_str(), "." | "..") {
        return Err("it has a . or .. for a part".to_string());
    }
    if name.chars().any(char::is_control) {
        return Err(format!("{what} has a control character"));
    }
    Ok(name)
}

/// A worker's name, or the namespace of its functions.
fn worker_name(name: &str) -> Read<String> {
    let of_a_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let first = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    if !first || name.len() > 64 || !name.chars().all(of_a_name) {
        return Err("the name of its worker is none a worker can have".to_string());
    }
    if name == "app" {
        return Err("app is the iii app itself, and no worker".to_string());
    }
    Ok(name.to_string())
}

/// `+` stays a `+`.
fn decoded(text: &str) -> Read<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte != b'%' {
            bytes.push(byte);
            rest = after;
            continue;
        }
        let digit = |at: usize| after.get(at).and_then(|c| (*c as char).to_digit(16));
        let (Some(high), Some(low)) = (digit(0), digit(1)) else {
            return Err("it has a % without two hexadecimal digits after it".to_string());
        };
        bytes.push((high * 16 + low) as u8);
        rest = &after[2..];
    }
    String::from_utf8(bytes).map_err(|_| "its % signs don't make UTF-8".to_string())
}

/// `slashes`: whether a `/` stays one.
fn encoded(text: &str, slashes: bool) -> String {
    escaped(text, |byte| {
        let slash = slashes && byte == b'/';
        slash || byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
    })
}

/// No control character gets here. What is written with a `%` stays so.
fn may_be_in_a_uri(byte: u8) -> bool {
    byte.is_ascii_graphic()
        && !matches!(
            byte,
            b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}'
        )
}

/// `text`, with each byte that is not to stay as `%` and its two digits.
fn escaped(text: &str, stays: impl Fn(u8) -> bool) -> String {
    let mut written = String::with_capacity(text.len());
    for byte in text.bytes() {
        match stays(byte) {
            true => written.push(byte as char),
            false => written.push_str(&format!("%{byte:02X}")),
        }
    }
    written
}

/// The one way to write it.
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = |text: &str| encoded(text, false);
        let address = match self {
            Self::Settings { worker: None } => "app/settings".to_string(),
            Self::Settings {
                worker: Some(worker),
            } => format!("app/settings/{}", part(worker)),
            Self::Worker { worker } => format!("app/worker/{}", part(worker)),
            Self::Dashboard { view } => format!("app/dashboard/{}", part(view)),
            Self::Chat { session } => format!("app/chat/{}", part(session)),
            Self::NewChat(new) => {
                let given = [
                    ("folder", &new.folder),
                    ("model", &new.model),
                    ("account", &new.account),
                    ("text", &new.text),
                ];
                let pairs: Vec<_> = given
                    .into_iter()
                    .filter_map(|(key, value)| {
                        let value = value.as_ref()?;
                        Some(format!("{key}={}", encoded(value, key == "folder")))
                    })
                    .collect();
                match pairs.is_empty() {
                    true => "app/chat/new".to_string(),
                    false => format!("app/chat/new?{}", pairs.join("&")),
                }
            }
            Self::Widget { widget } => format!("app/widget/{}", part(widget)),
            Self::File { path } => format!("app/file?path={}", encoded(path, true)),
            Self::Storage { bucket, key } if key.is_empty() => format!("storage/{}", part(bucket)),
            Self::Storage { bucket, key } => {
                format!("storage/{}/{}", part(bucket), encoded(key, true))
            }
            Self::Page { worker, rest } => return write!(f, "{SCHEME}{worker}/{rest}"),
        };
        // A full stop at the end would pass for the end of a sentence.
        match address.strip_suffix('.') {
            Some(start) => write!(f, "{SCHEME}{start}%2E"),
            None => write!(f, "{SCHEME}{address}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const VECTORS: &str = include_str!("../../vectors/addresses.json");

    fn vectors(of: &str) -> Vec<Value> {
        let all: Value = serde_json::from_str(VECTORS).unwrap();
        all[of].as_array().unwrap().clone()
    }

    #[test]
    fn each_opens_what_it_says_and_is_written_in_one_way() {
        for mut vector in vectors("opens") {
            let said = vector["address"].take().as_str().unwrap().to_string();
            let is = vector["is"].take();
            let is = is.as_str().unwrap_or(&said).to_string();
            let parts = vector.as_object_mut().unwrap();
            parts.retain(|_, part| !part.is_null());
            let read = Address::read(&said).expect(&said);
            assert_eq!(json!(read), vector, "{said}");
            assert_eq!(read.to_string(), is);
            assert_eq!(Address::read(&is), Ok(read), "{is}");
        }
    }

    #[test]
    fn what_could_be_read_in_two_ways_is_refused() {
        for vector in vectors("refused") {
            let said = vector["address"].as_str().unwrap();
            let why = vector["why"].as_str().unwrap();
            assert_eq!(Address::read(said), Err(why.to_string()), "{said}");
        }
    }

    #[test]
    fn nothing_is_longer_than_it_may_be() {
        let fits = |address: String| Address::read(&address).is_ok();
        let text = |bytes| format!("iii://app/chat/new?text={}", "é".repeat(bytes / 2));
        assert!(fits(text(MAX_TEXT)) && !fits(text(MAX_TEXT + 2)));
        let path = |bytes| format!("iii://app/file?path=/{}", "a".repeat(bytes - 1));
        assert!(fits(path(MAX_PATH)) && !fits(path(MAX_PATH + 1)));
        let view = |bytes| format!("iii://app/dashboard/{}", "a".repeat(bytes));
        assert!(fits(view(MAX_NAME)) && !fits(view(MAX_NAME + 1)));
        let page = |bytes| format!("iii://kanban/{}", "a".repeat(bytes - 13));
        assert!(fits(page(MAX)) && !fits(page(MAX + 1)));
        // What it grows to is what the apps get, and is read again: a letter
        // of these has two bytes, and six once it is percent-encoded.
        let page = |letters| format!("iii://kanban/{}", "é".repeat(letters));
        let most = (MAX - 13) / 6;
        assert!(fits(page(most)) && !fits(page(most + 1)));
        let key = |letters| format!("iii://storage/shop/{}", "é".repeat(letters));
        let most = (MAX - 19) / 6;
        assert!(fits(key(most)) && !fits(key(most + 1)));
        let (text, slash) = ("é".repeat(MAX_TEXT / 2), "iii://app/chat/new?folder=/");
        let chat = |letters| format!("{slash}{}&text={text}", "é".repeat(letters));
        let most = (MAX - slash.len() - 6 - 3 * MAX_TEXT) / 6;
        assert!(fits(chat(most)) && !fits(chat(most + 1)));
    }

    /// The vectors have one of each.
    #[test]
    fn every_kind_has_its_name() {
        let opens = vectors("opens");
        for (kind, name) in Kind::ALL {
            let mut of_it = opens.iter().filter(|vector| vector["kind"] == name);
            let one = of_it.next().expect(name)["address"].as_str().unwrap();
            assert_eq!(Address::read(one).unwrap().kind(), kind);
            assert_eq!(Kind::of(name), Some(kind));
        }
    }

    /// No refusal has what the address said.
    #[test]
    fn a_refusal_does_not_repeat_it() {
        for vector in vectors("refused") {
            let why = vector["why"].as_str().unwrap();
            for word in ["s_81", "pay", "acme", "ana@", "example.com"] {
                assert!(!why.contains(word), "{why}");
            }
        }
    }
}
