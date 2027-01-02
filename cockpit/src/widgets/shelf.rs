//! The widgets on disk: a folder for each, with what is known of it, the last
//! versions of its source and what each compiled to. The SDK in front of a
//! compiled widget is kept once, so that a widget goes on as it was when this
//! worker has a newer one.
//!
//! Everything here waits for the disk: it runs off the async threads
//! (`worker::Worker::shelf`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::widgets::error::{Refusal, Res, codes, disk, not_found, refuse};
use crate::widgets::pushes::{Pushes, Slot};
use iii_widget_compiler::sdk;

/// The largest file the iii app runs (`limits.maxBundleBytes`).
pub const LARGEST_BUNDLE: usize = 1 << 20;
/// Versions of one widget whose source and bundle are here: somebody may still
/// be looking at the one before.
const VERSIONS: usize = 3;
/// Widgets of one conversation.
pub const EACH: usize = 40;
/// How long a widget stays after somebody last looked at it, unless it was kept.
const DAYS: i64 = 90;
/// What all the widgets are together, in bytes. Past it, the ones that nobody kept
/// and nobody looked at for [`QUIET`] days go first, the oldest first.
const WHOLE: usize = 512 << 20;
/// What those of one conversation are together: some that write all they may don't
/// leave the others without room.
const SHARE: usize = 8 << 20;
const QUIET: i64 = 7;
/// Widgets in the Context of one conversation, the person's and the agent's.
pub const IN_CONTEXT: usize = 8;
const DAY: i64 = 24 * 60 * 60 * 1000;

/// An id, which is the name of a folder: `w_` and hexadecimal digits.
const OURS: &str = "w_";
const DIGITS: usize = 16;
const ABOUT: &str = "widget.json";
/// The widgets that went while they were on the Dashboard, and whose views there
/// are still to be taken off.
const LEFT: &str = "left.json";
const SDKS: &str = "sdk";

/// Where a widget may be drawn.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// In the conversation.
    Message,
    /// In the pane beside it.
    Context,
    /// On the person's Dashboard: a page, which only they keep there.
    Dashboard,
    /// A page of its own.
    Page,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub version: u32,
    /// sha256 of the bundle, the SDK in front of it included.
    pub hash: String,
    pub size: usize,
    /// What its two files take on the disk.
    on_disk: usize,
    /// sha256 of that SDK.
    sdk: String,
    /// The catalogue that it needs, as the compiler saw when it was written.
    pub catalog: u32,
    pub written_ms: i64,
}

/// What went wrong with it on somebody's screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Trouble {
    pub version: u32,
    pub error: String,
}

/// What the person chose of a widget in the Context of its conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Chosen {
    /// They put it there, or took it out. Nothing that an agent does is over this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
    /// Whether it is whole there, or one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
}

/// Why a widget that its agent wrote for the Context isn't there, when it isn't the
/// person who took it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoRoom {
    /// Another one took its place.
    Newer,
    /// The person keeps as many as there may be.
    Persons,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    /// The conversation whose rules it lives by.
    pub session_id: String,
    pub title: String,
    /// Its words, where it can't be drawn.
    pub text: String,
    pub calls: Vec<String>,
    pub observes: Vec<String>,
    /// Without `Context` where there was no room for it, whatever its agent wrote.
    pub places: Vec<Place>,
    #[serde(default)]
    pub context: Chosen,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_room: Option<NoRoom>,
    /// The last few, the newest last. Never empty.
    versions: Vec<Version>,
    /// The person keeps it on the Dashboard, and this is what they saw there. Only
    /// what the Dashboard says is written here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<Saw>,
    pub created_ms: i64,
    pub looked_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
}

impl Widget {
    pub fn now(&self) -> &Version {
        self.versions.last().expect("written with one")
    }

    pub fn version(&self) -> u32 {
        self.now().version
    }

    /// By what name its calls are made: this version of it.
    pub fn name(&self) -> String {
        format!("widget:{}@{}", self.id, self.version())
    }

    /// `places`, as everybody is told them. An app from before the Context draws a
    /// widget in its conversation or as a page, and one for neither nowhere: there it
    /// stays a message, also after it made way. One for the Dashboard alone is nowhere
    /// either, until the person keeps it there.
    pub fn told_places(&self) -> Vec<Place> {
        let mut places = self.places.clone();
        let has = |place| self.places.contains(&place);
        let drawn = has(Place::Message) || has(Place::Page);
        if !drawn && (self.for_context() || self.dashboard.is_none()) {
            places.insert(0, Place::Message);
        }
        places
    }

    /// Its agent wrote it for the Context, also where it made way there.
    fn for_context(&self) -> bool {
        self.places.contains(&Place::Context) || self.no_room.is_some()
    }

    /// It is in the Context of its conversation.
    pub fn in_context(&self) -> bool {
        let wrote = self.places.contains(&Place::Context);
        self.context.shown.unwrap_or(wrote)
    }

    /// Why one that its agent wrote for the Context isn't there, for the agent.
    pub fn out_of_context(&self) -> Option<&'static str> {
        match (self.context.shown, self.no_room) {
            (Some(true), _) => None,
            (Some(false), _) => self.for_context().then_some(
                "the person took it out of the Context, and it stays out. Don't put another in its place.",
            ),
            (None, Some(NoRoom::Persons)) => Some(
                "the Context has the eight widgets that the person keeps there: this one is in the conversation.",
            ),
            (None, Some(NoRoom::Newer)) => Some(
                "the Context has eight widgets at most, and a newer one took the place of this: it is in the \
                 conversation.",
            ),
            (None, None) => None,
        }
    }

    fn made_way(&self, why: NoRoom) -> Self {
        let mut out = self.clone();
        out.makes_way(why);
        out
    }

    /// It isn't in the Context by its agent's word any more.
    fn makes_way(&mut self, why: NoRoom) {
        // To an agent that never wrote it for the Context there is nothing to say.
        self.no_room = self.for_context().then_some(why);
        self.places.retain(|place| *place != Place::Context);
        if self.places.is_empty() {
            self.places.push(Place::Message);
        }
        if self.context.shown == Some(true) {
            self.context.shown = None;
        }
    }

    fn on_disk(&self) -> usize {
        self.versions.iter().map(|version| version.on_disk).sum()
    }

    fn has(&self, version: u32) -> Res<&Version> {
        let mut all = self.versions.iter();
        all.find(|one| one.version == version).ok_or_else(|| {
            not_found(format!(
                "version {version} of this widget isn't here: it is at {}, and the last {VERSIONS} are kept",
                self.version()
            ))
        })
    }
}

/// What is written.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub session_id: String,
    /// The widget to write again. None: a new one.
    pub widget_id: Option<String>,
    /// The version it was read at.
    pub version: Option<u32>,
    pub title: String,
    pub text: String,
    pub source: String,
    /// What `source` compiled to.
    pub code: String,
    /// The catalogue that it needs.
    pub catalog: u32,
    pub calls: Vec<String>,
    pub observes: Vec<String>,
    pub places: Vec<Place>,
    /// Nobody said `places`: the ones it has as it is written stay.
    pub places_left: bool,
}

/// What the person saw that a widget may do, when they put it on the Dashboard or
/// said yes to a version that does more.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saw {
    pub calls: BTreeSet<String>,
    pub observes: BTreeSet<String>,
}

/// What a writing did.
#[derive(Debug)]
pub struct Wrote {
    pub widget: Widget,
    /// The ones that went to make room for it.
    pub gone: Vec<Widget>,
    /// The one that made way for it in the Context.
    pub out: Option<Widget>,
}

pub struct Shelf {
    root: PathBuf,
    widgets: Mutex<HashMap<String, Widget>>,
    /// What [`LEFT`] has. Locked after `widgets`.
    left: Mutex<BTreeSet<String>>,
    /// What was pushed to each of them. Never asks for `widgets`.
    pub pushes: Pushes,
    /// The SDK of this binary.
    sdk: String,
    /// [`WHOLE`], but in a test.
    whole: usize,
    /// [`SHARE`], but in a test.
    share: usize,
}

pub fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn sha256(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    parts.iter().for_each(|part| hash.update(part));
    hex::encode(hash.finalize())
}

impl Shelf {
    /// Opens the folder, or makes it. A widget that can't be read stays where
    /// it is and is left out.
    pub fn open(root: PathBuf) -> Res<Self> {
        private_folder(&root).map_err(disk("the folder of the widgets"))?;
        let mut widgets = HashMap::new();
        let pushes = Pushes::default();
        for entry in fs::read_dir(&root).map_err(disk("the folder of the widgets"))? {
            let folder = entry.map_err(disk("the folder of the widgets"))?.path();
            let Ok(text) = fs::read_to_string(folder.join(ABOUT)) else {
                // A new one that this worker had no time to finish.
                if is_ours(&folder) && !folder.join(ABOUT).exists() {
                    let _ = fs::remove_dir_all(&folder);
                }
                continue;
            };
            match serde_json::from_str::<Widget>(&text) {
                Ok(widget) if !widget.versions.is_empty() && folder.ends_with(&widget.id) => {
                    pushes.came(&widget.id, &widget.session_id, &folder);
                    widgets.insert(widget.id.clone(), widget);
                }
                Ok(_) => tracing::warn!(folder = %folder.display(), "this widget isn't whole"),
                Err(error) => {
                    tracing::warn!(folder = %folder.display(), %error, "this widget can't be read");
                }
            }
        }
        let left = fs::read_to_string(root.join(LEFT)).ok();
        let left = left.and_then(|text| serde_json::from_str(&text).ok());
        let shelf = Self {
            root,
            widgets: Mutex::new(widgets),
            left: Mutex::new(left.unwrap_or_default()),
            pushes,
            sdk: sha256(&[sdk::SCRIPT]),
            whole: WHOLE,
            share: SHARE,
        };
        shelf.sweep(now_ms())?;
        shelf.fit_in_context();
        Ok(shelf)
    }

    pub fn folder(&self) -> &Path {
        &self.root
    }

    fn all(&self) -> MutexGuard<'_, HashMap<String, Widget>> {
        self.widgets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn of(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    fn sdk_file(&self, hash: &str) -> PathBuf {
        self.root.join(SDKS).join(format!("{hash}.js"))
    }

    pub fn get(&self, id: &str) -> Res<Widget> {
        self.all().get(id).cloned().ok_or_else(|| gone(id))
    }

    /// What was pushed to a widget, and where more of it goes.
    pub fn slot(&self, id: &str) -> Res<Arc<Slot>> {
        self.pushes.of(id).ok_or_else(|| gone(id))
    }

    /// The widgets of a conversation, or all of them, the newest first.
    pub fn list(&self, session_id: Option<&str>) -> Vec<Widget> {
        let all = self.all();
        let of = |widget: &&Widget| session_id.is_none_or(|session| widget.session_id == session);
        let mut some: Vec<_> = all.values().filter(of).cloned().collect();
        some.sort_by(|a, b| {
            let when = |widget: &Widget| widget.now().written_ms;
            when(b).cmp(&when(a)).then_with(|| a.id.cmp(&b.id))
        });
        some
    }

    /// Writes a widget, or refuses and leaves everything as it was. What goes to
    /// make room goes after the new one is there.
    pub fn write(&self, draft: Draft) -> Res<Wrote> {
        let mut all = self.all();
        let now = now_ms();
        let before = match &draft.widget_id {
            None => None,
            Some(id) => {
                let widget = all.get(id).cloned().ok_or_else(|| gone(id))?;
                if widget.session_id != draft.session_id {
                    return Err(refuse(
                        codes::NOT_YOURS,
                        "this widget is another conversation's: write one of your own, without `widget_id`",
                    ));
                }
                if draft.version != Some(widget.version()) {
                    return Err(refuse(
                        codes::CHANGED,
                        format!(
                            "this widget is at version {}: read it with cockpit::widgets::read, then send that `version`",
                            widget.version()
                        ),
                    ));
                }
                Some(widget)
            }
        };
        let session = &draft.session_id;
        let of_session = |widget: &&Widget| widget.session_id == *session;
        if before.is_none() && all.values().filter(of_session).count() >= EACH {
            return Err(refuse(
                codes::TOO_BIG,
                format!(
                    "this conversation has {EACH} widgets already: write one of them again, or remove one"
                ),
            ));
        }
        let size = sdk::SCRIPT.len() + draft.code.len();
        if size > LARGEST_BUNDLE {
            return Err(refuse(
                codes::TOO_BIG,
                "it compiles to more than a phone takes: make the file smaller",
            ));
        }
        let mut widget = before.unwrap_or_else(|| Widget {
            id: format!(
                "{OURS}{}",
                &uuid::Uuid::new_v4().simple().to_string()[..DIGITS]
            ),
            session_id: draft.session_id,
            title: String::new(),
            text: String::new(),
            calls: Vec::new(),
            observes: Vec::new(),
            places: Vec::new(),
            context: Chosen::default(),
            no_room: None,
            versions: Vec::new(),
            dashboard: None,
            created_ms: now,
            looked_ms: now,
            trouble: None,
        });
        let version = widget.versions.last().map_or(1, |last| last.version + 1);
        let on_disk = draft.source.len() + draft.code.len();
        let smaller = widget
            .versions
            .last()
            .is_some_and(|last| on_disk < last.on_disk);
        widget.versions.push(Version {
            version,
            hash: sha256(&[sdk::SCRIPT, &draft.code]),
            size,
            on_disk,
            sdk: self.sdk.clone(),
            catalog: draft.catalog,
            written_ms: now,
        });
        let old = widget.versions.len().saturating_sub(VERSIONS);
        let mut old: Vec<Version> = widget.versions.drain(..old).collect();
        widget.title = draft.title;
        widget.text = draft.text;
        widget.calls = draft.calls;
        widget.observes = draft.observes;
        let was_there = widget.in_context();
        // Left out, one that had to make way is still one that its agent wrote for
        // the Context, also when it did after the writing began.
        if !draft.places_left {
            widget.no_room = None;
            widget.places = draft.places;
        }
        let out = match widget.in_context() && !was_there {
            true => room_in_context(&mut widget, &all),
            false => None,
        };
        widget.looked_ms = now;
        widget.trouble = None;
        let go = loop {
            match self.room_for(&widget, &all) {
                Ok(go) => break go,
                Err(refusal) if !smaller => return Err(refusal),
                // Where there is no room a widget may still be made smaller: the
                // versions before it make way, and alone it is less than it was.
                Err(_) if widget.versions.len() > 1 => old.push(widget.versions.remove(0)),
                Err(_) => break Vec::new(),
            }
        };

        let folder = self.of(&widget.id);
        let failed = || disk("the widget");
        private_folder(&folder).map_err(failed())?;
        private_folder(&self.root.join(SDKS)).map_err(failed())?;
        let sdk = self.sdk_file(&self.sdk);
        if !sdk.exists() {
            put(&sdk, sdk::SCRIPT).map_err(failed())?;
        }
        put(&folder.join(format!("{version}.tsx")), &draft.source).map_err(failed())?;
        put(&folder.join(format!("{version}.js")), &draft.code).map_err(failed())?;
        // Until this is written, the widget is what it was.
        self.note(&widget)?;
        for Version { version, .. } in old {
            for file in [format!("{version}.tsx"), format!("{version}.js")] {
                let _ = fs::remove_file(folder.join(file));
            }
        }
        if version == 1 {
            self.pushes.came(&widget.id, &widget.session_id, &folder);
        }
        all.insert(widget.id.clone(), widget.clone());
        let gone = self.drop_all(&mut all, go);
        let out = out.filter(|out| all.contains_key(&out.id));
        self.out_of_context(&mut all, out.as_ref());
        Ok(Wrote { widget, gone, out })
    }

    /// Eight of each conversation in the Context, also of what was written before
    /// there was a most, or where one that made way couldn't be written down.
    fn fit_in_context(&self) {
        let mut all = self.all();
        let there = all.values().filter(|widget| widget.in_context());
        let talks: BTreeSet<String> = there.map(|widget| widget.session_id.clone()).collect();
        for talk in talks {
            loop {
                let there = in_context_of(&talk, &all);
                if there.len() <= IN_CONTEXT {
                    break;
                }
                let out = first_out(&there, true).map(|out| out.made_way(NoRoom::Newer));
                self.out_of_context(&mut all, out.as_ref());
            }
        }
    }

    /// Keeps that `out` made way in the Context. One that can't be written down
    /// makes way again as the worker starts again.
    fn out_of_context(&self, all: &mut HashMap<String, Widget>, out: Option<&Widget>) {
        let Some(out) = out else { return };
        if let Err(refusal) = self.note(out) {
            tracing::warn!(widget = %out.id, "that it left the Context isn't on the disk: {refusal}");
        }
        all.insert(out.id.clone(), out.clone());
    }

    /// What the person chose of a widget in the Context: `None` leaves a choice as
    /// it is, and `Some(None)` takes it back. The widget, and the one that made way
    /// for it.
    pub fn choose(
        &self,
        id: &str,
        shown: Option<Option<bool>>,
        open: Option<Option<bool>>,
    ) -> Res<(Widget, Option<Widget>)> {
        let mut all = self.all();
        let mut widget = all.get(id).cloned().ok_or_else(|| gone(id))?;
        let was_there = widget.in_context();
        widget.context.shown = shown.unwrap_or(widget.context.shown);
        widget.context.open = open.unwrap_or(widget.context.open);
        let out = match widget.in_context() && !was_there {
            true => room_in_context(&mut widget, &all),
            false => None,
        };
        if all.get(id) != Some(&widget) {
            self.note(&widget)?;
            all.insert(id.to_string(), widget.clone());
            self.out_of_context(&mut all, out.as_ref());
        }
        Ok((widget, out))
    }

    /// The ones that have to go for `widget` as it will be, the longest unseen
    /// first. Refused when they aren't enough, or when its conversation has its
    /// share.
    fn room_for(&self, widget: &Widget, all: &HashMap<String, Widget>) -> Res<Vec<String>> {
        let others = || all.values().filter(|other| other.id != widget.id);
        let size = |some: &mut dyn Iterator<Item = &Widget>| -> usize {
            some.map(Widget::on_disk).sum::<usize>() + widget.on_disk()
        };
        let its = &mut others().filter(|other| other.session_id == widget.session_id);
        if size(its) > self.share {
            return Err(refuse(
                codes::TOO_BIG,
                format!(
                    "the widgets of this conversation have all the {} MB they may: write smaller files, or remove \
                     the ones that nobody needs, with cockpit::widgets::remove",
                    self.share >> 20
                ),
            ));
        }
        let quiet = |other: &&Widget| {
            other.dashboard.is_none() && widget.looked_ms - other.looked_ms > QUIET * DAY
        };
        let mut quiet: Vec<_> = others().filter(quiet).collect();
        quiet.sort_by_key(|other| other.looked_ms);
        let mut over = size(&mut others()).saturating_sub(self.whole);
        let goes = |other: &&Widget| {
            let goes = over > 0;
            over = over.saturating_sub(other.on_disk());
            goes
        };
        let go: Vec<_> = quiet.into_iter().take_while(goes).collect();
        match over {
            0 => Ok(go.into_iter().map(|other| other.id.clone()).collect()),
            _ => Err(refuse(
                codes::TOO_BIG,
                format!(
                    "the widgets of this engine have all the {} MB they may, and somebody looked at each of them this \
                     week: remove the ones of this conversation that nobody needs, with cockpit::widgets::remove, or \
                     tell the person",
                    self.whole >> 20
                ),
            )),
        }
    }

    fn note(&self, widget: &Widget) -> Res<()> {
        let text = serde_json::to_string_pretty(widget).expect("strings and numbers serialize");
        put(&self.of(&widget.id).join(ABOUT), &text).map_err(disk("the widget"))
    }

    fn change<T>(&self, id: &str, change: impl FnOnce(&mut Widget) -> Res<T>) -> Res<T> {
        let mut all = self.all();
        let mut widget = all.get(id).cloned().ok_or_else(|| gone(id))?;
        let made = change(&mut widget)?;
        if all.get(id) != Some(&widget) {
            self.note(&widget)?;
            all.insert(id.to_string(), widget);
        }
        Ok(made)
    }

    pub fn source(&self, id: &str, version: Option<u32>) -> Res<String> {
        let widget = self.get(id)?;
        let version = widget.has(version.unwrap_or(widget.version()))?.version;
        let file = self.of(id).join(format!("{version}.tsx"));
        fs::read_to_string(file).map_err(disk("the widget's source"))
    }

    /// The script with this hash, the SDK in front.
    pub fn bundle(&self, hash: &str) -> Res<String> {
        let found = {
            let all = self.all();
            all.values().find_map(|widget| {
                let mut versions = widget.versions.iter();
                let version = versions.find(|version| version.hash == hash)?;
                Some((widget.id.clone(), version.clone()))
            })
        };
        let Some((id, version)) = found else {
            return Err(not_found("no version of a widget here has this hash"));
        };
        let mut bundle = match version.sdk == self.sdk {
            true => sdk::SCRIPT.to_string(),
            false => fs::read_to_string(self.sdk_file(&version.sdk)).map_err(disk("the SDK"))?,
        };
        let code = self.of(&id).join(format!("{}.js", version.version));
        bundle += &fs::read_to_string(code).map_err(disk("the widget"))?;
        Ok(bundle)
    }

    /// Somebody looks at it. Written down once a day.
    pub fn look(&self, id: &str) -> Res<Widget> {
        self.change(id, |widget| {
            let now = now_ms();
            if now - widget.looked_ms > DAY {
                widget.looked_ms = now;
            }
            Ok(widget.clone())
        })
    }

    /// What is on the Dashboard now, and nothing else is.
    pub fn keep(&self, dashboard: &HashMap<String, Saw>) -> Res<()> {
        let all: Vec<_> = self.all().keys().cloned().collect();
        for id in all {
            let saw = dashboard.get(&id).cloned();
            let changed = self.change(&id, |widget| {
                widget.dashboard = saw;
                Ok(())
            });
            // It may have gone meanwhile.
            changed.or_else(|refusal| match refusal.code {
                codes::NOT_FOUND => Ok(()),
                _ => Err(refusal),
            })?;
        }
        Ok(())
    }

    fn left_ones(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.left.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The widgets that are gone and whose views may still be on the Dashboard.
    pub fn left(&self) -> BTreeSet<String> {
        self.left_ones().clone()
    }

    /// The Dashboard has none of these any more.
    pub fn taken_off(&self, ids: &BTreeSet<String>) -> Res<()> {
        self.change_left(|left| left.retain(|id| !ids.contains(id)))
    }

    fn change_left(&self, change: impl FnOnce(&mut BTreeSet<String>)) -> Res<()> {
        let mut left = self.left_ones();
        let mut after = left.clone();
        change(&mut after);
        if after != *left {
            let text = serde_json::to_string(&after).expect("strings serialize");
            put(&self.root.join(LEFT), &text).map_err(disk("what left the Dashboard"))?;
            *left = after;
        }
        Ok(())
    }

    /// Whether this is the first trouble with this version, which is the one
    /// there is.
    pub fn trouble(&self, id: &str, version: u32, error: &str) -> Res<bool> {
        self.change(id, |widget| {
            let first = widget.version() == version && widget.trouble.is_none();
            if first {
                let error = error.to_string();
                widget.trouble = Some(Trouble { version, error });
            }
            Ok(first)
        })
    }

    pub fn remove(&self, id: &str) -> Res<Widget> {
        self.take(&mut self.all(), id)
    }

    fn take(&self, all: &mut HashMap<String, Widget>, id: &str) -> Res<Widget> {
        let widget = all.get(id).cloned().ok_or_else(|| gone(id))?;
        // First, so that whatever happens next its view is not forgotten.
        if widget.dashboard.is_some() {
            self.change_left(|left| {
                left.insert(id.to_string());
            })?;
        }
        let folder = self.of(id);
        let remove = || fs::remove_dir_all(folder).map_err(disk("the widget"));
        self.pushes.goes(id, remove)?;
        all.remove(id);
        Ok(widget)
    }

    /// The conversation was deleted, and with it its widgets, also the ones on the
    /// Dashboard. The ones that went.
    pub fn forget(&self, session_id: &str) -> Vec<Widget> {
        self.drop_those(|widget| widget.session_id == session_id)
    }

    /// Nobody looked at them for long, and nobody kept them.
    pub fn sweep(&self, now: i64) -> Res<Vec<Widget>> {
        let old =
            |widget: &Widget| widget.dashboard.is_none() && now - widget.looked_ms > DAYS * DAY;
        let gone = self.drop_those(old);
        let all = self.all();
        let versions = all.values().flat_map(|widget| &widget.versions);
        let used: HashSet<_> = versions.map(|version| version.sdk.as_str()).collect();
        let Ok(files) = fs::read_dir(self.root.join(SDKS)) else {
            return Ok(gone);
        };
        for file in files.flatten() {
            let name = file.file_name();
            let hash = name.to_str().and_then(|name| name.strip_suffix(".js"));
            if hash.is_none_or(|hash| !used.contains(hash)) {
                fs::remove_file(file.path()).map_err(disk("an old SDK"))?;
            }
        }
        Ok(gone)
    }

    fn drop_those(&self, goes: impl Fn(&Widget) -> bool) -> Vec<Widget> {
        let mut all = self.all();
        let some = all.values().filter(|widget| goes(widget));
        let some = some.map(|widget| widget.id.clone()).collect();
        self.drop_all(&mut all, some)
    }

    fn drop_all(&self, all: &mut HashMap<String, Widget>, some: Vec<String>) -> Vec<Widget> {
        let dropped = |id: String| match self.take(all, &id) {
            Ok(widget) => Some(widget),
            Err(refusal) => {
                tracing::warn!(widget = %id, "a widget stays: {refusal}");
                None
            }
        };
        some.into_iter().filter_map(dropped).collect()
    }
}

/// Makes room in the Context for `widget`, which wasn't there. What the person put
/// there makes way for nothing but what they put there; then `widget` isn't there
/// by its agent's word. The one that made way, as it is from now on.
fn room_in_context(widget: &mut Widget, all: &HashMap<String, Widget>) -> Option<Widget> {
    let mut there = in_context_of(&widget.session_id, all);
    there.retain(|other| other.id != widget.id);
    if there.len() < IN_CONTEXT {
        return None;
    }
    let out = first_out(&there, persons(widget)).map(|out| out.made_way(NoRoom::Newer));
    if out.is_none() {
        widget.makes_way(NoRoom::Persons);
    }
    out
}

fn in_context_of<'a>(session_id: &str, all: &'a HashMap<String, Widget>) -> Vec<&'a Widget> {
    let its = |one: &&Widget| one.session_id == session_id && one.in_context();
    all.values().filter(its).collect()
}

/// The person put it in the Context.
fn persons(one: &Widget) -> bool {
    one.context.shown == Some(true)
}

/// Which of `there` makes way: the agent's oldest, and where there is none the
/// person's, if theirs may.
fn first_out<'a>(there: &[&'a Widget], theirs_may: bool) -> Option<&'a Widget> {
    // The last of the list, where the newest is the first.
    let oldest = |of_persons: bool| {
        let some = there.iter().filter(|one| persons(one) == of_persons);
        let some = some.min_by(|a, b| {
            a.now()
                .written_ms
                .cmp(&b.now().written_ms)
                .then(b.id.cmp(&a.id))
        });
        some.copied()
    };
    oldest(false).or_else(|| oldest(true).filter(|_| theirs_may))
}

pub(super) fn gone(id: &str) -> Refusal {
    let id: String = id.chars().take(80).collect();
    not_found(format!("there is no widget {id:?}, or not any more"))
}

fn is_ours(folder: &Path) -> bool {
    let name = folder.file_name().and_then(|name| name.to_str());
    let digits = name.and_then(|name| name.strip_prefix(OURS));
    digits.is_some_and(|digits| {
        digits.len() == DIGITS && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// What agents write for one person is nobody else's on this machine.
fn private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// The whole file or none of it.
pub(super) fn put(file: &Path, text: &str) -> std::io::Result<()> {
    let half = file.with_extension("half");
    let mut writing = fs::File::create(&half)?;
    writing.write_all(text.as_bytes())?;
    writing.sync_all()?;
    fs::rename(&half, file)
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
