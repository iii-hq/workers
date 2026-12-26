//! One server of an agent's config as an entry of this worker, with `""` at
//! every place whose value is withheld ([`super::withhold`]).

use serde_json::{Map, Value, json};

use super::withhold::{self, Paths, Shown};
use super::{LeftOut, Need};
use crate::config::{esc, reserved_header};
use crate::refs::looks_secret_name;

/// The fields an entry is made of; any other is named as left out.
const READ: [&str; 15] = [
    "args",
    "bearer_token_env_var",
    "command",
    "cwd",
    "disabled",
    "enabled",
    "env",
    "env_http_headers",
    "env_vars",
    "headers",
    "http_headers",
    "name",
    "oauth",
    "type",
    "url",
];
const HELPERS: [&str; 2] = ["headersHelper", "http_headers_helper"];

#[derive(Debug, Default)]
pub(super) struct Built {
    pub entry: Map<String, Value>,
    /// Where it connects or what it runs, with `…` for what is withheld.
    pub target: String,
    pub needs: Vec<Need>,
    pub left_out: Vec<LeftOut>,
    pub notes: Vec<String>,
}

type Fields = Map<String, Value>;

fn text<'a>(o: &'a Fields, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn object<'a>(o: &'a Fields, key: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    o.get(key).and_then(Value::as_object).into_iter().flatten()
}

/// The entry for `value`, or why there is none.
pub(super) fn build(value: &Value, paths: &Paths) -> Result<Built, &'static str> {
    let o = value.as_object().ok_or("Not a server entry")?;
    match text(o, "type") {
        Some("sse") => return Err("SSE is not supported"),
        Some("ws") => return Err("WebSocket is not supported"),
        Some("sdk") => return Err("In-process SDK servers cannot be imported"),
        _ => {}
    }
    let mut built = Built::default();
    if let Some(command) = text(o, "command") {
        built.stdio(o, command, paths);
    } else if let Some(url) = text(o, "url") {
        built.http(o, url);
    } else {
        return Err("No command and no url");
    }
    if o.get("disabled") == Some(&Value::Bool(true))
        || o.get("enabled") == Some(&Value::Bool(false))
    {
        built.entry.insert("disabled".into(), Value::Bool(true));
    }
    for key in o.keys().filter(|key| !READ.contains(&key.as_str())) {
        let note = HELPERS.contains(&key.as_str()).then_some("not run");
        built.leave(key, note);
    }
    Ok(built)
}

impl Built {
    fn leave(&mut self, field: &str, note: Option<&str>) {
        // A field may be anything somebody typed: only a plain name is said.
        let named = field.split('.').all(withhold::is_field);
        let field = if named { field } else { "another field" };
        self.left_out.push(LeftOut {
            field: field.into(),
            note: note.map(Into::into),
        });
    }

    /// What the entry holds at `path`: the value, a reference, or `""` and a
    /// need for it.
    fn put(&mut self, shown: Shown, path: &str, label: &str, secret: bool) -> String {
        match shown {
            Shown::Plain(text) => text,
            Shown::Env(name, defaulted) => {
                if defaulted {
                    self.notes.push(format!("default for `{name}` dropped"));
                }
                format!("env://{name}")
            }
            Shown::Withheld => {
                self.needs.push(Need {
                    path: path.into(),
                    label: label.into(),
                    secret,
                });
                String::new()
            }
        }
    }

    fn stdio(&mut self, o: &Fields, command: &str, paths: &Paths) {
        self.entry.insert("type".into(), "stdio".into());
        // A command and a folder take no reference: what is typed is no secret.
        let program = self.put(
            withhold::command(command, paths),
            "/command",
            "Command",
            false,
        );
        let mut target = vec![program.clone()];
        self.entry.insert("command".into(), program.into());

        let args: Vec<_> = o
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(Value::as_str)
            .collect();
        let mut kept = Vec::with_capacity(args.len());
        for (i, (shown, label)) in withhold::arguments(command, &args, paths)
            .into_iter()
            .enumerate()
        {
            kept.push(self.put(shown, &format!("/args/{i}"), &label, true));
        }
        target.extend(kept.iter().cloned());
        if !kept.is_empty() {
            self.entry.insert("args".into(), json!(kept));
        }

        let mut env = Fields::new();
        let mut unusual = 0;
        for (name, value) in object(o, "env") {
            if !withhold::is_variable(name) {
                unusual += 1;
                continue;
            }
            let shown = named_value(name, value);
            let path = format!("/env/{}", esc(name));
            let value = self.put(shown, &path, name, true);
            env.insert(name.clone(), value.into());
        }
        // Codex: a name, or `{name, source}` with the computer it is read on.
        let passed = o.get("env_vars").and_then(Value::as_array);
        for item in passed.into_iter().flatten() {
            if item["source"].as_str().is_some_and(|s| s != "local") {
                self.leave("env_vars", Some("read on another computer"));
                continue;
            }
            let name = item.as_str().or_else(|| item["name"].as_str());
            match name.filter(|name| withhold::is_bare_variable(name)) {
                Some(name) => {
                    env.entry(name)
                        .or_insert_with(|| format!("env://{name}").into());
                }
                None => unusual += 1,
            }
        }
        self.unusual(unusual, "variable");
        if !env.is_empty() {
            self.entry.insert("env".into(), env.into());
        }

        if let Some(cwd) = text(o, "cwd") {
            let label = "Working directory (absolute path)";
            let cwd = self.put(withhold::folder(cwd, paths), "/cwd", label, false);
            self.entry.insert("cwd".into(), cwd.into());
        }
        self.target = target
            .iter()
            .map(|part| {
                if part.is_empty() {
                    "…"
                } else {
                    part.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        for field in ["headers", "http_headers", "env_http_headers", "oauth"] {
            if o.contains_key(field) {
                self.leave(field, Some("for http servers"));
            }
        }
    }

    fn http(&mut self, o: &Fields, url: &str) {
        self.entry.insert("type".into(), "http".into());
        let (shown, hint) = withhold::endpoint(url);
        let label = hint.as_ref().map(|hint| format!("URL ({hint})"));
        let url = self.put(shown, "/url", label.as_deref().unwrap_or("URL"), true);
        self.target = match hint {
            Some(hint) => hint,
            None if url.is_empty() => "…".into(),
            None => url.clone(),
        };
        self.entry.insert("url".into(), url.into());

        let mut bearer = o
            .get("bearer_token_env_var")
            .and_then(Value::as_str)
            .map(bare);
        let mut headers = Fields::new();
        let mut unusual = 0;
        let written = object(o, "headers").chain(object(o, "http_headers"));
        let written = written.map(|(name, value)| {
            let text = value.as_str().unwrap_or_default();
            (name, text, named_value(name, value))
        });
        let named = object(o, "env_http_headers").map(|(name, value)| {
            let variable = value.as_str().unwrap_or_default();
            (name, "", bare(variable))
        });
        // Codex sends the variable's value when a header is in both its tables.
        for (name, text, shown) in named.chain(written) {
            if !withhold::is_header(name) {
                unusual += 1;
                continue;
            }
            if reserved_header(&name.to_ascii_lowercase()) {
                self.left_out.push(LeftOut {
                    field: format!("headers.{name}"),
                    note: Some("set by mcp-client".into()),
                });
                continue;
            }
            if headers.keys().any(|had| had.eq_ignore_ascii_case(name)) {
                continue;
            }
            if name.eq_ignore_ascii_case("authorization")
                && let Some(token) = bearer_of(text)
            {
                bearer.get_or_insert_with(|| secret_value(token));
                continue;
            }
            let path = format!("/headers/{}", esc(name));
            let value = self.put(shown, &path, name, true);
            headers.insert(name.clone(), value.into());
        }
        self.unusual(unusual, "header");

        let auth = match bearer {
            Some(token) => {
                // `auth` and an `Authorization` header cannot both be set.
                headers.retain(|name, _| !name.eq_ignore_ascii_case("authorization"));
                self.needs
                    .retain(|need| !need.path.eq_ignore_ascii_case("/headers/authorization"));
                let token = self.put(token, "/auth/token", "API key", true);
                Some(json!({"type": "bearer", "token": token}))
            }
            None => self.oauth(o),
        };
        if auth.as_ref().is_some_and(|a| a["type"] == "bearer") && o.contains_key("oauth") {
            self.leave("oauth", Some("a token is set"));
        }
        if !headers.is_empty() {
            self.entry.insert("headers".into(), headers.into());
        }
        if let Some(auth) = auth {
            self.entry.insert("auth".into(), auth);
        }
    }

    /// A client the person registered. Without one, the server is signed in
    /// to as any other, and needs nothing from here.
    fn oauth(&mut self, o: &Fields) -> Option<Value> {
        let oauth = o.get("oauth")?.as_object()?;
        let either = |a: &str, b: &str| oauth.contains_key(a) || oauth.contains_key(b);
        for key in oauth.keys() {
            if !["clientId", "client_id", "clientSecret", "client_secret"].contains(&key.as_str()) {
                self.leave(&format!("oauth.{key}"), None);
            }
        }
        if !either("clientId", "client_id") {
            return None;
        }
        let mut auth = json!({"type": "oauth"});
        // An id takes no reference, and is no secret where it is typed.
        auth["client_id"] = self
            .put(Shown::Withheld, "/auth/client_id", "OAuth client ID", false)
            .into();
        if either("clientSecret", "client_secret") {
            let label = "OAuth client secret";
            auth["client_secret"] = self
                .put(Shown::Withheld, "/auth/client_secret", label, true)
                .into();
        }
        Some(auth)
    }

    fn unusual(&mut self, count: usize, what: &str) {
        if count > 0 {
            let s = if count == 1 { "" } else { "s" };
            self.notes
                .push(format!("{count} {what}{s} left out: the name is unusual"));
        }
    }
}

/// The value of a variable or a header. An empty one under the name of a
/// secret is missing, so it is asked for.
fn named_value(name: &str, value: &Value) -> Shown {
    match value.as_str() {
        Some(text) if looks_secret_name(name) => secret_value(text),
        Some(text) => withhold::value(text),
        None => Shown::Withheld,
    }
}

/// The value of a secret: an empty one is missing.
fn secret_value(text: &str) -> Shown {
    match withhold::value(text) {
        Shown::Plain(_) => Shown::Withheld,
        shown => shown,
    }
}

/// A field that takes the bare name of a variable.
fn bare(name: &str) -> Shown {
    if withhold::is_bare_variable(name) {
        Shown::Env(name.into(), false)
    } else {
        Shown::Withheld
    }
}

/// The token of `Bearer <token>`, empty when only the word is there.
fn bearer_of(value: &str) -> Option<&str> {
    let value = value.trim();
    let (scheme, token) = value.split_once(' ').unwrap_or((value, ""));
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}
