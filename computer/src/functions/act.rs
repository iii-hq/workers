//! `computer::act` — drive the desktop by coordinate (pointer and keyboard,
//! in the pixels of the latest screenshot) or by `ref` (an accessibility
//! action on an element from `computer::observe`/`computer::find`).

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::driver::{Driver, Screen};
use crate::journal::{Act, Conversation};
use crate::semantic::{Code, MAX_SET_VALUE_CHARS, SemanticError, SemanticSession, Verb};
use crate::session::Session;
use crate::typed::{self, Press};

#[derive(Default, Deserialize, JsonSchema)]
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
    /// Target x (pixels). Required for click/right_click/double_click/move and
    /// the drag start; the scroll anchor defaults to screen center.
    // A finger lands between pixels: a fraction is the pixel it falls in.
    #[serde(default, deserialize_with = "pixel")]
    pub x: Option<i64>,
    /// Target y (pixels).
    #[serde(default, deserialize_with = "pixel")]
    pub y: Option<i64>,
    /// Drag end x (with `to_y`), for `action=drag`.
    #[serde(default)]
    pub to_x: Option<i64>,
    /// Drag end y.
    #[serde(default)]
    pub to_y: Option<i64>,
    /// Mouse button for `drag` (`left`, `right`, `middle`). Default `left`.
    #[serde(default)]
    pub button: Option<String>,
    /// Text to type (`type`) or the value to set (`set_value`).
    #[serde(default, deserialize_with = "typed::text")]
    pub text: Option<String>,
    /// Keys for `press`/`hotkey`: a single key (`["enter"]`) or a chord
    /// (`["ctrl", "c"]`).
    #[serde(default, deserialize_with = "typed::keys")]
    pub keys: Option<Vec<String>>,
    /// Horizontal scroll amount for `action=scroll`. Default 0.
    #[serde(default)]
    pub scroll_x: Option<i64>,
    /// Vertical scroll amount for `action=scroll`; positive scrolls down.
    /// Default 3.
    #[serde(default)]
    pub scroll_y: Option<i64>,
    /// For `action=scroll`, how far to move the content in pixels of the
    /// screen, `[x, y]`, instead of `scroll_x`/`scroll_y`: a finger's drag,
    /// told little by little. What does not make a whole step of the wheel is
    /// kept for the next one.
    #[serde(default)]
    pub scroll_px: Option<[f64; 2]>,
    /// The `frame_seq` of the live picture a person made this click on
    /// (computer::on-frame-event). When the place under it looks different by
    /// now, or that picture is long gone, nothing is clicked and the call
    /// fails with `screen_changed`. For a click or the start of a drag; an
    /// agent leaves it out.
    #[serde(default)]
    pub seen_frame: Option<u64>,
}

/// A pixel, from a number that may have a fraction.
fn pixel<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let number = Option::<serde_json::Number>::deserialize(deserializer)?;
    Ok(number.and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.floor() as i64))))
}

/// What is typed is printed as its length: see [`crate::typed`].
impl std::fmt::Debug for ActInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActInput")
            .field("session_id", &self.session_id)
            .field("action", &self.action)
            .field("ref", &self.r#ref)
            .field("x", &self.x)
            .field("y", &self.y)
            .field(
                "text",
                &self.text.as_ref().map(|t| typed::count(t.chars().count())),
            )
            .field("keys", &self.keys.as_deref().map(Press::of))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActOutput {
    pub ok: bool,
    /// What was done, for the transcript.
    pub detail: String,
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
    },
    Drag {
        from: (i64, i64),
        to: (i64, i64),
        button: String,
    },
    Type(String),
    Keys(Vec<String>),
}

fn require_xy(req: &ActInput) -> Result<(i64, i64), Error> {
    match (req.x, req.y) {
        (Some(x), Some(y)) => Ok((x, y)),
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
    Ok(match req.action.as_str() {
        "click" | "left_click" => {
            let (x, y) = require_xy(req)?;
            Physical::Click(x, y)
        }
        "right_click" => {
            let (x, y) = require_xy(req)?;
            Physical::RightClick(x, y)
        }
        "double_click" => {
            let (x, y) = require_xy(req)?;
            Physical::DoubleClick(x, y)
        }
        "move" | "move_cursor" => {
            let (x, y) = require_xy(req)?;
            Physical::Move(x, y)
        }
        "scroll" => Physical::Scroll {
            x: req.x.unwrap_or(screen.width as i64 / 2),
            y: req.y.unwrap_or(screen.height as i64 / 2),
            sx: req.scroll_x.unwrap_or(0),
            sy: req.scroll_y.unwrap_or(3),
        },
        "drag" => {
            let from = require_xy(req)?;
            let to = match (req.to_x, req.to_y) {
                (Some(tx), Some(ty)) => (tx, ty),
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
        Physical::Scroll { x, y, sx, sy } => {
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
            match Press::of(&keys) {
                Press::Keys(names) => format!("press {}", names.join("+")),
                Press::Characters(n) => format!("press {}", typed::count(n)),
            }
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

impl Physical {
    /// Where a finger went down, for what presses something there.
    fn pressed(&self) -> Option<(i64, i64)> {
        match self {
            Self::Click(x, y) | Self::RightClick(x, y) | Self::DoubleClick(x, y) => Some((*x, *y)),
            Self::Drag { from, .. } => Some(*from),
            _ => None,
        }
    }

    /// What the journal and the observers are told of it.
    fn told(&self) -> Act {
        let (action, act) = match self {
            Self::Click(x, y) => ("click", Act::at(*x, *y)),
            Self::RightClick(x, y) => ("right_click", Act::at(*x, *y)),
            Self::DoubleClick(x, y) => ("double_click", Act::at(*x, *y)),
            Self::Move(x, y) => ("move", Act::at(*x, *y)),
            Self::Scroll { x, y, sx, sy } => (
                "scroll",
                Act {
                    scroll_x: Some(*sx),
                    scroll_y: Some(*sy),
                    ..Act::at(*x, *y)
                },
            ),
            Self::Drag { from, to, .. } => (
                "drag",
                Act {
                    to_x: Some(to.0),
                    to_y: Some(to.1),
                    ..Act::at(from.0, from.1)
                },
            ),
            Self::Type(text) => ("type", Act::typed(text.chars().count())),
            Self::Keys(keys) => match Press::of(keys) {
                Press::Characters(n) => ("press", Act::typed(n)),
                Press::Keys(names) => (
                    "press",
                    Act {
                        keys: Some(names),
                        ..Act::default()
                    },
                ),
            },
        };
        Act {
            function: super::ACT_ID.to_string(),
            action: action.to_string(),
            ..act
        }
    }
}

/// Turn a drag's pixels into steps of the wheel. `None`: it does not make one
/// yet.
fn wheel(session: &Session, req: &mut ActInput) -> Result<Option<()>, Error> {
    let Some([x, y]) = req.scroll_px else {
        return Ok(Some(()));
    };
    if req.action != "scroll" || req.scroll_x.is_some() || req.scroll_y.is_some() {
        return Err(invalid(
            "scroll_px is for action 'scroll', without scroll_x and scroll_y",
        ));
    }
    let (x, y) = session.notches(x, y);
    (req.scroll_x, req.scroll_y) = (Some(x), Some(y));
    Ok(((x, y) != (0, 0)).then_some(()))
}

pub(crate) async fn handle(session: &Arc<Session>, mut req: ActInput) -> Result<ActOutput, Error> {
    // Read here, in the handler's own context.
    let who = Conversation::calling();
    if let Some(verb) = Verb::parse(&req.action) {
        return by_ref(session, &req, verb, who).await;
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
    if wheel(session, &mut req)?.is_none() {
        return Ok(ActOutput {
            ok: true,
            detail: "scroll: less than one step of the wheel so far".to_string(),
        });
    }
    let planned = plan(&req, session.screen)?;
    let told = Act {
        conversation: who.clone(),
        ..planned.told()
    };
    let _guard = session.act_lock.lock().await;
    session
        .refuse_if_held(who.as_ref())
        .map_err(SemanticError::into_iii)?;
    session.touch();
    // Refused here, nothing was done: there is nothing to tell.
    let tapped = match req.seen_frame.zip(planned.pressed()) {
        Some((seen, point)) => {
            session
                .aimed(seen, point)
                .await
                .map_err(SemanticError::into_iii)?;
            Some(point)
        }
        None => None,
    };
    let started = session.journal().starts(session, told);
    // Refs taken before this input die now; `_after` (dropped before
    // `_guard`) kills the ones a concurrent walk takes while it lands.
    if let Some(semantic) = &session.semantic {
        semantic.invalidate();
    }
    let _after = InvalidateOnDrop(session.semantic.as_ref());
    let detail = dispatch(session.driver(), planned).await;
    session
        .journal()
        .ended(session, started, detail.is_ok(), None);
    if let (Some(point), Ok(_)) = (tapped, &detail) {
        session.tapped(point);
    }
    // Whatever the input did, the live view shows it without waiting for
    // the screencast's next tick.
    session.frame_soon();
    Ok(ActOutput {
        ok: true,
        detail: detail?,
    })
}

async fn by_ref(
    session: &Arc<Session>,
    req: &ActInput,
    verb: Verb,
    who: Option<Conversation>,
) -> Result<ActOutput, Error> {
    let stray: Vec<&str> = [
        ("x", req.x.is_some()),
        ("y", req.y.is_some()),
        ("to_x", req.to_x.is_some()),
        ("to_y", req.to_y.is_some()),
        ("button", req.button.is_some()),
        ("keys", req.keys.is_some()),
        ("scroll_x", req.scroll_x.is_some()),
        ("scroll_y", req.scroll_y.is_some()),
        ("scroll_px", req.scroll_px.is_some()),
        ("seen_frame", req.seen_frame.is_some()),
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
    let told = Act {
        function: super::ACT_ID.to_string(),
        action: verb.as_str().to_string(),
        characters: text.as_ref().map(|t| t.chars().count()),
        conversation: who.clone(),
        ..Act::default()
    };
    let _guard = session.act_lock.lock().await;
    session
        .refuse_if_held(who.as_ref())
        .map_err(SemanticError::into_iii)?;
    session.touch();
    let started = session.journal().starts(session, told);
    let done = layer.act_on(r.to_string(), verb, text).await;
    session.frame_soon();
    match done {
        Ok((detail, target)) => {
            let started = started.on(target);
            session.journal().ended(session, started, true, None);
            Ok(ActOutput { ok: true, detail })
        }
        Err(e) => {
            // Refused before anything was done: there is nothing to tell.
            if e.code == Code::EffectUnknown {
                session.journal().ended(session, started, false, None);
            }
            Err(e.into_iii())
        }
    }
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

    #[tokio::test]
    async fn a_tap_on_a_picture_the_screen_left_clicks_nothing() {
        use crate::config::WorkerConfig;
        use crate::test_support::{painted, session_kept};
        use serde_json::json;
        use std::time::Duration;
        let cfg = WorkerConfig {
            screencast_fps: 200,
            ..Default::default()
        };
        let (s, desktop, _) = session_kept(cfg, None, None);
        let show = |boxes: &[(u32, u32, u32, u32)]| {
            *desktop.screen.lock().unwrap() = Some(painted(boxes));
        };
        let clicks = || desktop.inputs.load(Ordering::SeqCst);
        // The picture a phone has once it had time to be seen.
        let next = async |after: u64| {
            for _ in 0..1_000 {
                let seq = s.latest_frame().map_or(0, |f| f.frame_seq);
                if seq > after {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    return seq;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("no new picture");
        };
        let tap = async |x: i64, seen: Option<u64>| {
            let mut tap = json!({"session_id": "c1", "action": "click", "x": x, "y": 300});
            if let Some(seen) = seen {
                tap["seen_frame"] = seen.into();
            }
            handle(&s, req(tap)).await.map(|_| ()).map_err(code)
        };
        let refused = Err("screen_changed".to_string());
        let button = (340, 280, 120, 40);

        show(&[button]);
        s.hold(60, Some("phone".to_string()));
        s.acquire_screencast(Some(("phone".to_string(), 60_000)))
            .await;
        let first = next(0).await;
        assert_eq!(tap(400, Some(first)).await, Ok(()));
        // The second tap of a double tap, whatever the first one did.
        show(&[button, (200, 200, 500, 300)]);
        s.tapped((400, 300));
        assert_eq!(tap(402, Some(first)).await, Ok(()));
        assert_eq!(clicks(), 2);

        // A dialog is there now, and the phone still shows the button.
        let second = next(first).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(tap(400, Some(first)).await, refused);
        assert_eq!(tap(400, Some(first)).await, refused);
        assert_eq!(clicks(), 2, "nothing was clicked");
        let (acts, _, _) = s.journal().list(&crate::journal::Query {
            limit: 9,
            ..Default::default()
        });
        assert_eq!(acts.len(), 2, "and nothing is told");
        // Beside the dialog nothing changed; on it, the new picture says so.
        assert_eq!(tap(900, Some(first)).await, Ok(()));
        assert_eq!(tap(400, Some(second)).await, Ok(()));
        assert_eq!(clicks(), 4);

        // A picture nobody has any more, and one who names none: an agent.
        assert_eq!(tap(700, Some(9_999)).await, refused);
        assert_eq!(tap(700, None).await, Ok(()));
        // The screen can't be read: nothing says what is there.
        desktop.fail.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(tap(100, Some(second)).await.is_err());
        assert_eq!(clicks(), 5);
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
}
