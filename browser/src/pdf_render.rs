//! The Chromium side of `browser::render-pdf-page`: one page of a PDF held in
//! memory, drawn in a separate browser context.
//!
//! Fetch on the render page serves the PDF from memory. Context-wide
//! proxy settings block direct HTTP(S) even in other targets.

mod slots;
mod viewer;

pub(crate) use slots::RenderSlots;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::browser as cdp_browser;
use chromiumoxide::cdp::browser_protocol::emulation as cdp_emulation;
use chromiumoxide::cdp::browser_protocol::fetch as cdp_fetch;
use chromiumoxide::cdp::browser_protocol::network as cdp_network;
use chromiumoxide::cdp::browser_protocol::page::{self as cdp_page, CaptureScreenshotFormat};
use chromiumoxide::cdp::browser_protocol::target as cdp_target;
use futures::StreamExt;

use crate::functions::render_pdf_page::{Intercept, intercept_for, page_url};
use crate::session::{Sessions, SharedBrowser};

/// One render: what to draw and how.
pub struct Job {
    pub pdf: Vec<u8>,
    pub page: u32,
    pub png: bool,
    pub quality: u64,
    pub width: u32,
    pub height: u32,
    pub settle: Duration,
    pub load_timeout: Duration,
}

/// A drawn page and what the context's interception did on the way.
pub struct Rendered {
    pub image: Vec<u8>,
    pub fulfilled: u64,
    pub blocked: u64,
}

#[derive(Default)]
struct Tally {
    fulfilled: u64,
    blocked: u64,
}

/// A bound, non-listening socket reserves the proxy address until disposal.
/// Chromium applies the proxy to the whole context, including targets that
/// chromiumoxide 0.9 auto-attaches and resumes before we can enable Fetch.
pub struct RenderProxy(tokio::net::TcpSocket);

impl RenderProxy {
    pub fn reserve() -> std::io::Result<Self> {
        let socket = tokio::net::TcpSocket::new_v4()?;
        socket.bind(([127, 0, 0, 1], 0).into())?;
        Ok(Self(socket))
    }

    pub fn address(&self) -> std::io::Result<String> {
        Ok(format!("http://{}", self.0.local_addr()?))
    }

    pub fn context_params(&self) -> std::io::Result<cdp_target::CreateBrowserContextParams> {
        Ok(cdp_target::CreateBrowserContextParams::builder()
            .dispose_on_detach(true)
            .proxy_server(self.address()?)
            // Remove Chromium's implicit direct route for loopback hosts.
            .proxy_bypass_list("<-loopback>")
            .build())
    }
}

/// These resources can outlive the draw. Never hold a reference back to
/// the browser here, since it owns the guard if disposal fails.
pub(crate) struct RenderGuard {
    pub(crate) proxy: RenderProxy,
    _permit: slots::Permit,
}

impl RenderGuard {
    pub(crate) fn reserve(permit: slots::Permit) -> Result<Self, String> {
        let proxy =
            RenderProxy::reserve().map_err(|e| format!("failed to reserve render proxy: {e}"))?;
        Ok(Self {
            proxy,
            _permit: permit,
        })
    }
}

/// The owner keeps the render guard until disposal finishes, even when
/// the caller goes away while Chromium is still creating the context.
///
/// A launch of its own leaves a `chromium_provider` about half of the time:
/// the rest is for the browser's own Chromium to start and draw.
pub async fn render(
    sessions: &Arc<Sessions>,
    timeout_ms: u64,
    prepare: impl FnOnce() -> Result<Job, String>,
) -> Result<(Rendered, u64), String> {
    let provider_until = tokio::time::Instant::now() + Duration::from_millis(timeout_ms / 2);
    sessions
        .render_slots
        .run(timeout_ms, |permit| async move {
            let job = prepare()?;
            let bytes = job.pdf.len() as u64;
            let rendered = render_page(sessions, job, permit, provider_until).await?;
            Ok((rendered, bytes))
        })
        .await
}

async fn within_deadline<T>(
    timeout_ms: u64,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(Duration::from_millis(timeout_ms), work)
        .await
        .map_err(|_| format!("render_pdf_timeout_ms deadline exceeded ({timeout_ms} ms)"))?
}

async fn render_page(
    sessions: &Arc<Sessions>,
    job: Job,
    permit: slots::Permit,
    provider_until: tokio::time::Instant,
) -> Result<Rendered, String> {
    let (shared, active) = sessions.render_browser(provider_until).await?;
    let opener = shared.clone();
    let renderer = shared.clone();
    let guard = RenderGuard::reserve(permit)?;
    let params = guard
        .proxy
        .context_params()
        .map_err(|e| format!("failed to configure render proxy: {e}"))?;
    with_context(
        async move { opener.create_context(params, guard).await },
        move |context| async move { render_in(&renderer, &context, &job).await },
        move |context, guard| async move {
            let result = shared.dispose_context(context, guard).await;
            drop(active);
            result
        },
    )
    .await
}

/// Dropping the receiver cancels only the work. Creation must finish to
/// recover the context id, and disposal must finish before releasing it.
async fn with_context<C, G, T, Work, Dispose>(
    open: impl Future<Output = Result<(C, G), String>> + Send + 'static,
    work: impl FnOnce(C) -> Work + Send + 'static,
    dispose: impl FnOnce(C, G) -> Dispose + Send + 'static,
) -> Result<T, String>
where
    C: Clone + Send + 'static,
    G: Send + 'static,
    T: Send + 'static,
    Work: Future<Output = Result<T, String>> + Send,
    Dispose: Future<Output = Result<(), String>> + Send,
{
    let (mut send, receive) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (context, guard) = match open.await {
            Ok(context) => context,
            Err(error) => {
                let _ = send.send(Err(error));
                return;
            }
        };
        let result = tokio::select! {
            biased;
            _ = send.closed() => None,
            result = work(context.clone()) => Some(result),
        };
        let cleanup = dispose(context, guard).await;
        if let Some(result) = result {
            let _ = send.send(cleanup.and(result));
        }
    });
    receive
        .await
        .map_err(|_| "render task stopped".to_string())?
}

/// Poll the interception stream alongside the draw. There is no detached
/// pump task to outlive a cancelled or failed draw.
async fn with_pump<T, Pump>(
    draw: impl Future<Output = Result<T, String>>,
    pump: impl FnOnce(tokio::sync::oneshot::Receiver<()>) -> Pump,
) -> Result<T, String>
where
    Pump: Future<Output = Result<(), String>>,
{
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let pump = pump(stopped);
    tokio::pin!(pump);
    tokio::select! {
        biased;
        result = &mut pump => {
            result?;
            Err("PDF interception stream closed before capture".into())
        }
        result = draw => {
            let image = result?;
            // Stop accepting requests, but finish any CDP command already sent.
            let _ = stop.send(());
            pump.await?;
            Ok(image)
        },
    }
}

async fn render_in(
    shared: &SharedBrowser,
    context: &cdp_browser::BrowserContextId,
    job: &Job,
) -> Result<Rendered, String> {
    let mut params = cdp_target::CreateTargetParams::new("about:blank");
    params.browser_context_id = Some(context.clone());
    params.new_window = Some(true);
    let page = shared
        .open_page(params)
        .await
        .map_err(|e| format!("failed to open a render page: {e}"))?;

    // Nothing this context downloads is written anywhere.
    let deny = cdp_browser::SetDownloadBehaviorParams::builder()
        .behavior(cdp_browser::SetDownloadBehaviorBehavior::Deny)
        .browser_context_id(context.clone())
        .build()?;
    page.execute(deny)
        .await
        .map_err(|e| format!("failed to deny downloads in the render context: {e}"))?;

    // Listen before enabling, so no paused request goes unanswered.
    let mut paused = page
        .event_listener::<cdp_fetch::EventRequestPaused>()
        .await
        .map_err(|e| format!("failed to listen for requests: {e}"))?;
    page.execute(cdp_fetch::EnableParams::default())
        .await
        .map_err(|e| format!("failed to intercept requests: {e}"))?;

    let mut tally = Tally::default();
    let body = chromiumoxide::Binary::from(STANDARD.encode(&job.pdf));
    let drawn = with_pump(draw(&page, job, shared, context), |mut stop| {
        let page = &page;
        let tally = &mut tally;
        async move {
            loop {
                let event = tokio::select! {
                    biased;
                    _ = &mut stop => return Ok(()),
                    next = paused.next() => next.ok_or("PDF interception stream closed before capture")?,
                };
                answer(page, &event, &body, tally).await?;
            }
        }
    }).await;
    let _ = page.close().await;
    Ok(Rendered {
        image: drawn?,
        fulfilled: tally.fulfilled,
        blocked: tally.blocked,
    })
}

/// Count only commands that Chromium accepted.
impl Tally {
    fn record(&mut self, action: Intercept, result: Result<(), String>) -> Result<(), String> {
        result.map_err(|e| format!("PDF request interception failed: {e}"))?;
        match action {
            Intercept::Fulfill => self.fulfilled += 1,
            Intercept::Fail => self.blocked += 1,
        }
        Ok(())
    }
}

async fn answer(
    page: &Page,
    event: &cdp_fetch::EventRequestPaused,
    body: &chromiumoxide::Binary,
    tally: &mut Tally,
) -> Result<(), String> {
    let action = intercept_for(&event.request.method, &event.request.url);
    let outcome = match action {
        Intercept::Fulfill => {
            let params = cdp_fetch::FulfillRequestParams::builder()
                .request_id(event.request_id.clone())
                .response_code(200)
                .response_header(cdp_fetch::HeaderEntry::new(
                    "content-type",
                    "application/pdf",
                ))
                .response_header(cdp_fetch::HeaderEntry::new("cache-control", "no-store"))
                .body(body.clone())
                .build()?;
            page.execute(params).await.map(|_| ())
        }
        Intercept::Fail => page
            .execute(cdp_fetch::FailRequestParams::new(
                event.request_id.clone(),
                cdp_network::ErrorReason::BlockedByClient,
            ))
            .await
            .map(|_| ()),
    };
    tally.record(action, outcome.map_err(|e| e.to_string()))
}

/// Open the page, let the viewer draw, capture it.
///
/// The page keeps the browser's own pixel density (`frame_density`) rather
/// than the 1 a tab is held to: the PDF viewer draws in a frame of its own,
/// which follows the browser's density, and a page held to another one lays
/// the document out for a window that many times wider. The capture is
/// scaled back, so the image is `width` x `height` pixels either way.
async fn draw(
    page: &Page,
    job: &Job,
    shared: &SharedBrowser,
    context: &cdp_browser::BrowserContextId,
) -> Result<Vec<u8>, String> {
    let density = shared.frame_density;
    let density = if density.is_finite() && density >= 1.0 {
        density
    } else {
        1.0
    };
    page.execute(cdp_emulation::SetDeviceMetricsOverrideParams::new(
        i64::from(job.width),
        i64::from(job.height),
        density,
        false,
    ))
    .await
    .map_err(|e| format!("failed to size the render page: {e}"))?;

    tokio::time::timeout(job.load_timeout, async {
        page.goto(page_url(job.page))
            .await
            .map_err(|e| format!("the PDF did not load: {e}"))?;
        viewer::wait(page, shared, context, job.page)
            .await
            .map_err(|e| format!("PDF viewer did not load the document: {e}"))
    })
    .await
    .map_err(|_| {
        format!(
            "PDF viewer did not show the fitted page within {} ms",
            job.load_timeout.as_millis()
        )
    })??;
    if !job.settle.is_zero() {
        tokio::time::sleep(job.settle).await;
    }

    let clip = cdp_page::Viewport {
        x: 0.0,
        y: 0.0,
        width: f64::from(job.width),
        height: f64::from(job.height),
        scale: 1.0 / density,
    };
    let mut params = cdp_page::CaptureScreenshotParams::builder().clip(clip);
    params = if job.png {
        params.format(CaptureScreenshotFormat::Png)
    } else {
        params
            .format(CaptureScreenshotFormat::Jpeg)
            .quality(job.quality.clamp(1, 100) as i64)
    };
    let shot = page
        .execute(params.build())
        .await
        .map_err(|e| format!("capturing the page failed: {e}"))?;
    let image = STANDARD
        .decode(String::from(shot.result.data))
        .map_err(|e| format!("capturing the page returned bad data: {e}"))?;
    if image.is_empty() {
        return Err("capturing the page returned no image".to_string());
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::pending;
    use tokio::sync::oneshot;

    #[test]
    fn only_acknowledged_interceptions_are_counted() {
        let mut tally = Tally::default();
        for action in [Intercept::Fulfill, Intercept::Fail] {
            let error = tally.record(action, Err("rejected".into())).unwrap_err();
            assert!(error.contains("rejected"));
        }
        assert_eq!((tally.fulfilled, tally.blocked), (0, 0));
        tally.record(Intercept::Fulfill, Ok(())).unwrap();
        assert_eq!((tally.fulfilled, tally.blocked), (1, 0));
        tally.record(Intercept::Fail, Ok(())).unwrap();
        assert_eq!((tally.fulfilled, tally.blocked), (1, 1));
    }

    #[tokio::test]
    async fn capture_fails_if_interception_ends_or_returns_an_error() {
        let draw = || async { Ok(()) };
        let closed = with_pump(draw(), |_| async { Ok(()) }).await.unwrap_err();
        assert!(closed.contains("closed"), "{closed}");
        let failed = with_pump(draw(), |_| async { Err("rejected".into()) })
            .await
            .unwrap_err();
        assert_eq!(failed, "rejected");
    }

    #[tokio::test]
    async fn completed_draw_waits_for_a_pending_interception_failure() {
        let (ack, pending_ack) = oneshot::channel();
        let capture = with_pump(async { Ok("image") }, |stop| async move {
            // The command is in flight before the draw completes.
            let result = pending_ack.await.unwrap();
            drop(stop);
            result
        });
        tokio::pin!(capture);
        assert!(futures::poll!(&mut capture).is_pending());
        ack.send(Err("late rejection".to_string())).unwrap();
        assert_eq!(capture.await.unwrap_err(), "late rejection");
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_stops_a_stalled_render_and_allows_disposal() {
        let (disposed, done) = oneshot::channel();
        let work = with_context(
            async { Ok((42, ())) },
            |_| pending::<Result<(), String>>(),
            move |id, ()| async move {
                disposed.send(id).unwrap();
                Ok(())
            },
        );
        let start = tokio::time::Instant::now();
        let error = within_deadline(500, work).await.unwrap_err();
        assert!(error.contains("render_pdf_timeout_ms"), "{error}");
        assert_eq!(start.elapsed(), Duration::from_millis(500));
        assert_eq!(done.await.unwrap(), 42);
    }

    #[tokio::test]
    async fn failed_disposal_rejects_a_successful_capture() {
        let capture = with_context(
            async { Ok((42, ())) },
            |_| async { Ok("image") },
            |_, ()| async { Err("disposal failed".into()) },
        )
        .await;
        assert_eq!(capture.unwrap_err(), "disposal failed");
    }

    #[tokio::test]
    async fn cancellation_during_creation_still_disposes_the_context() {
        let (created, creating) = oneshot::channel();
        let (disposed, done) = oneshot::channel();
        let render = with_context::<_, _, (), _, _>(
            async move { Ok((creating.await.unwrap(), ())) },
            |_: u32| async { panic!("cancelled before creation finished") },
            move |id, ()| async move {
                disposed.send(id).unwrap();
                Ok(())
            },
        );
        let mut render = Box::pin(render);
        assert!(futures::poll!(&mut render).is_pending());
        drop(render);
        created.send(42).unwrap();
        assert_eq!(done.await.unwrap(), 42);
    }

    async fn check_cleanup(cancel: bool) {
        let (running, started) = oneshot::channel();
        let (fail, failed) = oneshot::channel();
        let (pump, mut stopped) = oneshot::channel::<()>();
        let (disposed, done) = oneshot::channel();
        let render = with_context(
            async { Ok((42, ())) },
            move |_| {
                with_pump(
                    async move {
                        failed.await.unwrap();
                        Err::<(), _>("draw failed".to_string())
                    },
                    |_| async move {
                        running.send(()).unwrap();
                        pending::<()>().await;
                        drop(pump);
                        Ok(())
                    },
                )
            },
            move |id, ()| async move {
                assert_eq!(
                    stopped.try_recv(),
                    Err(oneshot::error::TryRecvError::Closed)
                );
                disposed.send(id).unwrap();
                Ok(())
            },
        );
        let mut render = Box::pin(render);
        assert!(futures::poll!(&mut render).is_pending());
        started.await.unwrap();
        if cancel {
            drop(render);
        } else {
            fail.send(()).unwrap();
            assert_eq!(render.await.unwrap_err(), "draw failed");
        }
        assert_eq!(done.await.unwrap(), 42);
    }

    #[tokio::test]
    async fn cancelling_a_draw_stops_the_pump_and_disposes_the_context() {
        check_cleanup(true).await;
    }

    #[tokio::test]
    async fn a_draw_error_stops_the_pump_and_disposes_the_context() {
        check_cleanup(false).await;
    }
}
