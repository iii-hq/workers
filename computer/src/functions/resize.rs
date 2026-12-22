//! `computer::resize`: the desktop takes the shape of the device of the
//! person in control. Only they may ask; the desktop returns to its own size
//! when their control ends. Sandbox desktops only: every other driver answers
//! `resized: false` and the picture stays as it is.

use std::sync::Arc;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::session::Session;
use crate::session::size::desktop_size;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResizeInput {
    pub session_id: String,
    /// The view's width in points. Required unless `restore`.
    #[serde(default)]
    pub width: Option<i64>,
    /// The view's height in points. Required unless `restore`.
    #[serde(default)]
    pub height: Option<i64>,
    /// Return to the size the session started with.
    #[serde(default)]
    pub restore: bool,
    /// The token from computer::control::take.
    #[serde(default)]
    pub control_token: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizeOutput {
    pub ok: bool,
    /// The desktop's size now.
    pub width: u32,
    pub height: u32,
    /// False when this desktop cannot change its size.
    pub resized: bool,
}

pub(crate) async fn handle(
    session: &Arc<Session>,
    req: ResizeInput,
) -> Result<ResizeOutput, Error> {
    let token = req.control_token.as_deref();
    session.require_control(token)?;
    let to = match (req.restore, req.width, req.height) {
        (true, ..) => session.original_screen(),
        (false, Some(w), Some(h)) => desktop_size(w, h).map_err(invalid)?,
        _ => return Err(invalid("resize needs width and height, or restore: true")),
    };
    let _act = session.act_lock.lock().await;
    // The lease may have ended while an act held the desktop.
    session.require_control(token)?;
    session.touch();
    let resized = session.driver().resizable();
    if resized {
        if req.restore {
            session.restore_size().await
        } else {
            session.resize(to).await
        }
        .map_err(Error::Handler)?;
    }
    let screen = session.screen();
    Ok(ResizeOutput {
        ok: true,
        width: screen.width,
        height: screen.height,
        resized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Screen;
    use crate::test_support::{code, recording_emitter, session_with};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    fn req(v: serde_json::Value) -> ResizeInput {
        serde_json::from_value(v).unwrap()
    }

    fn shape(token: &str) -> ResizeInput {
        req(serde_json::json!({
            "session_id": "c1", "width": 402, "height": 520, "control_token": token
        }))
    }

    #[tokio::test]
    async fn only_the_person_in_control_reshapes_the_desktop() {
        let (s, d) = session_with(None);
        d.resizable.store(true, Ordering::SeqCst);
        let (emitter, _) = recording_emitter();
        let e = handle(&s, shape("any")).await.unwrap_err();
        assert_eq!(code(e), "CONTROL_REQUIRED");
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        let e = handle(&s, shape("guess")).await.unwrap_err();
        assert_eq!(code(e), "CONTROL_HELD");
        for bad in [
            serde_json::json!({"session_id":"c1","control_token":token}),
            serde_json::json!({"session_id":"c1","width":402,"control_token":token}),
            serde_json::json!({"session_id":"c1","width":0,"height":5,"control_token":token}),
        ] {
            assert_eq!(
                code(handle(&s, req(bad)).await.unwrap_err()),
                "invalid_input"
            );
        }
        assert!(d.sizes.lock().unwrap().is_empty());

        let out = handle(&s, shape(&token)).await.unwrap();
        assert_eq!((out.width, out.height, out.resized), (784, 1014, true));
        assert_eq!(
            s.screen(),
            Screen {
                width: 784,
                height: 1014
            }
        );
        let restore = req(serde_json::json!({
            "session_id":"c1","restore":true,"control_token":token
        }));
        let out = handle(&s, restore).await.unwrap();
        assert_eq!((out.width, out.height), (1280, 800));
        // Release, then a lapse, each put the desktop back.
        handle(&s, shape(&token)).await.unwrap();
        s.release_control(&emitter, &token).await;
        assert_eq!(s.screen().width, 1280);
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        handle(&s, shape(&token)).await.unwrap();
        s.expire_control();
        for _ in 0..400 {
            if s.screen().width == 1280 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(s.screen().width, 1280);
        assert_eq!(
            *d.sizes.lock().unwrap(),
            vec![
                (784, 1014),
                (1280, 800),
                (784, 1014),
                (1280, 800),
                (784, 1014),
                (1280, 800)
            ]
        );
        s.shutdown().await;
    }

    #[tokio::test]
    async fn a_desktop_that_cannot_resize_keeps_its_size_without_an_error() {
        let (s, d) = session_with(None);
        let (emitter, _) = recording_emitter();
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        let out = handle(&s, shape(&token)).await.unwrap();
        assert!(out.ok && !out.resized);
        assert_eq!((out.width, out.height), (1280, 800));
        assert!(d.sizes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_act_is_checked_against_the_size_it_lands_on() {
        let (s, d) = session_with(None);
        d.resizable.store(true, Ordering::SeqCst);
        let (emitter, _) = recording_emitter();
        let token = s.take_control(&emitter, None, None).await.unwrap().token;
        handle(&s, shape(&token)).await.unwrap();
        let click = |x: i64| {
            serde_json::from_value(serde_json::json!({
                "session_id":"c1","action":"click","x":x,"y":1000,"control_token":token
            }))
            .unwrap()
        };
        crate::functions::act::handle(&s, click(783)).await.unwrap();
        let e = crate::functions::act::handle(&s, click(1000))
            .await
            .unwrap_err();
        assert_eq!(code(e), "invalid_input");
        assert_eq!(d.inputs.load(Ordering::SeqCst), 1);
        s.shutdown().await;
    }
}
