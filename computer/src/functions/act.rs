//! `computer::act` — drive the desktop by coordinate (pointer and keyboard,
//! in the pixels of the latest screenshot) or by `ref` (an accessibility
//! action on an element from `computer::observe`/`computer::find`).

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::aim::Tap;
use crate::clock::steady_ms;
use crate::driver::{Driver, Screen};
use crate::events::PointerEvent;
use crate::journal::{Act, Conversation};
use crate::pointer::{Pointer, RESTS_MS};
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
    #[serde(default, deserialize_with = "typed::number")]
    pub to_x: Option<i64>,
    /// Drag end y.
    #[serde(default, deserialize_with = "typed::number")]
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
    #[serde(default, deserialize_with = "typed::number")]
    pub scroll_x: Option<i64>,
    /// Vertical scroll amount for `action=scroll`; positive scrolls down.
    /// Default 3.
    #[serde(default, deserialize_with = "typed::number")]
    pub scroll_y: Option<i64>,
    /// For `action=scroll`, how far to move the content in pixels of the
    /// screen, `[x, y]`, instead of `scroll_x`/`scroll_y`: a finger's drag,
    /// told little by little. What does not make a whole step of the wheel is
    /// kept for the next one.
    #[serde(default, deserialize_with = "typed::number")]
    pub scroll_px: Option<[f64; 2]>,
    /// For `action=move`, how far a finger was dragged over the live picture,
    /// `[x, y]` in pixels of the screen and told as in `scroll_px`, instead of
    /// `x` and `y`: a trackpad. The pointer goes the finger's way from where it
    /// is, further with a fast one, and computer::on-pointer tells where to. The
    /// desktop's own follows once the finger rests. For the person who has the
    /// wheel; an agent leaves it out.
    #[serde(default, deserialize_with = "typed::number")]
    pub pointer_px: Option<[f64; 2]>,
    /// For a click of any kind: at that pointer, instead of `x` and `y`. An
    /// agent leaves it out.
    #[serde(default)]
    pub at_pointer: bool,
    /// The `frame_seq` of the live picture a person made this on
    /// (computer::on-frame-event). When the screen has another size than that
    /// picture by now, or the place under a click (or the start of a drag)
    /// looks different, or that picture is long gone, nothing is done and the
    /// call fails with `screen_changed`. An agent leaves it out.
    #[serde(default, deserialize_with = "typed::number")]
    pub seen_frame: Option<u64>,
    /// Who has the wheel, as they said it to computer::sessions::hold: while
    /// somebody does, only their own calls do anything. An agent has none.
    #[serde(default)]
    pub holder: Option<String>,
}

/// A pixel, from a number that may have a fraction.
fn pixel<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let number: Option<serde_json::Number> = typed::number(deserializer)?;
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
    /// Where the pointer is, after `pointer_px`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerEvent>,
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
        // Not repeated: it can be the text itself, in the wrong field.
        _ => {
            return Err(Error::Handler(
                "unknown action (by coordinate: click, right_click, double_click, move, drag, \
                 scroll, type, press, hotkey; by ref: invoke, set_value, toggle, select)"
                    .to_string(),
            ));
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
    /// It is made at a place, in the pixels of a picture.
    fn is_placed(&self) -> bool {
        !matches!(self, Self::Type(_) | Self::Keys(_))
    }

    /// Where a finger went down, for what presses something there.
    fn pressed(&self) -> Option<(i64, i64)> {
        match self {
            Self::Click(x, y) | Self::RightClick(x, y) | Self::DoubleClick(x, y) => Some((*x, *y)),
            Self::Drag { from, .. } => Some(*from),
            _ => None,
        }
    }

    /// Where it leaves the pointer.
    fn ends(&self) -> Option<(i64, i64)> {
        match self {
            Self::Move(x, y) | Self::Scroll { x, y, .. } => Some((*x, *y)),
            Self::Drag { to, .. } => Some(*to),
            _ => self.pressed(),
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

fn pointer(session: &Session) -> std::sync::MutexGuard<'_, Pointer> {
    let pointer = &session.desktop.pointer;
    pointer.lock().unwrap_or_else(|e| e.into_inner())
}

/// A drag on the picture as a trackpad: the pointer goes along. A pointer that
/// moves does nothing, so nothing is told of an action.
async fn push(session: &Arc<Session>, req: &ActInput, moved: [f64; 2]) -> Result<ActOutput, Error> {
    if req.action != "move" || req.x.is_some() || req.y.is_some() {
        return Err(invalid("pointer_px is for action 'move', without x and y"));
    }
    at_the_wheel(session, req)?;
    let screen = session.screen();
    let (went, at, moves) = {
        let mut pointer = pointer(session);
        let went = pointer.push(moved.into(), screen, steady_ms());
        (went, pointer.on(screen), pointer.moves())
    };
    session.touch();
    let pointer = session.pointed(at, screen, moves).await;
    if went {
        tokio::spawn(follow(session.clone(), moves));
    }
    Ok(ActOutput {
        ok: true,
        detail: format!("the pointer is at ({}, {})", at.0, at.1),
        pointer: Some(pointer),
    })
}

/// The pointer is for whoever has the wheel.
fn at_the_wheel(session: &Session, req: &ActInput) -> Result<(), Error> {
    let hold = session.held();
    if hold.is_some_and(|hold| req.holder.as_deref() == Some(hold.holder.as_str())) {
        return Ok(());
    }
    Err(SemanticError::with_recovery(
        Code::InvalidInput,
        "you don't have the wheel of this computer",
        "take it first, with computer::sessions::hold",
    )
    .into_iii())
}

/// The desktop's own pointer goes where the finger left it, unless something
/// moved it since, or a click brought it there.
async fn follow(session: Arc<Session>, moves: u64) {
    tokio::time::sleep(Duration::from_millis(RESTS_MS as u64)).await;
    if !pointer(&session).is_awaited(moves) {
        return;
    }
    let _guard = session.desktop.act_lock.lock().await;
    // Again: a click may have been under way, or the person is gone.
    if !pointer(&session).is_awaited(moves) || session.held().is_none() {
        return;
    }
    let (x, y) = pointer(&session).on(session.screen());
    if let Err(e) = session.driver().move_cursor(x, y).await {
        tracing::debug!(error = %e, "the pointer did not follow");
        return;
    }
    pointer(&session).followed(steady_ms());
    session.frame_soon();
}

/// The pointer as it is now, which what is done `at_pointer` is done at.
fn at_pointer(session: &Session, req: &ActInput) -> Result<Pointer, Error> {
    let placed = matches!(
        req.action.as_str(),
        "click" | "left_click" | "right_click" | "double_click"
    );
    if !placed || req.x.is_some() || req.y.is_some() {
        return Err(invalid("at_pointer is for a click, without x and y"));
    }
    at_the_wheel(session, req)?;
    Ok(pointer(session).clone())
}

pub(crate) async fn handle(session: &Arc<Session>, mut req: ActInput) -> Result<ActOutput, Error> {
    // Read here, in the handler's own context.
    let (who, came) = (Conversation::calling(), steady_ms());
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
            "unknown action; with `ref` use invoke, set_value, toggle or select".to_string()
        }));
    }
    super::require_coordinates(session)?;
    // Also what does nothing yet, a drag too short for a step of the wheel.
    session
        .refuse_if_held(who.as_ref(), req.holder.as_deref())
        .map_err(SemanticError::into_iii)?;
    if who.is_some() && (req.at_pointer || req.pointer_px.is_some()) {
        return Err(invalid(
            "the pointer is for the person who has the wheel; act at x and y",
        ));
    }
    if let Some(moved) = req.pointer_px {
        return push(session, &req, moved).await;
    }
    // A finger that goes on meanwhile takes it elsewhere: the tap was here.
    let pressed = match req.at_pointer {
        true => Some(at_pointer(session, &req)?),
        false => None,
    };
    if wheel(session, &mut req)?.is_none() {
        return Ok(ActOutput {
            ok: true,
            detail: "scroll: less than one step of the wheel so far".to_string(),
            pointer: None,
        });
    }
    let mut planned = match &pressed {
        Some(_) => None,
        None => Some(plan(&req, session.screen())?),
    };
    let _guard = session.desktop.act_lock.lock().await;
    session
        .refuse_if_held(who.as_ref(), req.holder.as_deref())
        .map_err(SemanticError::into_iii)?;
    if let Some(pressed) = &pressed {
        // The screen may have taken another shape while this waited.
        let (x, y) = pressed.on(session.screen());
        (req.x, req.y) = (Some(x), Some(y));
    }
    let planned = match planned.take() {
        Some(planned) => planned,
        None => plan(&req, session.screen())?,
    };
    let told = Act {
        conversation: who.clone(),
        ..planned.told()
    };
    session.touch();
    // Refused here, nothing was done: there is nothing to tell.
    let tapped = match req.seen_frame.zip(planned.pressed()) {
        Some((seen, point)) => {
            let tap = Tap { seen, point, came };
            if !(req.at_pointer && pointer(session).lights_up(came)) {
                session.aimed(tap).await.map_err(SemanticError::into_iii)?;
            }
            Some(tap)
        }
        None => None,
    };
    if planned.is_placed() {
        if req.seen_frame.is_none() && who.is_some() {
            // The picture from before the act, taken now: it has the size.
            session.before().await;
        }
        let (elsewhere, recovery) = match (req.seen_frame, &who) {
            (Some(seen), _) => (session.misplaced(seen), ""),
            (None, Some(_)) => (
                session.resized(),
                "take a new computer::screenshot: x and y are in its pixels",
            ),
            (None, None) => (None, ""),
        };
        if let Some(why) = elsewhere {
            return Err(
                SemanticError::with_recovery(Code::ScreenChanged, why, recovery).into_iii(),
            );
        }
    }
    let started = session.journal().starts(session, told).await;
    // The look at the screen took a while: a person may have it now.
    session
        .refuse_if_held(who.as_ref(), req.holder.as_deref())
        .map_err(SemanticError::into_iii)?;
    // Refs taken before this input die now; `_after` (dropped before
    // `_guard`) kills the ones a concurrent walk takes while it lands.
    if let Some(semantic) = &session.semantic {
        semantic.invalidate();
    }
    let _after = InvalidateOnDrop(session.semantic.as_ref());
    let ends = planned.ends();
    let detail = dispatch(session.driver(), planned).await;
    if let Some(pressed) = &pressed {
        // Where it is stays as it is: the finger may have moved it on.
        pointer(session).clicked(pressed.moves());
    } else if let Some(place) = ends {
        pointer(session).put(place, session.screen());
    }
    session
        .journal()
        .ended(session, started, detail.is_ok(), None);
    if let (Some(tap), Ok(_)) = (tapped, &detail) {
        session.tapped(tap);
    }
    // Whatever the input did, the live view shows it without waiting for
    // the screencast's next tick.
    session.frame_soon();
    Ok(ActOutput {
        ok: true,
        detail: detail?,
        pointer: None,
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
        ("pointer_px", req.pointer_px.is_some()),
        ("at_pointer", req.at_pointer),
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
    let _guard = session.desktop.act_lock.lock().await;
    session
        .refuse_if_held(who.as_ref(), req.holder.as_deref())
        .map_err(SemanticError::into_iii)?;
    session.touch();
    let started = session.journal().starts(session, told).await;
    session
        .refuse_if_held(who.as_ref(), req.holder.as_deref())
        .map_err(SemanticError::into_iii)?;
    let done = layer.act_on(r.to_string(), verb, text).await;
    session.frame_soon();
    match done {
        Ok((detail, target)) => {
            let started = started.on(target);
            session.journal().ended(session, started, true, None);
            Ok(ActOutput {
                ok: true,
                detail,
                pointer: None,
            })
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
    use iii_sdk::errors::Error;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use xa11y_core::Role;

    fn req(v: serde_json::Value) -> ActInput {
        serde_json::from_value(v).unwrap()
    }

    use crate::test_support::{FakeDesktop, as_conversation, painted, painted_at, session_kept};
    use serde_json::json;
    use std::time::Duration;

    type Box = (u32, u32, u32, u32);

    /// A phone at the wheel of a computer, whose screen it is sent.
    struct Phone {
        s: Arc<crate::session::Session>,
        desktop: Arc<FakeDesktop>,
    }

    impl Phone {
        async fn new(boxes: &[Box]) -> Self {
            Self::at(200, boxes).await
        }

        /// One that gets `fps` pictures a second.
        async fn at(fps: u64, boxes: &[Box]) -> Self {
            let cfg = crate::config::WorkerConfig {
                screencast_fps: fps,
                ..Default::default()
            };
            let (s, desktop, _) = session_kept(cfg, None, None);
            *desktop.screen.lock().unwrap() = Some(painted(boxes));
            s.desktop.hold(60, "phone");
            s.acquire_screencast(Some(("phone".to_string(), 60_000)))
                .await;
            Self { s, desktop }
        }

        fn show(&self, boxes: &[Box]) {
            *self.desktop.screen.lock().unwrap() = Some(painted(boxes));
        }

        fn clicks(&self) -> u64 {
            self.desktop.inputs.load(Ordering::SeqCst)
        }

        fn newest(&self) -> u64 {
            self.s.latest_frame().map_or(0, |f| f.frame_seq)
        }

        /// The picture after `after`, once a person had time to see it.
        async fn next(&self, after: u64) -> u64 {
            for _ in 0..2_000 {
                if self.newest() > after {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    return self.newest();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("no new picture");
        }

        /// One newer than any the worker has now: the newest may be on its way.
        async fn sure_next(&self) -> u64 {
            self.next(self.next(self.newest()).await).await
        }

        /// The newest one once a film has shown all it has since now, however
        /// slow the machine is.
        async fn whole_film(&self) -> u64 {
            self.next(self.newest() + 8).await
        }

        /// Why it was refused, when it was.
        async fn tap(&self, x: i64, seen: u64) -> Result<(), String> {
            let tap = json!({
                "session_id": "c1", "action": "click", "x": x, "y": 300,
                "seen_frame": seen, "holder": "phone",
            });
            match handle(&self.s, req(tap)).await {
                Ok(_) => Ok(()),
                Err(Error::Remote { code, message, .. }) => {
                    assert_eq!(code, "screen_changed", "{message}");
                    Err(message)
                }
                Err(e) => Err(e.to_string()),
            }
        }
    }

    /// What the app calls while the picture is a trackpad.
    fn pad(rest: serde_json::Value) -> ActInput {
        let mut call = json!({ "session_id": "c1", "holder": "phone" });
        call.as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        req(call)
    }

    fn slide(x: f64, y: f64) -> ActInput {
        pad(json!({ "action": "move", "pointer_px": [x, y] }))
    }

    #[tokio::test]
    async fn a_finger_pushes_the_pointer_and_a_tap_clicks_there() {
        let phone = Phone::new(&[]).await;
        let (s, desktop) = (&phone.s, &phone.desktop);
        // The finger goes right and up; two batches of one drag.
        handle(s, slide(-60.0, 30.0)).await.unwrap();
        let said = handle(s, slide(-60.0, 30.0))
            .await
            .unwrap()
            .pointer
            .unwrap();
        assert_eq!(phone.clicks(), 0, "not while the finger is on its way");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(phone.clicks(), 1, "the desktop's own follows, once");
        let (x, y) = desktop.last().unwrap();
        assert!(x > 640 && y < 400, "{x} {y}");
        assert_eq!((said.x, said.y), (x, y), "and the answer says where to");

        for action in ["click", "right_click", "double_click"] {
            let did = handle(s, pad(json!({ "action": action, "at_pointer": true })));
            let detail = did.await.unwrap().detail;
            assert!(detail.ends_with(&format!("({x}, {y})")), "{detail}");
        }
        assert_eq!(desktop.last(), Some((x, y)));
        // What is done at a place leaves the pointer there.
        let click = pad(json!({ "action": "click", "x": 10, "y": 20 }));
        handle(s, click).await.unwrap();
        handle(s, pad(json!({ "action": "click", "at_pointer": true })))
            .await
            .unwrap();
        assert_eq!(desktop.last(), Some((10, 20)));

        let (acts, _, _) = s.journal().list(&crate::journal::Query {
            limit: 9,
            ..Default::default()
        });
        assert_eq!(acts.len(), 5, "a pointer that moves is no action");
    }

    /// The next drag starts while the click before it is still under way.
    #[tokio::test]
    async fn a_click_brings_no_pointer_back_that_moved_on() {
        let phone = Phone::new(&[]).await;
        phone.desktop.hold.store(true, Ordering::SeqCst);
        let s = phone.s.clone();
        let click = tokio::spawn(async move {
            handle(&s, pad(json!({ "action": "click", "at_pointer": true }))).await
        });
        while phone.clicks() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let there = handle(&phone.s, slide(-100.0, 0.0)).await.unwrap().pointer;
        phone.desktop.hold.store(false, Ordering::SeqCst);
        click.await.unwrap().unwrap();
        let now = handle(&phone.s, slide(0.0, 0.0)).await.unwrap().pointer;
        assert_eq!(there.map(|at| at.x), now.map(|at| at.x));
    }

    /// A tap right after the finger rests: what the pointer lit up is on no
    /// picture yet. Later a tap is held to what the person saw, as any other.
    #[tokio::test]
    async fn what_lights_up_under_the_pointer_refuses_no_tap() {
        let phone = Phone::new(&[]).await;
        let first = phone.next(0).await;
        handle(&phone.s, slide(-10.0, 0.0)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        phone.show(&[(600, 360, 120, 80)]);
        let tap = || pad(json!({ "action": "click", "at_pointer": true, "seen_frame": first }));
        handle(&phone.s, tap()).await.unwrap();
        phone.next(first).await;
        assert_eq!(
            code(handle(&phone.s, tap()).await.unwrap_err()),
            "screen_changed"
        );
    }

    /// The person taps before the desktop's own pointer followed: the click
    /// brings it there, and what follows is no light of the pointer's.
    #[tokio::test]
    async fn a_tap_before_the_pointer_rests_leaves_the_next_one_held_to_its_picture() {
        let phone = Phone::new(&[]).await;
        let first = phone.next(0).await;
        let tap = || pad(json!({ "action": "click", "at_pointer": true, "seen_frame": first }));
        handle(&phone.s, slide(-10.0, 0.0)).await.unwrap();
        handle(&phone.s, tap()).await.unwrap();
        // It opened a dialog under the pointer.
        phone.show(&[(400, 260, 500, 300)]);
        phone.next(first).await;
        assert_eq!(phone.clicks(), 1, "nothing goes there a second time");
        assert_eq!(
            code(handle(&phone.s, tap()).await.unwrap_err()),
            "screen_changed"
        );
        assert_eq!(phone.clicks(), 1);
    }

    /// The phone is turned while a finger held on it waits for its turn.
    #[tokio::test]
    async fn a_click_goes_where_the_pointer_is_on_a_screen_of_another_shape() {
        let phone = Phone::new(&[]).await;
        phone.next(0).await;
        let middle = pad(json!({ "action": "click", "x": 640, "y": 400 }));
        handle(&phone.s, middle).await.unwrap();
        let waits = phone.s.desktop.act_lock.lock().await;
        let s = phone.s.clone();
        let click = tokio::spawn(async move {
            handle(
                &s,
                pad(json!({ "action": "right_click", "at_pointer": true })),
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // As computer::resize does, which has the lock meanwhile.
        *phone.desktop.screen.lock().unwrap() = Some(painted_at((800, 1_280), &[]));
        phone.s.shoot().await.unwrap();
        assert_eq!(phone.s.screen().width, 800);
        drop(waits);
        let detail = click.await.unwrap().unwrap().detail;
        assert!(detail.ends_with("(400, 640)"), "{detail}");
    }

    #[tokio::test]
    async fn the_pointer_is_only_for_the_person_at_the_wheel() {
        let (s, desktop) = session_with(None);
        let alone = handle(&s, slide(-60.0, 0.0)).await.unwrap_err();
        assert_eq!(code(alone), "invalid_input", "nobody holds it");
        let click = pad(json!({ "action": "click", "at_pointer": true }));
        let alone = handle(&s, click).await.unwrap_err();
        assert_eq!(
            code(alone),
            "invalid_input",
            "nor is there a pointer to click at"
        );
        let theirs = as_conversation("chat", handle(&s, slide(-60.0, 0.0))).await;
        assert!(theirs.is_err());
        let click = pad(json!({ "action": "click", "at_pointer": true }));
        assert!(as_conversation("chat", handle(&s, click)).await.is_err());

        s.desktop.hold(60, "somebody");
        assert_eq!(
            code(handle(&s, slide(-60.0, 0.0)).await.unwrap_err()),
            "busy"
        );
        s.desktop.hold(60, "phone");
        for wrong in [
            json!({ "action": "click", "pointer_px": [1.0, 1.0] }),
            json!({ "action": "move", "x": 1, "y": 1, "pointer_px": [1.0, 1.0] }),
            json!({ "action": "move", "at_pointer": true }),
            json!({ "action": "click", "x": 1, "y": 1, "at_pointer": true }),
        ] {
            assert!(handle(&s, pad(wrong.clone())).await.is_err(), "{wrong}");
        }
        // The person gives it back before the desktop's own followed.
        handle(&s, slide(-60.0, 0.0)).await.unwrap();
        s.desktop.give_back("phone");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(desktop.inputs.load(Ordering::SeqCst), 0);
    }

    const BUTTON: Box = (340, 280, 120, 40);
    const DIALOG: Box = (200, 200, 500, 300);
    const CHANGED: &str = "The screen changed, nothing was clicked";
    const MOVES: &str = "This keeps moving. Tap again: it clicks unless something new appeared";
    const SIZE: &str = "The screen has another size, nothing was clicked";

    #[tokio::test]
    async fn a_tap_on_a_picture_the_screen_left_clicks_nothing() {
        let phone = Phone::new(&[BUTTON]).await;
        let first = phone.next(0).await;
        assert_eq!(phone.tap(400, first).await, Ok(()));

        // A dialog is there now, and the phone still shows the button.
        phone.show(&[BUTTON, DIALOG]);
        let second = phone.next(first).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(phone.tap(400, first).await, Err(CHANGED.into()));
        assert_eq!(phone.tap(400, first).await, Err(CHANGED.into()));
        assert_eq!(phone.clicks(), 1, "nothing was clicked");
        let (acts, _, _) = phone.s.journal().list(&crate::journal::Query {
            limit: 9,
            ..Default::default()
        });
        assert_eq!(acts.len(), 1, "and nothing is told");
        // Beside the dialog nothing changed; on it, the new picture says so.
        assert_eq!(phone.tap(900, first).await, Ok(()));
        assert_eq!(phone.tap(400, second).await, Ok(()));
        assert_eq!(phone.clicks(), 3);

        // A picture nobody has any more.
        let old = phone.tap(700, 9_999).await.unwrap_err();
        assert!(old.starts_with("That picture was old"), "{old}");
        // The screen can't be read: nothing says what is there.
        phone.desktop.fail.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(phone.tap(100, second).await.is_err());
        assert_eq!(phone.clicks(), 3);
    }

    /// A dialog that opened a moment ago, which no picture shows yet: the
    /// newest one is young enough to be taken for the screen.
    #[tokio::test]
    async fn a_tap_gets_a_look_of_its_own() {
        let phone = Phone::at(1, &[BUTTON]).await;
        let first = phone.next(0).await;
        // Somebody just looked, and it was still the button.
        phone.s.shoot().await.unwrap();
        phone.s.look_took(1);
        phone.show(&[BUTTON, DIALOG]);
        assert_eq!(phone.tap(400, first).await, Err(CHANGED.into()));
        assert_eq!(phone.clicks(), 0);
    }

    /// The network held two taps up. The first one opens another page, with
    /// another button in the same place. A clock that is set neither lets the
    /// second one through nor holds it up.
    #[tokio::test]
    async fn two_taps_that_come_together_are_two_taps() {
        for by in [0, -20_000, 40_000] {
            crate::clock::step(by);
            let phone = Phone::new(&[BUTTON]).await;
            let first = phone.next(0).await;
            let both = async {
                tokio::join!(phone.tap(400, first), phone.tap(400, first), async {
                    while phone.clicks() == 0 {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    // It takes the page a while.
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    phone.show(&[BUTTON, DIALOG]);
                })
            };
            let (one, two, ()) = tokio::time::timeout(Duration::from_secs(10), both)
                .await
                .expect("held up");
            assert_eq!((one, two), (Ok(()), Err(CHANGED.into())), "{by}");
            assert_eq!(phone.clicks(), 1);
        }
    }

    /// One that has had something in front of it that never rests for a while.
    async fn at_a_film() -> Phone {
        let phone = Phone::at(10, &[]).await;
        phone.desktop.film.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(4_500)).await;
        phone
    }

    /// Whatever the machine's clock is set to.
    #[tokio::test]
    async fn in_a_place_that_never_rests_the_next_tap_lands_once() {
        for by in [0, -20_000, 40_000] {
            crate::clock::step(by);
            let phone = at_a_film().await;
            let refused = phone.tap(400, phone.newest()).await;
            assert_eq!(refused, Err(MOVES.into()), "{by}");
            assert_eq!(phone.clicks(), 0);
            let seen = phone.whole_film().await;
            assert_eq!(phone.tap(400, seen).await, Ok(()), "{by}");
            // It passed once: the one after is held to the picture again.
            let seen = phone.whole_film().await;
            assert!(phone.tap(400, seen).await.is_err(), "{by}");
            assert_eq!(phone.clicks(), 1);
        }
    }

    /// The app shows the same words once in 5 s, and other words at once. A yes
    /// to the next tap that nobody would read is not given.
    #[tokio::test]
    async fn no_tap_is_promised_to_land_where_nobody_reads_it() {
        let phone = at_a_film().await;
        assert!(phone.tap(400, 9_999).await.is_err());
        let seen = phone.sure_next().await;
        let promised = std::time::Instant::now();
        assert_eq!(phone.tap(400, seen).await, Err(MOVES.into()));
        let seen = phone.whole_film().await;
        assert_eq!(phone.tap(400, seen).await, Ok(()));
        let seen = phone.sure_next().await;
        let said = phone.tap(400, seen).await.unwrap_err();
        if promised.elapsed() < Duration::from_secs(5) {
            assert_eq!(said, CHANGED);
        }
        assert_eq!(phone.clicks(), 1);
    }

    /// The page comes as the person goes for "Tap again: it clicks".
    #[tokio::test]
    async fn the_next_tap_never_lands_on_a_page_nobody_saw() {
        let phone = at_a_film().await;
        assert_eq!(phone.tap(400, phone.newest()).await, Err(MOVES.into()));
        let seen = phone.sure_next().await;
        let page = crate::test_support::plain((480, 360), [200, 20, 20]);
        *phone.desktop.screen.lock().unwrap() = Some(page);
        phone.desktop.film.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(phone.tap(400, seen).await, Err(CHANGED.into()));
        assert_eq!(phone.clicks(), 0);
        // Once they have seen it, it is a button like any other.
        let seen = phone.next(seen).await;
        assert_eq!(phone.tap(400, seen).await, Ok(()));
    }

    /// Somebody sets the clock 20 s back between two taps, or ahead.
    #[tokio::test]
    async fn a_clock_that_is_set_holds_no_tap_up() {
        // The second one from 20 s behind to 20 s ahead.
        for by in [-20_000, 40_000] {
            let phone = Phone::new(&[BUTTON]).await;
            let first = phone.next(0).await;
            assert_eq!(phone.tap(400, first).await, Ok(()));
            crate::clock::step(by);
            phone.show(&[BUTTON, (900, 100, 300, 300)]);
            let seen = phone.next(first).await;
            let tapped = tokio::time::timeout(Duration::from_secs(4), phone.tap(400, seen));
            assert_eq!(tapped.await, Ok(Ok(())), "{by}");
            // And it is held to what is on the screen now.
            phone.show(&[BUTTON, DIALOG]);
            let newer = phone.next(seen).await;
            assert_eq!(phone.tap(400, seen).await, Err(CHANGED.into()), "{by}");
            // Tapped again on what they see by now, it lands.
            assert_eq!(phone.tap(400, newer).await, Ok(()), "{by}");
            assert_eq!(phone.clicks(), 3);
        }
    }

    #[tokio::test]
    async fn on_a_screen_that_was_turned_a_tap_lands_nowhere() {
        let phone = Phone::new(&[BUTTON]).await;
        let first = phone.next(0).await;
        *phone.desktop.screen.lock().unwrap() = Some(painted_at((800, 1_280), &[BUTTON]));
        assert_eq!(phone.tap(400, first).await, Err(SIZE.into()));
        let second = phone.next(first).await;
        let frame = phone.s.latest_frame().unwrap();
        assert_eq!((frame.width, frame.height), (800, 1_280));
        let info = phone.s.screen();
        assert_eq!((info.width, info.height), (800, 1_280));
        // Nor does a scroll made on the old picture.
        let scroll = |seen: u64| {
            json!({
                "session_id": "c1", "action": "scroll", "x": 400, "y": 300, "scroll_y": 3,
                "seen_frame": seen, "holder": "phone",
            })
        };
        let refused = handle(&phone.s, req(scroll(first))).await.unwrap_err();
        assert_eq!(code(refused), "screen_changed");
        // Nor one on a picture nobody has any more: its size is not known.
        let refused = handle(&phone.s, req(scroll(9_999))).await.unwrap_err();
        assert_eq!(code(refused), "screen_changed");
        assert_eq!(phone.clicks(), 0);
        handle(&phone.s, req(scroll(second))).await.unwrap();
        assert_eq!(phone.tap(400, second).await, Ok(()));
    }

    /// An agent aims in the pixels of the last picture it was answered.
    #[tokio::test]
    async fn an_agent_aims_on_the_screen_it_saw() {
        let (s, desktop, _) = session_kept(Default::default(), None, None);
        *desktop.screen.lock().unwrap() = Some(painted(&[BUTTON]));
        let does = |what: serde_json::Value| {
            let mut act = json!({ "session_id": "c1" });
            act.as_object_mut()
                .unwrap()
                .extend(what.as_object().unwrap().clone());
            as_conversation("s-1", handle(&s, req(act)))
        };
        let looks = || as_conversation("s-1", crate::functions::capture(&s));
        let click = || does(json!({ "action": "click", "x": 640, "y": 400 }));
        looks().await.unwrap();
        click().await.unwrap();
        // The looks after that click are over: nothing else learns the size.
        let last = crate::journal::Query {
            limit: 1,
            ..Default::default()
        };
        let acts = || s.journal().list(&last).0;
        while acts().iter().any(|act| !act.settled) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let looked = desktop.shots.load(Ordering::SeqCst);
        *desktop.screen.lock().unwrap() = Some(painted_at((800, 1_280), &[BUTTON]));
        tokio::time::sleep(Duration::from_millis(1_050)).await;
        assert_eq!(desktop.shots.load(Ordering::SeqCst), looked);
        // Nobody looked since: the act itself does.
        assert_eq!(code(click().await.unwrap_err()), "screen_changed");
        // What has no place needs no picture.
        does(json!({ "action": "press", "keys": ["enter"] }))
            .await
            .unwrap();
        looks().await.unwrap();
        click().await.unwrap();
        assert_eq!(desktop.inputs.load(Ordering::SeqCst), 3);
    }

    /// An act looks at the screen first. Whoever takes the wheel in the middle
    /// of that look has it: nothing lands under their hands.
    #[tokio::test]
    async fn an_act_that_only_looked_so_far_lands_on_nobody() {
        let t = FakeTree::new("App", 1);
        let w = t.add(0, Role::Window, "W");
        t.add(w, Role::Button, "Salvar");
        let t = Arc::new(t);
        let tree = SemanticSession::new(t.factory());
        let (s, d, _) = session_kept(Default::default(), None, Some(tree));
        let r = observed_salvar(&s).await;
        for act in [
            json!({ "session_id": "c1", "action": "click", "x": 1, "y": 1 }),
            json!({ "session_id": "c1", "action": "invoke", "ref": r }),
        ] {
            // The last picture is too old to be the one from before.
            tokio::time::sleep(Duration::from_millis(1_050)).await;
            d.look_ms.store(120, Ordering::SeqCst);
            let looked = d.shots.load(Ordering::SeqCst);
            let (done, ()) = tokio::join!(handle(&s, req(act.clone())), async {
                while d.shots.load(Ordering::SeqCst) == looked {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                s.desktop.hold(30, "phone");
            });
            assert_eq!(code(done.unwrap_err()), "busy", "{act}");
            s.desktop.give_back("phone");
        }
        assert_eq!(d.inputs.load(Ordering::SeqCst), 0);
        assert!(t.actions().is_empty());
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
            message.contains("unknown action")
                && !message.contains("clik")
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
        let desktop = Arc::new(crate::desktop::Desktop::default());
        let inv = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let t = FakeTree::new("App", 1);
        let w = t.add(0, Role::Window, "W");
        t.add(w, Role::Button, "Salvar");
        let t = Arc::new(t);
        let (s1, _) = session_sharing(
            "c1",
            &desktop,
            Some(SemanticSession::on_desktop(t.factory(), inv.clone())),
        );
        let (s2, d2) = session_sharing(
            "c2",
            &desktop,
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
        let held = s1.desktop.act_lock.lock().await;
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
