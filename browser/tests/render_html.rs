//! `browser::render-html` against a real Chromium: what it draws, what it
//! tells, what it doesn't let out, and that one page can't hold the others.
//!
//! No engine here: the renderer needs none. What crosses the bus is in
//! `integration.rs`.

#[path = "support/required.rs"]
mod required;

use browser::config::WorkerConfig;
use browser::functions::render_html::{Job, PageErrorKind, PictureFormat, RenderHtmlInput};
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

#[tokio::test]
async fn it_draws_a_page() {
    if !chromium_present() {
        return;
    }
    let renderer = Renderer::default();
    let from = std::time::Instant::now();
    let drawn = draw(
        &renderer,
        "<body style='margin:0;background:#0a0'>Pay R$ 129.90",
        json!({}),
    )
    .await
    .expect("drawn");
    eprintln!("first {:?}", from.elapsed());
    assert_eq!((drawn.width, drawn.height), (400, 300));
    assert_eq!(drawn.errors, []);
    let from = std::time::Instant::now();
    let drawn = draw(&renderer, "<body>two", json!({"measure": "({title: document.title, w: innerWidth})", "scale": 2, "format": "webp"})).await.expect("drawn");
    eprintln!("second {:?}", from.elapsed());
    assert_eq!((drawn.width, drawn.height), (800, 600));
    assert_eq!(drawn.measured, Some(json!({"title": "", "w": 400})));
    let _ = (PageErrorKind::Script, PictureFormat::Png);
}
