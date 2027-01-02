//! The `devices::*` functions.
//!
//! Which chat calls is said by the call itself. It decides whose device is
//! whose, and is no protection: anybody who may call these functions could say
//! otherwise.

use std::sync::Arc;
use std::time::Duration;

use iii_device_control::{Chat, Chats, Gesture, Step, calling_session, is_for_others, keys};
use iii_quiet_traces::Quiet;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InputStream, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;
use url::{Host, Url};

use crate::commands::Do;
use crate::config::try_machine;
use crate::events::PaidEvent;
use crate::expo::preview::Preview;
use crate::leases::{Held, Owner, Stage, Who};
use crate::models::{Model, is_a_phone, means_a_phone};
use crate::picture;
use crate::receipt::{self, Receipts};
use crate::screen::{self, Connections};
use crate::service::{Devices, PHONE, Pay};
use crate::source::Checked;
use crate::wire::*;

/// `devices::open` waits this long at most for the device to be there.
const LONGEST_WAIT: u64 = 25;
/// What an address of `localhost` leads to on a device of another computer.
const ITS_OWN: &str = "opened, but localhost there is the device's own computer, not this server; \
                       for something that runs here, use an address that computer reaches";
/// Minutes a person can allow a chat at once: a working day.
const LONGEST_SUM: u32 = 480;
/// How often a finger that is drawn over the screen moves.
const MOVE_MS: u64 = 17;
/// Nobody else touches the device or types on it meanwhile.
const LONGEST_GESTURE_MS: u64 = 10_000;

// ── registration ────────────────────────────────────────────────────────

/// What every function gets: the devices, and whose chats call.
pub struct Desk {
    pub devices: Arc<Devices>,
    pub chats: Chats,
    /// Whether a person said yes to a call.
    pub receipts: Receipts,
    /// What a connection is.
    pub connections: Connections,
    /// Tells every open screen that something that costs money was started.
    pub tell_paid: Box<dyn Fn(PaidEvent) + Send + Sync>,
}

/// Who calls: a chat's agent, or a person.
struct Caller {
    session: Option<String>,
    chat: Option<Chat>,
    /// One of the person's screens, by its connection's name.
    screen: bool,
    /// Its connection's name, and what the engine calls it.
    connection: Option<(String, String)>,
}

impl Caller {
    fn who(&self) -> Who {
        match (&self.chat, &self.session) {
            (Some(chat), Some(session)) if chat.certain => Who::Chat {
                id: chat.id.clone(),
                session: session.clone(),
            },
            (_, None) if self.screen => Who::Person,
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

    /// Whether this call may open what costs money: only a person's, who said
    /// yes to it on a screen.
    fn pay(&self, said: bool) -> Pay {
        match (&self.session, self.screen, said) {
            (None, true, true) => Pay::Yes,
            (None, true, false) => Pay::No,
            (Some(session), ..) if self.is_a_chats(session) => Pay::Chat,
            _ => Pay::Agent,
        }
    }

    /// An agent's of a chat that could be looked up, or a script's it runs.
    fn is_a_chats(&self, session: &str) -> bool {
        !is_for_others(session) && self.chat.as_ref().is_some_and(|chat| chat.certain)
    }

    /// Who it is, for the person.
    fn called(&self) -> String {
        let name = self.chat.as_ref().and_then(|chat| chat.name.as_deref());
        match name.map(plain).filter(|name| !name.is_empty()) {
            Some(name) => format!("the agent of “{name}”"),
            None => "an agent".to_string(),
        }
    }

    /// Which of the person's screens it is, as far as its connection can show
    /// that it is one.
    async fn on_a_screen(&self, desk: &Desk) -> Result<&'static str, String> {
        let (name, id) = (self.connection.as_ref()).ok_or("it can't be told who asks")?;
        screen::check(&desk.connections, name, Some(id)).await?;
        Ok(screen::place(name).unwrap_or("a screen"))
    }

    /// For the settings: nobody but a person at a screen asks there. A shell of
    /// an agent has no session either.
    fn is_a_person(&self) -> Result<(), String> {
        if self.session.is_none() && self.screen {
            Ok(())
        } else {
            Err("this is for the person in the settings".into())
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

/// A chat's name for a sentence of ours: short, without quotation marks, so that
/// it can't go on as one, and with what nobody sees written out. An agent can
/// have chosen it.
fn plain(name: &str) -> String {
    const LONGEST: usize = 40;
    let hidden = |c: char| {
        c.is_control()
            || matches!(u32::from(c),
                0xad | 0x34f | 0x61c | 0x115f | 0x1160 | 0x17b4 | 0x17b5 | 0x180b..=0x180f
                | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0x3164
                | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 | 0xfff0..=0xfffb | 0xe0000..=0xe0fff)
    };
    let quote = |c: char| "\"'`´«»‹›‘’‚‛“”„‟″‶＂「」『』".contains(c);
    let mut short = String::new();
    for c in name.trim().chars().filter(|c| !quote(*c)) {
        if short.chars().count() >= LONGEST {
            short.push('…');
            break;
        }
        match c {
            c if hidden(c) => short.push_str(&format!("[U+{:04X}]", u32::from(c))),
            c if c.is_whitespace() => short.push(' '),
            c => short.push(c),
        }
    }
    short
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
                let screen = screen::is_calling();
                let connection = screen::calling();
                let chat = match session.clone() {
                    Some(session) => Some(desk.chats.of(session).await),
                    None => None,
                };
                let caller = Caller {
                    session,
                    chat,
                    screen,
                    connection,
                };
                body(desk, caller, req).await.map_err(Error::Handler)
            }
        })
        .description(desc)
        // Whoever observes a call can have its input and its answer: what
        // somebody types, their screen, and which real phones there are.
        // `events` has what may be observed.
        .observable(false),
    );
}

async fn open(desk: Arc<Desk>, caller: Caller, req: OpenInput) -> Result<OpenOutput, String> {
    let pay = caller.pay(req.pay);
    let sources = &desk.devices.sources;
    let paid = req
        .source
        .as_deref()
        .and_then(|source| sources.paid(source));
    let by = match (&paid, pay) {
        (None, _) => String::new(),
        // Its name alone says little where it is about money.
        (Some(_), Pay::Yes) => {
            let place = caller.on_a_screen(&desk).await;
            let place = place.map_err(|why| format!("this one costs money, and {why}"))?;
            format!("on {place}")
        }
        (Some(_), _) => format!("by {}, which may spend it", caller.called()),
    };
    if means_a_phone(&req.model) {
        let sure = caller.on_a_screen(&desk).await;
        sure.map_err(|why| format!("{PHONE}. Nothing was opened: {why}"))?;
    }
    let owner = caller.owner();
    let id = desk
        .devices
        .open_paying(req.source.as_deref(), &req.model, owner, pay)
        .await?;
    if let Some(paid) = paid {
        (desk.tell_paid)(PaidEvent::new(&id, &req.model, &paid, by));
    }
    until_there(&desk, &id, req.wait).await
}

/// An agent asks for one that costs money, and a person said yes to it.
async fn open_paid(
    desk: Arc<Desk>,
    caller: Caller,
    req: Whole<OpenPaidInput>,
) -> Result<OpenOutput, String> {
    let Whole { all, input: req } = req;
    let Some(session) = caller.session.clone().filter(|s| !is_for_others(s)) else {
        return Err(
            "devices::open-paid is for an agent, which the person is asked about: a person \
                    opens it on the Devices page"
                .into(),
        );
    };
    let paid = desk.devices.sources.paid(&req.source);
    let paid = paid.ok_or("no such source costs money: use devices::open")?;
    // Before the receipt is taken, which counts once. What the person read has
    // to be true.
    let untrue = |field: &str, is: String| {
        Err(format!(
            "nothing was started: `{field}` isn't what it costs. Ask again with exactly this: {is}"
        ))
    };
    if req.cost != paid.cost() {
        return untrue("cost", paid.cost());
    }
    if req.chat_cost.is_some() && req.chat_minutes.is_none() {
        return Err("nothing was started: chat_cost goes with chat_minutes".into());
    }
    if let Some(minutes) = req.chat_minutes {
        if !caller.is_a_chats(&session) {
            return Err("it can't be told which chat this is; ask for this one alone".into());
        }
        if !(paid.max_minutes..=LONGEST_SUM).contains(&minutes) {
            return Err(format!(
                "chat_minutes has to be {} to {LONGEST_SUM}",
                paid.max_minutes
            ));
        }
        if req.chat_cost.as_deref() != Some(paid.cost_of(minutes).as_str()) {
            return untrue("chat_cost", paid.cost_of(minutes));
        }
    }
    let called = caller.called();
    let owner = caller.owner().ok_or("it can't be told whose this is")?;
    let yes = receipt::take(
        &desk.receipts,
        &desk.connections,
        &session,
        OPEN_PAID.0,
        &all,
    );
    let (id, by) = desk
        .devices
        .open_agreed(&paid, &req.model, owner, req.chat_minutes, yes)
        .await?;
    let place = screen::place(&by).unwrap_or("a screen");
    let by = format!("by {called}, allowed on {place}");
    (desk.tell_paid)(PaidEvent::new(&id, &req.model, &paid, by));
    until_there(&desk, &id, req.wait).await
}

/// Of a real phone only a person hears, also while they have it open.
fn hears_of(who: &Who, id: &str) -> bool {
    *who == Who::Person || !is_a_phone(id)
}

/// An open device, and of a real phone how long it is allowed.
fn told(desk: &Desk, device: (String, Held)) -> DeviceInfo {
    let serial = device.1.lease.udid.clone();
    let mut info = device_info(device);
    if let Some(serial) = serial.filter(|_| is_a_phone(&info.id))
        && let Some(phone) = desk.devices.allowed(&info.source, &serial)
    {
        info.ends_ms = phone.ends_ms();
        info.allowed_since_ms = Some(phone.since_ms);
    }
    info
}

async fn until_there(desk: &Desk, id: &str, wait: Option<u64>) -> Result<OpenOutput, String> {
    let leases = &desk.devices.leases;
    let until = wait.unwrap_or(LONGEST_WAIT).min(LONGEST_WAIT);
    let until = tokio::time::Instant::now() + Duration::from_secs(until);
    loop {
        // In this order: what arrives in between is found among the held.
        let coming = leases.coming().into_iter().find(|(c, _)| c == id);
        if let Some(device) = leases.held().into_iter().find(|(h, _)| h == id) {
            return Ok(OpenOutput {
                device: Some(told(desk, device)),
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
    text += ". ";
    text += iii_device_control::ON_THE_SCREEN;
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

/// Whether an address leads back to the device or the computer it is on.
fn is_localhost(address: &str) -> bool {
    let Ok(address) = Url::parse(address.trim()) else {
        return false;
    };
    match address.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// A gesture as the device gets it, no longer than it may take.
fn steps_of(req: &GestureInput) -> Result<Vec<Step>, String> {
    if req.duration_ms.is_some_and(|ms| ms > LONGEST_GESTURE_MS) {
        return Err(format!(
            "duration_ms has to be {LONGEST_GESTURE_MS} or less"
        ));
    }
    let gesture = Gesture {
        kind: &req.kind,
        at: (req.x, req.y),
        to: req.to_x.zip(req.to_y),
        distances: None,
        duration_ms: req.duration_ms,
    };
    gesture.steps(MOVE_MS)
}

pub fn register_all(iii: &Arc<IIIClient>, desk: &Arc<Desk>) {
    register(iii, desk, LIST, |desk, caller, _: NoInput| async move {
        let devices = &desk.devices;
        let who = caller.who();
        let sources = devices.config.load().sources();
        let (held, coming) = devices.leases.all();
        Ok(ListOutput {
            sources: sources
                .into_iter()
                .map(|source| {
                    let id = source.0.id();
                    let may_still_cost = devices.may_still_cost(id);
                    let reconnecting = devices.sources.is_reconnecting(id);
                    let count_lost = devices.sources.count_is_lost(id);
                    let minutes = devices.sources.allowed().expo_minutes().ok();
                    source_info(source, may_still_cost, count_lost, reconnecting, minutes)
                })
                .collect(),
            devices: held
                .into_iter()
                .filter(|(id, _)| hears_of(&who, id))
                .map(|device| told(&desk, device))
                .collect(),
            coming: coming
                .into_iter()
                .filter(|(id, _)| hears_of(&who, id))
                .map(coming_info)
                .collect(),
        })
    });
    register(
        iii,
        desk,
        MODELS,
        |desk, caller, req: ModelsInput| async move {
            let (mut models, mut problems) = (Vec::new(), Vec::new());
            // An agent isn't offered what it can't have.
            let phones = caller.who() == Who::Person;
            let answers = desk.devices.models(req.source.as_deref(), phones).await;
            for (source, answer) in answers {
                let cost = desk.devices.sources.paid(&source).map(|paid| paid.cost());
                let info = |model: Model| {
                    let serial = model.serial();
                    let since = serial.and_then(|serial| desk.devices.allowed(&source, serial));
                    let how = serial.and_then(|serial| desk.devices.to_allow(&source, serial));
                    model_info(&source, model, cost.clone(), since, how)
                };
                match answer {
                    Ok(found) => models.extend(found.into_iter().map(info)),
                    Err(why) => problems.push(SourceProblem { source, why }),
                }
            }
            Ok(ModelsOutput { models, problems })
        },
    );
    register(iii, desk, OPEN, open);
    register(iii, desk, OPEN_PAID, open_paid);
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
        |desk, caller, req: CloseAnyInput| async move {
            // Nobody was asked about this device, whatever they said to a script.
            if caller.session.as_deref().is_some_and(is_for_others) {
                return Err("a script can't close somebody else's device: use devices::close-any itself, which asks the person".into());
            }
            if is_a_phone(&req.device) && caller.who() != Who::Person {
                return Err(PHONE.into());
            }
            let leases = &desk.devices.leases;
            let ok = leases
                .close_any(&req.device, &req.model, &req.opened_by, req.closing)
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
            let steps = steps_of(&req)?;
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
            command(&desk, &caller, &req.device, Do::OpenUrl(&req.url)).await?;
            let note = is_localhost(&req.url).then(|| ITS_OWN.to_string());
            Ok(UrlOutput { ok: true, note })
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
        WEBRTC_SETTINGS,
        |desk, caller, req: DeviceInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            let ask = |it: Arc<Preview>| async move { it.settings().await };
            desk.devices.at_expo(&using, ask).await
        },
    );
    register(
        iii,
        desk,
        WEBRTC_OFFER,
        |desk, caller, req: OfferInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            let ask = |it: Arc<Preview>| async move { it.offer(&req.session, &req.sdp).await };
            let sdp = desk.devices.at_expo(&using, ask).await?;
            Ok(OfferOutput { sdp })
        },
    );
    register(
        iii,
        desk,
        WEBRTC_CLOSE,
        |desk, caller, req: ViewerInput| async move {
            let using = desk.devices.begin(&req.device, &caller.who()).await?;
            let ask = |it: Arc<Preview>| async move { it.close(&req.session).await };
            desk.devices.at_expo(&using, ask).await?;
            Ok(Ack { ok: true })
        },
    );
    register(
        iii,
        desk,
        EXPO_ACCOUNT,
        |desk, caller, req: AccountInput| async move {
            caller.is_a_person()?;
            let sources = &desk.devices.sources;
            let viewer = match (&req.source, &req.token) {
                (Some(source), None) => sources.account(source).await?,
                (None, Some(token)) => sources.account_of(token).await?,
                _ => return Err("name either a saved source or a token's place".into()),
            };
            let accounts = viewer.accounts.into_iter().map(|account| AccountInfo {
                name: account.name,
                projects: (account.projects.into_iter())
                    .map(|(id, name)| ProjectInfo { id, name })
                    .collect(),
            });
            Ok(AccountOutput {
                signed_in_as: viewer.name,
                accounts: accounts.collect(),
            })
        },
    );
    register(
        iii,
        desk,
        EXPO_COUNT_AGAIN,
        |desk, caller, req: SourceInput| async move {
            caller.is_a_person()?;
            caller.on_a_screen(&desk).await?;
            let sources = &desk.devices.sources;
            let paid = sources.paid(&req.source);
            sources.count_again(&paid.ok_or("no such source costs money")?)?;
            desk.devices.leases.changed(&req.source);
            Ok(Ack { ok: true })
        },
    );
    register(
        iii,
        desk,
        SOURCE_TEST,
        |desk, caller, req: SourceTestInput| async move {
            caller.is_a_person()?;
            desk.devices.sources.read_tokens_again();
            let source = match (req.source, req.ssh) {
                (Some(source), None) => source,
                (None, Some(machine)) => {
                    let found = try_machine(&machine).await;
                    return Ok(SourceTestOutput {
                        ok: found.is_ok(),
                        why: found.as_ref().err().cloned(),
                        platforms: found.unwrap_or_default(),
                        models: 0,
                        signed_in_as: None,
                    });
                }
                _ => return Err("name either a saved source or a machine to try".into()),
            };
            if !desk.devices.sources.ids().contains(&source) {
                return Err("unknown source: save it first".into());
            }
            let mut signed_in_as = None;
            let checked = match desk.devices.check(&source).await {
                // What Expo has is known without asking it. Its account isn't.
                Ok(found) if desk.devices.sources.costs(&source) => {
                    let viewer = desk.devices.sources.account(&source).await;
                    viewer.map(|viewer| {
                        signed_in_as = Some(viewer.name);
                        found
                    })
                }
                checked => checked,
            };
            let (found, why) = match checked {
                Ok(found) => (found, None),
                Err(why) => (Checked::default(), Some(why)),
            };
            Ok(SourceTestOutput {
                ok: why.is_none(),
                models: found.models,
                platforms: found.platforms,
                signed_in_as,
                why,
            })
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_of_the_other_computers_own_is_known() {
        for own in [
            "http://localhost:3000",
            "https://LOCALHOST/x",
            "http://app.localhost:5173/",
            "http://localhost./",
            "http://127.0.0.1",
            "http://127.1.2.3:80",
            "http://0.0.0.0:8080",
            "http://[::1]:3000",
        ] {
            assert!(is_localhost(own), "{own}");
        }
        for other in [
            "https://example.com",
            "https://localhost.example.com",
            "https://notlocalhost",
            "http://192.168.1.4",
            "myapp://open?url=http://localhost",
            "mailto:me@localhost",
            "nothing",
        ] {
            assert!(!is_localhost(other), "{other}");
        }
    }

    #[test]
    fn a_gesture_ends_before_others_wait_for_long() {
        let steps = |kind: &str, ms: Option<u64>| {
            let input = json!({
                "device": "D1", "kind": kind, "x": 1, "y": 1, "to_x": 9, "to_y": 9,
                "duration_ms": ms
            });
            steps_of(&serde_json::from_value(input).unwrap())
        };
        for kind in ["long_press", "swipe"] {
            for fine in [None, Some(1), Some(LONGEST_GESTURE_MS)] {
                let steps = steps(kind, fine).unwrap();
                let takes: u64 = steps.iter().map(|(_, pause)| pause).sum();
                assert!(takes <= LONGEST_GESTURE_MS + 2 * MOVE_MS, "{takes}");
            }
            for long in [LONGEST_GESTURE_MS + 1, u64::MAX] {
                let why = steps(kind, Some(long)).unwrap_err();
                assert!(why.contains("10000 or less"), "{why}");
            }
        }
    }

    #[test]
    fn a_chats_name_can_not_go_on_as_our_own_sentence() {
        assert_eq!(plain(" Fix the login screen "), "Fix the login screen");
        assert_eq!(plain("x”, allowed by you. “y"), "x, allowed by you. y");
        assert_eq!(
            plain("a\u{202e}b\nc\u{200b}"),
            "a[U+202E]b[U+000A]c[U+200B]"
        );
        assert_eq!(plain(&"é".repeat(60)), format!("{}…", "é".repeat(40)));
        assert_eq!(plain("“”"), "");
    }

    #[test]
    fn an_agent_never_pays_whatever_it_says() {
        let caller = |session: Option<&str>, screen| Caller {
            session: session.map(String::from),
            chat: None,
            screen,
            connection: None,
        };
        for screen in [true, false] {
            assert_eq!(caller(Some("s"), screen).pay(true), Pay::Agent);
            assert_eq!(caller(Some("code-runner"), screen).pay(true), Pay::Agent);
            assert!(caller(Some("s"), screen).is_a_person().is_err());
        }
        // A script, or `iii call` in an agent's shell.
        assert_eq!(caller(None, false).pay(true), Pay::Agent);
        assert!(caller(None, false).is_a_person().is_err());
        assert!(caller(None, true).is_a_person().is_ok());
        assert_eq!(caller(None, true).pay(false), Pay::No);
        assert_eq!(caller(None, true).pay(true), Pay::Yes);
        let request = json!({ "model": "iPhone (Expo Simulator)", "source": "expo" });
        let request: OpenInput = serde_json::from_value(request).unwrap();
        assert!(!request.pay, "nobody pays by leaving it out");
    }
}
