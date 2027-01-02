//! Pictures of the screens. The `browser` worker draws a page where nothing
//! reaches the network, and the picture is kept in `shots/` by what it is a
//! picture of: the same version at the same width is drawn once. What looks
//! wrong with it is measured in the same drawing, and kept beside it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::check::measured::{self, Measured, Under};
use crate::error::{Refusal, Res, bad, codes, refuse};
use crate::folder::fonts::look;
use crate::folder::names::Rel;
use crate::folder::{MAX_FILE, Store};
use crate::page::version::{Source, Version};
use crate::ready::{Ready, is_want};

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
    /// Waits this long after the page is there, before the picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
    pub timeout_ms: u64,
}

/// What a page has to draw itself in. Whoever looks waits 20 s, and a page
/// that never ends should say so in that time.
const PAGE_MS: u64 = 15_000;
/// What a page that shows nothing is given to draw itself with a script.
const LATE_MS: u64 = 2_000;
/// How long a page that can't be drawn isn't tried again.
const REST: Duration = Duration::from_secs(120);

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
            wait_ms: None,
            timeout_ms: PAGE_MS,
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

/// The refusal of a page that was drawn and couldn't be measured.
pub const UNMEASURED: &str = "measure_failed";

/// Draws pages. Behind a trait, so that no test needs a browser.
#[async_trait::async_trait]
pub trait Browser: Send + Sync + 'static {
    async fn render(&self, page: Render) -> Res<Rendered>;
    /// Whether it can.
    async fn readiness(&self) -> Ready;
    /// Begins to bring what it lacks.
    async fn install(&self) -> Res<()>;
}

/// Renders asked for at once: the browser does two, and a queue there costs
/// each of them its time.
const AT_ONCE: usize = 2;

pub struct Pictures {
    browser: Arc<dyn Browser>,
    turns: tokio::sync::Semaphore,
    /// Screens being drawn now: whoever asks for the same one waits for it.
    making: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Versions that couldn't be drawn, and why: asked for again and again, one
    /// that never ends would keep the browser from the others.
    failed: Mutex<HashMap<String, (Instant, Refusal)>>,
    /// Why the last one couldn't be made, when it was the browser's fault.
    trouble: Mutex<Option<Refusal>>,
    /// Pictures somebody waits for now.
    waited_for: watch::Sender<usize>,
}

/// Counts one of them for as long as it is there.
struct Waiting<'a>(&'a watch::Sender<usize>);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

impl Pictures {
    pub fn new(browser: Arc<dyn Browser>) -> Self {
        Self {
            browser,
            turns: tokio::sync::Semaphore::new(AT_ONCE),
            making: Mutex::default(),
            failed: Mutex::default(),
            trouble: Mutex::default(),
            waited_for: watch::Sender::new(0),
        }
    }

    fn waiting(&self) -> Waiting<'_> {
        self.waited_for.send_modify(|count| *count += 1);
        Waiting(&self.waited_for)
    }

    /// Comes back once nobody waits for a picture.
    pub async fn nobody_waits(&self) {
        // The sender lives as long as this does.
        let _ = self
            .waited_for
            .subscribe()
            .wait_for(|count| *count == 0)
            .await;
    }

    /// Why there are no pictures now. `None` when there are, or nobody knows.
    pub fn trouble(&self) -> Option<Refusal> {
        self.trouble
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub async fn readiness(&self) -> Ready {
        self.browser.readiness().await
    }

    pub async fn install(&self) -> Res<()> {
        self.browser.install().await
    }

    /// The last picture failed for want of a browser.
    pub fn wants_browser(&self) -> bool {
        self.trouble().is_some_and(|refusal| is_want(&refusal))
    }

    /// Forgets that there was no browser. Whether anybody was told so.
    pub fn forget_want(&self) -> bool {
        let mut trouble = self.trouble.lock().unwrap_or_else(PoisonError::into_inner);
        trouble.take_if(|refusal| is_want(refusal)).is_some()
    }

    pub async fn render(&self, page: Render) -> Res<Rendered> {
        let _waiting = self.waiting();
        let _turn = self.turns.acquire().await;
        let drawn = self.browser.render(page).await;
        let mut trouble = self.trouble.lock().unwrap_or_else(PoisonError::into_inner);
        *trouble = match &drawn {
            Err(refusal) if refusal.code == codes::OFFLINE => Some(refusal.clone()),
            _ => None,
        };
        drawn
    }

    /// The picture of a screen at `width` pixels.
    pub async fn shot(&self, store: &Arc<Store>, screen: &Screen, width: u32) -> Res<Vec<u8>> {
        let _waiting = self.waiting();
        let drawn = self.draw(store, screen, width, false, &[]).await?;
        Ok(drawn.bytes)
    }

    /// The picture, with what looks wrong and what is under each of the
    /// points, which are in fractions of the screen.
    pub async fn seen(
        &self,
        store: &Arc<Store>,
        screen: &Screen,
        width: u32,
        points: &[(f64, f64)],
    ) -> Res<Drawn> {
        let _waiting = self.waiting();
        self.draw(store, screen, width, true, points).await
    }

    fn failure(&self, version_id: &str) -> Option<Refusal> {
        let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, refusal) = failed.get(version_id)?;
        (at.elapsed() < REST).then(|| refusal.clone())
    }

    fn fail(&self, version_id: &str, refusal: &Refusal) {
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed.retain(|_, (at, _)| at.elapsed() < REST);
        failed.insert(version_id.to_string(), (Instant::now(), refusal.clone()));
    }

    async fn draw(
        &self,
        store: &Arc<Store>,
        screen: &Screen,
        width: u32,
        measure: bool,
        points: &[(f64, f64)],
    ) -> Res<Drawn> {
        let Screen {
            canvas_id,
            version_id,
            version,
        } = screen;
        if !matches!(version.source, Source::Page(_)) {
            return Err(refuse(codes::UNSUPPORTED, "a still screen has one size"));
        }
        let (w, h) = (side(version.w), side(version.h));
        let scale = f64::from(width) / f64::from(w);
        if !(0.25..=3.0).contains(&scale)
            || f64::from(w) * f64::from(h) * scale * scale > MOST_PIXELS
        {
            return Err(bad(format!(
                "this screen has no picture {width} pixels wide"
            )));
        }
        let place = |name: String| {
            Rel::parse(&format!("shots/{version_id}-{name}"))
                .ok_or_else(|| bad("this is no version"))
        };
        let picture = place(format!("{width}.png"))?;
        let report = place("check.json".to_string())?;
        let path = Some(store.folder_of(canvas_id).join(picture.as_str()));
        let gate = {
            let mut making = self.making.lock().unwrap_or_else(PoisonError::into_inner);
            making.retain(|_, gate| Arc::strong_count(gate) > 1);
            making
                .entry(format!("{canvas_id}/{version_id}"))
                .or_default()
                .clone()
        };
        let _alone = gate.lock().await;
        let at = (picture.clone(), report.clone());
        let (had, known) = look(store, canvas_id, move |canvas| {
            let had = canvas.dir.read(&at.0, 4 * MAX_FILE)?;
            let known = canvas.dir.read(&at.1, MAX_FILE)?;
            let known = known.and_then(|(bytes, _)| Measured::from_bytes(&bytes));
            Ok((had.map(|(bytes, _)| bytes), known))
        })
        .await?;
        let had = match had {
            Some(bytes) if points.is_empty() && (known.is_some() || !measure) => {
                return Ok(Drawn {
                    bytes,
                    path,
                    measured: known,
                    under: Vec::new(),
                });
            }
            had => had,
        };
        if let Some(refusal) = self.failure(version_id) {
            return Err(refusal);
        }
        let (html, lines) = {
            let version = version.clone();
            look(store, canvas_id, move |canvas| {
                let whole = canvas.whole(&version)?.html;
                let Source::Page(sha) = &version.source else {
                    return Ok((whole, false));
                };
                let count = |bytes: &[u8]| bytes.iter().filter(|byte| **byte == b'\n').count();
                let lines = count(&canvas.bytes(sha)?) == count(whole.as_bytes());
                Ok((whole, lines))
            })
            .await?
        };
        let late = html.contains("<script");
        let page = Render::of(html, w, h);
        let page = Render {
            scale: Some(scale),
            measure: Some(measured::script(w, h, page.clip.is_some(), points)),
            ..page
        };
        let drawn = match self.render(page.clone()).await {
            // A picture never depends on what is said of it.
            Err(refusal) if refusal.code == UNMEASURED && had.is_none() => {
                let page = Render {
                    measure: None,
                    ..page.clone()
                };
                self.render(page).await?
            }
            Err(refusal) if refusal.code == UNMEASURED => Rendered::default(),
            Err(refusal) => {
                if refusal.code == codes::UNSUPPORTED {
                    self.fail(version_id, &refusal);
                }
                return Err(refusal);
            }
            Ok(drawn) => drawn,
        };
        let understood = |drawn: &mut Rendered| {
            let said = drawn.measured.take()?;
            measured::understand(said, &drawn.errors, lines)
        };
        let mut drawn = drawn;
        let mut said = understood(&mut drawn);
        if late && said.as_ref().is_some_and(|(said, _)| said.is_blank()) {
            // It may draw itself after a moment: whoever plays it sees that.
            let page = Render {
                wait_ms: Some(LATE_MS),
                ..page
            };
            drawn = self.render(page).await?;
            said = understood(&mut drawn);
        }
        let (measured, under) = said.map_or((known, Vec::new()), |(new, under)| (Some(new), under));
        let bytes = match had {
            Some(bytes) => bytes,
            None => decode(&drawn.data)?,
        };
        let kept = (bytes.clone(), measured.clone());
        let is_kept = look(store, canvas_id, move |canvas| {
            let written = canvas
                .dir
                .write(&picture, &kept.0)
                .and_then(|_| match kept.1 {
                    Some(measured) => canvas.dir.write(&report, &measured.to_bytes()).map(drop),
                    None => Ok(()),
                });
            match written {
                // Somebody waits for it, and it is here.
                Err(refusal) if refusal.code == codes::DISK => {
                    tracing::warn!(canvas = %canvas.id, "a picture isn't kept: {refusal}");
                    Ok(false)
                }
                written => written.map(|()| true),
            }
        })
        .await?;
        Ok(Drawn {
            bytes,
            path: path.filter(|_| is_kept),
            measured,
            under,
        })
    }
}

/// A screen as it was at one moment.
#[derive(Debug, Clone)]
pub struct Screen {
    pub canvas_id: String,
    pub version_id: String,
    pub version: Version,
}

pub struct Drawn {
    pub bytes: Vec<u8>,
    /// Missing: it couldn't be written.
    pub path: Option<PathBuf>,
    /// Missing: the page couldn't be measured.
    pub measured: Option<Measured>,
    /// One for each point, when they could be asked for.
    pub under: Vec<Option<Under>>,
}

fn side(points: i32) -> u32 {
    u32::try_from(points).unwrap_or(1).max(1)
}

pub fn decode(data: &str) -> Res<Vec<u8>> {
    STANDARD.decode(data).map_err(|_| {
        refuse(
            codes::OFFLINE,
            "the browser worker answered with no picture",
        )
    })
}
