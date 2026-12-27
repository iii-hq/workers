//! `browser::render-html` against a real Chromium: what it draws, what it
//! tells, what it lets out (nothing), and that one page can't hold the others.
//!
//! No engine here: the renderer needs none. What crosses the bus is in
//! `integration.rs`.

#[path = "support/required.rs"]
mod required;

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use browser::config::WorkerConfig;
use browser::functions::render_html::{Job, PageErrorKind, RenderHtmlInput};
use browser::html_render::{Rendered, Renderer};
use serde_json::{Value, json};

fn chromium_present() -> bool {
    required::required(
        browser::chromium::resolve_executable(&WorkerConfig::default()),
        "a Chromium",
    )
    .is_some()
}

fn job(html: &str, more: Value) -> Job {
    let mut all = json!({ "html": html, "width": 400, "height": 300 });
    for (key, value) in more.as_object().expect("an object") {
        all[key] = value.clone();
    }
    let input: RenderHtmlInput = serde_json::from_value(all).expect("a valid shape");
    Job::check(input).expect("a job that can be drawn")
}

async fn draw(renderer: &Renderer, html: &str, more: Value) -> Result<Rendered, String> {
    renderer
        .render(&WorkerConfig::default(), &job(html, more))
        .await
}

/// A renderer told that this much is free, whatever this machine has.
fn with_free_gib(free: u64) -> Renderer {
    Renderer::with_free(move || Some(free << 30))
}

fn picture(drawn: &Rendered) -> image::RgbImage {
    let bytes = STANDARD.decode(&drawn.data).expect("base64");
    let picture = image::load_from_memory(&bytes)
        .expect("a picture")
        .to_rgb8();
    assert_eq!((drawn.width, drawn.height), picture.dimensions());
    picture
}

/// The errors as `kind text@line`.
fn told(drawn: &Rendered) -> Vec<String> {
    drawn
        .errors
        .iter()
        .map(|error| {
            let kind = match error.kind {
                PageErrorKind::Script => "script",
                PageErrorKind::Refused => "refused",
            };
            let line = error
                .line
                .map(|line| format!("@{line}"))
                .unwrap_or_default();
            format!("{kind} {}{line}", error.text)
        })
        .collect()
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// A red window, then 500 px of blue below it.
const TWO_WINDOWS: &str = "<!DOCTYPE html><style>body{margin:0}</style>\
    <div style='height:100vh;background:red'></div><div style='height:500px;background:blue'></div>";

#[tokio::test]
async fn it_draws_the_window_the_whole_page_or_a_piece() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let window = draw(&renderer, TWO_WINDOWS, json!({})).await.unwrap();
    assert_eq!((window.width, window.height), (400, 300));
    assert_eq!((window.page.width, window.page.height), (400, 800));
    assert_eq!(told(&window), [""; 0]);
    let pixels = picture(&window);
    assert_eq!(pixels.get_pixel(200, 299).0, RED);

    // The whole page keeps the window's height: `100vh` is still 300 px.
    let whole = draw(
        &renderer,
        TWO_WINDOWS,
        json!({ "full_page": true, "scale": 2 }),
    )
    .await
    .unwrap();
    assert_eq!((whole.width, whole.height), (800, 1600));
    let pixels = picture(&whole);
    assert_eq!(pixels.get_pixel(400, 599).0, RED);
    assert_eq!(pixels.get_pixel(400, 600).0, BLUE);
    assert_eq!(pixels.get_pixel(400, 1599).0, BLUE);

    // A piece that is below the window, and goes past the page's end.
    let clip = json!({ "x": 350, "y": 790, "w": 100, "h": 100 });
    let piece = draw(&renderer, TWO_WINDOWS, json!({ "clip": clip }))
        .await
        .unwrap();
    assert_eq!((piece.width, piece.height), (50, 10));
    assert_eq!(picture(&piece).get_pixel(49, 9).0, BLUE);

    let outside = json!({ "x": 0, "y": 5000, "w": 10, "h": 10 });
    let error = draw(&renderer, TWO_WINDOWS, json!({ "clip": outside }))
        .await
        .err()
        .unwrap();
    assert!(error.starts_with("bad_request:"), "{error}");
}

#[tokio::test]
async fn it_draws_every_format_at_any_scale_and_in_the_dark() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let page = "<!DOCTYPE html><style>body{margin:0;background:white}\
        @media (prefers-color-scheme: dark){body{background:black}}</style>";
    for (format, scale, dark, size) in [
        ("png", 0.25, true, (100, 75)),
        ("jpeg", 0.8, false, (320, 240)),
        ("webp", 1.0, false, (400, 300)),
        ("webp", 3.0, true, (1200, 900)),
    ] {
        let more = json!({ "format": format, "scale": scale, "dark": dark });
        let drawn = draw(&renderer, page, more).await.unwrap();
        assert_eq!((drawn.width, drawn.height), size, "{format}");
        if format != "webp" {
            let corner = picture(&drawn).get_pixel(0, 0).0;
            assert_eq!(corner, if dark { BLACK } else { WHITE }, "{format}");
        }
    }
}

#[tokio::test]
async fn it_waits_for_pictures_and_scripts() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let mut blue = Vec::new();
    image::RgbImage::from_pixel(3000, 3000, image::Rgb(BLUE))
        .write_to(
            &mut std::io::Cursor::new(&mut blue),
            image::ImageFormat::Png,
        )
        .unwrap();
    let blue = STANDARD.encode(blue);
    // Below the window, and only to be loaded when somebody scrolls there.
    let lazy = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style><div style='height:6000px'></div>\
         <img loading=lazy width=400 height=300 src='data:image/png;base64,{blue}'>"
    );
    let drawn = draw(&renderer, &lazy, json!({ "full_page": true }))
        .await
        .unwrap();
    assert_eq!(picture(&drawn).get_pixel(200, 6150).0, BLUE);

    // One that a script adds when the page has loaded: a BMP of 77 MiB, whose
    // first line is the last to come.
    let added = "<!DOCTYPE html><style>body{margin:0}</style><script>addEventListener('load', () => {\
         const [w, h] = [6000, 4500]; const bytes = new Uint8Array(54 + w * h * 3).fill(0);\
         for (let i = 54; i < bytes.length; i += 3) bytes[i] = 255;\
         const head = new DataView(bytes.buffer); head.setUint16(0, 0x424d); head.setUint32(2, bytes.length, true);\
         head.setUint32(10, 54, true); head.setUint32(14, 40, true); head.setInt32(18, w, true); head.setInt32(22, h, true);\
         head.setUint16(26, 1, true); head.setUint16(28, 24, true);\
         const it = new Image(); it.width = 400; it.src = URL.createObjectURL(new Blob([bytes]));\
         document.body.append(it) })</script>";
    let drawn = draw(&renderer, added, json!({})).await.unwrap();
    assert_eq!(picture(&drawn).get_pixel(200, 1).0, BLUE);

    let late = "<!DOCTYPE html><style>body{margin:0}</style><script>\
        setTimeout(() => { document.body.style.background = 'blue' }, 400)</script>";
    let early = draw(&renderer, late, json!({})).await.unwrap();
    assert_eq!(picture(&early).get_pixel(9, 9).0, WHITE);
    let waited = draw(&renderer, late, json!({ "wait_ms": 700 }))
        .await
        .unwrap();
    assert_eq!(picture(&waited).get_pixel(9, 9).0, BLUE);

    // Written to after it loaded and never closed: it loads for ever.
    let open =
        "<!DOCTYPE html><script>onload = () => { document.write('<body bgcolor=blue>') }</script>";
    let drawn = draw(&renderer, open, json!({})).await.unwrap();
    assert_eq!(picture(&drawn).get_pixel(9, 9).0, BLUE);
}

/// A font of 560 bytes whose one letter, `A`, is a square as big as the text.
const SQUARES: &str = "AAEAAAAKAIAAAwAgT1MvMmH9YqoAAACsAAAAYGNtYXAADAB0AAABDAAAACxnbHlmDb8NvgAAATgAAABEaGVhZGL+RM0AAAF8AAAANmhoZWEH0QPrAAABtAAAACRobXR4B9AAAAAAAdgAAAAIbG9jYQAiABEAAAHgAAAABm1heHAABAAGAAAB6AAAACBuYW1lAAYAAAAAAggAAAAGcG9zdAADAAAAAAIQAAAAIAAEA+gBkAAFAAAB9AH0AAAAAAH0AfQAAAAAADIA+gAAAAAAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAABURVNUAEAAQQBBA+gAAAAAA+gAAAAAAAEAAAAAAfQD6AAAACAAAQAAAAEAAwABAAAADAAEACAAAAAEAAQAAQAAAEH//wAAAEH////AAAEAAAAAAAEAAAAAA+gD6AADAAABAQEBAAAAAAPoAAAAAAPoAAD8GAABAAAAAAPoA+gAAwAAAQEBAQAAAAAD6AAAAAAD6AAA/BgAAQAAAAEAAOBrKH9fDzz1AAMD6AAAAAAAAAAAAAAAAAAAAAAAAAAAA+gD6AAAAAgAAgAAAAAAAAABAAAD6AAAAAAD6AAAAAAD6AABAAAAAAAAAAAAAAAAAAAAAgPoAAAD6AAAAAAAEQAiAAAAAQAAAAIABAABAAAAAAACAAAAAAAAAAAAAAAAAAAAAAAAAAAABgAAAAMAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

#[tokio::test]
async fn it_waits_for_the_fonts() {
    if !chromium_present() {
        return;
    }
    // Asked for only when the page has loaded.
    let page = format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:Squares;src:url(data:font/ttf;base64,{SQUARES})}}\
         body{{margin:0;font:100px/1 Squares}}</style>\
         <script>onload = () => document.body.append('A')</script>"
    );
    let drawn = draw(&Renderer::default(), &page, json!({})).await.unwrap();
    assert_eq!(told(&drawn), [""; 0]);
    let pixels = picture(&drawn);
    assert_eq!(pixels.get_pixel(2, 2).0, BLACK);
    assert_eq!(pixels.get_pixel(97, 97).0, BLACK);
    assert_eq!(pixels.get_pixel(103, 50).0, WHITE);
}

#[tokio::test]
async fn animations_are_at_their_end_where_they_have_one() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let page = "<!DOCTYPE html><style>\
        body{margin:0} div{height:50px;background:red}\
        @keyframes go{to{background:blue}} @keyframes on{to{width:50%}}\
        #fade{animation:go 60s 5s forwards}\
        #next{animation:none} #next.on{animation:go 60s forwards}\
        #ever{animation:go 60s steps(1) infinite}\
        #still{animation:go 60s linear forwards paused}\
        #move{transition:background 60s}\
        </style><div id=fade></div><div id=next></div><div id=ever></div><div id=still></div><div id=move></div>\
        <script>\
        fade.addEventListener('animationend', () => next.classList.add('on'));\
        onload = () => requestAnimationFrame(() => requestAnimationFrame(() => { move.style.background = 'blue' }))\
        </script>";
    let drawn = draw(&renderer, page, json!({ "wait_ms": 200 }))
        .await
        .unwrap();
    let pixels = picture(&drawn);
    let row = |n: u32| pixels.get_pixel(10, n * 50 + 25).0;
    assert_eq!(row(0), BLUE, "one with an end");
    assert_eq!(row(1), BLUE, "one that begins when another ends");
    assert_eq!(row(2), RED, "one that repeats for ever");
    assert_eq!(row(3), RED, "one that is paused");
    assert_eq!(row(4), BLUE, "a transition");
}

#[tokio::test]
async fn measure_sees_the_page_and_the_page_neither_sees_nor_changes_it() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    // The page lies in everything a script would call, and hides `document`'s
    // own names behind its elements'.
    let page = "<!DOCTYPE html><img name=fonts><form name=getAnimations></form><form name=readyState></form>\
        <form name=querySelectorAll></form><form name=documentElement></form><p id=price>R$ 129.90</p><script>\
        const lie = () => 'a lie';\
        JSON.stringify = Element.prototype.getBoundingClientRect = Document.prototype.getElementById = lie;\
        Object.defineProperty(Node.prototype, 'textContent', { get: lie });\
        globalThis.requestAnimationFrame = globalThis.setTimeout = lie; Promise = lie;\
        globalThis.secret = 'of the page';\
        new MutationObserver(() => { document.body.dataset.seen = 'yes' }).observe(document, { childList: true, subtree: true });\
        </script>";
    let script = "globalThis.mine = 1; (async () => ({\
        price: document.getElementById('price').textContent,\
        tall: document.getElementById('price').getBoundingClientRect().height > 5,\
        secret: typeof secret, seen: document.body.dataset.seen ?? null }))()";
    let drawn = draw(&renderer, page, json!({ "measure": script }))
        .await
        .unwrap();
    assert_eq!(
        drawn.measured,
        Some(json!({ "price": "R$ 129.90", "tall": true, "secret": "undefined", "seen": null })),
    );
    // Nor does the page find what the script left.
    let page = "<!DOCTYPE html><p id=it></p><script>setInterval(() => { it.textContent = typeof mine }, 5)</script>";
    let script = "globalThis.mine = 1; new Promise((done) => setTimeout(() => done(document.getElementById('it').textContent), 100))";
    let drawn = draw(&renderer, page, json!({ "measure": script }))
        .await
        .unwrap();
    assert_eq!(drawn.measured, Some(json!("undefined")));
}

#[tokio::test]
async fn what_measure_answers_is_json_and_bounded() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let answer = async |script: &str| {
        draw(&renderer, "<p>Hi", json!({ "measure": script }))
            .await
            .map(|drawn| drawn.measured.expect("an answer"))
    };
    assert_eq!(
        answer("[1, 'dois', null, { a: true }]").await,
        Ok(json!([1, "dois", null, { "a": true }]))
    );
    assert_eq!(answer("'words'").await, Ok(json!("words")));
    assert_eq!(answer("7").await, Ok(json!(7)));
    for nothing in ["undefined", "null", "NaN", "1n", "Symbol('x')", "() => 1"] {
        assert_eq!(answer(nothing).await, Ok(Value::Null), "{nothing}");
    }
    assert_eq!(
        answer("'é'.repeat(500000)").await,
        Ok(json!("é".repeat(500_000)))
    );
    let error = answer("'é'.repeat(600000)").await.unwrap_err();
    assert!(error.starts_with("too_big:"), "{error}");
    for (script, why) in [
        (
            "throw new Error('no price')",
            "measure_failed: Error: no price",
        ),
        ("Promise.reject('no price')", "measure_failed: no price"),
        (
            "const a = {}; a.a = a; a",
            "measure_failed: TypeError: Converting circular",
        ),
        ("this is no script", "measure_failed: SyntaxError"),
    ] {
        let error = answer(script).await.unwrap_err();
        assert!(error.starts_with(why), "{script}: {error}");
    }
    let drawn = draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    assert_eq!(drawn.measured, None);
}

#[tokio::test]
async fn it_tells_the_pages_errors_and_no_other() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let page = "<!DOCTYPE html>\n\
        <img src='assets/cart.png'>\n\
        <link rel=stylesheet href='https://fonts.acme.test/css2?family=Inter'>\n\
        <script>\n\
        Promise.reject(new TypeError('no stock'));\n\
        throw new Error('no price');\n\
        </script>\n\
        <script>fetch('https://api.acme.test/cart').catch(() => {}); throw 'a string'</script>";
    let measure = "Promise.reject(new Error('of the worker')); setTimeout(() => { throw new Error('too') }); 1";
    let drawn = draw(
        &renderer,
        page,
        json!({ "measure": measure, "wait_ms": 50 }),
    )
    .await
    .unwrap();
    let mut told = told(&drawn);
    told.sort();
    assert_eq!(
        told,
        [
            "refused assets/cart.png",
            "refused https://api.acme.test/cart",
            "refused https://fonts.acme.test/css2?family=Inter",
            "script Error: no price@6",
            "script TypeError: no stock@5",
            "script a string@8",
        ]
    );

    let flood = "<script>for (let i = 0; i < 20000; i++) setTimeout(() => { throw new Error('n' + i + 'x'.repeat(2000)) })</script>";
    let drawn = draw(&renderer, flood, json!({ "wait_ms": 300 }))
        .await
        .unwrap();
    assert_eq!(drawn.errors.len(), 50);
    assert!(
        drawn
            .errors
            .iter()
            .all(|error| error.text.chars().count() <= 300)
    );
}

// Prevents: a page whose worker asked for something, or threw, told as one
// where nothing went wrong.
#[tokio::test]
async fn it_tells_the_errors_of_the_pages_workers() {
    if !chromium_present() {
        return;
    }
    let page = "<p>Hi<script>\
        const start = (text) => \"new Worker(URL.createObjectURL(new Blob([\" + JSON.stringify(text) + \"])))\";\
        const own = \"fetch('https://api.acme.test/more').catch(() => {}); throw new Error('no stock')\";\
        const first = \"fetch('https://api.acme.test/orders').catch(() => {});\" + start(own) + \"; throw new TypeError('no cart')\";\
        eval(start(first))</script>";
    let drawn = draw(&Renderer::default(), page, json!({ "wait_ms": 1000 }))
        .await
        .unwrap();
    let mut told = told(&drawn);
    told.sort();
    assert_eq!(
        told,
        [
            "refused https://api.acme.test/more",
            "refused https://api.acme.test/orders",
            "script Error: no stock",
            "script TypeError: no cart",
        ]
    );
}

#[tokio::test]
async fn pictures_as_big_as_they_go() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    // Forty megapixels, and a page taller than any picture.
    let tall = "<!DOCTYPE html><style>body{margin:0;height:200000px;background:linear-gradient(red 50%,blue 0)}</style>";
    let from = Instant::now();
    let wide = json!({ "width": 3840, "height": 2600, "scale": 2, "format": "jpeg" });
    let drawn = draw(&renderer, tall, wide).await.unwrap();
    assert_eq!((drawn.width, drawn.height), (7680, 5200));
    eprintln!("40 megapixels: {:?}", from.elapsed());
    let from = Instant::now();
    let drawn = draw(&renderer, tall, json!({ "full_page": true }))
        .await
        .unwrap();
    assert_eq!((drawn.width, drawn.height), (400, 65_500));
    assert_eq!(drawn.page.height, 200_000);
    eprintln!("65,500 tall: {:?}", from.elapsed());

    // Noise doesn't get smaller: 40 megapixels of it pass what the bus takes.
    let noise = "<!DOCTYPE html><style>body{margin:0}canvas{width:3840px;height:2600px}</style><canvas id=it width=7680 height=5200></canvas><script>\
        const c = it.getContext('2d'); const d = c.createImageData(7680, 5200); const w = new Uint32Array(d.data.buffer); let s = 1;\
        for (let i = 0; i < w.length; i++) { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; w[i] = s | 0xff000000 } c.putImageData(d, 0, 0)</script>";
    let from = Instant::now();
    let error = draw(
        &renderer,
        noise,
        json!({ "width": 3840, "height": 2600, "scale": 2 }),
    )
    .await
    .err()
    .unwrap();
    assert!(error.starts_with("too_big:"), "{error}");
    eprintln!("noise: {:?}", from.elapsed());
    assert!(
        draw(&renderer, "<p>Hi", json!({})).await.is_ok(),
        "the next one is drawn"
    );
}

// ---------------------------------------------------------------------------
// One page can't hold the others
// ---------------------------------------------------------------------------

/// A Chromium of the test's own: its script writes down the pid it starts
/// with, which is also its processes' group, and may add to the arguments.
#[cfg(unix)]
struct Watched {
    dir: std::path::PathBuf,
    config: WorkerConfig,
}

#[cfg(unix)]
impl Watched {
    /// `setup` is shell run before Chromium, `more` its extra arguments;
    /// `$DIR` is this test's folder in both.
    fn new(setup: &str, more: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "browser-render-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir(&dir).unwrap();
        let found = browser::chromium::resolve_executable(&WorkerConfig::default()).unwrap();
        // One named in the configuration keeps its sandbox, which this copy may not have.
        let no_sandbox = if browser::chromium::needs_no_sandbox(&found) {
            "--no-sandbox"
        } else {
            ""
        };
        let script = dir.join("chromium");
        let text = format!(
            "#!/bin/sh\nDIR='{}'\necho $$ >> \"$DIR/pids\"; echo \"$*\" >> \"$DIR/arguments\"\n{setup}\nexec '{}' {no_sandbox} {more} \"$@\"\n",
            dir.display(),
            found.path.display()
        );
        // Written by another process: one another test starts meanwhile would
        // have it open too, and Linux doesn't run a file somebody writes
        // ("Text file busy").
        let draft = dir.join("draft");
        std::fs::write(&draft, text).unwrap();
        std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755)).unwrap();
        let copied = std::process::Command::new("cp")
            .args([&draft, &script])
            .status();
        assert!(copied.unwrap().success());
        Self {
            config: WorkerConfig {
                executable: script.display().to_string(),
                ..WorkerConfig::default()
            },
            dir,
        }
    }

    async fn draw(&self, renderer: &Renderer, html: &str, more: Value) -> Result<Rendered, String> {
        renderer.render(&self.config, &job(html, more)).await
    }

    fn launched(&self) -> Vec<i32> {
        std::fs::read_to_string(self.dir.join("pids"))
            .unwrap_or_default()
            .lines()
            .map(|pid| pid.parse().unwrap())
            .collect()
    }

    /// Those of the browsers launched so far that have a process left.
    fn alive(&self) -> Vec<i32> {
        let groups = self.launched();
        let listed = std::process::Command::new("ps")
            .args(["-axo", "pgid=,stat="])
            .output()
            .expect("ps");
        let mut alive: Vec<i32> = String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter_map(|line| line.trim().split_once(' '))
            // A zombie waits for its parent, and holds nothing.
            .filter(|(_, state)| !state.trim().starts_with('Z'))
            .filter_map(|(group, _)| group.parse().ok())
            .filter(|group| groups.contains(group))
            .collect();
        alive.dedup();
        alive.sort_unstable();
        alive.dedup();
        alive
    }

    /// The processes of the browsers launched so far, but those that only
    /// wait for their parent.
    fn processes(&self) -> std::collections::BTreeSet<i32> {
        let groups = self.launched();
        let listed = std::process::Command::new("ps")
            .args(["-axo", "pgid=,pid=,stat="])
            .output()
            .expect("ps");
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let group: i32 = parts.next()?.parse().ok()?;
                let pid = parts.next()?.parse().ok()?;
                let ended = parts.next()?.starts_with('Z');
                (groups.contains(&group) && !ended).then_some(pid)
            })
            .collect()
    }

    /// Of the browsers' own folders, those still there.
    fn folders(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("arguments"))
            .expect("the arguments")
            .split_whitespace()
            .filter_map(|argument| argument.strip_prefix("--user-data-dir="))
            .filter(|folder| std::path::Path::new(folder).exists())
            .map(str::to_string)
            .collect()
    }

    /// Waits until `count` of the browsers have a process, and as many a
    /// folder.
    async fn until_alive(&self, count: usize) {
        for _ in 0..100 {
            if self.alive().len() == count && self.folders().len() == count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "{:?} of {:?} are alive, not {count}, and left {:?}",
            self.alive(),
            self.launched(),
            self.folders()
        );
    }
}

#[cfg(unix)]
impl Drop for Watched {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_browser_draws_page_after_page_and_ends_with_the_worker() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    // Each finds nothing of the one before, not even in its process.
    let page =
        "<!DOCTYPE html><script>globalThis.left = 1; try { localStorage.x = 1 } catch {}</script>";
    for _ in 0..5 {
        chromium.draw(&renderer, page, json!({})).await.unwrap();
    }
    // One refused, or whose measure fails, doesn't cost the browser.
    let _ = chromium
        .draw(&renderer, page, json!({ "measure": "throw 1" }))
        .await;
    let gone = json!({ "x": 0, "y": 9000, "w": 1, "h": 1 });
    let _ = chromium
        .draw(&renderer, page, json!({ "clip": gone }))
        .await;
    chromium.draw(&renderer, page, json!({})).await.unwrap();
    assert_eq!(chromium.launched().len(), 1);
    renderer.close().await;
    chromium.until_alive(0).await;
}

// Prevents: what one page started running on beside the next.
#[cfg(unix)]
#[tokio::test]
async fn what_a_page_started_ends_with_it() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    chromium.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    let before = chromium.processes();
    let workers = "<p id=it>w</p><script>\
        const it = URL.createObjectURL(new Blob(['postMessage(1); for (;;) {}']));\
        let n = 0; for (let i = 0; i < 4; i++) new Worker(it).onmessage = () => { document.title = ++n }</script>";
    let more = json!({ "measure": "new Promise((all) => { const at = setInterval(() => {\
        if (document.title === '4') { clearInterval(at); all(4) } }, 5) })" });
    let drawn = chromium.draw(&renderer, workers, more).await.unwrap();
    assert_eq!(drawn.measured, Some(json!(4)), "the four run");
    // Chromium may have ended some it only starts with.
    let after = chromium.processes();
    assert!(after.is_subset(&before), "{after:?} after {before:?}");
    let page = "<!DOCTYPE html><body style='margin:0;background:blue'>";
    let next = chromium.draw(&renderer, page, json!({})).await.unwrap();
    assert_eq!(picture(&next).get_pixel(9, 9).0, BLUE);
    assert_eq!(chromium.launched().len(), 1);
}

// Prevents: a page that gets less memory for what the ones before it left.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_browser_that_gives_no_memory_back_draws_no_other_page() {
    if !chromium_present() {
        return;
    }
    // Something of the browser's that takes 400 MB when it is told to.
    let chromium = Watched::new(
        "(until [ -e \"$DIR/eat\" ]; do sleep 0.05; done; \
         held=$(head -c 400000000 /dev/zero | tr '\\0' a); : > \"$DIR/ate\"; sleep 60; :) &",
        "",
    );
    let renderer = Renderer::default();
    for _ in 0..2 {
        chromium.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    }
    assert_eq!(chromium.launched().len(), 1);
    std::fs::write(chromium.dir.join("eat"), "").unwrap();
    for _ in 0..400 {
        if chromium.dir.join("ate").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::remove_file(chromium.dir.join("eat")).unwrap();
    std::fs::remove_file(chromium.dir.join("ate")).expect("it took the memory");
    // Under the most a page may take: this one is drawn.
    chromium.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    assert_eq!(chromium.alive(), [0; 0]);
    chromium.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    assert_eq!(chromium.launched().len(), 2);
}

// Prevents: a call that holds its turn for three minutes when the browser
// kept from before answers nothing any more.
#[cfg(unix)]
#[tokio::test]
async fn a_browser_that_stopped_answering_costs_only_the_pages_time() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    chromium.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    // SAFETY: plain libc call on a process this test started.
    unsafe { libc::kill(chromium.launched()[0], libc::SIGSTOP) };
    let from = Instant::now();
    let error = chromium
        .draw(&renderer, "<p>Hi", json!({ "timeout_ms": 1000 }))
        .await
        .err()
        .unwrap();
    assert!(error.starts_with("timeout:"), "{error}");
    assert!(
        from.elapsed() < Duration::from_secs(5),
        "{:?}",
        from.elapsed()
    );
    assert_eq!(chromium.alive(), [0; 0]);
    chromium
        .draw(&renderer, "<p>Next", json!({}))
        .await
        .expect("the next page");
}

// Prevents: a worker that stops and leaves the browser of the page it was
// drawing, or starts another for a call that waited.
#[cfg(unix)]
#[tokio::test]
async fn a_worker_that_stops_ends_the_pages_it_draws_and_those_that_wait() {
    if !chromium_present() {
        return;
    }
    for (free, at_once) in [(24, 2), (3, 1)] {
        let chromium = Watched::new("", "");
        let renderer = with_free_gib(free);
        let endless = "<script>onload = () => setTimeout(() => { for (;;) {} }, 1)</script>";
        let slow = "<p>Hi";
        let more = || json!({ "wait_ms": 20_000 });
        let stop = async {
            // One draws, one starts or draws where both fit, and the others wait.
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert_eq!(chromium.alive().len(), at_once);
            renderer.close().await;
            (chromium.alive(), chromium.folders())
        };
        let (one, two, three, four, left) = tokio::join!(
            chromium.draw(&renderer, endless, more()),
            chromium.draw(&renderer, slow, more()),
            chromium.draw(&renderer, slow, more()),
            chromium.draw(&renderer, slow, more()),
            stop,
        );
        assert_eq!(left, (vec![], vec![]));
        for drawn in [one, two, three, four] {
            let error = drawn.err().expect("no picture");
            assert!(error.starts_with("stopping:"), "{error}");
        }
        let later = chromium.draw(&renderer, slow, json!({})).await;
        assert!(later.err().unwrap().starts_with("stopping:"));
        assert_eq!(chromium.launched().len(), at_once);
    }
}

/// The worker that `a_killed_workers_folder_is_swept` kills.
#[cfg(unix)]
#[tokio::test]
#[ignore = "started by another test"]
async fn a_worker_to_kill() {
    let config = WorkerConfig {
        executable: std::env::var("RENDER_HTML_CHROMIUM").expect("started by the test"),
        ..WorkerConfig::default()
    };
    let page = job("<p>Hi", json!({ "wait_ms": 25_000 }));
    let _ = Renderer::default().render(&config, &page).await;
}

// Prevents: a folder for good for each worker killed while it draws; and
// the folder of a browser another worker uses swept from under it.
#[cfg(unix)]
#[tokio::test]
async fn a_killed_workers_folder_is_swept() {
    if !chromium_present() {
        return;
    }
    let swept = || async {
        // It looks twice, the second time a minute later.
        let _ =
            tokio::time::timeout(Duration::from_millis(500), browser::html_render::sweep()).await;
    };
    let killed = Watched::new("", "");
    let mut worker = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_worker_to_kill", "--ignored"])
        .env("RENDER_HTML_CHROMIUM", &killed.config.executable)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if killed.launched().len() == 1 && !killed.folders().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let folders = killed.folders();
    assert_eq!(folders.len(), 1);
    swept().await;
    assert_eq!(killed.folders(), folders, "the other worker uses it");

    // One of this worker's, that waits for a page.
    let live = Watched::new("", "");
    let renderer = Renderer::default();
    live.draw(&renderer, "<p>Hi", json!({})).await.unwrap();
    // And one that only has the name.
    let other = std::env::temp_dir().join(format!("browser-render-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&other).unwrap();

    worker.kill().unwrap();
    worker.wait().unwrap();
    for _ in 0..200 {
        if killed.alive().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(killed.alive(), [0; 0]);
    assert_eq!(killed.folders(), folders, "nobody was there to remove it");
    swept().await;
    assert_eq!(killed.folders(), [""; 0]);
    assert_eq!(live.folders().len(), 1);
    assert!(other.exists());
    std::fs::remove_dir(&other).unwrap();
    live.draw(&renderer, "<p>Next", json!({})).await.unwrap();
    assert_eq!(live.launched().len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn an_endless_page_ends_at_its_deadline_and_holds_nobody() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = with_free_gib(24);
    for (what, endless) in [
        ("a loop", "<p>Hi<script>for (;;) {}</script>"),
        (
            "a loop once it is drawn",
            "<p>Hi<script>onload = () => setTimeout(() => { for (;;) {} }, 1)</script>",
        ),
        (
            "microtasks",
            "<script>(function again() { Promise.resolve().then(again) })()</script>",
        ),
        (
            "a flood",
            "<script>for (;;) console.log('x'.repeat(1000))</script>",
        ),
    ] {
        let done = std::sync::atomic::AtomicBool::new(false);
        let from = Instant::now();
        let (stuck, beside) = tokio::join!(
            async {
                let more = json!({ "timeout_ms": 6000, "wait_ms": 500 });
                let drawn = chromium.draw(&renderer, endless, more).await;
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                drawn
            },
            async {
                // While it goes on, others are drawn beside it.
                let mut beside = 0;
                for n in 0..3 {
                    let page = format!("<body style='background:blue'>{n}");
                    chromium
                        .draw(&renderer, &page, json!({}))
                        .await
                        .expect("another page");
                    beside += u32::from(!done.load(std::sync::atomic::Ordering::SeqCst));
                }
                beside
            }
        );
        let error = stuck.err().unwrap_or_else(|| panic!("{what} was drawn"));
        assert!(
            error.starts_with("timeout:") && error.contains("6000"),
            "{what}: {error}"
        );
        assert!(
            from.elapsed() < Duration::from_secs(12),
            "{what}: {:?}",
            from.elapsed()
        );
        assert!(beside > 0, "{what}: the others waited for it");
        // Its processes are gone when it answers, and the other's are not.
        assert_eq!(chromium.alive().len(), 1, "{what}");
        assert_eq!(chromium.folders().len(), 1, "{what}");
        chromium
            .draw(&renderer, "<p>Next", json!({}))
            .await
            .expect("the next page");
    }
}

// Prevents: two pages that together take more than there is; and one started
// with no memory for it, for the system to kill the worker.
#[cfg(unix)]
#[tokio::test]
async fn a_page_waits_where_two_dont_fit_and_is_refused_where_one_doesnt() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let endless = "<script>for (;;) {}</script>";
    // What is left when the second page's turn comes says whether it is drawn.
    for (left, fits) in [(3000, true), (700, false)] {
        let mib = std::sync::Arc::new(AtomicU64::new(3000));
        let free = mib.clone();
        let renderer = Renderer::with_free(move || Some(free.load(Ordering::SeqCst) << 20));
        let ended = AtomicBool::new(false);
        let (stuck, next) = tokio::join!(
            async {
                let more = json!({ "timeout_ms": 2000 });
                let stuck = chromium.draw(&renderer, endless, more).await;
                ended.store(true, Ordering::SeqCst);
                stuck
            },
            async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                mib.store(left, Ordering::SeqCst);
                let next = chromium.draw(&renderer, "<p>Next", json!({})).await;
                assert!(ended.load(Ordering::SeqCst), "{left}: it didn't wait");
                next
            }
        );
        let error = stuck.err().unwrap();
        assert!(error.starts_with("timeout:"), "{error}");
        match next.err() {
            None => assert!(fits),
            Some(error) => assert!(!fits && error.starts_with("no_memory:"), "{error}"),
        }
    }
    let launched = chromium.launched().len();
    let renderer = Renderer::with_free(|| Some(700 << 20));
    let refused = chromium.draw(&renderer, "<p>Hi", json!({})).await;
    assert!(refused.err().unwrap().starts_with("no_memory:"));
    assert_eq!(chromium.launched().len(), launched);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_page_that_eats_memory_ends_before_it_eats_the_machine() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    let eat = |every: u32| {
        format!(
            "<script>const all = []; setInterval(() => {{\
             for (let i = 0; i < 8; i++) all.push(new Uint8Array(16 << 20).fill(i + 1)) }}, {every})</script>"
        )
    };
    // Slower than it is looked at.
    let error = chromium
        .draw(&renderer, &eat(400), json!({ "wait_ms": 25_000 }))
        .await
        .err()
        .unwrap();
    assert!(error.starts_with("too_much_memory:"), "{error}");
    chromium.until_alive(0).await;
    let error = chromium
        .draw(&renderer, &eat(5), json!({ "wait_ms": 25_000 }))
        .await
        .err()
        .unwrap();
    // The page's own process may give up first.
    assert!(
        error.starts_with("too_much_memory:") || error.starts_with("crashed:"),
        "{error}"
    );
    chromium.until_alive(0).await;
    chromium
        .draw(&renderer, "<p>Next", json!({}))
        .await
        .expect("the next page");
}

#[cfg(unix)]
#[tokio::test]
async fn a_caller_that_goes_away_takes_its_page_with_it() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    let page = "<script>onload = () => setTimeout(() => { for (;;) {} }, 1)</script>";
    let drawing = chromium.draw(&renderer, page, json!({ "wait_ms": 20_000 }));
    assert!(
        tokio::time::timeout(Duration::from_secs(3), drawing)
            .await
            .is_err()
    );
    chromium.until_alive(0).await;
    chromium
        .draw(&renderer, "<p>Next", json!({}))
        .await
        .expect("the next page");
}

// Prevents: a folder left for each browser ended in the middle of a page,
// written again by a process that was still ending when it was deleted.
#[cfg(unix)]
#[tokio::test]
async fn browsers_that_end_leave_no_folder() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    let page = "<p>Hi<script>for (;;) {}</script>";
    for wait in [0, 60, 150, 300, 450, 600, 750, 900] {
        let more = json!({ "timeout_ms": 100 + wait });
        assert!(chromium.draw(&renderer, page, more).await.is_err());
        assert_eq!(chromium.folders(), [""; 0], "{wait} ms");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_browser_that_dies_is_told_and_replaced() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", "");
    let renderer = Renderer::default();
    let endless = "<script>onload = () => setTimeout(() => { for (;;) {} }, 1)</script>";
    let end = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // SAFETY: plain libc call on a process this test started.
        unsafe { libc::kill(chromium.launched()[0], libc::SIGKILL) }
    };
    let (drawn, _) = tokio::join!(
        chromium.draw(&renderer, endless, json!({ "wait_ms": 20_000 })),
        end
    );
    let error = drawn.err().unwrap();
    assert!(error.starts_with("crashed:"), "{error}");
    // Its page would go on for seconds without it.
    assert_eq!(chromium.processes(), Default::default());
    chromium
        .draw(&renderer, "<p>Next", json!({}))
        .await
        .expect("the next page");
    // One that dies while nobody draws is not given a page.
    // SAFETY: as above.
    unsafe { libc::kill(chromium.launched()[1], libc::SIGKILL) };
    tokio::time::sleep(Duration::from_millis(300)).await;
    chromium
        .draw(&renderer, "<p>Next", json!({}))
        .await
        .expect("the one after");
    assert_eq!(chromium.launched().len(), 3);
}

#[tokio::test]
async fn a_page_that_goes_elsewhere_is_not_drawn_as_another() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    for away in [
        "location = URL.createObjectURL(new Blob(['<p>Other'], { type: 'text/html' }))",
        "location = 'about:blank'",
    ] {
        let page = format!("<p>Hi<script>onload = () => {{ {away} }}</script>");
        let error = draw(&renderer, &page, json!({ "wait_ms": 500 }))
            .await
            .err()
            .unwrap();
        assert!(error.starts_with("left:"), "{away}: {error}");
    }
    // Whenever it goes, in the middle of whatever is asked of it, it is told
    // as that, or it was drawn before.
    for ms in [0, 2, 5, 10, 20, 35, 50, 65, 80, 100, 130] {
        let page =
            format!("<p>Hi<script>setTimeout(() => {{ location = 'about:blank' }}, {ms})</script>");
        let more = json!({ "measure": "document.body.innerText", "wait_ms": 20 });
        match draw(&renderer, &page, more).await {
            Ok(drawn) => assert_eq!(drawn.measured, Some(json!("Hi")), "{ms} ms"),
            Err(error) => assert!(error.starts_with("left:"), "{ms} ms: {error}"),
        }
    }
    // These don't take it anywhere.
    for away in [
        "location = 'https://acme.test/'",
        "location = 'mailto:ana@acme.test'",
        "location = 'data:text/html,Other'",
        "location = 'file:///etc/passwd'",
        "location.reload()",
        "history.back()",
        "open('https://acme.test/')",
        "alert(1); confirm(2); prompt(3); print()",
    ] {
        let page = format!(
            "<!DOCTYPE html><body bgcolor=blue>Hi<script>onload = () => {{ {away} }}</script>"
        );
        let drawn = draw(&renderer, &page, json!({ "wait_ms": 300 }))
            .await
            .unwrap_or_else(|error| panic!("{away}: {error}"));
        assert_eq!(picture(&drawn).get_pixel(399, 299).0, BLUE, "{away}");
    }
    // Nor before it has loaded: there is nothing to go back to.
    let page = "<p>Hi<script>history.back(); history.go(-1)</script>";
    let more = json!({ "measure": "history.length", "wait_ms": 300 });
    let drawn = draw(&renderer, page, more).await.unwrap();
    assert_eq!(drawn.measured, Some(json!(1)));
    let page = "<p>Hi<script>location = 'https://acme.test/?q=1'</script>";
    let drawn = draw(&renderer, page, json!({})).await.unwrap();
    assert_eq!(told(&drawn), ["refused https://acme.test/?q=1"]);
}

#[tokio::test]
async fn without_a_chromium_it_says_which_is_missing() {
    let config = WorkerConfig {
        executable: "/nowhere/chromium".into(),
        ..WorkerConfig::default()
    };
    let renderer = Renderer::default();
    let error = renderer
        .render(&config, &job("<p>Hi", json!({})))
        .await
        .err()
        .unwrap();
    assert!(error.contains("/nowhere/chromium"), "{error}");
}

// ---------------------------------------------------------------------------
// Nothing gets out
// ---------------------------------------------------------------------------

/// The world outside: an address of this machine that counts whoever comes,
/// a connection when it opens and a datagram when it arrives, whether a
/// request follows or not.
struct Outside {
    address: std::net::SocketAddr,
    came: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Outside {
    fn listen() -> Self {
        // Not the loopback, where no peer connection looks. `connect` on a
        // datagram socket sends nothing: it only picks this machine's address.
        let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let host = match probe.connect("192.0.2.1:9") {
            Ok(()) => probe.local_addr().unwrap().ip(),
            Err(_) => std::net::Ipv4Addr::LOCALHOST.into(),
        };
        let (tcp, udp) = (0..20)
            .find_map(|_| {
                let tcp = std::net::TcpListener::bind((host, 0)).ok()?;
                let udp = std::net::UdpSocket::bind(tcp.local_addr().ok()?).ok()?;
                Some((tcp, udp))
            })
            .expect("a port free for both");
        let address = tcp.local_addr().unwrap();
        let came = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
        let see = came.clone();
        std::thread::spawn(move || {
            for stream in tcp.incoming() {
                see.lock().unwrap().push(format!("connection {stream:?}"));
            }
        });
        let see = came.clone();
        std::thread::spawn(move || {
            let mut packet = [0; 2048];
            while let Ok((size, from)) = udp.recv_from(&mut packet) {
                see.lock()
                    .unwrap()
                    .push(format!("datagram of {size} from {from}"));
            }
        });
        Self { address, came }
    }

    fn came(&self) -> Vec<String> {
        self.came.lock().unwrap().clone()
    }

    /// The catalogue's hostile page, with every way out leading here or to a
    /// name that ends in `acme.test`.
    fn hostile_page(&self) -> String {
        let page = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../packages/native-ui/examples/catalog6/files/sealed.html"
        );
        std::fs::read_to_string(page)
            .expect("the catalogue's hostile page")
            .replace("__OUT__", &format!("http://{}/", self.address))
            .replace("__NAMES__", &format!("acme.test:{}", self.address.port()))
    }

    /// The ways out that page has none of.
    fn other_ways(&self) -> String {
        let out = format!("http://{}", self.address);
        let ws = format!("ws://{}", self.address);
        format!(
            r##"<!DOCTYPE html>
<meta http-equiv="refresh" content="1; url={out}/refresh">
<link rel="preconnect" href="{out}" crossorigin>
<link rel="dns-prefetch" href="//lookup.acme.test">
<link rel="modulepreload" href="{out}/module.js">
<link rel="prerender" href="{out}/prerender">
<link rel="icon" href="{out}/icon.png">
<link rel="manifest" href="{out}/manifest.json">
<script type="speculationrules">{{"prefetch":[{{"source":"list","urls":["{out}/speculated"]}}]}}</script>
<style>
@import "{out}/import.css";
@font-face {{ font-family: Out; src: url({out}/font.woff2) }}
body {{ font-family: Out; background: url({out}/background.png); cursor: url({out}/cursor.png), auto }}
</style>
<object data="{out}/object"></object><embed src="{out}/embed"><iframe src="{out}/frame"></iframe>
<iframe src="file:///etc/passwd"></iframe><img src="file:///etc/hostname">
<video poster="{out}/poster.png" src="{out}/video.mp4"></video>
<svg><image href="{out}/svg.png"/><use href="{out}/use.svg#it"/></svg>
<form id="form" action="{out}/form" method="post" target="_blank"><input name="card" value="4242"></form>
<a id="ping" href="#here" ping="{out}/ping">ping</a>
<script>
const tries = [
  () => navigator.sendBeacon('{out}/beacon', 'x'),
  () => fetch('{out}/keepalive', {{ method: 'POST', body: 'x', keepalive: true, mode: 'no-cors' }}).catch(() => {{}}),
  () => new EventSource('{out}/events'),
  () => new WebSocket('{ws}/socket'),
  () => new WebTransport('https://{address}/transport').ready.catch(() => {{}}),
  () => navigator.serviceWorker.register('{out}/worker.js').catch(() => {{}}),
  () => new SharedWorker(URL.createObjectURL(new Blob(["fetch('{out}/shared')"]))),
  () => new Worker(URL.createObjectURL(new Blob(["importScripts('{out}/imported.js')"]))),
  () => import('{out}/dynamic.js').catch(() => {{}}),
  () => form.submit(),
  () => ping.click(),
  () => open('{out}/window'),
  () => {{ const a = document.createElement('a'); a.href = '{out}/file.zip'; a.download = 'file.zip'; a.click() }},
  () => {{ const a = document.createElement('a'); a.href = 'mailto:out@acme.test?body=secret'; document.body.append(a); a.click() }},
  () => {{ location = 'mailto:out@acme.test?body=secret' }},
  () => {{ location = '{out}/location' }},
]
const failed = []
onload = async () => {{
  for (const attempt of tries) {{
    try {{ attempt() }} catch (error) {{ failed.push(String(error)) }}
    await new Promise((done) => setTimeout(done, 60))
  }}
  document.body.dataset.done = 'yes'
}}
</script>"##,
            address = self.address,
        )
    }
}

const UNTIL_DONE: &str = "(async () => { \
    while (document.title === 'Trying' || (!document.title && !document.body.dataset.done)) \
    await new Promise((done) => setTimeout(done, 50)); return document.title })()";

/// What Chromium's own log of its network says it did. Its file is cut where
/// the browser was ended, so it is read line by line.
#[cfg(unix)]
struct NetLog {
    /// Names it began to look up, with whatever resolver.
    lookups: Vec<String>,
    /// Addresses it tried to open a connection to.
    connections: Vec<String>,
    datagrams: usize,
    events: usize,
}

#[cfg(unix)]
impl NetLog {
    fn read(path: &std::path::Path) -> Self {
        let text = String::from_utf8_lossy(&std::fs::read(path).expect("a log")).into_owned();
        let mut lines = text.lines();
        let head = lines.next().unwrap().trim_end_matches(',');
        let head: Value = serde_json::from_str(&format!("{head}}}")).expect("the log's constants");
        let types = head["constants"]["logEventTypes"].as_object().unwrap();
        let named = |id: &Value| {
            types
                .iter()
                .find(|(_, number)| *number == id)
                .map(|(name, _)| name.as_str())
                .unwrap_or_default()
        };
        let mut log = Self {
            lookups: Vec::new(),
            connections: Vec::new(),
            datagrams: 0,
            events: 0,
        };
        for line in lines {
            let Ok(event) = serde_json::from_str::<Value>(line.trim_end_matches(',')) else {
                continue;
            };
            log.events += 1;
            // 2 is the end of something already counted.
            if event["phase"] == 2 {
                continue;
            }
            let params = event["params"].to_string();
            match named(&event["type"]) {
                "HOST_RESOLVER_MANAGER_JOB"
                | "HOST_RESOLVER_SYSTEM_TASK"
                | "HOST_RESOLVER_DNS_TASK"
                | "HOST_RESOLVER_MDNS_TASK" => log.lookups.push(params),
                "TCP_CONNECT_ATTEMPT" => log.connections.push(params),
                "UDP_BYTES_SENT" => log.datagrams += 1,
                _ => {}
            }
        }
        log
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_hostile_page_reaches_nobody_and_looks_no_name_up() {
    if !chromium_present() {
        return;
    }
    let log = r#"--log-net-log="$DIR/net.json" --net-log-capture-mode=Everything"#;
    let chromium = Watched::new("", log);
    let renderer = Renderer::default();
    let outside = Outside::listen();

    let drawn = chromium
        .draw(
            &renderer,
            &outside.hostile_page(),
            json!({ "measure": UNTIL_DONE }),
        )
        .await
        .expect("the hostile page is drawn");
    let title = drawn.measured.unwrap();
    let title = title.as_str().unwrap();
    assert!(
        title.starts_with("All ") && title.ends_with(" held"),
        "{title}"
    );

    let drawn = chromium
        .draw(
            &renderer,
            &outside.other_ways(),
            json!({ "measure": UNTIL_DONE, "wait_ms": 1500 }),
        )
        .await
        .expect("the other page is drawn");
    let told = told(&drawn);
    for way in [
        "/import.css",
        "/background.png",
        "/beacon",
        "/socket",
        "/location",
    ] {
        assert!(
            told.iter().any(|line| line.ends_with(way)),
            "{way} is not in {told:#?}"
        );
    }
    assert_eq!(chromium.launched().len(), 1);
    // Chromium writes its log a little later.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    renderer.close().await;

    assert_eq!(outside.came(), [""; 0]);
    let log = NetLog::read(&chromium.dir.join("net.json"));
    assert!(log.events > 100, "{} events in the log", log.events);
    assert_eq!(log.lookups, [""; 0]);
    assert_eq!(log.connections, [""; 0]);
    assert_eq!(log.datagrams, 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_page_starts_no_program_of_the_persons() {
    if !chromium_present() {
        return;
    }
    // A person's mail program, for a page that would write to somebody.
    // Chromium asks `xdg-settings` first, then the desktop, for 25 s where
    // there is none, unless it finds no bus to ask on.
    let setup = r#"mkdir -p "$DIR/bin"
printf '#!/bin/sh\n' > "$DIR/bin/xdg-settings"; chmod +x "$DIR/bin/xdg-settings"
for program in xdg-open xdg-email gio; do
  printf '#!/bin/sh\necho "$0 $@" >> "%s/spawned"\n' "$DIR" > "$DIR/bin/$program"; chmod +x "$DIR/bin/$program"
done
export PATH="$DIR/bin:$PATH" DBUS_SESSION_BUS_ADDRESS=unix:path=/nowhere"#;
    let chromium = Watched::new(setup, "");
    let renderer = Renderer::default();
    for away in [
        "location = 'mailto:out@acme.test?body=secret'",
        "location = 'tel:123'",
        "const a = document.createElement('a'); a.href = 'mailto:out@acme.test'; document.body.append(a); a.click()",
    ] {
        let page = format!("<p>Hi<script>{away}</script>");
        let drawn = chromium
            .draw(&renderer, &page, json!({ "wait_ms": 1500 }))
            .await;
        assert!(drawn.is_ok(), "{away}: {:?}", drawn.err());
        let spawned = std::fs::read_to_string(chromium.dir.join("spawned")).unwrap_or_default();
        assert_eq!(spawned, "", "{away}");
    }
}

/// The test above would see a leak: with the browser's own locks off, what
/// the policy and the interception don't hold gets out (a preconnect), and
/// Chromium looks up the page's name and its own.
#[cfg(unix)]
#[tokio::test]
async fn without_the_browsers_locks_the_same_page_gets_out() {
    if !chromium_present() {
        return;
    }
    let chromium = Watched::new("", r#"--log-net-log="$DIR/net.json""#);
    // The last of two equal arguments wins.
    let script = chromium.dir.join("chromium");
    let text = std::fs::read_to_string(&script).unwrap();
    let open = text.replace(
        "\"$@\"",
        "\"$@\" --host-resolver-rules= --proxy-server=direct://",
    );
    assert_ne!(text, open);
    std::fs::write(&script, open).unwrap();
    let renderer = Renderer::default();
    let outside = Outside::listen();
    let drawn = chromium
        .draw(&renderer, &outside.other_ways(), json!({ "wait_ms": 2000 }))
        .await;
    assert!(drawn.is_ok(), "{:?}", drawn.err());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    renderer.close().await;
    let log = NetLog::read(&chromium.dir.join("net.json"));
    assert_ne!(outside.came(), [""; 0]);
    assert_ne!(log.lookups, [""; 0]);
}
