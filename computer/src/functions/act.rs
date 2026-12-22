//! `computer::act` — drive the desktop by coordinate (pointer and keyboard,
//! in the pixels of the latest screenshot) or by `ref` (an accessibility
//! action on an element from `computer::observe`/`computer::find`).

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::driver::{Driver, Screen};
use crate::semantic::{MAX_SET_VALUE_CHARS, SemanticError, SemanticSession, Verb};
use crate::session::Session;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ActInput {
    pub session_id: String,
    /// By coordinate: `click`, `right_click`, `double_click`, `move`, `drag`,
    /// `scroll`, `type`, `press`, or `hotkey`. By `ref`: `invoke`,
    /// `set_value` (with `text`), `toggle`, or `select`.
    pub action: String,
    /// Element ref from `computer::observe` (include_a11y) or
    /// `computer::find`, for invoke/set_value/toggle/select. Refs die when a
    /// newer observe/find replaces them or a coordinate action runs.
    #[serde(default)]
    pub r#ref: Option<String>,
    /// Target x (pixels; a fraction is rounded to the nearest). Required for
    /// click/right_click/double_click/move and the drag start; the scroll
    /// anchor defaults to screen center.
    #[serde(default)]
    pub x: Option<f64>,
    /// Target y (pixels).
    #[serde(default)]
    pub y: Option<f64>,
    /// Drag end x (with `to_y`), for `action=drag`.
    #[serde(default)]
    pub to_x: Option<f64>,
    /// Drag end y.
    #[serde(default)]
    pub to_y: Option<f64>,
    /// Mouse button for `drag` (`left`, `right`, `middle`). Default `left`.
    #[serde(default)]
    pub button: Option<String>,
    /// Text to type (`type`) or the value to set (`set_value`).
    #[serde(default)]
    pub text: Option<String>,
    /// Keys for `press`/`hotkey`: a single key (`["enter"]`) or a chord
    /// (`["ctrl", "c"]`).
    #[serde(default)]
    pub keys: Option<Vec<String>>,
    /// Horizontal scroll amount for `action=scroll`. Default 0.
    #[serde(default)]
    pub scroll_x: Option<i64>,
    /// Vertical scroll amount for `action=scroll`; positive scrolls down.
    /// Default 3.
    #[serde(default)]
    pub scroll_y: Option<i64>,
    /// `scroll` by distance instead of notches, in pixels: positive scrolls
    /// right. About 50 px make a notch; what is left over counts toward the
    /// next call of the same drag. Exclusive with scroll_x/scroll_y.
    #[serde(default)]
    pub scroll_px_x: Option<f64>,
    /// Like `scroll_px_x`, positive scrolls down.
    #[serde(default)]
    pub scroll_px_y: Option<f64>,
    /// The control token of the person driving the desktop. Only the app that
    /// took control has one; agents leave it out.
    #[serde(default)]
    pub control_token: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActOutput {
    pub ok: bool,
    /// What was done, for the transcript.
    pub detail: String,
}

/// Pixels of a finger drag per wheel notch.
const PX_PER_NOTCH: f64 = 50.0;
/// Most notches one call by distance sends; the rest is dropped, so a fling
/// never runs on.
const MAX_PX_NOTCHES: f64 = 20.0;
/// A pause this long, or an anchor that moved further than `ANCHOR_SLACK`, is
/// a new drag.
const DRAG_IDLE: Duration = Duration::from_secs(1);
const ANCHOR_SLACK: i64 = 8;

/// What a drag has scrolled short of a whole notch, per session.
#[derive(Default)]
pub(crate) struct ScrollCarry {
    rem: (f64, f64),
    anchor: (i64, i64),
    at: Option<Instant>,
}

impl ScrollCarry {
    /// The whole notches `px` adds up to at `anchor`, keeping the remainder.
    fn notches(&mut self, anchor: (i64, i64), px: (f64, f64), now: Instant) -> (i64, i64) {
        let moved = (anchor.0 - self.anchor.0).abs() > ANCHOR_SLACK
            || (anchor.1 - self.anchor.1).abs() > ANCHOR_SLACK;
        if moved || self.at.is_none_or(|at| now.duration_since(at) > DRAG_IDLE) {
            self.rem = (0.0, 0.0);
        }
        self.anchor = anchor;
        self.at = Some(now);
        let take = |rem: &mut f64, px: f64| {
            // The other direction starts afresh.
            if *rem * px < 0.0 {
                *rem = 0.0;
            }
            let total = *rem + px;
            *rem = total % PX_PER_NOTCH;
            (total / PX_PER_NOTCH)
                .trunc()
                .clamp(-MAX_PX_NOTCHES, MAX_PX_NOTCHES) as i64
        };
        (take(&mut self.rem.0, px.0), take(&mut self.rem.1, px.1))
    }

    /// Make the last call look `by` older.
    #[cfg(test)]
    fn age(&mut self, by: Duration) {
        self.at = self.at.and_then(|at| at.checked_sub(by));
    }
}

/// A validated coordinate action, ready to dispatch.
enum Physical {
    Click(i64, i64),
    RightClick(i64, i64),
    DoubleClick(i64, i64),
    Move(i64, i64),
    Scroll {
        x: i64,
        y: i64,
        sx: i64,
        sy: i64,
        /// A distance still to turn into `sx`/`sy` (see [`ScrollCarry`]).
        px: Option<(f64, f64)>,
    },
    Drag {
        from: (i64, i64),
        to: (i64, i64),
        button: String,
    },
    Type(String),
    Keys(Vec<String>),
}

/// The nearest pixel of `v` on a side of `side` pixels. A point inside the
/// last half pixel stays on the desktop instead of rounding off its edge.
fn pixel(v: f64, side: u32) -> i64 {
    let rounded = v.round() as i64;
    if rounded == i64::from(side) && v < f64::from(side) {
        rounded - 1
    } else {
        rounded
    }
}

fn point(x: f64, y: f64, screen: Screen) -> (i64, i64) {
    (pixel(x, screen.width), pixel(y, screen.height))
}

fn require_xy(req: &ActInput, screen: Screen) -> Result<(i64, i64), Error> {
    match (req.x, req.y) {
        (Some(x), Some(y)) => Ok(point(x, y, screen)),
        _ => Err(Error::Handler(format!(
            "action '{}' needs x and y",
            req.action
        ))),
    }
}

/// The actions `plan` dispatches by coordinate.
fn is_coordinate(action: &str) -> bool {
    matches!(
        action,
        "click"
            | "left_click"
            | "right_click"
            | "double_click"
            | "move"
            | "move_cursor"
            | "scroll"
            | "drag"
            | "type"
            | "press"
            | "hotkey"
            | "key"
    )
}

fn plan(req: &ActInput, screen: Screen) -> Result<Physical, Error> {
    let by_distance = req.scroll_px_x.is_some() || req.scroll_px_y.is_some();
    if by_distance {
        if req.action != "scroll" {
            return Err(invalid(
                "scroll_px_x/scroll_px_y are only for action=scroll",
            ));
        }
        if req.scroll_x.is_some() || req.scroll_y.is_some() {
            return Err(invalid(
                "scroll by distance (scroll_px_*) or by notches (scroll_x/scroll_y), not both",
            ));
        }
    }
    Ok(match req.action.as_str() {
        "click" | "left_click" => {
            let (x, y) = require_xy(req, screen)?;
            Physical::Click(x, y)
        }
        "right_click" => {
            let (x, y) = require_xy(req, screen)?;
            Physical::RightClick(x, y)
        }
        "double_click" => {
            let (x, y) = require_xy(req, screen)?;
            Physical::DoubleClick(x, y)
        }
        "move" | "move_cursor" => {
            let (x, y) = require_xy(req, screen)?;
            Physical::Move(x, y)
        }
        "scroll" => Physical::Scroll {
            x: req
                .x
                .map_or(i64::from(screen.width) / 2, |x| pixel(x, screen.width)),
            y: req
                .y
                .map_or(i64::from(screen.height) / 2, |y| pixel(y, screen.height)),
            sx: req.scroll_x.unwrap_or(0),
            sy: req.scroll_y.unwrap_or(if by_distance { 0 } else { 3 }),
            px: by_distance.then(|| {
                (
                    req.scroll_px_x.unwrap_or(0.0),
                    req.scroll_px_y.unwrap_or(0.0),
                )
            }),
        },
        "drag" => {
            let from = require_xy(req, screen)?;
            let to = match (req.to_x, req.to_y) {
                (Some(tx), Some(ty)) => point(tx, ty, screen),
                _ => {
                    return Err(Error::Handler(
                        "action 'drag' needs to_x and to_y".to_string(),
                    ));
                }
            };
            Physical::Drag {
                from,
                to,
                button: req.button.clone().unwrap_or_else(|| "left".into()),
            }
        }
        "type" => Physical::Type(
            req.text
                .clone()
                .ok_or_else(|| Error::Handler("action 'type' needs text".to_string()))?,
        ),
        "press" | "hotkey" | "key" => {
            Physical::Keys(req.keys.clone().filter(|k| !k.is_empty()).ok_or_else(|| {
                Error::Handler(format!(
                    "action '{}' needs a non-empty keys array",
                    req.action
                ))
            })?)
        }
        other => {
            return Err(Error::Handler(format!(
                "unknown action '{other}' (by coordinate: click, right_click, double_click, \
                 move, drag, scroll, type, press, hotkey; by ref: invoke, set_value, toggle, select)"
            )));
        }
    })
}

async fn dispatch(driver: &Arc<dyn Driver>, p: Physical) -> Result<String, Error> {
    Ok(match p {
        Physical::Click(x, y) => {
            driver.left_click(x, y).await.map_err(Error::Handler)?;
            format!("left click at ({x}, {y})")
        }
        Physical::RightClick(x, y) => {
            driver.right_click(x, y).await.map_err(Error::Handler)?;
            format!("right click at ({x}, {y})")
        }
        Physical::DoubleClick(x, y) => {
            driver.double_click(x, y).await.map_err(Error::Handler)?;
            format!("double click at ({x}, {y})")
        }
        Physical::Move(x, y) => {
            driver.move_cursor(x, y).await.map_err(Error::Handler)?;
            format!("move to ({x}, {y})")
        }
        Physical::Scroll { x, y, sx, sy, .. } => {
            driver.scroll(x, y, sx, sy).await.map_err(Error::Handler)?;
            format!("scroll ({sx}, {sy}) at ({x}, {y})")
        }
        Physical::Drag { from, to, button } => {
            driver
                .drag(from, to, &button)
                .await
                .map_err(Error::Handler)?;
            format!("drag ({}, {}) -> ({}, {})", from.0, from.1, to.0, to.1)
        }
        Physical::Type(text) => {
            driver.type_text(&text).await.map_err(Error::Handler)?;
            format!("type {} chars", text.chars().count())
        }
        Physical::Keys(keys) => {
            driver.keypress(&keys).await.map_err(Error::Handler)?;
            format!("press {}", keys.join("+"))
        }
    })
}

/// Bumps the ref-invalidation counter when dropped — after the input
/// returns, fails, or the handler is cancelled mid-dispatch — so a walk that
/// ran while the input was landing is stale too.
struct InvalidateOnDrop<'a>(Option<&'a SemanticSession>);

impl Drop for InvalidateOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(semantic) = self.0 {
            semantic.invalidate();
        }
    }
}

/// A resizable desktop changes shape: a point past its edge was read off a
/// picture of another size.
fn on_desktop(p: &Physical, screen: Screen) -> Result<(), Error> {
    let points = match p {
        Physical::Click(x, y)
        | Physical::RightClick(x, y)
        | Physical::DoubleClick(x, y)
        | Physical::Move(x, y)
        | Physical::Scroll { x, y, .. } => vec![(*x, *y)],
        Physical::Drag { from, to, .. } => vec![*from, *to],
        Physical::Type(_) | Physical::Keys(_) => Vec::new(),
    };
    let (w, h) = (i64::from(screen.width), i64::from(screen.height));
    match points.into_iter().find(|(x, y)| *x >= w || *y >= h) {
        Some((x, y)) => Err(invalid(format!(
            "({x}, {y}) is outside the {w}x{h} desktop; take a new screenshot"
        ))),
        None => Ok(()),
    }
}

pub(crate) async fn handle(session: &Arc<Session>, req: ActInput) -> Result<ActOutput, Error> {
    announced(session, req, std::future::ready(())).await
}

/// [`handle`], running `started` once input is about to reach the desktop by
/// coordinate: a scroll short of a notch never runs it.
pub(crate) async fn announced<S>(
    session: &Arc<Session>,
    req: ActInput,
    started: S,
) -> Result<ActOutput, Error>
where
    S: Future<Output = ()>,
{
    session.refuse_without_control(req.control_token.as_deref())?;
    if let Some(verb) = Verb::parse(&req.action) {
        return by_ref(session, &req, verb).await;
    }
    if req.r#ref.is_some() {
        return Err(invalid(if is_coordinate(&req.action) {
            format!(
                "action '{}' acts by coordinates; `ref` is only for invoke, set_value, toggle and select",
                req.action
            )
        } else {
            format!(
                "unknown action '{}'; with `ref` use invoke, set_value, toggle or select",
                req.action
            )
        }));
    }
    super::require_coordinates(session)?;
    // Refused before waiting for the desktop; planned again under the lock,
    // at the size it has when the input lands.
    plan(&req, session.screen())?;
    let _guard = session.act_lock.lock().await;
    // A person may have taken control while this waited.
    session.refuse_without_control(req.control_token.as_deref())?;
    let mut planned = plan(&req, session.screen())?;
    if session.driver().resizable() {
        on_desktop(&planned, session.screen())?;
    }
    session.touch();
    if let Physical::Scroll {
        x,
        y,
        sx,
        sy,
        px: Some(px),
    } = &mut planned
    {
        (*sx, *sy) = session
            .scroll_carry()
            .notches((*x, *y), *px, Instant::now());
        if (*sx, *sy) == (0, 0) {
            return Ok(ActOutput {
                ok: true,
                detail: format!("scroll (0, 0) at ({x}, {y})"),
            });
        }
    }
    started.await;
    // Refs taken before this input die now; `_after` (dropped before
    // `_guard`) kills the ones a concurrent walk takes while it lands.
    if let Some(semantic) = &session.semantic {
        semantic.invalidate();
    }
    let _after = InvalidateOnDrop(session.semantic.as_ref());
    let detail = dispatch(session.driver(), planned).await;
    // Whatever the input did, the live view shows it without waiting for
    // the screencast's next tick.
    session.frame_soon();
    Ok(ActOutput {
        ok: true,
        detail: detail?,
    })
}

async fn by_ref(session: &Arc<Session>, req: &ActInput, verb: Verb) -> Result<ActOutput, Error> {
    let stray: Vec<&str> = [
        ("x", req.x.is_some()),
        ("y", req.y.is_some()),
        ("to_x", req.to_x.is_some()),
        ("to_y", req.to_y.is_some()),
        ("button", req.button.is_some()),
        ("keys", req.keys.is_some()),
        ("scroll_x", req.scroll_x.is_some()),
        ("scroll_y", req.scroll_y.is_some()),
        ("scroll_px_x", req.scroll_px_x.is_some()),
        ("scroll_px_y", req.scroll_px_y.is_some()),
    ]
    .into_iter()
    .filter_map(|(name, set)| set.then_some(name))
    .collect();
    if !stray.is_empty() {
        return Err(invalid(format!(
            "{} acts by ref; drop {}",
            verb.as_str(),
            stray.join(", ")
        )));
    }
    let r = req
        .r#ref
        .as_deref()
        .filter(|r| !r.is_empty())
        .ok_or_else(|| {
            invalid(format!(
                "{} needs `ref` from computer::observe or computer::find",
                verb.as_str()
            ))
        })?;
    let text = match (verb, req.text.as_deref()) {
        (Verb::SetValue, None) => return Err(invalid("set_value needs `text`")),
        (Verb::SetValue, Some(t)) if t.chars().count() > MAX_SET_VALUE_CHARS => {
            return Err(invalid(format!(
                "text is longer than {MAX_SET_VALUE_CHARS} characters"
            )));
        }
        (Verb::SetValue, Some(t)) => Some(t.to_string()),
        (_, Some(_)) => return Err(invalid(format!("{} does not take `text`", verb.as_str()))),
        (_, None) => None,
    };
    let Some(layer) = &session.semantic else {
        return Err(SemanticError::coordinates_only().into_iii());
    };
    let _guard = session.act_lock.lock().await;
    session.refuse_without_control(req.control_token.as_deref())?;
    session.touch();
    let detail = layer.act(r.to_string(), verb, text).await;
    session.frame_soon();
    let detail = detail.map_err(SemanticError::into_iii)?;
    Ok(ActOutput { ok: true, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semantic::fake::FakeTree;
    use crate::semantic::{Query, Scope, SemanticSession};
    use crate::test_support::{code, session_with};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use xa11y_core::Role;

    fn req(v: serde_json::Value) -> ActInput {
        serde_json::from_value(v).unwrap()
    }

    async fn semantic_session() -> (
        Arc<crate::session::Session>,
        Arc<crate::test_support::FakeDesktop>,
        Arc<FakeTree>,
        String,
    ) {
        let t = FakeTree::new("App", 1);
        let w = t.add(0, Role::Window, "W");
        t.add(w, Role::Button, "Salvar");
        let t = Arc::new(t);
        let (s, d) = session_with(Some(SemanticSession::new(t.factory())));
        let q = Query {
            scope: Scope::default(),
            selector: None,
            max_nodes: 256,
            max_depth: 6,
        };
        let out = s
            .semantic
            .as_ref()
            .unwrap()
            .snapshot(q, true)
            .await
            .unwrap();
        let line = out.text.lines().find(|l| l.contains("Salvar")).unwrap();
        let r = line
            .trim_start()
            .strip_prefix("[ref=")
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_string();
        (s, d, t, r)
    }

    #[tokio::test]
    async fn physical_click_hits_the_driver_once() {
        let (s, d) = session_with(None);
        let out = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"click","x":42,"y":17})),
        )
        .await
        .unwrap();
        assert_eq!(out.detail, "left click at (42, 17)");
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn semantic_invoke_never_touches_the_driver() {
        let (s, d, t, r) = semantic_session().await;
        let out = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap();
        assert!(out.ok && out.detail.starts_with("dispatched invoke on"));
        assert_eq!(t.actions(), vec!["press:Salvar"]);
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn mixed_payloads_are_refused_without_any_effect() {
        let (s, d, t, r) = semantic_session().await;
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r,"x":42,"y":17})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "invalid_input");
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"click","ref":r,"x":1,"y":1})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "invalid_input");
        assert!(t.actions().is_empty());
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn text_rules_per_verb() {
        let (s, _, t, r) = semantic_session().await;
        for bad in [
            serde_json::json!({"session_id":"c1","action":"set_value","ref":r}),
            serde_json::json!({"session_id":"c1","action":"invoke","ref":r,"text":"x"}),
            serde_json::json!({"session_id":"c1","action":"set_value","ref":r,"text":"a".repeat(16_385)}),
            serde_json::json!({"session_id":"c1","action":"toggle"}),
        ] {
            assert_eq!(
                code(handle(&s, req(bad)).await.unwrap_err()),
                "invalid_input"
            );
        }
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn semantic_actions_need_a_semantic_session() {
        let (s, _) = session_with(None);
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":"e1"})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "unsupported_session");
    }

    #[tokio::test]
    async fn a_coordinate_action_invalidates_refs() {
        let (s, d, t, r) = semantic_session().await;
        handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"click","x":1,"y":1})),
        )
        .await
        .unwrap();
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_click_during_an_observe_walk_invalidates_its_refs() {
        let t = FakeTree::new("App", 1);
        let w = t.add(0, Role::Window, "W");
        t.add(w, Role::Button, "Salvar");
        let t = Arc::new(t);
        let (s, d) = session_with(Some(SemanticSession::new(t.factory())));
        t.block_reads.store(true, Ordering::SeqCst);
        let bg = s.clone();
        let walking = tokio::spawn(async move {
            crate::functions::observe::handle(
                &bg,
                serde_json::from_value(serde_json::json!({
                    "session_id":"c1","include_image":false,"include_a11y":true
                }))
                .unwrap(),
            )
            .await
            .unwrap()
        });
        while t.children_calls() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // A console click lands while the tree is being read.
        handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"click","x":5,"y":5})),
        )
        .await
        .unwrap();
        t.block_reads.store(false, Ordering::SeqCst);
        let out = walking.await.unwrap();
        let text = out.content[0].text.clone().unwrap();
        let line = text.lines().find(|l| l.contains("Salvar")).unwrap();
        let r = line
            .trim_start()
            .strip_prefix("[ref=")
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_string();
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_coordinate_action_cancelled_mid_dispatch_still_invalidates() {
        let (s, d, t, r) = semantic_session().await;
        d.hold.store(true, Ordering::SeqCst);
        // The caller gives up while the click is inside the driver.
        tokio::select! {
            res = handle(
                &s,
                req(serde_json::json!({"session_id":"c1","action":"click","x":1,"y":1})),
            ) => panic!("the click must still be pending: {:?}", res.map(|o| o.detail)),
            () = async {
                while d.inputs.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            } => {}
        }
        d.hold.store(false, Ordering::SeqCst);
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn a_refused_coordinate_action_does_not_invalidate() {
        let (s, _, t, r) = semantic_session().await;
        // `click` without coordinates is refused before any input.
        handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"click"})),
        )
        .await
        .unwrap_err();
        handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap();
        assert_eq!(t.actions().len(), 1);
    }

    #[tokio::test]
    async fn a_misspelled_ref_action_is_named_unknown() {
        let (s, d, t, r) = semantic_session().await;
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"clik","ref":r})),
        )
        .await
        .unwrap_err();
        let iii_sdk::errors::Error::Remote { code, message, .. } = e else {
            panic!("expected Error::Remote");
        };
        assert_eq!(code, "invalid_input");
        assert!(
            message.contains("unknown action 'clik'")
                && message.contains("invoke, set_value, toggle or select"),
            "{message}"
        );
        assert!(t.actions().is_empty());
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
    }

    /// The `Salvar` ref of a fresh tree-only observe (reads take no act lock,
    /// so this runs while a click holds the desktop).
    async fn observed_salvar(s: &Arc<crate::session::Session>) -> String {
        let out = crate::functions::observe::handle(
            s,
            serde_json::from_value(serde_json::json!({
                "session_id": s.id, "include_image": false, "include_a11y": true
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let text = out.content[0].text.clone().unwrap();
        let line = text.lines().find(|l| l.contains("Salvar")).unwrap();
        line.trim_start()
            .strip_prefix("[ref=")
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_string()
    }

    /// A click held inside the driver until `d.hold` clears.
    async fn click_in_flight(
        s: &Arc<crate::session::Session>,
        d: &Arc<crate::test_support::FakeDesktop>,
    ) -> tokio::task::JoinHandle<Result<ActOutput, Error>> {
        d.hold.store(true, Ordering::SeqCst);
        let bg = s.clone();
        let click = tokio::spawn(async move {
            handle(
                &bg,
                req(serde_json::json!({"session_id":"c1","action":"click","x":1,"y":1})),
            )
            .await
        });
        while d.inputs.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        click
    }

    #[tokio::test]
    async fn a_walk_during_the_input_is_stale_once_the_input_returns() {
        let (s, d, t, _) = semantic_session().await;
        let click = click_in_flight(&s, &d).await;
        let r = observed_salvar(&s).await;
        d.hold.store(false, Ordering::SeqCst);
        click.await.unwrap().unwrap();
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn a_walk_during_a_cancelled_input_is_stale_too() {
        let (s, d, t, _) = semantic_session().await;
        let click = click_in_flight(&s, &d).await;
        let r = observed_salvar(&s).await;
        click.abort();
        let _ = click.await;
        d.hold.store(false, Ordering::SeqCst);
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn a_failed_input_still_invalidates() {
        let (s, d, t, _) = semantic_session().await;
        d.fail_input.store(true, Ordering::SeqCst);
        // The ref is read while the failing input is held, so only the bump
        // after the driver error can kill it.
        let click = click_in_flight(&s, &d).await;
        let r = observed_salvar(&s).await;
        d.hold.store(false, Ordering::SeqCst);
        click.await.unwrap().unwrap_err();
        let e = handle(
            &s,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn native_sessions_share_one_desktop() {
        use crate::test_support::session_sharing;
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let inv = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let t = FakeTree::new("App", 1);
        let w = t.add(0, Role::Window, "W");
        t.add(w, Role::Button, "Salvar");
        let t = Arc::new(t);
        let (s1, _) = session_sharing(
            "c1",
            lock.clone(),
            Some(SemanticSession::on_desktop(t.factory(), inv.clone())),
        );
        let (s2, d2) = session_sharing(
            "c2",
            lock.clone(),
            Some(SemanticSession::on_desktop(t.factory(), inv.clone())),
        );
        let r = observed_salvar(&s1).await;
        // A ref belongs to its session's table even on a shared desktop.
        let e = handle(
            &s2,
            req(serde_json::json!({"session_id":"c2","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        // While c1 holds the desktop, c2's click waits.
        let held = s1.act_lock.lock().await;
        let bg = s2.clone();
        let click = tokio::spawn(async move {
            handle(
                &bg,
                req(serde_json::json!({"session_id":"c2","action":"click","x":1,"y":1})),
            )
            .await
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(
            d2.inputs.load(Ordering::SeqCst),
            0,
            "c2 dispatched while c1 held the desktop"
        );
        drop(held);
        click.await.unwrap().unwrap();
        // c2's click killed c1's refs.
        let e = handle(
            &s1,
            req(serde_json::json!({"session_id":"c1","action":"invoke","ref":r})),
        )
        .await
        .unwrap_err();
        assert_eq!(code(e), "stale_ref");
        assert!(t.actions().is_empty());
    }

    #[tokio::test]
    async fn fractional_positions_round_to_the_pixel_and_stay_on_the_desktop() {
        let (s, d) = session_with(None);
        for v in [
            serde_json::json!({"session_id":"c1","action":"click","x":412.37,"y":17.5}),
            // Rounding alone would push these off the 1280x800 desktop.
            serde_json::json!({"session_id":"c1","action":"click","x":1279.6,"y":799.9}),
            serde_json::json!({"session_id":"c1","action":"drag","x":0.4,"y":1.6,"to_x":1279.5,"to_y":2}),
            // Really outside: left as it is, as before.
            serde_json::json!({"session_id":"c1","action":"click","x":1280,"y":900.2}),
        ] {
            handle(&s, req(v)).await.unwrap();
        }
        assert_eq!(
            *d.points.lock().unwrap(),
            vec![(412, 18), (1279, 799), (0, 2), (1279, 2), (1280, 900)]
        );
        for bad in ["\"12\"", "true", "1e400", "[1]"] {
            let text = format!(r#"{{"session_id":"c1","action":"click","x":{bad},"y":1}}"#);
            assert!(serde_json::from_str::<ActInput>(&text).is_err(), "{bad}");
        }
    }

    async fn scroll_px(s: &Arc<Session>, x: i64, px: f64, py: f64) -> String {
        handle(
            s,
            req(serde_json::json!({
                "session_id":"c1","action":"scroll","x":x,"y":100,
                "scroll_px_x":px,"scroll_px_y":py
            })),
        )
        .await
        .unwrap()
        .detail
    }

    #[tokio::test]
    async fn a_slow_drag_adds_up_to_notches_and_a_new_one_starts_from_zero() {
        let (s, d) = session_with(None);
        assert_eq!(
            scroll_px(&s, 100, 0.0, 20.0).await,
            "scroll (0, 0) at (100, 100)"
        );
        assert_eq!(
            scroll_px(&s, 103, 0.0, 20.0).await,
            "scroll (0, 0) at (103, 100)"
        );
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0, "no notch, no input");
        assert_eq!(
            scroll_px(&s, 100, 0.0, 20.0).await,
            "scroll (0, 1) at (100, 100)"
        );
        // 10 px are left: 40 more make the next notch.
        scroll_px(&s, 100, 0.0, 40.0).await;
        // A flipped direction drops what was left.
        scroll_px(&s, 100, 0.0, 40.0).await;
        scroll_px(&s, 100, 0.0, -20.0).await;
        scroll_px(&s, 100, 0.0, -30.0).await;
        assert_eq!(*d.scrolls.lock().unwrap(), vec![(0, 1), (0, 1), (0, -1)]);
        // Each axis keeps its own.
        scroll_px(&s, 100, -30.0, 0.0).await;
        assert_eq!(
            scroll_px(&s, 100, -30.0, 0.0).await,
            "scroll (-1, 0) at (100, 100)"
        );
        // A moved anchor, or a second without a call, is a new drag.
        scroll_px(&s, 100, 0.0, 45.0).await;
        assert_eq!(
            scroll_px(&s, 130, 0.0, 45.0).await,
            "scroll (0, 0) at (130, 100)"
        );
        s.scroll_carry().age(Duration::from_millis(1100));
        assert_eq!(
            scroll_px(&s, 130, 0.0, 45.0).await,
            "scroll (0, 0) at (130, 100)"
        );
        // A fling is capped, and does not run on into the next call.
        assert_eq!(
            scroll_px(&s, 130, 0.0, 1e9).await,
            "scroll (0, 20) at (130, 100)"
        );
        assert_eq!(
            scroll_px(&s, 130, 0.0, 1.0).await,
            "scroll (0, 0) at (130, 100)"
        );
    }

    #[tokio::test]
    async fn distance_is_only_for_scroll_and_never_beside_notches() {
        let (s, d) = session_with(None);
        for bad in [
            serde_json::json!({"session_id":"c1","action":"click","x":1,"y":1,"scroll_px_y":60}),
            serde_json::json!({"session_id":"c1","action":"scroll","scroll_px_y":60,"scroll_y":1}),
            serde_json::json!({"session_id":"c1","action":"scroll","scroll_px_x":60,"scroll_x":1}),
            serde_json::json!({"session_id":"c1","action":"invoke","ref":"e1","scroll_px_y":6}),
        ] {
            assert_eq!(
                code(handle(&s, req(bad)).await.unwrap_err()),
                "invalid_input"
            );
        }
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn only_a_scroll_that_reaches_the_desktop_is_announced() {
        let (s, _) = session_with(None);
        let announced_for = |px: f64| {
            let s = s.clone();
            async move {
                let announced = std::sync::atomic::AtomicBool::new(false);
                super::announced(
                    &s,
                    req(serde_json::json!({"session_id":"c1","action":"scroll","scroll_px_y":px})),
                    async { announced.store(true, Ordering::SeqCst) },
                )
                .await
                .unwrap();
                announced.load(Ordering::SeqCst)
            }
        };
        assert!(!announced_for(10.0).await);
        assert!(announced_for(45.0).await);
    }
}
