//! `home::*`, as they are called.

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Instant;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::bus::{Bus, Event};
use crate::caller::{Caller, Callers};
use crate::catalog::{Catalog, Widget};
use crate::change::{Answer, Changed};
use crate::chat::{self, Chat, Chats};
use crate::context::{self, Contexts};
use crate::keeper::{Asked, Keeper, Stored, now_ms, print};
use crate::look;
use crate::model::{Board, By, DeviceName, PAGE, View, Who};
use crate::now;
use crate::ops::Op;
use crate::presence::{Device, Looking, Presence, Said};
use crate::reduce::{find_view, unknown_widget};
use crate::refusal::{PERSON_ONLY, Refusal, bad_op, quoted};
use crate::said::Telling;
use crate::titles;
use crate::words::line;
use crate::{deeds, ideas};

pub const GET_FN: &str = "home::get";
pub const LOOK_FN: &str = "home::look";
pub const WIDGETS_FN: &str = "home::widgets";
pub const APPLY_FN: &str = "home::apply";
pub const UNDO_FN: &str = "home::undo";
pub const SHOW_FN: &str = "home::show";
pub const IMPORT_FN: &str = "home::import";
pub const HERE_FN: &str = "home::here";
pub const ON_CHANGED_FN: &str = "home::on-changed";
pub const ON_SHOW_FN: &str = "home::on-show";

const GET_DESCRIPTION: &str = "Home as its devices keep it: { v, rev, views: [{ id, name, items: [{ id, kind, size, \
     params? }], … }] }, the views in the order of the tabs, the widgets of each in reading order. To read it \
     yourself, home::look says the same in words.";
const LOOK_DESCRIPTION: &str = "What the person's Home shows, in words: who is looking and at which view, the views in \
     order, and the widgets of one view with their ids, sizes and settings; and at the end which other chats work or wait \
     for the person now. Without `view`, the view the person is looking at. Call it before home::apply: it has every id \
     that takes.";
const WIDGETS_DESCRIPTION: &str = "What can go on Home, from the iii app and from every worker of this engine. `search` \
     finds widgets by what they show (\"queue stuck\") or the question they answer (\"is the shop ok\"); when none does, \
     `nearest` has the ones with the most similar words. `kind` answers one widget with its `params` and the values \
     they take now: ask before setting any. `view` adds `fits`: the kinds that go with what is in that view.";
const APPLY_DESCRIPTION: &str = "Changes Home on every device at once: { ops: [{ op: \"add\", view: \"Today\", kind: \
     \"system/machine\", size: \"M\" }] }. One call for one intention, with all its ops: they are done together or \
     not at all, and home::undo takes the call back whole. The ops are add, remove, move, resize, params, add_view, \
     set_view, remove_view and move_view. An answer that needs a view of its own is an add_view with temp: true. \
     Remove a view only when the person asks for it.";
const UNDO_DESCRIPTION: &str = "Takes back a change of Home: the one with `change_id` (the `change.id` that home::apply \
     answered), or the last one that your chat made. What somebody changed after it stays as they left it: `skipped` \
     says what and who, and with nothing left to take back it is refused. It never guesses at another change: \
     when the refusal names one, its last line is data, with the `change_id` of `earlier` (yours) or `last` (the last \
     of anybody). Call again with it only if the person means that change. Undoing an undo does the change again.";
const SHOW_DESCRIPTION: &str = "Points at Home without changing it: opens `view` on the device that is looking, and \
     lights `widgets` (ids of that view) for a few seconds while the others dim. Answers which device, null when no \
     device shows Home.";
const IMPORT_DESCRIPTION: &str = "For the iii app: brings the Home a device had before there were views, once. Answers \
     the view it is in and the board.";
const HERE_DESCRIPTION: &str = "For the iii app: says which device shows Home, and at which view. Said when Home shows, \
     when the view changes, every 60 seconds while it shows, and with visible: false when it goes.";
const ON_CHANGED_DESCRIPTION: &str = "One call for each change of Home, with what changed: observe it. A board at \
     `prev_rev` takes `views` and keeps the ones in `order`, in that order; one at an older revision asks \
     home::get. The same change may be told twice: its `rev` says so. Only the home worker calls it.";
const ON_SHOW_DESCRIPTION: &str = "Something is pointed at on Home: observe it. Only the device with the id `device` \
     follows it. Only the home worker calls it.";

/// Widgets in an answer when nobody says how many, and in one to a search.
const LIMIT: usize = 40;
const FOUND: usize = 10;
const MAX_LIMIT: usize = 500;
/// How long widgets are lit.
const FOR_MS: u64 = 8_000;
const MIN_FOR_MS: u64 = 500;
const MAX_FOR_MS: u64 = 120_000;
/// Characters of a device's id, and of its name.
const MAX_DEVICE: usize = 64;

// ---- what they take and answer ----------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetRequest {}

/// What an app may put on Home beside widgets. An app skips a word that it
/// doesn't know; without a word, this worker would keep the key and do nothing
/// with it.
const TAKES: [&str; 1] = [PAGE];

/// The worker that has the pages of agents.
const PAGES: &str = "widgets";

/// What [`PAGES`] may change here: it takes off the view of a page of its own,
/// when the page went with its conversation.
fn only_its_pages(ops: &[Value], board: &Board) -> Result<(), Refusal> {
    let its = |view: &View| {
        let page = view.page().and_then(|page| page.split_once('/'));
        page.is_some_and(|(worker, _)| worker == PAGES)
    };
    for op in ops {
        let named = op["view"].as_str().unwrap_or_default();
        let fine = op["op"] == "remove_view" && its(&board.views[find_view(board, named)?]);
        if !fine {
            let message = format!("{PAGES} only takes off the views of its own pages");
            return Err(Refusal::new(PERSON_ONLY, message));
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetAnswer {
    #[serde(flatten)]
    board: Board,
    /// For the iii app: what a view takes beside widgets. `page`: a page that an
    /// agent made.
    takes: Vec<String>,
}

impl GetAnswer {
    fn of(board: Board) -> Self {
        Self {
            board,
            takes: TAKES.map(str::to_string).to_vec(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LookRequest {
    /// A view's id or name. Left out: the one the person is looking at, else the
    /// first.
    view: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LookAnswer {
    /// The board's revision.
    rev: u64,
    /// The id of the view that `text` describes; null when Home has none.
    view: Option<String>,
    text: String,
    /// What this call did, as a sentence for the person: "Looked at Today, 14
    /// widgets".
    did: String,
    /// The devices that show Home now, the one looking last first.
    devices: Vec<Looking>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WidgetsRequest {
    /// Words for what it should show, or a worker's name.
    search: Option<String>,
    /// Only this one, with its settings.
    kind: Option<String>,
    /// A view's id or name, for `fits`.
    view: Option<String>,
    /// How many at most. Left out: 40, or the 10 best of a `search`.
    limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WidgetsAnswer {
    widgets: Vec<Widget>,
    /// How many more there are.
    #[serde(skip_serializing_if = "Option::is_none")]
    more: Option<usize>,
    /// When nothing answers the `search`: the widgets with the words most like
    /// its own. They may have nothing to do with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    nearest: Option<Vec<Widget>>,
    /// With `view`: up to 8 kinds that go with it and are not in it, the best
    /// first.
    #[serde(skip_serializing_if = "Option::is_none")]
    fits: Option<Vec<String>>,
}

/// A device: its id or name, or `{id, name}` as it says it itself.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Which {
    Named(String),
    Itself(Device),
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyRequest {
    /// 1 to 200, done in order.
    #[schemars(with = "Vec<Op>")]
    ops: Vec<Value>,
    /// Up to 64 characters of your own that name this change, and no other; not
    /// beginning with `home:`. The same call sent again with the same one is done
    /// once and answered the same.
    change_id: Option<String>,
    /// What it is for, in a few words; devices show it: "A view for release 2.4".
    note: Option<String>,
    /// The device it is done on, when a device does it.
    device: Option<Which>,
    /// `false` leaves out the ops that cannot be done and does the rest: for a
    /// device that was offline. `true` when left out: all or nothing.
    strict: Option<bool>,
    /// Refuses the change when the board is at another revision.
    if_rev: Option<u64>,
    /// Your chat, if you are an agent that runs outside iii: what
    /// `printenv III_SESSION_ID` prints.
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UndoRequest {
    /// The change to take back. Left out: the last one of your chat, or of
    /// `device` when a device asks, that was not undone yet.
    change_id: Option<String>,
    /// The device it is done on, when a device does it.
    device: Option<Which>,
    /// Your chat, if you are an agent that runs outside iii.
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShowRequest {
    /// A view's id or name, to open there.
    view: Option<String>,
    /// Ids of widgets to light: of `view`, else of the view the device shows.
    widgets: Option<Vec<String>>,
    /// How long they are lit. 8000 when left out.
    for_ms: Option<u64>,
    /// A device's id or name, from home::look. Left out: the one looking last.
    device: Option<Which>,
    /// Puts out what is lit.
    clear: Option<bool>,
    /// Your chat, if you are an agent that runs outside iii.
    session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ShowAnswer {
    /// The device that shows it; null when no device shows Home.
    device: Option<DeviceName>,
    /// What this call did, as a sentence for the person: "Pointed at Engine and
    /// 2 more".
    did: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportRequest {
    device: Device,
    /// The layout as the device has it: `[{id, kind, size, params?}]`.
    items: Vec<Value>,
    /// Whether the person changed it, or it is as it came.
    saved: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ImportAnswer {
    rev: u64,
    /// The id of the view this device opens.
    view: String,
    /// As `home::get` answers.
    board: GetAnswer,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HereRequest {
    device: Device,
    /// The id of the view it shows.
    view: Option<String>,
    /// `false`: Home is no longer on its screen.
    visible: bool,
    /// The person just did something on it, so it is the one looking last.
    touched: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HereAnswer {
    ok: bool,
}

/// `home::on-show`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Shown {
    /// The id of the device it is for.
    device: String,
    /// The id of the view to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<String>,
    /// The ids of the widgets to light.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    widgets: Option<Vec<String>>,
    for_ms: u64,
    /// Put out what is lit.
    clear: bool,
    by: By,
}

// ---- what they do -----------------------------------------------------------

pub struct Home {
    pub bus: Arc<dyn Bus>,
    pub keeper: Arc<Keeper>,
    pub catalog: Arc<Catalog>,
    pub presence: Presence,
    pub callers: Callers,
    pub chats: Chats,
    pub contexts: Contexts,
}

impl Home {
    pub fn new(bus: Arc<dyn Bus>) -> Arc<Self> {
        Arc::new(Self {
            keeper: Keeper::new(bus.clone()),
            catalog: Arc::new(Catalog::new(bus.clone())),
            presence: Presence::default(),
            callers: Callers::new(bus.clone()),
            chats: Chats::new(bus.clone()),
            contexts: Contexts::new(bus.clone()),
            bus,
        })
    }

    async fn get(&self) -> Result<GetAnswer, Refusal> {
        Ok(GetAnswer::of(self.keeper.stored().await?.board.clone()))
    }

    async fn look(&self, request: LookRequest) -> Result<LookAnswer, Refusal> {
        let stored = self.keeper.stored().await?;
        let board = &stored.board;
        let devices = self.presence.looking(board, Instant::now());
        let view = match &request.view {
            Some(named) => Some(&board.views[find_view(board, named)?]),
            None => open_on(board, devices.first()),
        };
        Ok(LookAnswer {
            rev: board.rev,
            view: view.map(|view| view.id.clone()),
            text: look::text(board, view, &devices, &self.catalog, &self.now().await),
            did: deeds::looked(view),
            devices,
        })
    }

    /// What `home::look` says to somebody at `device`, else at the one looking
    /// last.
    pub(crate) async fn brief(&self, device: Option<&str>) -> Result<String, Refusal> {
        let stored = self.keeper.stored().await?;
        let board = &stored.board;
        let devices = self.presence.looking(board, Instant::now());
        let view = open_at(board, &devices, device);
        let now = self.now().await;
        Ok(look::text(board, view, &devices, &self.catalog, &now))
    }

    /// `chat`, with what somebody at `device` could ask it first. While the
    /// board cannot be read, that is what anybody could.
    pub(crate) async fn with_ideas(&self, chat: Chat, device: Option<&str>) -> Chat {
        let stored = self.keeper.stored().await.ok();
        let view = stored.as_ref().and_then(|stored| {
            let devices = self.presence.looking(&stored.board, Instant::now());
            open_at(&stored.board, &devices, device)
        });
        let views = stored
            .as_ref()
            .map_or(&[][..], |stored| &stored.board.views);
        let ideas = ideas::of(views, view, &self.catalog.kinds());
        Chat { ideas, ..chat }
    }

    /// What the other chats do now, for whoever looks.
    async fn now(&self) -> String {
        let caller = self.callers.now(None).await.ok();
        let caller = caller.and_then(|caller| caller.session);
        let own = self.chats.known(now::WITHIN).await;
        let apart: Vec<_> = caller.iter().chain(&own).map(String::as_str).collect();
        now::text(self.bus.as_ref(), &apart, now_ms()).await
    }

    async fn widgets(&self, request: WidgetsRequest) -> Result<WidgetsAnswer, Refusal> {
        let caller = self.callers.now(None).await?;
        let fits = match &request.view {
            Some(named) => {
                let stored = self.keeper.stored().await?;
                let view = &stored.board.views[find_view(&stored.board, named)?];
                // Nothing goes beside a page.
                let fits = view.page().is_none().then(|| self.catalog.fits(view));
                Some(fits.unwrap_or_default())
            }
            None => None,
        };
        if let Some(kind) = &request.kind {
            let kind = kind.trim();
            let widget = self.catalog.one(kind, caller.mark().as_ref()).await;
            let Some(widget) = widget else {
                self.catalog.kinds().known(kind)?;
                return Err(bad_op(format!(
                    "{kind} is the iii app's, but the worker it shows is not on this engine"
                )));
            };
            return Ok(WidgetsAnswer {
                widgets: vec![widget],
                more: None,
                nearest: None,
                fits,
            });
        }
        let mut widgets = self.catalog.found(request.search.as_deref());
        let limit = request.search.as_ref().map_or(LIMIT, |_| FOUND);
        let limit = request.limit.unwrap_or(limit).clamp(1, MAX_LIMIT);
        let more = widgets.len().saturating_sub(limit);
        widgets.truncate(limit);
        let missed = request.search.as_ref().filter(|_| widgets.is_empty());
        Ok(WidgetsAnswer {
            nearest: missed.map(|search| self.catalog.nearest(search)),
            widgets,
            more: (more > 0).then_some(more),
            fits,
        })
    }

    async fn apply(&self, mut request: ApplyRequest) -> Result<Answer, Refusal> {
        let caller = self.callers.now(request.session_id.as_deref()).await?;
        let stored = self.keeper.stored().await?;
        let known = self.known(&stored);
        let sent = print(&request.ops);
        // Before any name is looked up: a device that a repeat names may be
        // gone, or have another name.
        if let Some(id) = &request.change_id {
            let device = known.of(&caller, request.device.clone()).ok().flatten();
            let by = self.callers.by(&caller, device).await;
            if let Some(answer) = self.keeper.answered(id, &by, &sent).await? {
                return Ok(answer);
            }
        }
        let device = known.of(&caller, request.device)?;
        if caller.worker.as_deref() == Some(PAGES) {
            only_its_pages(&request.ops, &stored.board)?;
        }
        let strict = request.strict.unwrap_or(true);
        // A person's app knows its own id better than this worker does, which
        // may not have heard of it since it started.
        let itself = caller.who == Who::Person && !strict;
        known.name_devices(&mut request.ops, itself)?;
        clean_names(&mut request.ops);
        let looking = || known.looking.first().map(|device| device.id.clone());
        let kinds = request.ops.iter().flat_map(kinds_in);
        let kinds = match strict {
            true => self.catalog.kinds_with(kinds).await,
            false => self.catalog.kinds(),
        };
        let asked = Asked {
            device: device.as_ref().map(|own| own.id.clone()).or_else(looking),
            by: self.callers.by(&caller, device).await,
            ops: request.ops,
            sent,
            change_id: request.change_id,
            note: request.note,
            strict,
            if_rev: request.if_rev,
            titles: self.catalog.titles(),
        };
        self.keeper.apply(asked, &kinds).await
    }

    async fn undo(&self, request: UndoRequest) -> Result<Answer, Refusal> {
        let caller = self.callers.now(request.session_id.as_deref()).await?;
        let stored = self.keeper.stored().await?;
        let device = self.known(&stored).of(&caller, request.device)?;
        let by = self.callers.by(&caller, device).await;
        let titles = self.catalog.titles();
        let undone = self.keeper.undo(request.change_id, by, &titles).await;
        undone.map_err(|refusal| match caller.who {
            Who::Agent => refusal.to_agent(),
            _ => refusal,
        })
    }

    async fn show(&self, request: ShowRequest) -> Result<ShowAnswer, Refusal> {
        let caller = self.callers.now(request.session_id.as_deref()).await?;
        let clear = request.clear.unwrap_or_default();
        let widgets = request.widgets.filter(|widgets| !widgets.is_empty());
        if request.view.is_none() && widgets.is_none() && !clear {
            return Err(bad_op("show needs a view, widgets, or clear: true"));
        }
        let stored = self.keeper.stored().await?;
        let board = &stored.board;
        let known = self.known(&stored);
        let target = match request.device {
            Some(which) => {
                let named = known.which(Some(which))?;
                let named = named.map(|device| device.id);
                let mut there = known.looking.iter();
                there.find(|device| Some(&device.id) == named.as_ref())
            }
            None => known.looking.first(),
        };
        let view = match &request.view {
            Some(named) => Some(&board.views[find_view(board, named)?]),
            None => None,
        };
        let there = view.or_else(|| open_on(board, target));
        if let (Some(widgets), Some(shown)) = (&widgets, there) {
            for id in widgets {
                shown.item(id).ok_or_else(|| unknown_widget(shown, id))?;
            }
        }
        let Some(target) = target else {
            return Ok(ShowAnswer {
                device: None,
                did: deeds::NOBODY_LOOKS.to_string(),
            });
        };
        let by = self.callers.by(&caller, None).await;
        let telling = Telling {
            board,
            changes: &[],
            titles: &self.catalog.titles(),
            to: &by,
        };
        let did = deeds::pointed(&telling, view, there, widgets.as_deref());
        let shown = Shown {
            device: target.id.clone(),
            view: view.map(|view| view.id.clone()),
            widgets,
            for_ms: request
                .for_ms
                .unwrap_or(FOR_MS)
                .clamp(MIN_FOR_MS, MAX_FOR_MS),
            clear,
            by,
        };
        self.bus.emit(Event {
            function_id: ON_SHOW_FN,
            event: json!(shown),
            waits: false,
        });
        Ok(ShowAnswer {
            device: Some(DeviceName {
                id: target.id.clone(),
                name: target.name.clone(),
            }),
            did,
        })
    }

    async fn import(&self, request: ImportRequest) -> Result<ImportAnswer, Refusal> {
        let caller = self
            .person(IMPORT_FN, "To put widgets on Home, call home::apply")
            .await?;
        let device = itself(request.device)?;
        let by = self.callers.by(&caller, Some(device.clone().into())).await;
        let imported = self
            .keeper
            .import(device, &request.items, request.saved, by);
        let (view, board) = imported.await?;
        Ok(ImportAnswer {
            rev: board.rev,
            view,
            board: GetAnswer::of(board),
        })
    }

    async fn here(&self, request: HereRequest) -> Result<HereAnswer, Refusal> {
        let instead =
            "To see who is looking at Home call home::look, and to open a view there home::show";
        self.person(HERE_FN, instead).await?;
        let said = Said {
            device: itself(request.device)?,
            view: request.view,
            visible: request.visible,
            touched: request.touched.unwrap_or_default(),
        };
        self.presence.say(said, Instant::now());
        Ok(HereAnswer { ok: true })
    }

    /// The caller of a function that only the person's apps may call: anybody
    /// that is not known to be one is refused.
    /// What it wanted is done by `instead`.
    pub async fn person(&self, function_id: &str, instead: &str) -> Result<Caller, Refusal> {
        let caller = self.callers.now(None).await?;
        if caller.who == Who::Person {
            return Ok(caller);
        }
        let message =
            format!("only the iii app calls {function_id}, for the device it runs on. {instead}");
        Err(Refusal::new(PERSON_ONLY, message))
    }

    fn known<'a>(&self, stored: &'a Stored) -> KnownDevices<'a> {
        KnownDevices {
            looking: self.presence.looking(&stored.board, Instant::now()),
            stored,
        }
    }
}

/// The view that `device` has open, else the one of `devices` that is looking.
fn open_at<'a>(board: &'a Board, devices: &[Looking], device: Option<&str>) -> Option<&'a View> {
    let own = |there: &&Looking| Some(there.id.as_str()) == device;
    let own = devices.iter().find(own);
    open_on(board, own.or(devices.first()))
}

/// The view a device has open, else the first it shows. Without a device, the
/// first.
fn open_on<'a>(board: &'a Board, device: Option<&Looking>) -> Option<&'a View> {
    let open = device.and_then(|device| {
        let view = device.view.as_deref();
        let view = view.and_then(|view| board.view(view));
        view.or_else(|| board.first_on(device.form.as_deref()))
    });
    open.or(board.views.first())
}

/// A device as it says it is, with a name for a sentence: one without a name
/// has that of its form.
fn itself(device: Device) -> Result<Device, Refusal> {
    let id = device.id.trim();
    let fits = !id.is_empty() && id.chars().count() <= MAX_DEVICE;
    if !fits || id.chars().any(char::is_control) {
        return Err(bad_op("a device's id is a text of 1 to 64 characters"));
    }
    // A tablet shows what a computer does.
    let (form, plain) = match device.form.as_deref() {
        Some("phone") => (Some("phone"), "Phone"),
        Some("tablet") => (Some("computer"), "Tablet"),
        Some("computer") => (Some("computer"), "Computer"),
        _ => (None, "Device"),
    };
    let name = line(&device.name, MAX_DEVICE);
    Ok(Device {
        id: id.to_string(),
        name: if name.is_empty() { plain.into() } else { name },
        form: form.map(str::to_string),
    })
}

/// The names that the ops give views, and find them by, as Home keeps them:
/// without what cannot be seen. A name on two lines is left for the reducer to
/// refuse.
fn clean_names(ops: &mut [Value]) {
    for op in ops.iter_mut().filter_map(Value::as_object_mut) {
        for key in ["name", "view", "to_view", "copy"] {
            let Some(Value::String(name)) = op.get_mut(key) else {
                continue;
            };
            if !name.chars().any(char::is_control) {
                *name = line(name, usize::MAX);
            }
        }
    }
}

/// The kinds of the widgets that an op adds.
fn kinds_in(op: &Value) -> Vec<&str> {
    let items = op["items"].as_array().into_iter().flatten();
    let kinds = items.chain([op]).map(|widget| widget["kind"].as_str());
    kinds.flatten().collect()
}

/// The devices this worker heard of.
struct KnownDevices<'a> {
    looking: Vec<Looking>,
    stored: &'a Stored,
}

impl KnownDevices<'_> {
    fn all(&self) -> Vec<(&str, &str)> {
        let looking = self.looking.iter();
        let looking = looking.map(|device| (device.id.as_str(), device.name.as_str()));
        looking.chain(self.stored.devices()).collect()
    }

    /// The device with this id, or this name.
    fn named(&self, named: &str) -> Result<DeviceName, Refusal> {
        let named = named.trim();
        let all = self.all();
        let by = |same: &dyn Fn(&(&str, &str)) -> bool| all.iter().find(|device| same(device));
        let found = by(&|(id, _)| *id == named)
            .or_else(|| by(&|(_, name)| name.to_lowercase() == named.to_lowercase()));
        let (id, name) = found.ok_or_else(|| {
            let mut names: Vec<_> = all.iter().map(|(_, name)| *name).collect();
            names.sort_unstable();
            names.dedup();
            let there = match names.as_slice() {
                [] => "no device has opened Home yet".to_string(),
                names => format!("the devices of Home are {}", quoted(names.iter().copied())),
            };
            bad_op(format!(
                "no device is called \"{named}\": {there}. Leave it out for the one that is looking"
            ))
        })?;
        Ok(DeviceName {
            id: id.to_string(),
            name: name.to_string(),
        })
    }

    fn which(&self, which: Option<Which>) -> Result<Option<DeviceName>, Refusal> {
        match which {
            None => Ok(None),
            Some(Which::Named(named)) => self.named(&named).map(Some),
            Some(Which::Itself(device)) => itself(device).map(|device| Some(device.into())),
        }
    }

    /// The device `caller` says it does something on. Only a person's app can
    /// be one that nobody heard of; what another says of such a one is left
    /// out, and it does not rename one there is.
    fn of(&self, caller: &Caller, which: Option<Which>) -> Result<Option<DeviceName>, Refusal> {
        let said = self.which(which)?;
        if caller.who == Who::Person {
            return Ok(said);
        }
        Ok(said.and_then(|said| {
            let all = self.all();
            let known = all.into_iter().find(|(id, _)| *id == said.id);
            known.map(|(id, name)| DeviceName {
                id: id.to_string(),
                name: name.to_string(),
            })
        }))
    }

    /// Puts ids where the ops name a temporary view's device. With `itself`,
    /// one that is not known is the caller's own id, and stays.
    fn name_devices(&self, ops: &mut [Value], itself: bool) -> Result<(), Refusal> {
        for (at, op) in ops.iter_mut().enumerate() {
            let Some(device) = op.pointer_mut("/temp/device") else {
                continue;
            };
            let Some(named) = device.as_str() else {
                continue;
            };
            match self.named(named) {
                Ok(found) => *device = json!(found.id),
                Err(_) if itself => {}
                Err(why) => {
                    let message = format!("ops[{at}]: {}", why.message);
                    return Err(Refusal { message, ..why });
                }
            }
        }
        Ok(())
    }
}

// ---- how they are served ----------------------------------------------------

/// A request as it was sent, read in the handler: one that does not parse is
/// refused with what is wrong, in a sentence. Its schema is `T`'s.
struct Sent<T>(Value, PhantomData<T>);

impl<'de, T> Deserialize<'de> for Sent<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(|sent| Self(sent, PhantomData))
    }
}

impl<T: JsonSchema> JsonSchema for Sent<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }
}

impl<T: DeserializeOwned> Sent<T> {
    fn read(self) -> Result<T, Refusal> {
        // `iii call` without a payload sends null.
        let sent = if self.0.is_null() { json!({}) } else { self.0 };
        serde_json::from_value(sent)
            .map_err(|wrong| bad_op(format!("this cannot be read: {wrong}")))
    }
}

pub(crate) fn serve<Request, Reply, Work>(
    iii: &IIIClient,
    home: &Arc<Home>,
    function_id: &'static str,
    description: &'static str,
    work: impl Fn(Arc<Home>, Request) -> Work + Send + Sync + Clone + 'static,
) -> FunctionRef
where
    Request: DeserializeOwned + JsonSchema + Send + 'static,
    Reply: Serialize + JsonSchema + Send + 'static,
    Work: Future<Output = Result<Reply, Refusal>> + Send + 'static,
{
    let home = home.clone();
    iii.register_function(
        function_id,
        RegisterFunction::new_async(move |sent: Sent<Request>| {
            let (home, work) = (home.clone(), work.clone());
            async move { Ok::<_, Error>(work(home, sent.read()?).await?) }
        })
        .description(description)
        .metadata(titles::metadata(function_id)),
    )
}

/// One of this worker's events: a private function whose handler returns what
/// it is called with, which is what its observers observe.
pub(crate) fn event<Told>(
    iii: &IIIClient,
    id: &'static str,
    description: &'static str,
) -> FunctionRef
where
    Told: DeserializeOwned + Serialize + JsonSchema + Send + 'static,
{
    iii.register_function(
        id,
        RegisterFunction::new(|event: Told| Ok::<_, Error>(event))
            .description(description)
            .metadata(titles::metadata(id))
            .private(),
    )
}

/// Registers the functions and the events.
pub fn register(iii: &IIIClient, home: &Arc<Home>) -> Vec<FunctionRef> {
    macro_rules! serve {
        ($id:expr, $description:expr, |$home:ident, $request:ident: $kind:ty| $answer:expr) => {
            serve(
                iii,
                home,
                $id,
                $description,
                |$home, $request: $kind| async move { $answer.await },
            )
        };
    }
    let mut functions = chat::register(iii, home);
    functions.extend(context::register(iii, home));
    functions.extend([
        serve!(GET_FN, GET_DESCRIPTION, |home, _request: GetRequest| home
            .get()),
        serve!(LOOK_FN, LOOK_DESCRIPTION, |home, request: LookRequest| home
            .look(request)),
        serve!(
            WIDGETS_FN,
            WIDGETS_DESCRIPTION,
            |home, request: WidgetsRequest| home.widgets(request)
        ),
        serve!(
            APPLY_FN,
            APPLY_DESCRIPTION,
            |home, request: ApplyRequest| home.apply(request)
        ),
        serve!(UNDO_FN, UNDO_DESCRIPTION, |home, request: UndoRequest| home
            .undo(request)),
        serve!(SHOW_FN, SHOW_DESCRIPTION, |home, request: ShowRequest| home
            .show(request)),
        serve!(
            IMPORT_FN,
            IMPORT_DESCRIPTION,
            |home, request: ImportRequest| home.import(request)
        ),
        serve!(HERE_FN, HERE_DESCRIPTION, |home, request: HereRequest| home
            .here(request)),
        event::<Changed>(iii, ON_CHANGED_FN, ON_CHANGED_DESCRIPTION),
        event::<Shown>(iii, ON_SHOW_FN, ON_SHOW_DESCRIPTION),
    ]);
    functions
}
