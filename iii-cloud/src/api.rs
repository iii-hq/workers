//! `iii-cloud::api` (spec §11): any iii cloud route, as the person. `api` reads
//! (GET); `api::write` changes (POST, PUT, PATCH, DELETE) and is the page's own,
//! denied to agents (owner decision, 26/11).

use std::sync::Arc;

use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::types::*;

/// Relative to `/api/v1`: starts with `/`, no `..`, `//` or scheme.
pub fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains("//")
        && !path.contains("://")
        && !path.contains('\\')
        && !path.split(['/', '?', '#']).any(|seg| seg == "..")
        && !path.contains(['?', '#'])
        // An address is read without its tabs and line breaks: `.<tab>.` would be `..`.
        && !path.contains(char::is_control)
        // Percent-encoded dots, slashes and backslashes are how `..` gets past a plain check.
        && !["%2e", "%2f", "%5c", "%00"]
            .iter()
            .any(|e| path.to_lowercase().contains(e))
}

/// The parts of the route a path reaches, however it is written: read as an address is, then without its escapes (an
/// escape's own too), its capitals and what is empty.
fn route(path: &str) -> Vec<String> {
    let read = reqwest::Url::parse(&format!("https://iii.invalid{path}"));
    let mut path = read.map_or_else(|_| path.to_string(), |url| url.path().to_string());
    loop {
        let plain = crate::redact::unescaped(&path);
        if plain == path {
            break;
        }
        path = plain;
    }
    path.to_lowercase()
        .split('/')
        .map(|part| {
            part.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .filter(|part| !part.is_empty())
        .collect()
}

/// What only a person opens, and why: what a resource holds is people's data, and the link to a copy of all of it works
/// for whoever has it. What a resource is made of (its tables and their columns, its topics and how many wait) is open.
/// A read of the data that iii cloud adds later is closed until it is named here.
fn persons_data(path: &str) -> Option<&'static str> {
    let route = route(path);
    let route: Vec<&str> = route.iter().map(String::as_str).collect();
    (0..route.len()).find_map(|at| match route[at..] {
        ["resources", _, "exports", _, "download", ..] => Some(
            "A person downloads this export on the iii cloud screen: its link opens all of the data to whoever has it.",
        ),
        ["resources", _, "data", "session" | "tables" | "table" | "topics" | "topic"] => None,
        ["resources", _, "data", _, ..] => Some(
            "What a resource holds is people's data: a person opens it on the iii cloud screen. Its tables (/data/tables, /data/table) and topics (/data/topics, /data/topic) can be read without it.",
        ),
        _ => None,
    })
}

/// An environment's variables, or its configuration, its versions too.
fn is_settings(path: &str) -> bool {
    let route = route(path);
    route.iter().any(|p| p == "variables" || p == "config")
}

/// Every text of an answer without the signature of the links in it.
fn without_signatures(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Some(hidden) = crate::redact::redact_signatures(text) {
                *text = hidden;
            }
        }
        Value::Array(all) => all.iter_mut().for_each(without_signatures),
        Value::Object(all) => all.values_mut().for_each(without_signatures),
        _ => {}
    }
}

/// A write of a secret variable goes through the page, never through `api`.
pub fn refuses_secret(method: HttpMethod, path: &str, body: Option<&Value>) -> bool {
    // A resource's temporary credential is a Postgres URL with its password
    // (cloud-v1.yaml:5809-5834): refused for every method.
    let route = route(path);
    let has = |part: &str| route.iter().any(|p| p == part);
    has("temporary-credential")
        || (!matches!(method, HttpMethod::Get | HttpMethod::Delete)
            && has("variables")
            && body.and_then(|b| b.get("type")).and_then(Value::as_str) == Some("secret"))
}

fn verb(m: HttpMethod) -> reqwest::Method {
    match m {
        HttpMethod::Get => reqwest::Method::GET,
        HttpMethod::Post => reqwest::Method::POST,
        HttpMethod::Put => reqwest::Method::PUT,
        HttpMethod::Patch => reqwest::Method::PATCH,
        HttpMethod::Delete => reqwest::Method::DELETE,
    }
}

/// `iii-cloud::api`: reads only, and never people's data. A change goes through the page, and so does that.
pub async fn api(ctx: &Arc<Ctx>, mut request: ApiRequest) -> Res<ApiResponse> {
    if request.method != HttpMethod::Get {
        return Err(CloudError::new(
            "PERSON_ONLY",
            "iii-cloud::api only reads (GET). Changes to iii cloud (deploys, variables, settings) are the person's: ask them to make it on the iii cloud page.",
        ));
    }
    if let Some(why) = persons_data(&request.path) {
        return Err(CloudError::new("PERSONS_DATA", why));
    }
    let settings = is_settings(&request.path);
    let route = route(&request.path);
    let log = crate::agent_log::is_log(&route);
    let closed = (settings || log) && !crate::settings::are_open(ctx).await;
    let search = match log && closed {
        true => crate::agent_log::search(&route, &mut request.query)?,
        false => None,
    };
    let mut answer = write(ctx, request).await?;
    if closed {
        let (body, search) = (&mut answer.body, search.as_deref());
        answer.hidden = match settings {
            true => Some(crate::settings::hide(body)),
            // iii cloud's own words on what it refuses are no log.
            false if !(200..300).contains(&answer.status) => None,
            false => Box::pin(crate::agent_log::page(ctx, &route, body, search)).await?,
        };
    }
    // Whatever route it came from: a signed link is enough by itself.
    without_signatures(&mut answer.body);
    Ok(answer)
}

/// A filter's value, as it goes in the address.
pub(crate) fn plain(value: Value) -> String {
    match value {
        Value::String(text) => text,
        value => value.to_string(),
    }
}

/// `iii-cloud::api::write`: the page's call, any method. Denied to agents.
pub async fn write(ctx: &Arc<Ctx>, request: ApiRequest) -> Res<ApiResponse> {
    if !valid_path(&request.path) {
        return Err(CloudError::invalid(
            "path must start with / and have no .., //, scheme or query",
        ));
    }
    if refuses_secret(request.method, &request.path, request.body.as_ref()) {
        return Err(CloudError::new(
            "SECRET_VIA_API",
            "Secret values go through the page, not through the agent.",
        ));
    }
    let query = match request.query {
        Some(Value::Object(map)) => map.into_iter().map(|(k, v)| (k, plain(v))).collect(),
        Some(Value::Null) | None => vec![],
        Some(_) => return Err(CloudError::invalid("query must be an object")),
    };
    let changed_env = matches!(request.method, HttpMethod::Put | HttpMethod::Delete)
        .then(|| variable_env(&request.path))
        .flatten()
        .map(str::to_owned);
    let answer = ctx
        .raw(&Req {
            verb: Some(verb(request.method)),
            path: request.path,
            query,
            body: request.body,
            if_match: request.if_match,
            idempotency_key: request.idempotency_key,
        })
        .await;
    // A variable the page set or deleted changes iii cloud's plan: the checks before it are of another one. A write
    // whose outcome is unknown (lost answer, a failing cloud) may have landed too; only a definite refusal marks nothing.
    if let Some(env) = changed_env {
        let may_have_landed = match &answer {
            Ok((status, _)) => (200..300).contains(status) || *status >= 500,
            Err(e) => crate::secret::write_may_have_landed(e),
        };
        if may_have_landed {
            crate::secret::mark_values_saved(ctx, &env);
        }
    }
    let (status, body) = answer?;
    Ok(ApiResponse {
        status,
        body,
        hidden: None,
    })
}

/// The environment of `/teams/{team}/environments/{env}/variables/{name}`, the route of one variable.
fn variable_env(path: &str) -> Option<&str> {
    match path.split('/').collect::<Vec<_>>()[..] {
        ["", "teams", _, "environments", env, "variables", name]
            if !env.is_empty() && !name.is_empty() =>
        {
            Some(env)
        }
        _ => None,
    }
}
