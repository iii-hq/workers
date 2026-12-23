//! `computer::resize`: the desktop takes the shape of the screen of whoever
//! has the wheel, so that a phone is filled by it. Theirs alone, and only for
//! as long as they have it (see [`crate::desktop::Desktop::put_back`]).

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::driver::Screen;
use crate::driver::sandbox::MAX_SIDE;
use crate::journal::Conversation;
use crate::semantic::{Code, SemanticError};
use crate::session::Session;

/// The shorter side is at least this: desktop apps stay usable in the shape of
/// a phone.
const MIN_SHORT_SIDE: f64 = 784.0;
/// A wide view makes no desktop wider than this to get there, or its words are
/// too small, as long as it is not lower than `MIN_HEIGHT`: a small laptop's.
const WIDE_ENOUGH: f64 = 1280.0;
const MIN_HEIGHT: f64 = 600.0;
/// No screen is larger than this, and none is longer than so many tenths of its
/// width: what is left of one while a keyboard is up is no shape to work in.
const MAX_VIEW_SIDE: i64 = 8192;
const MAX_ASPECT_TENTHS: i64 = 25;

#[derive(Deserialize, JsonSchema)]
pub struct ResizeInput {
    pub session_id: String,
    /// The room the picture has on the person's screen, in points. Leave both
    /// out to give the desktop its own size again.
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    /// The word its holder said to computer::sessions::hold.
    pub holder: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizeOutput {
    /// The size of the desktop now.
    pub width: u32,
    pub height: u32,
    /// False when this desktop keeps its size.
    pub resized: bool,
}

/// The desktop for a view of `width` × `height` points: its shape, as large as
/// apps need and the display allows. The width is a multiple of 8, as `xrandr`
/// wants it, and the height is even.
fn shaped(width: i64, height: i64) -> Result<Screen, String> {
    let sides = 1..=MAX_VIEW_SIDE;
    if !sides.contains(&width) || !sides.contains(&height) {
        return Err(format!("width and height are 1 to {MAX_VIEW_SIDE}"));
    }
    if 10 * width.max(height) > MAX_ASPECT_TENTHS * width.min(height) {
        return Err("one side is at most 2.5 times as long as the other".to_string());
    }
    let (w, h) = (width as f64, height as f64);
    let whole = MIN_SHORT_SIDE / w.min(h);
    let wide = if w > h {
        (WIDE_ENOUGH / w).max(MIN_HEIGHT / h)
    } else {
        whole
    };
    let scale = whole.min(wide).max(1.0).min(f64::from(MAX_SIDE) / w.max(h));
    let to = |side: f64, step: f64| ((side * scale / step).round() * step) as u32;
    Ok(Screen {
        width: to(w, 8.0),
        height: to(h, 2.0),
    })
}

/// Refuse everybody but the person who has the wheel, who says `holder`.
fn theirs(session: &Session, holder: &str) -> Result<(), Error> {
    if Conversation::calling().is_some() {
        return Err(invalid(
            "the shape of the desktop is for the person who has the wheel",
        ));
    }
    session
        .refuse_if_held(None, Some(holder))
        .map_err(SemanticError::into_iii)?;
    if session.held().is_none() {
        return Err(SemanticError::with_recovery(
            Code::InvalidInput,
            "nobody has the wheel of this computer",
            "take it first, with computer::sessions::hold",
        )
        .into_iii());
    }
    Ok(())
}

pub async fn handle(session: &Arc<Session>, req: ResizeInput) -> Result<ResizeOutput, Error> {
    let holder = super::frame::viewer(Some(req.holder)).unwrap_or_default();
    theirs(session, &holder)?;
    let to = match (req.width, req.height) {
        (None, None) => None,
        (Some(width), Some(height)) => Some(shaped(width, height).map_err(invalid)?),
        _ => return Err(invalid("give width and height, or neither")),
    };
    let resized = session.driver().resizable();
    if resized {
        let _act = session.desktop.act_lock.lock().await;
        // It may have ended while an act was under way.
        theirs(session, &holder)?;
        session
            .desktop
            .reshape(session, &holder, to)
            .await
            .map_err(Error::Handler)?;
    }
    session.touch();
    let Screen { width, height } = session.screen();
    Ok(ResizeOutput {
        width,
        height,
        resized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::sessions::{HoldInput, hold};
    use crate::test_support::{FakeDesktop, as_conversation, code, session_with};
    use std::sync::atomic::Ordering::SeqCst;
    use std::time::Duration;

    const OWN: (u32, u32) = (1280, 800);
    const PHONE: (u32, u32) = (784, 1014);

    fn to(holder: &str, view: Option<(i64, i64)>) -> ResizeInput {
        ResizeInput {
            session_id: "c1".into(),
            width: view.map(|v| v.0),
            height: view.map(|v| v.1),
            holder: holder.into(),
        }
    }

    /// The view of a phone held upright.
    fn phone(holder: &str) -> ResizeInput {
        to(holder, Some((402, 520)))
    }

    async fn wheel(session: &Session, holder: &str, seconds: u64) {
        let asked = HoldInput {
            session_id: session.id.clone(),
            seconds,
            holder: holder.into(),
            renew: false,
        };
        hold(session, asked).await.unwrap();
    }

    fn size(session: &Session) -> (u32, u32) {
        let Screen { width, height } = session.screen();
        (width, height)
    }

    fn resizable() -> (Arc<Session>, Arc<FakeDesktop>) {
        let (session, desktop) = session_with(None);
        desktop.resizable.store(true, SeqCst);
        (session, desktop)
    }

    async fn until(what: &str, mut so: impl FnMut() -> bool) {
        for _ in 0..600 {
            if so() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never: {what}");
    }

    #[test]
    fn a_view_becomes_a_desktop_of_its_shape() {
        for ((w, h), want) in [
            ((402, 520), PHONE),
            ((951, 669), (1112, 784)),
            // On its side: no wider than its words can be read.
            ((610, 382), (1248, 784)),
            ((818, 382), (1288, 600)),
            ((466, 207), (1352, 600)),
            ((669, 951), (784, 1114)),
            // Already large enough: kept (width on a multiple of 8).
            ((1280, 800), OWN),
            ((360, 900), (784, 1960)),
            // No larger than the display can be.
            ((4000, 3000), (2048, 1536)),
        ] {
            let got = shaped(w, h).unwrap();
            assert_eq!((got.width, got.height), want, "{w}x{h}");
            assert!(got.width.is_multiple_of(8) && got.height.is_multiple_of(2));
        }
        for (w, h) in [
            (0, 520),
            (402, 0),
            (-402, 520),
            (8193, 4000),
            // A phone on its side, and a tablet, with the keyboard up.
            (610, 150),
            (669, 190),
            (100, 251),
            (i64::MAX, i64::MAX),
        ] {
            assert!(shaped(w, h).is_err(), "{w}x{h}");
        }
    }

    #[tokio::test]
    async fn only_whoever_has_the_wheel_gives_the_desktop_a_shape() {
        let (s, d) = resizable();
        let refused = async |asked| code(handle(&s, asked).await.unwrap_err());
        assert_eq!(refused(phone("phone")).await, "invalid_input", "no wheel");
        wheel(&s, "phone", 30).await;
        for word in ["", "desk"] {
            assert_eq!(refused(phone(word)).await, "busy", "{word:?}");
        }
        let agent = as_conversation("s-1", handle(&s, phone("phone"))).await;
        assert_eq!(code(agent.unwrap_err()), "invalid_input");
        let half = ResizeInput {
            height: None,
            ..phone("phone")
        };
        assert_eq!(refused(half).await, "invalid_input");
        assert_eq!(refused(to("phone", Some((0, 5)))).await, "invalid_input");
        assert!(d.sizes.lock().unwrap().is_empty(), "nothing was changed");

        let out = handle(&s, phone("phone")).await.unwrap();
        assert_eq!((out.width, out.height, out.resized), (784, 1014, true));
        assert_eq!(size(&s), PHONE);
        // The same shape once more costs nothing.
        handle(&s, phone("phone")).await.unwrap();
        assert_eq!(*d.sizes.lock().unwrap(), [PHONE]);
        // Its own again, while they go on.
        let out = handle(&s, to("phone", None)).await.unwrap();
        assert_eq!((out.width, out.height), OWN);
        assert!(s.held().is_some());
    }

    #[tokio::test]
    async fn a_desktop_that_keeps_its_size_says_so() {
        let (s, d) = session_with(None);
        wheel(&s, "phone", 30).await;
        let out = handle(&s, phone("phone")).await.unwrap();
        assert_eq!((out.width, out.height, out.resized), (1280, 800, false));
        assert!(d.sizes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_desktop_gets_its_size_back_however_the_wheel_is_left() {
        let (s, d) = resizable();
        let turned = || d.sizes.lock().unwrap().clone();
        // Given back: before anybody else can look.
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        wheel(&s, "phone", 0).await;
        assert_eq!((size(&s), s.held()), (OWN, None));
        assert_eq!(turned(), [PHONE, OWN], "once");

        // The phone went away.
        wheel(&s, "phone", 1).await;
        handle(&s, phone("phone")).await.unwrap();
        until("it got its size back", || size(&s) == OWN).await;
        assert!(s.held().is_none());

        // Another person took it, and wants another shape.
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        wheel(&s, "tablet", 30).await;
        handle(&s, to("tablet", Some((951, 669)))).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(size(&s), (1112, 784), "theirs stays");
        assert_eq!(
            code(handle(&s, phone("phone")).await.unwrap_err()),
            "busy",
            "the first one has no say"
        );
        wheel(&s, "tablet", 0).await;
        assert_eq!(size(&s), OWN, "its own, not the first person's");

        // Another took it who wants none.
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        wheel(&s, "desk", 30).await;
        until("the first shape is gone", || size(&s) == OWN).await;
    }

    #[tokio::test]
    async fn one_page_in_the_place_of_another_keeps_the_wheel() {
        let (s, _) = resizable();
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        // An act is under way as the first page gives it back.
        let act = s.desktop.act_lock.lock().await;
        let leaves = tokio::spawn({
            let s = s.clone();
            async move { wheel(&s, "phone", 0).await }
        });
        until("they are leaving", || s.held().is_some_and(|h| h.leaving)).await;
        assert!(
            s.desktop.renew(30, "phone").is_none(),
            "nothing of the first one keeps it"
        );
        s.desktop.hold(30, "phone");
        drop(act);
        leaves.await.unwrap();
        assert!(
            s.held().is_some_and(|h| !h.leaving),
            "the second one has it"
        );
    }

    #[tokio::test]
    async fn a_size_that_did_not_come_back_is_tried_again() {
        let (s, d) = resizable();
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        d.fail_resize.store(true, SeqCst);
        wheel(&s, "phone", 0).await;
        assert!(s.held().is_none(), "the wheel is given back all the same");
        assert_eq!(size(&s), PHONE);
        let own = s.desktop.own_size(&s);
        assert_eq!((own.width, own.height), OWN, "and remembered");
        d.fail_resize.store(false, SeqCst);
        until("another try, with nobody at the wheel", || size(&s) == OWN).await;
        wheel(&s, "desk", 30).await;

        // One that failed half way goes back too.
        d.fail_resize.store(true, SeqCst);
        assert!(handle(&s, phone("desk")).await.is_err());
        d.fail_resize.store(false, SeqCst);
        d.sizes.lock().unwrap().clear();
        wheel(&s, "desk", 0).await;
        assert_eq!(*d.sizes.lock().unwrap(), [OWN]);
    }

    /// Whoever takes it while it is tried again has the size they ask for.
    #[tokio::test]
    async fn trying_again_ends_with_the_next_shape() {
        let (s, d) = resizable();
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        d.fail_resize.store(true, SeqCst);
        wheel(&s, "phone", 0).await;
        wheel(&s, "phone", 30).await;
        d.fail_resize.store(false, SeqCst);
        handle(&s, phone("phone")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(size(&s), PHONE);
        wheel(&s, "phone", 0).await;
        assert_eq!(size(&s), OWN);
    }

    /// The hold ended after it was asked for, and before the shape was noted.
    #[tokio::test]
    async fn a_shape_for_nobody_is_not_made() {
        let (s, d) = resizable();
        let _act = s.desktop.act_lock.lock().await;
        let to = Some(shaped(402, 520).unwrap());
        assert!(s.desktop.reshape(&s, "phone", to).await.is_err());
        assert!(d.sizes.lock().unwrap().is_empty());
        assert_eq!(s.desktop.own_size(&s), s.screen());
    }

    /// Nothing lands where it was not aimed: the size is known before the first
    /// picture of it.
    #[tokio::test]
    async fn an_act_is_held_to_the_size_it_was_aimed_in() {
        use crate::functions::act;
        let (s, d) = resizable();
        let click = || {
            let click = serde_json::json!({
                "session_id": "c1", "action": "click", "x": 700, "y": 700,
            });
            as_conversation(
                "s-1",
                act::handle(&s, serde_json::from_value(click).unwrap()),
            )
        };
        // An agent's last picture was of the desktop's own size.
        s.told_size(Some(s.screen()));
        s.resize(shaped(402, 520).unwrap()).await.unwrap();
        assert_eq!(code(click().await.unwrap_err()), "screen_changed");
        s.resize(shaped(1280, 800).unwrap()).await.unwrap();
        click().await.expect("the desktop is as they saw it");
        // Once a person was there, too: they left it as it was.
        wheel(&s, "phone", 30).await;
        handle(&s, phone("phone")).await.unwrap();
        wheel(&s, "phone", 0).await;
        click().await.expect("it has its size back");
        assert_eq!(d.inputs.load(SeqCst), 2);
    }
}
