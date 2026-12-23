//! Pictures of the screens. The `browser` worker draws a page where nothing
//! reaches the network, and the picture is kept in `shots/` by what it is a
//! picture of: the same version at the same width is drawn once.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Refusal, Res, bad, codes, refuse};
use crate::folder::fonts::on;
use crate::folder::names::Rel;
use crate::folder::{MAX_FILE, Store};
use crate::page::version::{Source, Version};

/// What `browser::render-html` is asked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Render {
    pub html: String,
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_page: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<Clip>,
}

/// The windows the browser opens, in points.
const WINDOW: std::ops::RangeInclusive<u32> = 200..=3_840;
/// What it draws in one picture.
pub const MOST_PIXELS: f64 = 40_000_000.0;

impl Render {
    /// A screen as large as it is: one that no window can be as large as is
    /// cut out of the page.
    pub fn of(html: String, w: u32, h: u32) -> Self {
        let window = |side: u32| side.clamp(*WINDOW.start(), *WINDOW.end());
        let (width, height) = (window(w), window(h));
        Self {
            html,
            width,
            height,
            scale: None,
            full_page: None,
            measure: None,
            clip: ((width, height) != (w, h)).then(|| Clip {
                x: 0.0,
                y: 0.0,
                w: f64::from(w),
                h: f64::from(h),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Clip {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What it answers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Rendered {
    pub data: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub measured: Option<Value>,
    #[serde(default)]
    pub errors: Vec<PageError>,
}

/// Something that went wrong in the page while it was drawn.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PageError {
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub line: Option<u32>,
}

/// Draws pages. Behind a trait, so that no test needs a browser.
#[async_trait::async_trait]
pub trait Browser: Send + Sync + 'static {
    async fn render(&self, page: Render) -> Res<Rendered>;
}

/// Renders asked for at once: the browser does two, and a queue there costs
/// each of them its time.
const AT_ONCE: usize = 2;

pub struct Pictures {
    browser: Arc<dyn Browser>,
    turns: tokio::sync::Semaphore,
    /// Pictures being made now: whoever asks for the same one waits for it.
    making: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Why the last one couldn't be made, when it was the browser's fault.
    trouble: Mutex<Option<Refusal>>,
}

impl Pictures {
    pub fn new(browser: Arc<dyn Browser>) -> Self {
        Self {
            browser,
            turns: tokio::sync::Semaphore::new(AT_ONCE),
            making: Mutex::default(),
            trouble: Mutex::default(),
        }
    }

    /// Why there are no pictures now. `None` when there are, or nobody knows.
    pub fn trouble(&self) -> Option<Refusal> {
        self.trouble
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub async fn render(&self, page: Render) -> Res<Rendered> {
        let _turn = self.turns.acquire().await;
        let drawn = self.browser.render(page).await;
        let mut trouble = self.trouble.lock().unwrap_or_else(PoisonError::into_inner);
        *trouble = match &drawn {
            Err(refusal) if refusal.code == codes::OFFLINE => Some(refusal.clone()),
            _ => None,
        };
        drawn
    }

    /// The picture of a page at `width` pixels, and where it is on disk.
    pub async fn shot(
        &self,
        store: &Arc<Store>,
        canvas_id: &str,
        version_id: &str,
        version: &Version,
        width: u32,
    ) -> Res<(Vec<u8>, PathBuf)> {
        if !matches!(version.source, Source::Page(_)) {
            return Err(refuse(codes::UNSUPPORTED, "a still screen has one size"));
        }
        let (w, h) = (points(version.w), points(version.h));
        let scale = f64::from(width) / f64::from(w);
        if !(0.25..=3.0).contains(&scale)
            || f64::from(w) * f64::from(h) * scale * scale > MOST_PIXELS
        {
            return Err(bad(format!(
                "this screen has no picture {width} pixels wide"
            )));
        }
        let name = format!("shots/{version_id}-{width}.png");
        let place = Rel::parse(&name).ok_or_else(|| bad("this is no version"))?;
        let path = store.folder_of(canvas_id).join(&name);
        let gate = {
            let mut making = self.making.lock().unwrap_or_else(PoisonError::into_inner);
            making.retain(|_, gate| Arc::strong_count(gate) > 1);
            making
                .entry(format!("{canvas_id}/{name}"))
                .or_default()
                .clone()
        };
        let _alone = gate.lock().await;
        let at = place.clone();
        let had = on(store, canvas_id, move |canvas| {
            canvas.dir.read(&at, 4 * MAX_FILE)
        })
        .await?;
        if let Some((bytes, _)) = had {
            return Ok((bytes, path));
        }
        let html = {
            let version = version.clone();
            on(store, canvas_id, move |canvas| canvas.whole(&version))
                .await?
                .html
        };
        let drawn = self
            .render(Render {
                scale: Some(scale),
                ..Render::of(html, w, h)
            })
            .await?;
        let bytes = decode(&drawn.data)?;
        let kept = bytes.clone();
        on(store, canvas_id, move |canvas| {
            canvas.dir.write(&place, &kept).map(|_| ())
        })
        .await?;
        Ok((bytes, path))
    }
}

fn points(side: i32) -> u32 {
    u32::try_from(side).unwrap_or(1).max(1)
}

pub fn decode(data: &str) -> Res<Vec<u8>> {
    STANDARD.decode(data).map_err(|_| {
        refuse(
            codes::OFFLINE,
            "the browser worker answered with no picture",
        )
    })
}
