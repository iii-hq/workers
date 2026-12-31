//! The `devices::*` functions.
//!
//! Which chat calls is said by the call itself. It decides whose device is
//! whose, and is no protection: anybody who may call these functions could say
//! otherwise.

use std::sync::Arc;
use std::time::Duration;

use iii_device_control::{Chat, Chats, Gesture, calling_session, keys};
use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InputStream, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

use crate::commands::Do;
use crate::leases::{Owner, Stage, Who};
use crate::picture;
use crate::service::Devices;
use crate::wire::*;

/// `devices::open` waits this long at most for the device to be there.
const LONGEST_WAIT: u64 = 25;
/// How often a finger that is drawn over the screen moves.
const MOVE_MS: u64 = 17;

// ── registration ────────────────────────────────────────────────────────

/// What carries typed text, passwords included (the text itself, single keys,
/// and touches and taps, which land on the on-screen keyboard), and the live
/// picture. Nobody may observe these calls (`NOT_OBSERVABLE`), and `main` keeps
/// their error texts out of the traces.
pub const PRIVATE: [&str; 5] = [TYPE.0, KEY.0, TOUCH.0, GESTURE.0, WATCH.0];

/// What every function gets: the devices, and whose chats call.
pub struct Desk {
    pub devices: Arc<Devices>,
    pub chats: Chats,
}

/// Who calls: a chat's agent, or a person.
struct Caller {
    session: Option<String>,
    chat: Option<Chat>,
}

impl Caller {
    fn who(&self) -> Who {
        match (&self.chat, &self.session) {
            (Some(chat), Some(session)) if chat.certain => Who::Chat {
                id: chat.id.clone(),
                session: session.clone(),
            },
            // A session nobody could look up may be part of any chat.
            _ => Who::Anybody,
        }
    }

    /// Who it is where that decides what gets deleted: one whose chat can't be
    /// told is its own session and nobody else.
    fn itself(&self) -> Who {
        match &self.session {
            Some(session) => Who::Chat {
                id: self.chat.as_ref().map_or(session, |chat| &chat.id).clone(),
                session: session.clone(),
            },
            None => Who::Anybody,
        }
    }

    /// Whose a new device is. An agent's is never everybody's: when its chat
    /// can't be told now, it is noted under the session.
    fn owner(self) -> Option<Owner> {
        self.chat.map(|chat| Owner {
            id: chat.id,
            name: chat.name,
        })
    }
}

/// Register one async function. Whose call it is, is read before anything else.
fn register<Req, Resp, F, Fut>(iii: &IIIClient, desk: &Arc<Desk>, (id, desc): (&str, &str), body: F)
where
    Req: serde::de::DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Desk>, Caller, Req) -> Fut + Send + Sync + Copy + 'static,
    Fut: std::future::Future<Output = Result<Resp, String>> + Send + 'static,
{
    let desk = desk.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |Quiet(req): Quiet<Req>| {
            let desk = desk.clone();
            async move {
                let session = calling_session();
                let chat = match session.clone() {
                    Some(session) => Some(desk.chats.of(session).await),
                    None => None,
                };
                let caller = Caller { session, chat };
                body(desk, caller, req).await.map_err(Error::Handler)
            }
        })
        .description(desc)
        .observable(!PRIVATE.contains(&id)),
    );
}

async fn open(desk: Arc<Desk>, caller: Caller, req: OpenInput) -> Result<OpenOutput, String> {
    let leases = &desk.devices.leases;
    let id = desk
        .devices
        .open(req.source.as_deref(), &req.model, caller.owner())
        .await?;
    let until = req.wait.unwrap_or(LONGEST_WAIT).min(LONGEST_WAIT);
    let until = tokio::time::Instant::now() + Duration::from_secs(until);
    loop {
        // In this order: what arrives in between is found among the held.
        let coming = leases.coming().into_iter().find(|(c, _)| *c == id);
        if let Some(device) = leases.held().into_iter().find(|(h, _)| *h == id) {
            return Ok(OpenOutput {
                device: Some(device_info(device)),
                coming: None,
            });
        }
        let Some(coming) = coming else {
            return Err("somebody stopped waiting for this device".into());
        };
        if let Stage::Failed(why) = &coming.1.stage {
            return Err(why.clone());
        }
        if tokio::time::Instant::now() >= until {
            return Ok(OpenOutput {
                device: None,
                coming: Some(coming_info(coming)),
            });
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn screenshot(desk: Arc<Desk>, caller: Caller, id: &str) -> Result<ShotOutput, String> {
    let using = desk.devices.begin(id, &caller.who()).await?;
    let png = desk.devices.run(&using, Do::Screenshot).await?;
    let shot = tokio::task::spawn_blocking(move || picture::shot(&png))
        .await
        .map_err(|_| "the picture could not be read")??;
    let (width, height) = (shot.width, shot.height);
    let mut text = format!(
        "Screenshot of {} ({id}). Gestures are given in {width}x{height} px",
        using.name
    );
    if shot.scale > 1.0 {
        text += &format!(
            "; this picture is smaller, so multiply what you read off it by {:.3}",
            shot.scale
        );
    }
    text.push('.');
    Ok(ShotOutput {
        content: json!([
            { "type": "image", "mime": "image/jpeg", "data": shot.jpeg },
            { "type": "text", "text": text }
        ]),
        details: ShotDetails {
            model: using.name,
            width,
            height,
        },
    })
}

/// Run one of the fixed commands, of which nothing but the end is of interest.
async fn command(desk: &Desk, caller: &Caller, id: &str, what: Do<'_>) -> Result<Ack, String> {
    let using = desk.devices.begin(id, &caller.who()).await?;
    desk.devices.run(&using, what).await?;
    Ok(Ack { ok: true })
}

pub fn register_all(iii: &Arc<IIIClient>, desk: &Arc<Desk>) {
    register(iii, desk, LIST, |desk, _, _: NoInput| async move {
        let devices = &desk.devices;
        let pools = devices.config.load();
        Ok(ListOutput {
            sources: pools
                .pools()
                .into_iter()
                .map(|(p, fine)| SourceInfo {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    kind: "simlock".to_string(),
                    max_devices: p.max_devices,
                    problem: fine.err(),
                })
                .collect(),
            devices: devices.leases.held().into_iter().map(device_info).collect(),
            coming: devices
                .leases
                .coming()
                .into_iter()
                .map(coming_info)
                .collect(),
        })
    });
    register(iii, desk, MODELS, |desk, _, req: ModelsInput| async move {
        let (mut models, mut problems) = (Vec::new(), Vec::new());
        for (source, answer) in desk.devices.models(req.source.as_deref()).await {
            match answer {
                Ok(found) => models.extend(found.into_iter().map(|m| model_info(&source, m))),
                Err(why) => problems.push(SourceProblem { source, why }),
            }
        }
        Ok(ModelsOutput { models, problems })
    });
    register(iii, desk, OPEN, open);
    register(
        iii,
        desk,
        CLOSE,
        |desk, caller, req: DeviceInput| async move {
            let own = caller.itself();
            let ok = desk.devices.leases.close_own(&req.device, &own).await?;
            Ok(Ack { ok })
        },
    );
    register(
        iii,
        desk,
        CLOSE_ANY,
        |desk, _, req: CloseAnyInput| async move {
            let leases = &desk.devices.leases;
            let ok = leases
                .close_any(&req.device, &req.model, &req.opened_by)
                .await?;
            Ok(Ack { ok })
        },
    );
    register(
        iii,
        desk,
        SCREENSHOT,
        |desk, caller, req: DeviceInput| async move { screenshot(desk, caller, &req.device).await },
    );
    register(
        iii,
        desk,
        GESTURE,
        |desk, caller, req: GestureInput| async move {
            let gesture = Gesture {
                kind: &req.kind,
                at: (req.x, req.y),
                to: req.to_x.zip(req.to_y),
                distances: None,
                duration_ms: req.duration_ms,
            };
            let steps = gesture.steps(MOVE_MS)?;
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            desk.devices.play(&using, steps).await?;
            Ok(Ack { ok: true })
        },
    );
    register(
        iii,
        desk,
        BUTTON,
        |desk, caller, req: ButtonInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            desk.devices.press(&using, &req.button).await?;
            Ok(Ack { ok: true })
        },
    );
    register(iii, desk, TYPE, |desk, caller, req: TypeInput| async move {
        let using = desk.devices.begin(&req.device, &caller.who()).await?;
        desk.devices.type_text(&using, &req.text).await?;
        Ok(Ack { ok: true })
    });
    register(iii, desk, KEY, |desk, caller, req: KeyInput| async move {
        let commands = keys::chord_commands(&req.keys)?;
        let using = desk.devices.begin(&req.device, &caller.who()).await?;
        let steps = commands.into_iter().map(|c| (c, 0)).collect();
        desk.devices.play(&using, steps).await?;
        Ok(Ack { ok: true })
    });
    register(
        iii,
        desk,
        APP_LAUNCH,
        |desk, caller, req: AppInput| async move {
            command(&desk, &caller, &req.device, Do::Launch(&req.app)).await
        },
    );
    register(
        iii,
        desk,
        APP_TERMINATE,
        |desk, caller, req: AppInput| async move {
            command(&desk, &caller, &req.device, Do::Terminate(&req.app)).await
        },
    );
    register(
        iii,
        desk,
        OPEN_URL,
        |desk, caller, req: UrlInput| async move {
            command(&desk, &caller, &req.device, Do::OpenUrl(&req.url)).await
        },
    );
    register(
        iii,
        desk,
        TOUCH,
        |desk, caller, req: TouchInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            desk.devices.touch(&using, &req.phase, req.x, req.y).await?;
            Ok(Ack { ok: true })
        },
    );
    register(
        iii,
        desk,
        WATCH,
        |desk, caller, req: DeviceInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            let picture = desk.devices.watch(&using).await?;
            Ok(WatchOutput {
                picture: InputStream::from_stream(picture),
            })
        },
    );
    register(
        iii,
        desk,
        SOURCE_TEST,
        |desk, _, req: SourceInput| async move {
            desk.devices.read_tokens_again();
            let mut answers = desk.devices.models(Some(&req.source)).await;
            let (_, answer) = answers.pop().ok_or("unknown source: save it first")?;
            Ok(match answer {
                Ok(models) => SourceTestOutput {
                    ok: true,
                    models: models.len(),
                    why: None,
                },
                Err(why) => SourceTestOutput {
                    ok: false,
                    models: 0,
                    why: Some(why),
                },
            })
        },
    );
}
