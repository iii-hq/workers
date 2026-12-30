//! `harness::app::picture`: the picture of the app a stored call brought.
//!
//! The console asks when a call of an MCP server is on screen, by the entry
//! its result is stored in and nothing else: which server, which page and what
//! the app is told are read here. The page is read from the call's own server,
//! the browser worker draws it alone and without a network, and the picture is
//! kept with the session. It is drawn once.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::Handover;
use super::servers::{self, Stand};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::locks::SessionLocks;
use crate::types::message::AgentMessage;

pub const PICTURE_ID: &str = "harness::app::picture";
pub const PICTURE_DESC: &str = "The picture of the MCP App a finished call brought, for the page \
     that shows the call. Drawn once and kept with the session.";
pub const PICTURES_ID: &str = "harness::app::pictures";
pub const PICTURES_DESC: &str = "The kept pictures of a session's MCP Apps, by the transcript \
     entry of each call's result. Draws nothing.";
/// `{ <entry id>: AppPicture }` of each session.
pub const SCOPE: &str = "harness_app_pictures";

/// The width an app is laid out in, and its window's height; a picture is as
/// tall as the app, up to [`MOST_HEIGHT`].
const WIDTH: u32 = 760;
const HEIGHT: u32 = 200;
const MOST_HEIGHT: u32 = 2_000;
const SCALE: u32 = 2;
const PAGE_MS: u64 = 20_000;
/// The browser worker's queue, a Chromium's start and the page's own time.
const DRAW_MS: u64 = 150_000;
const READ_MS: u64 = 20_000;
/// New pictures of one session in an hour, failed ones too.
const MOST_IN_AN_HOUR: usize = 20;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// A picture's bytes as base64: 2 MiB of WebP.
const MOST_DATA: usize = 2 * 1024 * 1024 / 3 * 4;
/// Addresses told to the person.
const MOST_ADDRESSES: usize = 5;
const MOST_ADDRESS_CHARS: usize = 80;

/// Whether anything of the page can be seen.
const SHOWS: &str = "!!document.body && (document.body.innerText.trim() !== '' || \
     !!document.querySelector('img,svg,canvas,video,input,button,select,textarea,hr,meter,progress'))";

/// One picture of a session is drawn at a time.
static DRAWING: LazyLock<SessionLocks> = LazyLock::new(SessionLocks::new);

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AppPictureRequest {
    pub session_id: String,
    /// The transcript entry of the call's result.
    pub entry_id: String,
    /// The person's theme now. A picture keeps the one it was drawn in.
    #[serde(default)]
    pub dark: bool,
    /// Draw again where there was no picture the last time.
    #[serde(default)]
    pub again: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AppPicturesRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AppPicturesResponse {
    pub pictures: BTreeMap<String, AppPicture>,
}

/// Why there is no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoPicture {
    /// The app loads from addresses outside, and none is let through.
    NeedsInternet,
    /// The server, or the app's page, couldn't be read.
    Unread,
    /// No browser worker, or none that draws apps.
    NoBrowser,
    /// Whether there is one, or whether the call brought an app, couldn't be
    /// asked. Not kept.
    NoAnswer,
    /// No Chromium to draw with.
    NoChromium,
    /// Chromium has no sandbox on this machine.
    NoSandbox,
    TooBig,
    TooSlow,
    /// This session had its pictures for the hour. Not kept.
    TooMany,
    /// The app went to another page.
    LeftItsPage,
    /// The app drew nothing.
    Empty,
    /// The app drew nothing from what is left of a call that a hook changed,
    /// or failed on.
    Withheld,
    /// Another server stands behind the name the person knows, and they have
    /// not answered for it yet (`changed`). Not kept.
    ServerChanged,
    /// Anything else that went wrong while it was drawn.
    Failed,
}

/// What the person is asked about a server that is another one now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// Goes back with a yes, to `harness::app::choose`.
    pub identity: String,
    /// The app's page was read, so it is known what it loads from
    /// (`left_out`, empty for nothing). Without that nobody can say yes.
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Drawn {
    /// Read with `session::get-attachment`.
    pub attachment_id: String,
    /// In CSS pixels.
    pub width: u32,
    pub height: u32,
    /// The app goes on below the picture.
    pub cut: bool,
    /// Drawn without what a hook changed or didn't clear.
    pub reduced: bool,
    /// The app never asked for its call, so it may show nothing of it.
    #[serde(default)]
    pub unasked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AppPicture {
    /// The MCP server's name in this installation's settings.
    pub server: String,
    /// Where the server's functions are.
    #[serde(default)]
    pub namespace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Drawn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Changed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<NoPicture>,
    /// Addresses the app didn't get, as it wrote them. At most five.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// Epoch ms.
    pub at: i64,
}

/// `null` when the call brought no app, or the person doesn't want to see the
/// server's.
pub type AppPictureResponse = Option<AppPicture>;

type Pictures = BTreeMap<String, AppPicture>;

/// A call's app: whose it is, and where its page is read.
#[derive(Debug, PartialEq)]
struct App {
    server: String,
    uri: String,
}

/// The app of `function_id`, by what it is registered with. Only a tool of an
/// MCP server has one, and its page is read from that server alone.
fn app_of(function_id: &str, registered: &Value) -> Option<App> {
    let metadata = &registered["metadata"];
    let server = metadata["mcp"]["server"].as_str()?;
    let uri = metadata["ui"]["resourceUri"].as_str()?;
    let its_own = function_id
        .strip_prefix("mcp::")
        .and_then(|rest| rest.strip_prefix(server))
        .is_some_and(|rest| rest.starts_with("::"));
    (its_own && metadata["ui_read"] == json!(read_id(server)) && uri.starts_with("ui://")).then(
        || App {
            server: server.to_string(),
            uri: uri.to_string(),
        },
    )
}

/// The server in the name of a tool, `mcp::<server>::<tool>`.
fn server_in(function_id: &str) -> Option<&str> {
    let (server, _) = function_id.strip_prefix("mcp::")?.split_once("::")?;
    (!server.is_empty()).then_some(server)
}

fn read_id(server: &str) -> String {
    format!("mcp::{server}::ui::read")
}

/// The addresses a page says it loads from (`_meta.ui.csp`).
fn wants(page: &Value) -> Vec<String> {
    let csp = &page["_meta"]["ui"]["csp"];
    let named = [
        "resourceDomains",
        "connectDomains",
        "frameDomains",
        "baseUriDomains",
    ]
    .iter()
    .filter_map(|kind| csp[kind].as_array())
    .flatten()
    .filter_map(Value::as_str);
    shortened(named)
}

/// Addresses as the person is told them: each once, short, and few.
fn shortened<'a>(addresses: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut told: Vec<String> = Vec::new();
    for address in addresses {
        let plain: String = address
            .chars()
            .filter(|c| !c.is_control() && !c.is_whitespace())
            .take(MOST_ADDRESS_CHARS)
            .collect();
        if !plain.is_empty() && !told.contains(&plain) {
            told.push(plain);
        }
        if told.len() == MOST_ADDRESSES {
            break;
        }
    }
    told
}

/// The reason in an error of the browser worker, by its code.
fn reason(error: &str) -> NoPicture {
    let has = |code: &str| error.contains(&format!("{code}:"));
    if has("no_sandbox") {
        NoPicture::NoSandbox
    } else if has("chromium_missing") {
        NoPicture::NoChromium
    } else if has("too_big") || has("too_much_memory") || has("no_memory") {
        NoPicture::TooBig
    } else if has("timeout") || has("busy") || error.contains("timed out") {
        NoPicture::TooSlow
    } else if has("left") {
        NoPicture::LeftItsPage
    } else if error.contains("not found") || error.contains("not_found") {
        NoPicture::NoBrowser
    } else {
        NoPicture::Failed
    }
}

/// What it means that the registry didn't describe `render-html`: only its own
/// word for that says that there is none.
fn no_browser(error: &str) -> NoPicture {
    match is_not_found(error) {
        true => NoPicture::NoBrowser,
        false => NoPicture::NoAnswer,
    }
}

/// The registry's own word for a function that isn't registered.
fn is_not_found(error: &str) -> bool {
    error.to_ascii_lowercase().contains("not_found")
}

/// Whether the browser worker's `render-html` knows `app` and `sandboxed`. One
/// from before them would leave both out without a word, and draw a stranger's
/// page wherever its Chromium has no sandbox.
fn draws_apps(registered: &Value) -> bool {
    let takes = crate::clients::engine::parameters_of(registered);
    ["app", "sandboxed"]
        .iter()
        .all(|field| takes.is_some_and(|schema| schema["properties"][field].is_object()))
}

/// What `browser::render-html` is asked for.
fn asked(html: &str, given: &Handover, dark: bool) -> Value {
    let mut app = json!({ "result": given.result });
    if let Some(input) = given.input.as_ref().filter(|input| input.is_object()) {
        app["arguments"] = input.clone();
    }
    json!({
        "html": html,
        "width": WIDTH,
        "height": HEIGHT,
        "scale": SCALE,
        // As tall as the app, but no taller than the window it is cut to.
        "clip": { "x": 0, "y": 0, "w": WIDTH, "h": MOST_HEIGHT },
        "format": "webp",
        "dark": dark,
        "measure": SHOWS,
        "timeout_ms": PAGE_MS,
        // A chart in a canvas is drawn after the document stood still.
        "wait_ms": 400,
        "app": app,
        // `app` implies it today. The demand stands in the call itself.
        "sandboxed": true,
    })
}

pub(super) async fn call(
    deps: &Deps,
    function_id: &str,
    payload: Value,
    ms: u64,
) -> Result<Value, String> {
    let request = CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(ms),
    };
    deps.iii.call(request).await.map_err(|e| e.to_string())
}

/// What is kept for a session, as it was written. An entry this harness can't
/// read, such as one of a newer harness, reads as none, and it stays there: it
/// is replaced only when its own call is drawn again.
#[derive(Debug, Default)]
struct Kept(Map<String, Value>);

impl Kept {
    fn read(value: Value) -> Result<Self, HarnessError> {
        match value {
            Value::Null => Ok(Self::default()),
            Value::Object(entries) => Ok(Self(entries)),
            _ => Err(HarnessError::State(
                "the kept app pictures of this session don't read".into(),
            )),
        }
    }

    fn get(&self, entry_id: &str) -> Option<AppPicture> {
        AppPicture::deserialize(self.0.get(entry_id)?).ok()
    }

    fn all(&self) -> Pictures {
        let entries = self.0.keys();
        entries
            .filter_map(|id| Some((id.clone(), self.get(id)?)))
            .collect()
    }

    /// How many were drawn, or tried, after `then`.
    fn since(&self, then: i64) -> usize {
        let at = self.0.values().filter_map(|entry| entry["at"].as_i64());
        at.filter(|at| *at > then).count()
    }

    /// The whole of it with this one.
    fn with(mut self, entry_id: String, picture: &AppPicture) -> Result<Value, HarnessError> {
        let picture = serde_json::to_value(picture)
            .map_err(|e| HarnessError::State(format!("app picture serializes: {e}")))?;
        self.0.insert(entry_id, picture);
        Ok(Value::Object(self.0))
    }
}

async fn kept(deps: &Deps, session_id: &str, ms: u64) -> Result<Kept, HarnessError> {
    Kept::read(crate::state::state_get(&deps.iii, SCOPE, session_id, ms).await?)
}

pub async fn pictures(
    deps: &Deps,
    request: AppPicturesRequest,
) -> Result<AppPicturesResponse, HarnessError> {
    let ms = deps.cfg().await.session_timeout_ms;
    let mut pictures = kept(deps, &request.session_id, ms).await?.all();
    // A picture that was drawn stays. Where there is none, a server whose apps
    // the person doesn't want has no line about it either.
    if pictures.values().any(|kept| kept.picture.is_none()) {
        let known = servers::known(deps, ms).await?;
        pictures.retain(|_, kept| {
            kept.picture.is_some() || !known.hides(&kept.namespace, &kept.server)
        });
    }
    Ok(AppPicturesResponse { pictures })
}

pub async fn picture(
    deps: &Deps,
    request: AppPictureRequest,
) -> Result<AppPictureResponse, HarnessError> {
    let ms = deps.cfg().await.session_timeout_ms;
    let _alone = DRAWING.guard(&request.session_id).await;
    let pictures = kept(deps, &request.session_id, ms).await?;
    if let Some(kept) = pictures.get(&request.entry_id)
        && (kept.picture.is_some() || !request.again)
    {
        let hidden = kept.picture.is_none()
            && servers::known(deps, ms)
                .await?
                .hides(&kept.namespace, &kept.server);
        return Ok((!hidden).then(|| kept.clone()));
    }

    let entries = deps
        .session()
        .await
        .messages(&request.session_id, false)
        .await?;
    let Some(call_of) = super::stored_call(&entries, &request.entry_id) else {
        return Ok(None);
    };
    let Some(given) = super::handover(&entries, &request.entry_id) else {
        return Ok(None);
    };
    if !call_of.function_id.starts_with("mcp::") {
        return Ok(None);
    }
    let registered = call(
        deps,
        "engine::functions::info",
        json!({ "function_id": call_of.function_id, "namespace": call_of.namespace }),
        READ_MS,
    )
    .await;
    let registered = match registered {
        Ok(registered) => registered,
        // The server is gone, and with it whether the call brought an app.
        Err(error) if is_not_found(&error) => return Ok(None),
        Err(error) => {
            tracing::warn!(function_id = %call_of.function_id, %error, "whether a call brought an app was not answered");
            let Some(server) = server_in(&call_of.function_id) else {
                return Ok(None);
            };
            if servers::known(deps, ms)
                .await?
                .hides(&call_of.namespace, server)
            {
                return Ok(None);
            }
            return Ok(Some(AppPicture {
                server: server.to_string(),
                namespace: call_of.namespace,
                picture: None,
                changed: None,
                reason: Some(NoPicture::NoAnswer),
                left_out: Vec::new(),
                at: AgentMessage::now_ms(),
            }));
        }
    };
    let Some(app) = app_of(&call_of.function_id, &registered) else {
        return Ok(None);
    };

    let identity = servers::identity(deps, &call_of.namespace, &app.server).await;
    let identity = identity.as_deref();
    let stand = servers::stand(deps, &call_of.namespace, &app.server, identity, ms).await?;
    if stand == Stand::Hidden {
        return Ok(None);
    }

    let now = AgentMessage::now_ms();
    let lately = pictures.since(now - HOUR_MS);
    let mut answer = AppPicture {
        server: app.server.clone(),
        namespace: call_of.namespace.clone(),
        picture: None,
        changed: None,
        reason: None,
        left_out: Vec::new(),
        at: now,
    };
    if let (Stand::Changed, Some(identity)) = (stand, identity) {
        let page = read(deps, &app, &call_of.namespace, identity).await;
        answer.reason = Some(NoPicture::ServerChanged);
        answer.changed = Some(Changed {
            identity: identity.to_string(),
            read: page.is_ok(),
        });
        answer.left_out = page.map(|(_, wants)| wants).unwrap_or_default();
        return Ok(Some(answer));
    }
    if lately >= MOST_IN_AN_HOUR {
        answer.reason = Some(NoPicture::TooMany);
        return Ok(Some(answer));
    }
    let drawn = if let (Stand::Shows, Some(identity)) = (stand, identity) {
        draw(
            deps,
            &request,
            &app,
            (&call_of.namespace, identity),
            &given,
            &mut answer.left_out,
        )
        .await
    } else {
        tracing::warn!(server = %app.server, "mcp-client doesn't say which server this is");
        Err(NoPicture::Unread)
    };
    match drawn {
        Ok(drawn) => answer.picture = Some(drawn),
        Err(why) => answer.reason = Some(why),
    }
    if answer.reason == Some(NoPicture::NoAnswer) {
        return Ok(Some(answer));
    }
    let value = pictures.with(request.entry_id, &answer)?;
    crate::state::state_set(&deps.iii, SCOPE, &request.session_id, value, ms).await?;
    Ok(Some(answer))
}

/// The app's page and the addresses it says it loads from, read from its own
/// server and from no other: `identity` is the one that was judged.
async fn read(
    deps: &Deps,
    app: &App,
    namespace: &str,
    identity: &str,
) -> Result<(String, Vec<String>), NoPicture> {
    let read = CallRequest {
        function_id: read_id(&app.server),
        payload: json!({ "uri": app.uri, "identity": identity }),
        action: None,
        timeout_ms: Some(READ_MS),
    };
    let mut page = deps
        .iii
        .call(iii_sdk::protocol::CallRequestWithMetadata::from(read).namespace(namespace))
        .await
        .map_err(|error| {
            tracing::warn!(server = %app.server, %error, "an app's page was not read");
            NoPicture::Unread
        })?;
    let addresses = wants(&page);
    match page["text"].take() {
        Value::String(html) => Ok((html, addresses)),
        _ => Err(NoPicture::Unread),
    }
}

async fn draw(
    deps: &Deps,
    request: &AppPictureRequest,
    app: &App,
    (namespace, identity): (&str, &str),
    given: &Handover,
    left_out: &mut Vec<String>,
) -> Result<Drawn, NoPicture> {
    let html;
    (html, *left_out) = read(deps, app, namespace, identity).await?;
    if !left_out.is_empty() {
        return Err(NoPicture::NeedsInternet);
    }

    let browser = call(
        deps,
        "engine::functions::info",
        json!({ "function_id": "browser::render-html" }),
        READ_MS,
    )
    .await
    .map_err(|error| {
        tracing::warn!(%error, "the browser worker's render-html was not found");
        no_browser(&error)
    })?;
    if !draws_apps(&browser) {
        return Err(NoPicture::NoBrowser);
    }

    let drawn = call(
        deps,
        "browser::render-html",
        asked(&html, given, request.dark),
        DRAW_MS,
    )
    .await
    .map_err(|error| {
        tracing::warn!(server = %app.server, %error, "an app was not drawn");
        reason(&error)
    })?;
    let errors = drawn["errors"].as_array().cloned().unwrap_or_default();
    *left_out = shortened(
        errors
            .iter()
            .filter(|error| error["kind"] == "refused")
            .filter_map(|error| error["text"].as_str()),
    );
    let threw = errors.iter().any(|error| error["kind"] == "script");
    let shows = drawn["measured"] == true;
    if given.reduced && (threw || !shows) {
        return Err(NoPicture::Withheld);
    }
    if !shows {
        return Err(NoPicture::Empty);
    }
    if drawn["data"]
        .as_str()
        .is_none_or(|data| data.len() > MOST_DATA)
    {
        return Err(NoPicture::TooBig);
    }
    let side = |name: &str| drawn[name].as_u64().unwrap_or_default() as u32 / SCALE;
    let stored = call(
        deps,
        "session::put-attachment",
        json!({
            "session_id": request.session_id,
            "name": "app-picture.webp",
            "mime": drawn["mime"],
            "data": drawn["data"],
        }),
        READ_MS,
    )
    .await
    .map_err(|error| {
        tracing::warn!(%error, "an app's picture was not kept");
        NoPicture::Failed
    })?;
    Ok(Drawn {
        attachment_id: stored["attachment"]["attachment_id"]
            .as_str()
            .ok_or(NoPicture::Failed)?
            .to_string(),
        width: side("width"),
        height: side("height"),
        cut: drawn["page"]["height"].as_u64().unwrap_or_default() > u64::from(MOST_HEIGHT),
        reduced: given.reduced,
        unasked: errors.iter().any(|error| error["kind"] == "app"),
    })
}

/// A deleted session's. Its attachments go with session-manager.
pub async fn forget(deps: &Deps, session_id: &str, ms: u64) -> Result<(), HarnessError> {
    // The delete is a compare-and-set write: an absent key would get a null row.
    if crate::state::state_get(&deps.iii, SCOPE, session_id, ms)
        .await?
        .is_null()
    {
        return Ok(());
    }
    crate::state::state_delete(&deps.iii, SCOPE, session_id, ms).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registered(server: &str, uri: &str, read: &str) -> Value {
        json!({ "metadata": { "mcp": { "server": server, "tool": "beds" },
            "ui": { "resourceUri": uri }, "ui_read": read } })
    }

    #[test]
    fn an_entry_of_a_newer_harness_stays_as_it_is() {
        let ours =
            json!({ "server": "garden", "namespace": "default", "reason": "too_slow", "at": 50 });
        let newer = json!({ "server": "shed", "reason": "of_tomorrow", "more": [1], "at": 60 });
        let kept = || Kept::read(json!({ "ours": ours, "newer": newer })).unwrap();
        assert!(kept().get("newer").is_none());
        assert_eq!(kept().all().keys().collect::<Vec<_>>(), ["ours"]);
        // It was drawn in this hour all the same.
        assert_eq!((kept().since(40), kept().since(50)), (2, 1));

        let drawn = kept().get("ours").unwrap();
        let written = kept().with("next".into(), &drawn).unwrap();
        assert_eq!(written["newer"], newer);
        assert_eq!(written.as_object().unwrap().len(), 3);

        assert!(Kept::read(Value::Null).unwrap().0.is_empty());
        for odd in [json!([]), json!("x"), json!(7)] {
            assert!(Kept::read(odd).is_err());
        }
    }

    #[test]
    fn only_a_servers_own_tool_brings_its_app() {
        let own = registered("garden", "ui://garden/beds.html", "mcp::garden::ui::read");
        let app = app_of("mcp::garden::beds", &own).unwrap();
        assert_eq!(
            (app.server.as_str(), app.uri.as_str()),
            ("garden", "ui://garden/beds.html")
        );
        for (function, registered) in [
            ("shell::exec", own.clone()),
            ("mcp::gardener::beds", own.clone()),
            (
                "mcp::garden::beds",
                registered("garden", "ui://garden/beds.html", "shell::exec"),
            ),
            (
                "mcp::garden::beds",
                registered("garden", "https://acme.test/", "mcp::garden::ui::read"),
            ),
            (
                "mcp::garden::beds",
                json!({ "metadata": { "mcp": { "server": "garden" } } }),
            ),
            ("mcp::garden::beds", Value::Null),
        ] {
            assert_eq!(
                app_of(function, &registered),
                None,
                "{function} {registered}"
            );
        }
    }

    #[test]
    fn the_addresses_a_page_names_are_told_short_and_once() {
        let page = json!({ "_meta": { "ui": { "csp": {
            "resourceDomains": ["https://cdn.example.com", "https://cdn.example.com", "a\nb"],
            "connectDomains": ["https://api.example.com", 3],
            "frameDomains": [format!("https://{}", "x".repeat(500))],
        } } } });
        let told = wants(&page);
        assert_eq!(
            told[..3],
            ["https://cdn.example.com", "ab", "https://api.example.com"]
        );
        assert_eq!(told[3].chars().count(), MOST_ADDRESS_CHARS);
        assert!(
            wants(&json!({ "_meta": { "ui": { "csp": { "resourceDomains": [] } } } })).is_empty()
        );
        assert!(wants(&json!({})).is_empty());
    }

    #[test]
    fn each_refusal_has_its_reason() {
        for (error, why) in [
            (
                "handler error: no_sandbox: this page is only drawn",
                NoPicture::NoSandbox,
            ),
            ("chromium_missing: no Chromium", NoPicture::NoChromium),
            ("too_big: the picture", NoPicture::TooBig),
            ("too_much_memory: the page took", NoPicture::TooBig),
            ("timeout: the page wasn't drawn", NoPicture::TooSlow),
            ("busy: other pages", NoPicture::TooSlow),
            ("left: the page went to about:blank", NoPicture::LeftItsPage),
            (
                "function not found: browser::render-html",
                NoPicture::NoBrowser,
            ),
            ("crashed: the page's process ended", NoPicture::Failed),
        ] {
            assert_eq!(reason(error), why, "{error}");
        }
    }

    #[test]
    fn a_registry_that_gives_no_answer_is_no_missing_browser() {
        let gone = "remote error (NOT_FOUND): Function 'browser::render-html' is not registered.";
        assert_eq!(no_browser(gone), NoPicture::NoBrowser);
        for silent in [
            "remote error (timeout): no answer in 10 s",
            "connection lost",
            "",
        ] {
            assert_eq!(no_browser(silent), NoPicture::NoAnswer, "{silent}");
        }
    }

    // Prevents: a registry that gives no answer reads as a call without an app.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_nobody_could_look_up_says_so_and_is_asked_again() {
        use crate::side_chat::tests::{Fake, MAIN};
        let tool = "mcp::garden::beds";
        let fake = Fake::with_conversation().await;
        let result = json!({ "entry_id": "e_r1", "message": { "role": "function_result",
            "function_call_id": "c", "function_id": tool, "is_error": false, "timestamp": 2,
            "content": [{ "type": "text", "text": "Three beds" }], "details": {} } });
        {
            let mut data = fake.data.lock().unwrap();
            data.entries.get_mut(MAIN).unwrap().push(result);
            data.functions = [(tool.to_string(), Value::Null)].into();
        }
        let ask = || {
            let request = json!({ "session_id": MAIN, "entry_id": "e_r1" });
            picture(&fake.deps, serde_json::from_value(request).unwrap())
        };
        let silent = ask().await.unwrap().expect("a line that says why");
        assert_eq!(silent.reason, Some(NoPicture::NoAnswer));
        assert_eq!(silent.server, "garden");
        let kept = (SCOPE.to_string(), MAIN.to_string());
        assert!(!fake.data.lock().unwrap().state.contains_key(&kept));

        // Registered without an app: nothing to say.
        let plain = [(tool.to_string(), json!({}))].into();
        fake.data.lock().unwrap().functions = plain;
        assert!(ask().await.unwrap().is_none());

        // And of a server whose apps the person doesn't want there is no line.
        {
            let mut data = fake.data.lock().unwrap();
            data.functions = [(tool.to_string(), Value::Null)].into();
            let row = (servers::SCOPE.to_string(), "all".to_string());
            data.state.insert(row, json!({ "none_shows": true }));
        }
        assert!(ask().await.unwrap().is_none());
    }

    #[test]
    fn a_tools_name_says_its_server() {
        assert_eq!(server_in("mcp::garden::beds"), Some("garden"));
        for odd in ["mcp::garden", "mcp::::beds", "shell::exec"] {
            assert_eq!(server_in(odd), None, "{odd}");
        }
    }

    #[test]
    fn an_older_browser_worker_never_gets_an_app() {
        let takes = |properties: Value| json!({ "request_format": { "properties": properties } });
        assert!(draws_apps(&takes(json!({
            "html": { "type": "string" }, "app": { "anyOf": [] },
            "sandboxed": { "type": ["boolean", "null"] },
        }))));
        for older in [
            takes(json!({ "html": { "type": "string" } })),
            takes(json!({ "html": {}, "app": {} })),
            json!({ "request_format": null }),
            Value::Null,
        ] {
            assert!(!draws_apps(&older), "{older}");
        }
    }

    #[test]
    fn a_call_without_its_input_says_so_by_leaving_it_out() {
        let given = |input| Handover {
            input,
            result: json!({ "content": [] }),
            reduced: false,
        };
        let whole = asked("<p>", &given(Some(json!({ "bed": 3 }))), true);
        assert_eq!(whole["app"]["arguments"], json!({ "bed": 3 }));
        assert_eq!(whole["dark"], true);
        for input in [None, Some(json!("text"))] {
            let without = asked("<p>", &given(input), false);
            assert!(without["app"].get("arguments").is_none(), "{without}");
            assert_eq!(without["sandboxed"], true);
        }
    }
}
