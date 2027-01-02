//! Asks the iii app that the person has in front to open something, for an agent
//! or a worker. The app decides where it shows it, and whether the person is
//! asked first: this worker tells it, and has no answer.

pub mod address;
mod there;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::dashboard::bus::Event;
use crate::dashboard::caller::Caller;
use crate::dashboard::functions::{HereAnswer, Home, itself};
use crate::dashboard::model::{By, DeviceName};
use crate::dashboard::presence::{Device, InFront, SaidByApp};
use crate::dashboard::refusal::{
    APP_TOO_OLD, BAD_ADDRESS, LIMIT, Refusal, UNKNOWN_DEVICE, bad_op, joined, quoted,
};
use crate::dashboard::served::{Names, Served};
use crate::dashboard::words::{line, unquoted};
use address::{Address, Kind, forms};

pub const OPEN_FN: &str = "cockpit::open";
pub const HERE_FN: &str = "cockpit::here";
pub const ON_OPEN_FN: &str = "cockpit::on-open";

const OPEN_DESCRIPTION: &str = concat!(
    "Asks the iii app that the person has in front to open something, to show them what you speak of. With your \
     conversation on screen it goes beside it; else the person gets one line that says who wants to show what, and opens \
     it or not. Nothing is changed or sent by it. `address` is one of: ",
    forms!(),
    ". Answers { device, did }, and `did` is what to tell the person: the app was asked, which is not yet that they \
     see it. `device` is null when no app said that it is in front, and nothing waits for one. A file is not looked \
     for. For a widget of the Dashboard call cockpit::dashboard::show, and a page of the web goes in your answer, as a \
     link."
);
const HERE_DESCRIPTION: &str = "For the iii app: says which device has it in front, and the kinds of address that it opens. Said when it \
     comes to the front, when the person does something after a while, every minute, and with `visible: false` when it \
     leaves.";
const ON_OPEN_DESCRIPTION: &str = "For the iii app: something is to be opened, on the device with the id `device` alone. `address` is written \
     in one way: what cockpit::open read, with a view's id for its name. A place in a worker's own page is as it was \
     given, with what can't be in a URI percent-encoded.";

/// Bytes of a note.
const MAX_NOTE: usize = 300;
/// What one conversation, or one worker, may ask for in a minute. The app shows
/// one line at a time, and beside the conversation each would be a tab.
const MOST: usize = 6;
const MINUTE: Duration = Duration::from_secs(60);
/// Characters of a name in a sentence.
const MAX_SAID: usize = 80;

/// An app of before `cockpit::here` may well be in front: that it said nothing is
/// all there is to say.
const NOBODY: &str =
    "No iii app said that it is in front, and an older one can't say it, so nothing was opened";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenRequest {
    /// What to open, in one of the forms of this function's description.
    address: String,
    /// A device's id or name. Left out: the one the person touched last.
    device: Option<String>,
    /// Why, in a few words for the person: one line of up to 300 bytes.
    note: Option<String>,
    /// Your conversation, if you are an agent that runs outside iii, or the one
    /// that a worker does it for.
    session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenAnswer {
    /// The device that was asked; null when none has the app in front.
    device: Option<DeviceName>,
    /// What this call did, as a sentence for the person: "Asked Ana's Mac to
    /// open the settings of queue".
    did: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HereRequest {
    device: Device,
    /// `false`: the app is no longer in front.
    visible: bool,
    /// The person just did something on it, so it is the one touched last.
    touched: Option<bool>,
    /// What this app opens when it is asked to: `settings`, `worker`,
    /// `dashboard`, `chat`, `new-chat`, `widget`, `file`, `storage` and `page`.
    #[serde(default)]
    opens: Vec<String>,
}

/// `cockpit::on-open`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ToOpen {
    /// The id of the device it is for.
    device: String,
    address: String,
    by: Asker,
    /// Why, on one line. Whoever asks wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Asker {
    #[serde(flatten)]
    by: By,
    /// The name of the worker that asks, for itself or for the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker: Option<String>,
}

/// When each conversation, or worker, had something opened in the last minute.
#[derive(Default)]
pub struct Opened(Mutex<BTreeMap<String, VecDeque<Instant>>>);

impl Opened {
    fn one_more(&self, caller: &Caller, now: Instant) -> Result<(), Refusal> {
        let who = caller.session.as_ref().or(caller.worker.as_ref());
        let who = who.cloned().unwrap_or_default();
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, when| {
            when.retain(|at| now - *at < MINUTE);
            !when.is_empty()
        });
        let when = all.entry(who).or_default();
        if when.len() >= MOST {
            let message = format!(
                "{MOST} things were asked for in the last minute, and the person sees one at a time. Name what else \
                 there is in your answer, and they open what they want"
            );
            return Err(Refusal::new(LIMIT, message));
        }
        when.push_back(now);
        Ok(())
    }
}

async fn open(home: Arc<Home>, request: OpenRequest) -> Result<OpenAnswer, Refusal> {
    let caller = home.callers.asking(request.session_id.as_deref()).await?;
    let address = Address::read(&request.address).map_err(|why| {
        let message = format!(
            "this is no address to open: {why}. The forms are {}",
            forms!()
        );
        Refusal::new(BAD_ADDRESS, message)
    })?;
    let note = request.note.unwrap_or_default();
    if note.len() > MAX_NOTE {
        return Err(bad_op(format!("a note has up to {MAX_NOTE} bytes")));
    }
    let address = there::is(&home, address).await?;

    let now = Instant::now();
    let front = home.presence.in_front(now);
    let target = match &request.device {
        Some(named) => match named_in(&front, named) {
            Some(target) => target,
            None => return not_in_front(&home, &front, named, now).await,
        },
        None => match front.first() {
            Some(target) => target,
            None => return Ok(nothing(NOBODY.to_string())),
        },
    };
    let what = what(&address);
    let kind = address.kind();
    if !target.opens.contains(&kind) {
        return Err(too_old(target, &front, kind, &what));
    }
    home.opened.one_more(&caller, now)?;
    let asker = Asker {
        by: home.callers.by(&caller, None).await,
        worker: caller.worker,
    };
    let to_open = ToOpen {
        device: target.device.id.clone(),
        address: address.to_string(),
        by: asker,
        note: Some(line(&note, usize::MAX)).filter(|note| !note.is_empty()),
    };
    home.bus.emit(Event {
        function_id: ON_OPEN_FN,
        event: json!(to_open),
        waits: false,
    });
    let did = format!("Asked {} to open {what}", said(&target.device.name));
    Ok(OpenAnswer {
        device: Some(target.device.clone()),
        did,
    })
}

fn nothing(did: String) -> OpenAnswer {
    OpenAnswer { device: None, did }
}

fn said(name: &str) -> String {
    line(name, MAX_SAID)
}

fn is_called(device: &DeviceName, named: &str) -> bool {
    device.id == named || device.name.to_lowercase() == named.to_lowercase()
}

fn named_in<'a>(front: &'a [InFront], named: &str) -> Option<&'a InFront> {
    let named = named.trim();
    let by_id = front.iter().find(|one| one.device.id == named);
    by_id.or_else(|| front.iter().find(|one| is_called(&one.device, named)))
}

/// A device that is known did not say that it has the app in front; another was
/// never heard of.
async fn not_in_front(
    home: &Home,
    front: &[InFront],
    named: &str,
    now: Instant,
) -> Result<OpenAnswer, Refusal> {
    let mut known = home.presence.around(now);
    if home.gate.is_open()
        && let Ok(stored) = home.keeper.stored().await
    {
        let all = stored.devices().map(|(id, name)| DeviceName {
            id: id.to_string(),
            name: name.to_string(),
        });
        known.extend(all);
    }
    let named = named.trim();
    if let Some(device) = known.iter().find(|device| is_called(device, named)) {
        let name = said(&device.name);
        let did = format!(
            "{name} did not say that it has the iii app in front, and an older app can't say it, so nothing was \
             opened"
        );
        return Ok(nothing(did));
    }
    let named = unquoted(named, MAX_SAID);
    let there = match front {
        [] => "no iii app said that it is in front, and an older one can't say it".to_string(),
        front => {
            let names = front.iter().map(|one| one.device.name.as_str());
            format!("the iii app is in front on {}", quoted(names))
        }
    };
    let message = format!(
        "no device is called \"{named}\": {there}. Leave it out for the one the person touched last"
    );
    Err(Refusal::new(UNKNOWN_DEVICE, message))
}

fn too_old(target: &InFront, front: &[InFront], kind: Kind, what: &str) -> Refusal {
    let can = front.iter().filter(|one| one.opens.contains(&kind));
    let can: Vec<_> = can.map(|one| said(&one.device.name)).collect();
    let instead = match can.as_slice() {
        [] => "Tell the person where it is instead".to_string(),
        _ => format!("In front, {} can: name it in `device`", joined(can)),
    };
    let name = said(&target.device.name);
    let message =
        format!("the iii app on {name} is too old to open {what} when asked to. {instead}");
    Refusal::new(APP_TOO_OLD, message)
}

/// `address`, in a sentence. It names a file, and does not say that it is there.
fn what(address: &Address) -> String {
    let last = |path: &str, between: &[char]| {
        let mut parts = path.split(between).filter(|part| !part.is_empty());
        said(parts.next_back().unwrap_or(path))
    };
    match address {
        Address::Settings { worker: None } => "its settings".to_string(),
        Address::Settings {
            worker: Some(worker),
        } => format!("the settings of {worker}"),
        Address::Worker { worker } => format!("the page of {worker} in the registry"),
        Address::Dashboard { .. } => "a view of the Dashboard".to_string(),
        Address::Chat { .. } => "a conversation".to_string(),
        Address::NewChat(_) => "a new conversation".to_string(),
        Address::Widget { .. } => "a widget".to_string(),
        Address::File { path } if path.starts_with('/') => last(path, &['/']),
        Address::File { path } => last(path, &['\\', '/']),
        Address::Storage { bucket, key } if key.is_empty() => {
            format!("{} in Storage", said(bucket))
        }
        Address::Storage { key, .. } => format!("{} in Storage", last(key, &['/'])),
        Address::Page { worker, .. } => format!("the page of {worker}"),
    }
}

async fn here(home: Arc<Home>, request: HereRequest) -> Result<HereAnswer, Refusal> {
    home.person(HERE_FN, "To have something opened there call cockpit::open")
        .await?;
    let device = itself(request.device)?;
    home.callers.runs_on(device.clone().into()).await;
    let said = SaidByApp {
        device,
        opens: request
            .opens
            .iter()
            .filter_map(|one| Kind::of(one))
            .collect(),
        visible: request.visible,
        touched: request.touched.unwrap_or_default(),
    };
    home.presence.say_app(said, Instant::now());
    Ok(HereAnswer { ok: true })
}

/// Registers them. They have no id of before.
pub fn register(iii: &IIIClient, home: &Arc<Home>) -> Vec<FunctionRef> {
    let served = Served {
        iii,
        home,
        names: Names::Now,
    };
    vec![
        served.at_once(OPEN_FN, OPEN_DESCRIPTION, open),
        served.at_once(HERE_FN, HERE_DESCRIPTION, here),
        served.event::<ToOpen>(ON_OPEN_FN, ON_OPEN_DESCRIPTION),
    ]
}
