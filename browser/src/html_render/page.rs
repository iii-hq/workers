//! One document drawn in a sealed browser.

use std::collections::HashSet;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::FutureExt as _;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::Rendered;
use super::sealed::Sealed;
use crate::functions::render_html::{
    Job, MAX_DATA_BYTES, MAX_ERRORS, MAX_MEASURED_BYTES, PageError, PageErrorKind, PageErrors,
    PageSize, PictureFormat, QUALITY, picture_size,
};
use crate::scrapling::cdp::{CdpError, CdpEvent, CdpSession};

/// The one address the page has. `.invalid` is reserved (RFC 6761): nothing
/// on any network has this name, and the document is given to Chromium before
/// it looks.
const PAGE_URL: &str = "https://render-html.invalid/";

/// What the page may do, the same as in the iii app's sealed page:
/// `media.sealed` in `packages/native-ui/catalog.json`, which a test compares
/// with this. In a header, since a `<meta>` can't say `sandbox`.
const POLICY: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; \
     style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; \
     worker-src blob:; form-action 'none'; base-uri 'none'; sandbox allow-scripts";

/// Runs in every frame before the page's own scripts. The browser already
/// keeps a peer connection from going anywhere.
const NO_PEERS: &str = "delete globalThis.RTCPeerConnection; \
     delete globalThis.webkitRTCPeerConnection;";

const READY: &str = include_str!("ready.js");
const SETTLE: &str = include_str!("settle.js");
/// Stands in for the chat around an MCP App.
const APP: &str = include_str!("app.js");
/// Where the page's own world keeps the promise that the app has its result.
const APP_HAS_IT: &str = "__iiiAppHasItsResult";
/// How long a loaded app may take to ask for its call. One that never asks is
/// drawn as it is.
const APP_PATIENCE: Duration = Duration::from_secs(3);
const QUIET: &str = include_str!("quiet.js");
/// An app that has its result is drawn when nothing changed in it for this
/// long, or once it had the longer time.
const APP_STILL: Duration = Duration::from_millis(200);
const APP_DRAWS: Duration = Duration::from_secs(3);
/// How long a page may still be loading, or its fonts and pictures be on
/// their way, before it is drawn as it is. All of it is in the document.
const PATIENCE: Duration = Duration::from_secs(10);

/// What `measure` found, as JSON; more than the bound is not sent.
const AS_JSON: &str = "(it, most) => { const text = JSON.stringify(it) ?? 'null'; \
     return new TextEncoder().encode(text).length > most ? null : text }";

/// How the error of a command that Chromium refused starts, and how long the
/// event that says why (the page went elsewhere, or crashed) may take.
const REFUSED: &str = "failed: drawing the page: ";
const GRACE: Duration = Duration::from_secs(1);
/// What Chromium says of a document that is gone while something is asked of
/// it. One that a `javascript:` address replaced goes without an event.
const GONE: [&str; 2] = [
    "Execution context was destroyed",
    "Cannot find context with specified id",
];
/// How much of a picture's base64 is read for its size.
const HEAD_CHARS: usize = 64 * 1024;
/// Name of the world the worker's scripts run in.
const WORLD: &str = "render-html";
/// A page can say things faster than they are read.
const MAX_LATE_EVENTS: usize = 4_096;

/// The page's life as its events tell it.
#[derive(Clone, Copy, PartialEq)]
enum Life {
    Waiting,
    /// The document is there; its scripts may be running.
    Arrived,
}

pub(super) async fn draw(browser: &Sealed, context: &str, job: &Job) -> Result<Rendered, String> {
    let target = browser
        .call(
            "Target.createTarget",
            json!({ "url": "about:blank", "browserContextId": context, "newWindow": true }),
        )
        .await
        .map_err(failed)?;
    let target = target["targetId"]
        .as_str()
        .ok_or("failed: Chromium opened no page")?;
    // Before there is a session: a worker of the page's has its own.
    let mut events = browser.events();
    let session = browser.attach(target).await.map_err(failed)?;
    let mut page = Page {
        browser,
        session: &session,
        workers: HashSet::new(),
        job,
        main_frame: target,
        served: false,
        own_world: None,
        errors: PageErrors::default(),
        life: watch::Sender::new(Life::Waiting),
    };
    let life = page.life.subscribe();
    let work = work(browser, context, target, &session, job, life);
    tokio::pin!(work);
    let drawn = loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => page.hear(event)?,
                // Every command got its answer before this: the one the page
                // waited for may know why Chromium went.
                Err(_) => return Err((&mut work)
                    .now_or_never()
                    .and_then(Result::err)
                    .unwrap_or_else(|| failed(CdpError::Closed))),
            },
            drawn = &mut work => break drawn,
        }
    };
    // What the page said until then: an error of its script, say. Chromium
    // refuses a command to a page that went before it tells that it did.
    let more = match &drawn {
        Err(why) if why.starts_with(REFUSED) => GRACE,
        _ => Duration::ZERO,
    };
    let until = tokio::time::Instant::now() + more;
    for _ in 0..MAX_LATE_EVENTS {
        match tokio::time::timeout_at(until, events.recv()).await {
            Ok(Ok(event)) => page.hear(event)?,
            _ => break,
        }
    }
    let drawn = drawn.map_err(|why| {
        if why.starts_with(REFUSED) && GONE.iter().any(|gone| why.contains(gone)) {
            "left: the page put another in its place".into()
        } else {
            why
        }
    })?;
    // The worker's own word comes first, so no page can push it off the list.
    let mut errors = drawn.errors;
    errors.extend(page.errors.into_vec());
    errors.truncate(MAX_ERRORS);
    Ok(Rendered { errors, ..drawn })
}

struct Page<'a> {
    browser: &'a Sealed,
    session: &'a CdpSession,
    /// The sessions of its workers, and of theirs.
    workers: HashSet<String>,
    job: &'a Job,
    /// A page's target and its main frame have the same id.
    main_frame: &'a str,
    served: bool,
    /// Where the worker's scripts run: what they throw is not the page's.
    own_world: Option<i64>,
    errors: PageErrors,
    life: watch::Sender<Life>,
}

impl Page<'_> {
    /// Says something to Chromium and doesn't wait for its answer: a page
    /// that floods the events must not hold the ones behind them.
    fn say(&self, method: &str, params: Value) -> Result<(), String> {
        self.session.send(method, params).map(drop).map_err(failed)
    }

    fn hear(&mut self, event: CdpEvent) -> Result<(), String> {
        let params = &event.params;
        match &event.session_id {
            Some(from) if from == self.session.id() => {}
            Some(from) if self.workers.contains(from) => {
                return self.hear_worker(&event.method, params);
            }
            _ => return Ok(()),
        }
        match event.method.as_str() {
            "Fetch.requestPaused" => self.answer(params)?,
            "Page.javascriptDialogOpening" => {
                self.say("Page.handleJavaScriptDialog", json!({ "accept": false }))?;
            }
            "Page.frameNavigated" if params["frame"]["id"] == self.main_frame => {
                // Nothing the page asks for by its address is served twice, but
                // a `blob:` or `about:` page takes its place without asking.
                if *self.life.borrow() == Life::Arrived {
                    return Err(format!(
                        "left: the page went to {}",
                        address(params["frame"]["url"].as_str().unwrap_or_default())
                    ));
                }
                if self.served {
                    self.life.send_replace(Life::Arrived);
                }
            }
            "Inspector.targetCrashed" => {
                return Err("crashed: the page's process ended".into());
            }
            "Runtime.executionContextCreated" if params["context"]["name"] == WORLD => {
                self.own_world = params["context"]["id"].as_i64();
            }
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let world = details["executionContextId"].as_i64();
                if world.is_some() && world == self.own_world {
                    return Ok(());
                }
                let line = details["lineNumber"]
                    .as_u64()
                    .and_then(|line| u32::try_from(line + 1).ok());
                self.errors
                    .add(PageErrorKind::Script, &words(details), line);
            }
            "Audits.issueAdded" => self.hear_issue(params),
            "Target.attachedToTarget" => self.listen(params)?,
            _ => {}
        }
        Ok(())
    }

    fn hear_worker(&mut self, method: &str, params: &Value) -> Result<(), String> {
        match method {
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                // One of a worker that this one started comes here as null,
                // and is told by itself. The line is not of the document.
                if details["exception"]["subtype"] != "null" {
                    self.errors
                        .add(PageErrorKind::Script, &words(details), None);
                }
            }
            "Audits.issueAdded" => self.hear_issue(params),
            "Target.attachedToTarget" => self.listen(params)?,
            _ => {}
        }
        Ok(())
    }

    fn hear_issue(&mut self, params: &Value) {
        let violation = &params["issue"]["details"]["contentSecurityPolicyIssueDetails"];
        if let Some(blocked) = violation["blockedURL"].as_str() {
            self.refuse(blocked);
        }
    }

    /// Hears a worker that the page, or another worker, started. It didn't
    /// wait for this: Chromium tells what it refused until now.
    fn listen(&mut self, attached: &Value) -> Result<(), String> {
        let Some(id) = attached["sessionId"].as_str() else {
            return Ok(());
        };
        let worker = self.browser.session(id);
        for (method, params) in [
            ("Runtime.enable", json!({})),
            ("Audits.enable", json!({})),
            ("Target.setAutoAttach", attach_workers()),
        ] {
            worker.send(method, params).map(drop).map_err(failed)?;
        }
        self.workers.insert(id.to_string());
        Ok(())
    }

    /// The document is served once. Everything else fails here, before the
    /// network that isn't there.
    fn answer(&mut self, paused: &Value) -> Result<(), String> {
        let (id, url) = (&paused["requestId"], &paused["request"]["url"]);
        if !self.served && url == PAGE_URL && paused["frameId"] == self.main_frame {
            self.served = true;
            return self.say(
                "Fetch.fulfillRequest",
                json!({
                    "requestId": id,
                    "responseCode": 200,
                    "responseHeaders": [
                        { "name": "content-type", "value": "text/html; charset=utf-8" },
                        { "name": "content-security-policy", "value": POLICY },
                        { "name": "cache-control", "value": "no-store" },
                    ],
                    "body": STANDARD.encode(&self.job.html),
                }),
            );
        }
        self.refuse(url.as_str().unwrap_or_default());
        // `Aborted` leaves the page where it is; any other reason puts
        // Chromium's own error page in its place.
        let reason = if paused["resourceType"] == "Document" {
            "Aborted"
        } else {
            "BlockedByClient"
        };
        self.say(
            "Fetch.failRequest",
            json!({ "requestId": id, "errorReason": reason }),
        )
    }

    /// No line: the one Chromium gives for an element is where the parser was
    /// when it asked, not where the element is.
    fn refuse(&mut self, url: &str) {
        // Chromium asks for the tab's icon by itself.
        if url != "https://render-html.invalid/favicon.ico" {
            self.errors.add(PageErrorKind::Refused, address(url), None);
        }
    }
}

/// What a script threw.
fn words(details: &Value) -> String {
    let thrown = &details["exception"];
    thrown["description"]
        .as_str()
        .map(str::to_string)
        .or_else(|| match &thrown["value"] {
            Value::Null => None,
            Value::String(value) => Some(value.clone()),
            value => Some(value.to_string()),
        })
        .or_else(|| details["text"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// A worker goes on when it starts: what it does is over before a page is
/// drawn, or is not waited for.
fn attach_workers() -> Value {
    json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true })
}

/// An address as the page wrote it: a relative one is not told with the
/// address the page happens to have here.
fn address(url: &str) -> &str {
    url.strip_prefix(PAGE_URL)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(url)
}

fn failed(error: CdpError) -> String {
    match error {
        CdpError::Closed => "crashed: Chromium went while it drew the page".into(),
        // The client gives up on a message longer than this, picture included.
        CdpError::InvalidMessage(why) | CdpError::Transport(why)
            if why.contains("exceeds") || why.contains("too long") =>
        {
            too_heavy()
        }
        error => format!("{REFUSED}{error}"),
    }
}

fn too_heavy() -> String {
    format!(
        "too_big: the picture takes over {} MiB; ask for jpeg or webp, or for a smaller scale",
        MAX_DATA_BYTES / (1024 * 1024)
    )
}

async fn work(
    browser: &Sealed,
    context: &str,
    target: &str,
    session: &CdpSession,
    job: &Job,
    mut life: watch::Receiver<Life>,
) -> Result<Rendered, String> {
    let call = |method: &'static str, params: Value| async move {
        session
            .send(method, params)
            .map_err(failed)?
            .await
            .map_err(failed)
    };
    // Listening before the page is asked for, so that nothing it does is missed.
    tokio::try_join!(
        async {
            let denied = json!({ "behavior": "deny", "browserContextId": context });
            browser
                .call("Browser.setDownloadBehavior", denied)
                .await
                .map_err(failed)
        },
        async {
            let none = json!({ "permissions": [], "browserContextId": context });
            browser
                .call("Browser.grantPermissions", none)
                .await
                .map_err(failed)
        },
        call("Page.enable", json!({})),
        call("Runtime.enable", json!({})),
        call("Audits.enable", json!({})),
        call("Inspector.enable", json!({})),
        call("Fetch.enable", json!({})),
        call("Target.setAutoAttach", attach_workers()),
        call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": NO_PEERS })
        ),
        async {
            let Some(app) = &job.app else {
                return Ok(Value::Null);
            };
            // As a string: `{"__proto__": …}` says something else in a script.
            let source = format!("{}({}, {})", APP.trim_end(), json!(APP_HAS_IT), json!(app));
            call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": source }),
            )
            .await
        },
        call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": job.width,
                "height": job.height,
                // Below 1 the picture is made smaller, not the page: with less
                // than a pixel per CSS pixel a hairline would take several.
                "deviceScaleFactor": job.scale.max(1.0),
                "mobile": false,
            })
        ),
        call(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{
                "name": "prefers-color-scheme",
                "value": if job.dark { "dark" } else { "light" },
            }] })
        ),
        call(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true })
        ),
    )?;

    // In the empty page's place, not after it: the document has nowhere to go
    // back to.
    call(
        "Runtime.evaluate",
        json!({ "expression": format!("location.replace('{PAGE_URL}')") }),
    )
    .await?;
    life.wait_for(|life| *life == Life::Arrived)
        .await
        .map_err(|_| failed(CdpError::Closed))?;

    let world = call(
        "Page.createIsolatedWorld",
        // The main frame has its target's id.
        json!({ "frameId": target, "worldName": WORLD }),
    )
    .await?["executionContextId"]
        .clone();
    let run = |script: &'static str, arguments: Value| {
        let world = world.clone();
        async move {
            let answer = call(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": script,
                    "arguments": arguments,
                    "executionContextId": world,
                    "awaitPromise": true,
                    "returnByValue": true,
                }),
            )
            .await?;
            Ok::<_, String>(match thrown(&answer) {
                Some(why) => Err(why),
                None => Ok(answer["result"]["value"].clone()),
            })
        }
    };
    run(READY, json!([{ "value": PATIENCE.as_millis() as u64 }]))
        .await?
        .map_err(|why| format!("{REFUSED}{why}"))?;
    let mut errors = Vec::new();
    if job.app.is_some() {
        // The page can break this promise, or hold it for ever. Then it is
        // drawn as it is.
        let has_it = call(
            "Runtime.evaluate",
            json!({
                "expression": format!("Promise.resolve(globalThis[{}]).then(() => {{}})", json!(APP_HAS_IT)),
                "awaitPromise": true,
            }),
        );
        let took = tokio::time::timeout(APP_PATIENCE, has_it).await;
        if !matches!(took, Ok(Ok(answer)) if thrown(&answer).is_none()) {
            errors.push(PageError {
                kind: PageErrorKind::App,
                text: format!(
                    "the page didn't take its call within {} s, so it is drawn without: it isn't \
                     an MCP App, or it is a slow one",
                    APP_PATIENCE.as_secs()
                ),
                line: None,
            });
        }
        let quiet = json!([
            { "value": APP_STILL.as_millis() as u64 },
            { "value": APP_DRAWS.as_millis() as u64 },
        ]);
        run(QUIET, quiet)
            .await?
            .map_err(|why| format!("{REFUSED}{why}"))?;
        // What the app drew has pictures and fonts too.
        run(READY, json!([{ "value": PATIENCE.as_millis() as u64 }]))
            .await?
            .map_err(|why| format!("{REFUSED}{why}"))?;
    }
    if job.wait_ms > 0 {
        tokio::time::sleep(Duration::from_millis(job.wait_ms)).await;
    }
    run(SETTLE, json!([]))
        .await?
        .map_err(|why| format!("{REFUSED}{why}"))?;

    let measured = match &job.measure {
        None => None,
        Some(script) => {
            let found = call(
                "Runtime.evaluate",
                json!({ "expression": script, "contextId": world, "awaitPromise": true }),
            )
            .await?;
            if let Some(why) = thrown(&found) {
                return Err(format!("measure_failed: {why}"));
            }
            let found = &found["result"];
            let it = match found["objectId"].as_str() {
                Some(id) => json!({ "objectId": id }),
                // NaN and its like have no JSON of their own.
                None => json!({ "value": found["value"] }),
            };
            let text = run(AS_JSON, json!([it, { "value": MAX_MEASURED_BYTES }]))
                .await?
                .map_err(|why| format!("measure_failed: {why}"))?;
            let text = text.as_str().ok_or_else(|| {
                format!(
                    "too_big: what measure found takes over {} MiB",
                    MAX_MEASURED_BYTES / (1024 * 1024)
                )
            })?;
            Some(serde_json::from_str(text).map_err(|why| format!("measure_failed: {why}"))?)
        }
    };

    let size = call("Page.getLayoutMetrics", json!({})).await?;
    let side = |name: &str, least: u32| {
        let side = size["cssContentSize"][name].as_f64().unwrap_or(0.0).ceil();
        (side as u32).max(least)
    };
    let page = PageSize {
        width: side("width", job.width),
        height: side("height", job.height),
    };
    let area = job.area(page)?;
    // The document got a process of its own, later than the launch, when the
    // browser was looked at: once more, before anybody sees the picture.
    if job.sandboxed && !browser.is_sandboxed().await.map_err(failed)? {
        return Err("no_sandbox: the page's process runs without a sandbox".into());
    }
    let mut shot = json!({
        "format": job.format.as_str(),
        "captureBeyondViewport": true,
        "clip": {
            "x": area.x,
            "y": area.y,
            "width": area.width,
            "height": area.height,
            "scale": job.scale.min(1.0),
        },
    });
    if job.format != PictureFormat::Png {
        shot["quality"] = json!(QUALITY);
    }
    let mut shot = call("Page.captureScreenshot", shot).await?;
    let Value::String(data) = shot["data"].take() else {
        return Err("failed: Chromium gave no picture".into());
    };
    if data.len() > MAX_DATA_BYTES {
        return Err(too_heavy());
    }
    // The size is at the start, and whole groups of four decode by themselves.
    let (width, height) = STANDARD
        .decode(data.get(..HEAD_CHARS).unwrap_or(&data))
        .ok()
        .and_then(|head| picture_size(job.format, &head))
        .ok_or("failed: Chromium gave no picture")?;
    Ok(Rendered {
        data,
        width,
        height,
        page,
        measured,
        errors,
    })
}

/// What a script that ran in the worker's own world threw.
fn thrown(answer: &Value) -> Option<String> {
    let details = answer.get("exceptionDetails")?;
    let words = details["exception"]["description"]
        .as_str()
        .or(details["exception"]["value"].as_str())
        .or(details["text"].as_str())
        .unwrap_or("the script failed");
    Some(crate::session::truncate(
        words.lines().next().unwrap_or_default(),
        500,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_is_the_apps_sealed_pages() {
        let catalog = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../packages/native-ui/catalog.json"
        );
        let catalog = std::fs::read_to_string(catalog).expect("the catalogue");
        let catalog: Value = serde_json::from_str(&catalog).expect("the catalogue is JSON");
        let sealed = catalog["media"]["sealed"].as_str().expect("media.sealed");
        assert!(
            sealed.contains(&format!("in its header: {POLICY}. ")),
            "the catalogue's policy is another: {sealed}"
        );
    }
}
