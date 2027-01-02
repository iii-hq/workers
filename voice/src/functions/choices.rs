//! `voice::choices::*` — who listens and who reads: one answer that a chooser
//! draws, and the one way to make a choice.
//!
//! Voice installs no worker and takes no key. An app does both, and this
//! worker says what is missing, in the order to do it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use super::{AppState, catalog};
use crate::address::{self, Look, Server};
use crate::choices::{
    self, Choice, Facts, Getting, Manner, MemoryReport, Named, Pick, Provider, Removal,
    SideChoices, SummaryWish, Voices, Wish,
};
use crate::cleanup::{self, Tidier};
use crate::compose::{self, Added, Project};
use crate::config::{MAX_UNLOAD_MINUTES, WorkerConfig};
use crate::events::{ChoiceEvent, ChoiceState, Emitter, EventKind, now_ms};
use crate::host_voices::{self, HostVoice};
use crate::models::{self, ModelKind, ModelSpec, Progress, ProgressSink};
use crate::problem::{Fault, Problem, Side, WayOut};
use crate::screens;
use crate::store::Store;
use crate::summary::Summaries;
use crate::{configuration, language_choice, memory, router, tts, whisper_cpp};

pub const LIST_ID: &str = "voice::choices::list";
pub const LIST_DESC: &str = "Who can listen and who can read aloud: every service, model of this engine, and off, each with \
     what it still needs, where the sound or the text goes, its size and its memory. Reads only: it \
     downloads and loads nothing.";

pub const SET_ID: &str = "voice::choices::set";
pub const SET_DESC: &str = "Choose who listens or who reads aloud, by the id of an option of voice::choices::list. Refuses while \
     something is missing; a download needs download: true, the person's yes to its size, and the \
     choice before it goes on until the new one is here. Takes a reference to a key, never a key.";

pub const CHECK_ID: &str = "voice::choices::check";
pub const CHECK_DESC: &str = "What the key of a service may do, one line for each permission: yes, no or unknown. Spends nothing of \
     the account unless spend is true, and never answers the key.";

pub const CANCEL_ID: &str = "voice::choices::cancel";
pub const CANCEL_DESC: &str =
    "Stop the download of a choice on its way. The choice before it goes on.";

pub const REMOVE_ID: &str = "voice::choices::remove";
pub const REMOVE_DESC: &str = "What goes and what stays when a service is taken out. With apply, Voice stops using it: the sides that \
     did go off. The key and the worker are for the caller to take out.";

const CHANGED_ID: &str = "voice::on-options-change";

/// Asking the engine and the router, all at once.
const LOOK: Duration = Duration::from_secs(5);
/// How long a key somebody just kept may take to reach the provider.
const KEY_WAIT: Duration = Duration::from_secs(6);
const KEY_POLL: Duration = Duration::from_millis(400);
const HOST_VOICES_FRESH: Duration = Duration::from_secs(600);
const GETTING_EVERY: Duration = Duration::from_secs(1);
/// A provider that registers says so several times.
const SETTLE: Duration = Duration::from_millis(700);
/// Longest id of a model or a voice.
const MAX_ID_CHARS: usize = 200;

fn locked<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the choices keep between calls.
#[derive(Default)]
pub struct Desk {
    store: Store,
    project: Project,
    changed: OptionsChanged,
    speech: Mutex<Speech>,
    host: tokio::sync::Mutex<Option<(Instant, Vec<HostVoice>)>>,
    /// One writer of the settings at a time: they are read, changed and set.
    writing: tokio::sync::Mutex<()>,
    /// One decision at a time: what is on its way is looked at, stopped,
    /// replaced and applied as one.
    deciding: tokio::sync::Mutex<()>,
    on_the_way: Mutex<HashMap<Side, OnTheWay>>,
    manners: Mutex<Manners>,
    /// Who brings a model, when it is not the engine.
    carrier: Option<Carrier>,
    /// The yes to live words that a service charges for, as it was given on
    /// Voice's own screens.
    yes: Mutex<Option<String>>,
    /// Names of the voices listed, for the one that is chosen by its id.
    names: Mutex<HashMap<(String, String), String>>,
    /// The last messages that were summarized.
    pub(super) summaries: Summaries,
    /// Which models are told the country to read with.
    pub(super) told: router::Told,
}

/// What calls said of how messages are read, in the order in which they came:
/// one that takes longer, or waits for a download, gives way to a later one.
#[derive(Default)]
struct Manners {
    /// How many calls came.
    came: u64,
    said: VecDeque<(u64, Manner)>,
}

const MANNERS_KEPT: usize = 64;

impl Manners {
    fn turn(&mut self) -> u64 {
        self.came += 1;
        self.came
    }

    /// `manner` without what a call after `turn` said something of.
    fn still(&self, turn: u64, manner: &Manner) -> Manner {
        let mut manner = manner.clone();
        for (_, later) in self.said.iter().filter(|(at, _)| *at > turn) {
            manner.give_way(later);
        }
        manner
    }

    fn keep(&mut self, turn: u64, manner: Manner) {
        if manner.is_empty() {
            return;
        }
        if self.said.len() >= MANNERS_KEPT {
            self.said.pop_front();
        }
        self.said.push_back((turn, manner));
    }
}

/// The workers that serve speech, as the list that began last read them.
#[derive(Default)]
struct Speech {
    /// How many lists began.
    begun: u64,
    /// Their connections to the engine.
    connections: HashSet<String>,
    /// One was added and is not here: whoever comes now may be it.
    awaited: bool,
}

/// Brings the files of a model into the folder of the models.
pub type Carrier =
    Arc<dyn Fn(&'static ModelSpec) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

struct OnTheWay {
    /// What it becomes when it is here: the last wish for it.
    decision: Decision,
    coming: Vec<&'static ModelSpec>,
    total: u64,
    received: Arc<AtomicU64>,
    task: Option<AbortHandle>,
}

impl Desk {
    pub fn with_store(store: Store) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }

    /// Somebody came to the engine. It does not say who, so whoever draws the
    /// list hears of it only while a speech worker is awaited.
    pub(super) fn came(&self) {
        self.told.forget();
        if locked(&self.speech).awaited {
            self.changed.tell();
        }
    }

    /// Without Compose the list would say that whoever left is to be added, so
    /// a restart passes in silence.
    pub(super) fn left(&self, connection: &str) {
        self.told.forget();
        let mut speech = locked(&self.speech);
        if self.project.is_known() && speech.connections.contains(connection) {
            speech.awaited = true;
            self.changed.tell();
        }
    }

    pub fn with_project(self, project: Project) -> Self {
        Self { project, ..self }
    }

    pub fn with_carrier(self, carrier: Carrier) -> Self {
        Self {
            carrier: Some(carrier),
            ..self
        }
    }

    /// `true`: the same option is on its way with all that `decision` needs,
    /// so it is one download, and this is what it becomes at the end.
    fn join(&self, decision: &Decision, needed: &[&'static ModelSpec]) -> bool {
        let mut on_the_way = locked(&self.on_the_way);
        let Some(it) = on_the_way.get_mut(&decision.side) else {
            return false;
        };
        let comes = |spec: &&ModelSpec| it.coming.iter().any(|coming| coming.id == spec.id);
        let same = it.decision.choice.id == decision.choice.id && needed.iter().all(comes);
        if same {
            it.decision = decision.clone();
        }
        same
    }

    fn getting(&self, side: Side) -> Option<Getting> {
        locked(&self.on_the_way).get(&side).map(|it| Getting {
            option: it.decision.choice.id.clone(),
            received_bytes: it.received.load(Ordering::Relaxed).min(it.total),
            total_bytes: it.total,
        })
    }

    pub(super) fn remember(&self, provider: &str, voices: &[router::RouterVoice]) {
        let mut names = locked(&self.names);
        for voice in voices {
            names.insert((provider.into(), voice.id.clone()), voice.name.clone());
        }
    }

    pub(super) async fn host_voices(&self) -> Vec<HostVoice> {
        let mut seen = self.host.lock().await;
        if let Some((at, voices)) = seen.as_ref()
            && at.elapsed() < HOST_VOICES_FRESH
        {
            return voices.clone();
        }
        let voices = match tts::host_command() {
            Some(command) => host_voices::list(&command).await,
            None => Vec::new(),
        };
        *seen = (!voices.is_empty()).then(|| (Instant::now(), voices.clone()));
        voices
    }
}

async fn in_time<T: Default>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(LOOK, work).await.unwrap_or_default()
}

/// On the heap: it asks a dozen places at once, and whoever awaits it would
/// carry all of that on the stack, twice.
pub(super) fn facts<'a>(state: &'a AppState, cfg: &'a WorkerConfig) -> BoxFuture<'a, Facts> {
    Box::pin(look(state, cfg))
}

async fn look(state: &AppState, cfg: &WorkerConfig) -> Facts {
    let iii = &state.iii;
    // One that comes while this looks may be missed here, so it is told.
    let turn = {
        let mut speech = locked(&state.desk.speech);
        speech.awaited = true;
        speech.begun += 1;
        speech.begun
    };
    let dir = cfg.models_path();
    let faster = async {
        let mut faster = HashMap::new();
        for spec in models::catalog() {
            if spec.kind == ModelKind::OfflineNemoTransducer
                && let Some(bytes) = state.engine.accelerator_bytes(spec, &spec.dir(&dir)).await
            {
                faster.insert(spec.id, bytes);
            }
        }
        faster
    };
    let speech = async |modality| in_time(async { router::models(iii, modality).await.ok() }).await;
    let pinned = tokio::time::timeout(LOOK, cleanup::setting(iii, cfg));
    let (listed, functions, listens, reads, workers, store, host_voices, faster, in_memory, pinned) = tokio::join!(
        in_time(router::providers(iii)),
        in_time(router::speech_functions(iii)),
        speech("stt"),
        speech("tts"),
        in_time(compose::workers(iii)),
        state.desk.store.speech_providers(),
        state.desk.host_voices(),
        faster,
        in_time(state.engine.in_memory()),
        pinned,
    );
    let tidies = async {
        let pinned = pinned.map_err(|_| cleanup::UNSAID)??;
        pinned.ready(iii, listed.as_deref()).await
    };
    let summarizes = summarizes(state, cfg, listed.as_deref());
    let accents = in_time(accents(
        iii,
        &functions,
        reads.as_deref().unwrap_or_default(),
    ));
    let (tidies, summarizes, accents) = tokio::join!(
        tokio::time::timeout(LOOK, tidies),
        in_time(summarizes),
        accents
    );
    let (tidies, tidier_problem) = match tidies.unwrap_or_else(|_| Err(cleanup::UNSAID.into())) {
        Ok(who) => (Some(who), None),
        Err(why) => (None, Some(crate::problem::told(&why).0)),
    };
    let whisper = cfg.stt.whisper_cpp.clone();
    let custom_whisper = tokio::task::spawn_blocking(move || {
        whisper_cpp::custom_model_size(whisper.model.trim()).is_ok()
    });
    let known = listed.iter().flatten();
    let mut facts = Facts {
        listed: known.map(|it| (it.id.clone(), it.configured)).collect(),
        added: Added::default(),
        installed: models::catalog()
            .iter()
            .filter(|spec| spec.is_installed(&dir))
            .map(|spec| spec.id)
            .collect(),
        faster,
        in_memory,
        free_memory: memory::free(),
        whisper: whisper_cpp::runs(cfg),
        custom_whisper: custom_whisper.await.unwrap_or_default(),
        router: listed.is_some(),
        providers: providers(listed.unwrap_or_default(), &functions),
        store,
        workers: workers.iter().map(|(_, name)| name.clone()).collect(),
        listens: listens.unwrap_or_default(),
        reads: reads.unwrap_or_default(),
        chats: None,
        tidies,
        tidier_problem,
        summarizes,
        accents,
        host: tts::host_command().is_some(),
        host_voices,
        piper: which::which(&cfg.tts.piper.command).is_ok(),
    };
    let speech = workers.iter().filter(|(_, name)| {
        let mut providers = facts.providers.iter();
        name == "llm-router" || providers.any(|it| *name == format!("provider-{}", it.id))
    });
    let project = &state.desk.project;
    project.saw(speech.clone().map(|(_, name)| name));
    let connections = speech.map(|(connection, _)| connection.clone()).collect();
    let mut missing = facts.missing(cfg);
    if !missing.is_empty() {
        facts.added = project.look(iii).await;
    }
    // No option waits for what a provider brings along.
    missing.retain(|worker| worker == "llm-router" || worker.starts_with("provider-"));
    let mut speech = locked(&state.desk.speech);
    // One that ends late knows less than the one that began after it.
    if speech.begun == turn {
        speech.connections = connections;
        speech.awaited = missing.iter().any(|worker| facts.added.has(worker));
    }
    drop(speech);
    let emitter = state.emitter.clone();
    project.follow(iii, &missing, &facts.added, move || {
        let emitter = emitter.clone();
        tokio::spawn(async move { say_options(&emitter).await });
    });
    facts
}

/// What each provider that knows countries says of them and of its models.
async fn accents(
    iii: &IIIClient,
    functions: &[(String, String)],
    models: &[router::RouterSpeechModel],
) -> HashMap<String, router::Accents> {
    let able = functions.iter().filter(|(_, name)| name == "accents");
    let asked = able.map(|(provider, _)| async move {
        let own = models.iter().filter(|model| model.provider == *provider);
        let own: Vec<String> = own
            .map(|model| choices::bare(provider, &model.id).to_string())
            .collect();
        let known = router::accents(iii, provider, &own).await?;
        Some((provider.clone(), known))
    });
    let known = futures::future::join_all(asked).await;
    known.into_iter().flatten().collect()
}

/// Whoever serves a speech function on the engine, with what the router says
/// of it.
fn providers(listed: Vec<router::RouterProvider>, functions: &[(String, String)]) -> Vec<Provider> {
    let mut ids: Vec<&String> = functions.iter().map(|(id, _)| id).collect();
    ids.dedup();
    ids.into_iter()
        .map(|id| {
            let serves = |name: &str| functions.iter().any(|(p, f)| p == id && f == name);
            let known = listed.iter().find(|provider| provider.id == *id);
            let known = known.cloned().unwrap_or_default();
            Provider {
                id: id.clone(),
                registered: !known.id.is_empty(),
                local: known.is_local(),
                name: known.display_name,
                configured: known.configured,
                key_name: known.credential_env_var,
                icon_svg: known.icon_svg,
                listens: serves("transcribe"),
                reads: serves("speak"),
                lists_voices: serves("voices"),
                listens_live: serves("transcribe_live"),
            }
        })
        .filter(|provider| provider.listens || provider.reads)
        .collect()
}

pub(super) fn side_of(
    cfg: &WorkerConfig,
    facts: &Facts,
    side: Side,
    language: Option<&str>,
) -> SideChoices {
    match side {
        Side::Listening => choices::listening(cfg, facts, language),
        Side::Reading => choices::reading(cfg, facts, language),
    }
}

fn report(state: &AppState, cfg: &WorkerConfig, facts: &Facts, side: Side) -> SideChoices {
    SideChoices {
        getting: state.desk.getting(side),
        ..side_of(cfg, facts, side, None)
    }
}

fn memory_of(cfg: &WorkerConfig, facts: &Facts) -> MemoryReport {
    let named = |id: &String| Named {
        id: id.clone(),
        name: models::find(id).map_or_else(|| id.clone(), |spec| spec.name.to_string()),
    };
    MemoryReport {
        unload_after_minutes: cfg.unload_after_minutes,
        loaded: facts.in_memory.iter().map(named).collect(),
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// BCP-47 tag of the language spoken: adds speaks_language to each option,
    /// and offers the voice of Piper that reads it.
    #[serde(default)]
    pub language: Option<String>,
}

pub type ListResponse = choices::Choices;

pub async fn list(state: &AppState, req: ListRequest) -> Result<ListResponse, String> {
    let language = language_choice::tag(req.language.as_deref())?;
    let cfg = state.cfg.read().await.clone();
    let facts = facts(state, &cfg).await;
    let side = |side| SideChoices {
        getting: state.desk.getting(side),
        ..side_of(&cfg, &facts, side, language.as_deref())
    };
    Ok(choices::Choices {
        listening: side(Side::Listening),
        reading: side(Side::Reading),
        memory: memory_of(&cfg, &facts),
    })
}

/// What an app put on the engine from Voice's screens.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddedNow {
    /// The worker compose::add just brought.
    #[serde(default)]
    pub worker: Option<String>,
    /// The name of the secret just kept, never the key.
    #[serde(default)]
    pub key_name: Option<String>,
}

// No `deny_unknown_fields`: the engine adds `_caller_worker_id` to a call.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// Which of the two choices.
    #[serde(default, rename = "for")]
    pub side: Option<Side>,
    /// The id of an option of voice::choices::list.
    #[serde(default)]
    pub option: Option<String>,
    /// One of the option's models; the one it has, or the service's best, when
    /// omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Reading: the id of a voice; empty for the option's own.
    #[serde(default)]
    pub voice: Option<String>,
    /// Listening: words shown as they are said. Off with a service and on with
    /// the engine when omitted.
    #[serde(default)]
    pub live_words: Option<bool>,
    /// The source of the live words, one of the option's live_from; the
    /// engine's when omitted. A service's own is charged for: `charges` says
    /// it, to be read before.
    #[serde(default)]
    pub live_words_from: Option<String>,
    /// Only for the option `address`: a server that speaks as OpenAI's does.
    #[serde(default)]
    pub address: Option<String>,
    /// Only for `address`: secret://NAME, env://NAME or empty. Never a key.
    #[serde(default)]
    pub key_ref: Option<String>,
    /// With `for: reading`, beside an option or without one: the countries to
    /// read with, as `pt-BR`, one for each language at most, in place of those
    /// that were chosen; `[]` for none.
    #[serde(default)]
    pub accents: Option<Vec<String>>,
    /// With `for: reading`, beside an option or without one: the chat model
    /// that shortens a message before it is read. What is left out stays.
    #[serde(default)]
    pub summary: Option<SummaryWish>,
    /// The person's yes to the size of what the option still needs.
    #[serde(default)]
    pub download: Option<bool>,
    /// With `download: true`, that size, as `78 MB`: the refusal of the same
    /// call without a download says it. Everybody but the person's own screens
    /// says it, and another size is refused.
    #[serde(default)]
    pub size: Option<String>,
    /// Alone: minutes without use after which models leave memory; 0 keeps
    /// them.
    #[serde(default)]
    pub unload_after_minutes: Option<u64>,
    /// Alone: what was just put on the engine from Voice's screens, which
    /// voice::choices::remove may take out again.
    #[serde(default)]
    pub added: Option<AddedNow>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct SetResponse {
    /// `false`: its download began, and it takes its place by itself at the
    /// end.
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listening: Option<SideChoices>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<SideChoices>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryReport>,
}

impl SetResponse {
    fn of(side: Side, applied: bool, choices: SideChoices) -> Self {
        let mut answer = Self {
            applied,
            ..Self::default()
        };
        match side {
            Side::Listening => answer.listening = Some(choices),
            Side::Reading => answer.reading = Some(choices),
        }
        answer
    }
}

/// Change the settings: as they are written, `${NAME}` included, and nothing
/// but what `change` touches.
async fn write(
    state: &AppState,
    change: impl FnOnce(&mut Value, &WorkerConfig),
) -> Result<Arc<WorkerConfig>, String> {
    let _alone = state.desk.writing.lock().await;
    let mut stored = configuration::stored(&state.iii).await?;
    let cfg = state.cfg.read().await.clone();
    let before = stored["stt"]["live_words_from"].clone();
    change(&mut stored, &cfg);
    let yes = &stored["stt"]["live_words_from"];
    if *yes != before {
        *locked(&state.desk.yes) = yes.as_str().map(str::to_string);
    }
    configuration::store(&state.iii, stored).await?;
    configuration::reload(&state.iii, &state.cfg).await
}

/// The settings were read: when the worker `begins`, or another screen changed
/// them. A yes to what a service charges for live words holds while that
/// service listens and live words are on. Turned off, or with another in its
/// place, it is over, and only Voice's own choice gives a new one: a settings
/// form or the router's page may bring the service back, or an old copy of the
/// settings the yes itself, and nobody was asked there.
pub async fn look_at_the_yes(state: &AppState, begins: bool) -> Result<(), String> {
    let is_old = |cfg: &WorkerConfig| {
        let from = cfg.stt.live_words_from.trim();
        let yes = locked(&state.desk.yes);
        cfg.has_an_old_yes() || !from.is_empty() && yes.as_deref() != Some(from)
    };
    if begins {
        let cfg = state.cfg.read().await;
        let from = cfg.live_service().map(|_| cfg.stt.live_words_from.trim());
        *locked(&state.desk.yes) = from.map(str::to_string);
    }
    if !is_old(&*state.cfg.read().await) {
        return Ok(());
    }
    // A choice that is being made is waited for, and looked at again.
    write(state, |stored, cfg| {
        if is_old(cfg) {
            choices::forget_the_yes(stored);
        }
    })
    .await
    .map(|_| ())
}

fn plain_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_.-".contains(&b);
    (1..=128).contains(&name.len()) && name.bytes().all(plain)
}

fn checked_id(field: &str, id: Option<String>) -> Result<Option<String>, String> {
    let id = id.map(|id| id.trim().to_string());
    match &id {
        // `${NAME}` would be read as the variable of the engine.
        Some(id)
            if id.chars().count() > MAX_ID_CHARS
                || id.contains(char::is_control)
                || id.contains("${") =>
        {
            Err(format!("`{field}` is not an id"))
        }
        _ => Ok(id),
    }
}

pub async fn set(state: &AppState, mut req: SetRequest) -> Result<SetResponse, String> {
    let turn = locked(&state.desk.manners).turn();
    let manner = Manner::checked(req.accents.take(), req.summary.take())?;
    if !manner.is_empty() && req.side != Some(Side::Reading) {
        return Err("`accents` and `summary` go with `for: reading`".into());
    }
    let (side, option) = match (req.side, req.option.as_deref()) {
        (Some(side), Some(option)) => (side, option),
        (None, None) => return set_alone(state, req).await,
        (Some(_), None) if !manner.is_empty() => return set_manner(state, req, manner, turn).await,
        _ => return Err("`for` and `option` go together".into()),
    };
    let cfg = state.cfg.read().await.clone();
    let pick = Pick::parse(option.trim()).ok_or(NOT_AN_OPTION)?;
    let mut wish = Wish {
        model: checked_id("model", req.model)?.filter(|model| !model.is_empty()),
        voice: None,
        live_words: req.live_words,
        live_by_service: false,
        address: None,
        key_ref: None,
        manner,
    };
    let voice = checked_id("voice", req.voice)?;
    if pick == Pick::Address {
        wish.address = req.address.as_deref().map(address::checked).transpose()?;
        wish.key_ref = req
            .key_ref
            .as_deref()
            .map(address::checked_ref)
            .transpose()?;
    } else if req.address.is_some() || req.key_ref.is_some() {
        return Err("`address` and `key_ref` are only for the option `address`".into());
    }

    let mut facts = facts(state, &cfg).await;
    let choice = choices::option(&cfg, &facts, side, &pick).ok_or(NOT_AN_OPTION)?;
    if let Some(problem) = choices::refusal(&facts, side, &choice) {
        return Err(problem.into());
    }
    let live_from = req.live_words_from.as_deref().map(str::trim);
    if let Some(from) = live_from.filter(|from| !from.is_empty() && !from.starts_with("engine:")) {
        if !choice.live_from.iter().any(|source| source == from) {
            return Err("`live_words_from` must be one of the option's live_from".into());
        }
        wish.live_by_service = true;
    }
    if pick == Pick::Address {
        let new = wish.address.as_ref();
        if choice.address.is_none() && new.is_none() {
            return Err("`address` is needed: https://…/v1".into());
        }
        let moves = |to: &String| choice.address.is_none() || !Server::of(&cfg, side).is_at(to);
        if new.is_some_and(moves) && wish.model.is_none() {
            return Err("`model` is needed with a new address".into());
        }
    }
    if let Some(id) = voice {
        wish.voice = Some(named_voice(state, &facts, &pick, &wish, &choice, id).await?);
    }

    // What must come first, with the size on the screen.
    let model = choices::model_of(&cfg, side, &pick, &wish);
    let live = (side == Side::Listening && wish.live_words == Some(true))
        .then(|| choices::live_model(&cfg))
        .flatten()
        .filter(|_| choice.kind != choices::Kind::Off && !wish.live_by_service);
    let mut coming: Vec<&'static ModelSpec> = Vec::new();
    let mut total = 0;
    for spec in model.into_iter().chain(live) {
        let parts = choices::parts(&facts, spec);
        if parts.is_empty() || coming.iter().any(|it| it.id == spec.id) {
            continue;
        }
        // On disk already, and faster with the rest: only with a yes.
        if facts.installed.contains(spec.id) && req.download != Some(true) {
            continue;
        }
        total += parts.iter().map(|part| part.size_bytes).sum::<u64>();
        coming.push(spec);
    }
    if let Some(first) = coming.first()
        && req.download != Some(true)
    {
        return Err(choices::needs_yes(side, first, total).into());
    }
    if let Some(first) = coming.first()
        && !screens::is_calling(&state.iii).await
    {
        screens::size_was_said(req.size.as_deref(), first, total, None)?;
    }

    let works_now = model.is_none_or(|spec| facts.installed.contains(spec.id))
        && live.is_none_or(|spec| facts.installed.contains(spec.id));
    let _deciding = state.desk.deciding.lock().await;
    let decision = Decision {
        side,
        pick,
        choice,
        wish,
        turn,
        made_over: match coming.is_empty() {
            true => None,
            false => configuration::stored(&state.iii).await.ok(),
        },
    };
    let comes_already = !coming.is_empty() && state.desk.join(&decision, &coming);
    if !comes_already {
        stop_download(state, side).await;
    }
    if works_now {
        let cfg = decision.apply(state).await?;
        if decision.wish.manner.summary.model.is_some() {
            facts.summarizes = summarizes(state, &cfg, None).await;
        }
        if !coming.is_empty() && !comes_already {
            decision.bring(state, coming, total);
        }
        facts.in_memory = in_time(state.engine.in_memory()).await;
        return Ok(SetResponse::of(
            side,
            true,
            report(state, &cfg, &facts, side),
        ));
    }
    if !comes_already {
        decision.bring(state, coming, total);
    }
    Ok(SetResponse::of(
        side,
        false,
        report(state, &cfg, &facts, side),
    ))
}

/// How messages are read, and whoever reads them stays.
async fn set_manner(
    state: &AppState,
    req: SetRequest,
    manner: Manner,
    turn: u64,
) -> Result<SetResponse, String> {
    if req.model.is_some() || req.voice.is_some() {
        return Err("`model` and `voice` need the `option` they are of".into());
    }
    // A choice whose download ends now is kept first, and this after it.
    let _deciding = state.desk.deciding.lock().await;
    let manner = locked(&state.desk.manners).still(turn, &manner);
    let cfg = write(state, |stored, _| manner.put(stored)).await?;
    locked(&state.desk.manners).keep(turn, manner);
    // The other screens show it too.
    say_options(&state.emitter).await;
    let facts = facts(state, &cfg).await;
    let choices = report(state, &cfg, &facts, Side::Reading);
    Ok(SetResponse::of(Side::Reading, true, choices))
}

/// Who summarizes with `cfg`, among the providers that are `listed` or, without
/// a list, that the router has now.
async fn summarizes(
    state: &AppState,
    cfg: &WorkerConfig,
    listed: Option<&[router::RouterProvider]>,
) -> Option<Tidier> {
    let pinned = cfg.tts.summary.model.trim();
    if pinned.is_empty() {
        return None;
    }
    let iii = &state.iii;
    match listed {
        Some(listed) => Tidier::among(iii, listed, pinned).await,
        None => {
            let listed = in_time(router::providers(iii)).await.unwrap_or_default();
            Tidier::among(iii, &listed, pinned).await
        }
    }
}

const NOT_AN_OPTION: &str = "`option` is not one of voice::choices::list";

async fn set_alone(state: &AppState, req: SetRequest) -> Result<SetResponse, String> {
    if let Some(minutes) = req.unload_after_minutes {
        if minutes > MAX_UNLOAD_MINUTES {
            return Err(format!(
                "`unload_after_minutes` must be between 0 and {MAX_UNLOAD_MINUTES}"
            ));
        }
        let cfg = write(state, |stored, _| {
            choices::put_root(stored, "unload_after_minutes", json!(minutes));
        })
        .await?;
        let facts = Facts {
            in_memory: in_time(state.engine.in_memory()).await,
            ..Facts::default()
        };
        return Ok(SetResponse {
            applied: true,
            memory: Some(memory_of(&cfg, &facts)),
            ..SetResponse::default()
        });
    }
    let Some(added) = req.added else {
        return Err("name `for` and `option`, or `unload_after_minutes`, or `added`".into());
    };
    let names = [added.worker.as_deref(), added.key_name.as_deref()];
    if names.iter().flatten().count() == 0 || !names.iter().flatten().all(|name| plain_name(name)) {
        return Err("`added` takes the name of a worker, of a secret, or both".into());
    }
    write(state, |stored, _| {
        for (list, name) in ["workers", "keys"].into_iter().zip(names) {
            if let Some(name) = name {
                choices::note_added(stored, list, name);
            }
        }
    })
    .await?;
    Ok(SetResponse {
        applied: true,
        ..SetResponse::default()
    })
}

/// The voice `id` with the name to keep beside it.
async fn named_voice(
    state: &AppState,
    facts: &Facts,
    pick: &Pick,
    wish: &Wish,
    choice: &Choice,
    id: String,
) -> Result<Named, String> {
    let same = choice.voice.as_ref().filter(|voice| voice.id == id);
    if let Some(voice) = same {
        return Ok(voice.clone());
    }
    let name = match pick {
        Pick::Engine(what) if what == choices::PIPER => {
            let spec = models::find(&id).filter(|spec| spec.kind == ModelKind::PiperOnnx);
            Some(spec.ok_or("`voice` is not a Piper voice")?.name.to_string())
        }
        Pick::Engine(_) => facts
            .host_voices
            .iter()
            .find(|voice| voice.id == id)
            .map(|voice| voice.name.clone()),
        Pick::Service(provider) if !id.is_empty() && choice.voices == Some(Voices::List) => {
            let key = (provider.clone(), id.clone());
            let listed = locked(&state.desk.names).get(&key).cloned();
            match listed {
                Some(name) => Some(name),
                None => {
                    let model = wish.model.as_deref().or(choice.model.as_deref());
                    let voices = router::voices(&state.iii, provider, model, None);
                    let voices = in_time(async { voices.await.unwrap_or_default().0 }).await;
                    state.desk.remember(provider, &voices);
                    locked(&state.desk.names).get(&key).cloned()
                }
            }
        }
        _ => None,
    };
    // Without a name the screens show the id: it was typed.
    let name = name.unwrap_or_else(|| id.clone());
    Ok(Named { id, name })
}

/// A choice with all it needs, or whose needs are on their way.
#[derive(Clone)]
struct Decision {
    side: Side,
    pick: Pick,
    choice: Choice,
    wish: Wish,
    /// Of its call, among those of [`Manners`].
    turn: u64,
    /// The raw settings when it began to wait for a download.
    made_over: Option<Value>,
}

impl Decision {
    async fn apply(&self, state: &AppState) -> Result<Arc<WorkerConfig>, String> {
        let mut wish = self.wish.clone();
        wish.manner = locked(&state.desk.manners).still(self.turn, &wish.manner);
        let cfg = write(state, |stored, cfg| {
            // What the settings page changed while it waited was said later.
            if let Some(before) = &self.made_over {
                wish.manner.give_way(&Manner::changed(before, stored));
            }
            choices::apply(stored, cfg, self.side, &self.pick, &self.choice, &wish);
        })
        .await?;
        locked(&state.desk.manners).keep(self.turn, wish.manner);
        // What the one before kept in memory has no use now.
        state.engine.unload_idle(Duration::ZERO).await;
        self.tell(state, ChoiceState::Chosen, None).await;
        Ok(cfg)
    }

    async fn tell(&self, state: &AppState, state_now: ChoiceState, problem: Option<Problem>) {
        let event = ChoiceEvent {
            side: Some(self.side),
            option: Some(self.choice.id.clone()),
            state: state_now,
            received_bytes: None,
            total_bytes: None,
            problem,
            timestamp_ms: now_ms(),
        };
        state.emitter.emit(EventKind::Choice, &event).await;
    }

    /// Bring `coming`, then make the choice, whether anybody still looks or
    /// not.
    fn bring(self, state: &AppState, coming: Vec<&'static ModelSpec>, total: u64) {
        let received = Arc::new(AtomicU64::new(0));
        let progress = self.progress(state, total, received.clone());
        let mut on_the_way = locked(&state.desk.on_the_way);
        on_the_way.insert(
            self.side,
            OnTheWay {
                decision: self.clone(),
                coming: coming.clone(),
                total,
                received: received.clone(),
                task: None,
            },
        );
        let state = state.clone();
        let side = self.side;
        let desk = state.desk.clone();
        let task = tokio::spawn(async move {
            let dir = state.cfg.read().await.models_path();
            let mut outcome = Ok(());
            for spec in coming {
                let brought = match &desk.carrier {
                    Some(carrier) => carrier(spec).await,
                    None => {
                        let brought = state.engine.install(spec, &dir, &progress).await;
                        brought.map(|_| ())
                    }
                };
                if let Err(error) = brought {
                    tracing::warn!(model = spec.id, %error, "the model of a choice did not come");
                    outcome = Err(download_failed(side));
                    break;
                }
            }
            // From here on it is too late to cancel.
            let _deciding = desk.deciding.lock().await;
            let decision = {
                let mut on_the_way = locked(&desk.on_the_way);
                let it = on_the_way.remove(&side);
                match it {
                    Some(it) if Arc::ptr_eq(&it.received, &received) => it.decision,
                    // Another took its place.
                    other => {
                        on_the_way.extend(other.map(|it| (side, it)));
                        return;
                    }
                }
            };
            let outcome = match outcome {
                Ok(()) => decision.apply(&state).await.map(|_| ()).map_err(|error| {
                    tracing::warn!(%error, "a choice could not be kept");
                    not_kept(side)
                }),
                Err(problem) => Err(problem),
            };
            if let Err(problem) = outcome {
                let failed = ChoiceState::Failed;
                decision.tell(&state, failed, Some(problem)).await;
            }
        });
        if let Some(it) = on_the_way.get_mut(&side) {
            it.task = Some(task.abort_handle());
        }
    }

    /// One number for all the files, and the progress of each as before.
    fn progress(&self, state: &AppState, total: u64, received: Arc<AtomicU64>) -> ProgressSink {
        let models = catalog::progress_sink(state);
        let emitter = state.emitter.clone();
        let files: Mutex<HashMap<(String, String), u64>> = Mutex::default();
        let told: Mutex<Option<Instant>> = Mutex::default();
        let (side, option) = (self.side, self.choice.id.clone());
        Arc::new(move |progress: Progress| {
            let so_far = {
                let mut files = locked(&files);
                let file = (progress.id.clone(), progress.file.clone());
                files.insert(file, progress.received_bytes);
                files.values().sum::<u64>().min(total)
            };
            received.store(so_far, Ordering::Relaxed);
            models(progress);
            {
                let mut told = locked(&told);
                if told.is_some_and(|at| at.elapsed() < GETTING_EVERY) {
                    return;
                }
                *told = Some(Instant::now());
            }
            let event = ChoiceEvent {
                side: Some(side),
                option: Some(option.clone()),
                state: ChoiceState::Getting,
                received_bytes: Some(so_far),
                total_bytes: Some(total),
                problem: None,
                timestamp_ms: now_ms(),
            };
            let emitter = emitter.clone();
            tokio::spawn(async move { emitter.emit(EventKind::Choice, &event).await });
        })
    }
}

fn download_failed(side: Side) -> Problem {
    Problem {
        side: Some(side),
        ..Problem::new(
            "download_failed",
            "The download did not finish. Check the engine's connection and its free space, then try again.",
            &[WayOut::Again, WayOut::Choose],
        )
    }
}

fn not_kept(side: Side) -> Problem {
    Problem {
        side: Some(side),
        ..Problem::new(
            "not_saved",
            "It is on the engine, and the choice could not be saved. Choose it again.",
            &[WayOut::Choose],
        )
    }
}

/// Stop what is on its way for `side`, and say so.
async fn stop_download(state: &AppState, side: Side) -> bool {
    let Some(stopped) = locked(&state.desk.on_the_way).remove(&side) else {
        return false;
    };
    if let Some(task) = stopped.task {
        task.abort();
    }
    let event = ChoiceEvent {
        side: Some(side),
        option: Some(stopped.decision.choice.id),
        state: ChoiceState::Cancelled,
        received_bytes: None,
        total_bytes: None,
        problem: None,
        timestamp_ms: now_ms(),
    };
    state.emitter.emit(EventKind::Choice, &event).await;
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CancelRequest {
    /// Whose download.
    #[serde(rename = "for")]
    pub side: Side,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelResponse {
    /// `false`: nothing was on its way.
    pub cancelled: bool,
}

pub async fn cancel(state: &AppState, req: CancelRequest) -> Result<CancelResponse, String> {
    Ok(CancelResponse {
        cancelled: stop_download(state, req.side).await,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckRequest {
    #[serde(rename = "for")]
    pub side: Side,
    /// A service of voice::choices::list, or `address`.
    pub option: String,
    /// Settle what a free request cannot, with the smallest real one: it uses
    /// the account, as `proof` says.
    #[serde(default)]
    pub spend: Option<bool>,
    /// Try an address before it is chosen.
    #[serde(default)]
    pub address: Option<String>,
    /// The key to try it with: secret://NAME or env://NAME, never a key.
    #[serde(default)]
    pub key_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Yes,
    No,
    Unknown,
}

/// One thing a key may or may not do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    pub id: String,
    pub name: String,
    pub state: CheckState,
    pub says: String,
    /// On `no`: how to give the key that permission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// On `unknown`: what `spend: true` would use to settle it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Credits {
    pub left: u64,
    pub limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

/// A short sound to play.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Sound {
    pub audio_base64: String,
    pub mime: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResponse {
    #[serde(default)]
    pub option: String,
    /// `false`: this service has no check, and `checks` is empty.
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<Credits>,
    /// The page of the service where keys are edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_url: Option<String>,
    /// With `spend`: what the key read aloud to prove that it may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<Sound>,
    /// `address`: the models of its list that look like it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<address::Models>,
}

pub async fn check(state: &AppState, req: CheckRequest) -> Result<CheckResponse, String> {
    let option = req.option.trim().to_string();
    match Pick::parse(&option) {
        Some(Pick::Address) => check_address(state, &req).await,
        Some(Pick::Service(provider)) => {
            wait_for_key(state, req.side, &provider).await?;
            let spend = req.spend.unwrap_or(false);
            let answer = router::check(&state.iii, req.side, &provider, spend).await?;
            let mut answer: CheckResponse = match answer {
                Some(answer) => serde_json::from_value(answer)
                    .map_err(|_| "the check of this service answered something else".to_string())?,
                None => CheckResponse::default(),
            };
            answer.option = option;
            Ok(answer)
        }
        _ => Err("`option` is not a service".into()),
    }
}

/// The router reads a key a moment after it was kept.
async fn wait_for_key(state: &AppState, side: Side, provider: &str) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let listed = in_time(router::providers(&state.iii)).await;
        let found = listed.iter().flatten().find(|it| it.id == provider);
        let fault = match found {
            Some(it) if it.configured => return Ok(()),
            Some(_) => Fault::KeyMissing,
            None => Fault::WorkerMissing,
        };
        if started.elapsed() >= KEY_WAIT {
            let mut service = crate::problem::Service::of(provider);
            if let Some(it) = found.filter(|it| !it.display_name.is_empty()) {
                service.name = it.display_name.clone();
            }
            return Err(Problem::service(side, service, fault).into());
        }
        tokio::time::sleep(KEY_POLL).await;
    }
}

/// `cfg` with an address and a key to try, not saved.
pub(super) fn with_address(
    cfg: &WorkerConfig,
    side: Side,
    address: Option<&str>,
    key_ref: Option<&str>,
) -> Result<WorkerConfig, String> {
    let mut cfg = cfg.clone();
    let address = address.map(address::checked).transpose()?;
    let key_ref = key_ref.map(address::checked_ref).transpose()?;
    let moves = |to: &String| !Server::of(&cfg, side).is_at(to);
    let moved = address.as_ref().is_some_and(moves);
    let key = key_ref.or(moved.then(String::new));
    let (base_url, api_key) = match side {
        Side::Listening => (&mut cfg.stt.openai.base_url, &mut cfg.stt.openai.api_key),
        Side::Reading => (&mut cfg.tts.openai.base_url, &mut cfg.tts.openai.api_key),
    };
    if let Some(address) = address {
        *base_url = address;
    }
    if let Some(key) = key {
        *api_key = key;
    }
    Ok(cfg)
}

async fn check_address(state: &AppState, req: &CheckRequest) -> Result<CheckResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let cfg = with_address(
        &cfg,
        req.side,
        req.address.as_deref(),
        req.key_ref.as_deref(),
    )?;
    let server = Server::of(&cfg, req.side);
    let key = address::key(&state.iii, &server).await?;
    let (look, models) = address::look(&server, &key).await?;
    let name = address::service(server.base_url).name;
    let (state, says, how) = match (look, key.is_empty()) {
        (Look::Yes, true) => (
            CheckState::Yes,
            format!("{name} answers without a key."),
            None,
        ),
        (Look::Yes, false) => (
            CheckState::Yes,
            format!("{name} answers with this key."),
            None,
        ),
        (Look::Refused, true) => (
            CheckState::No,
            format!("{name} asks for a key."),
            Some("Add the key of this server.".to_string()),
        ),
        (Look::Refused, false) => (
            CheckState::No,
            format!("{name} does not accept this key."),
            Some("Copy the key again from where this server keeps its keys.".to_string()),
        ),
        (Look::Unknown, _) => (
            CheckState::Unknown,
            format!(
                "{name} answered, and does not list its models. It will be tried when it is used."
            ),
            None,
        ),
        (Look::Offline, _) => {
            return Err(address::problem(&server, Fault::Offline).into());
        }
    };
    Ok(CheckResponse {
        option: address::ID.to_string(),
        supported: true,
        checks: vec![Check {
            id: "signs_in".into(),
            name: "Signs in".into(),
            state,
            says,
            how,
            proof: None,
        }],
        models,
        ..CheckResponse::default()
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveRequest {
    /// A service of voice::choices::list, or `address`.
    pub option: String,
    /// Make Voice let go of it. Without it, this only tells.
    #[serde(default)]
    pub apply: bool,
}

pub type RemoveResponse = Removal;

pub async fn remove(state: &AppState, req: RemoveRequest) -> Result<RemoveResponse, String> {
    let pick = Pick::parse(req.option.trim()).ok_or(NOT_AN_OPTION)?;
    let cfg = state.cfg.read().await.clone();
    let (mut facts, chats) = tokio::join!(
        facts(state, &cfg),
        in_time(async { router::models(&state.iii, "chat").await.ok() })
    );
    facts.chats = chats.map(|chats| chats.into_iter().map(|model| model.provider).collect());
    let mut removal = choices::removal(&cfg, &facts, &pick).ok_or("`option` is not a service")?;
    if !req.apply {
        return Ok(removal);
    }
    let _deciding = state.desk.deciding.lock().await;
    for side in [Side::Listening, Side::Reading] {
        let coming = state.desk.getting(side);
        if coming.is_some_and(|getting| getting.option == removal.option) {
            stop_download(state, side).await;
        }
    }
    write(state, |stored, _| choices::forget(stored, &pick, &removal)).await?;
    removal.applied = true;
    for side in removal.sides() {
        let event = ChoiceEvent {
            side: Some(side),
            option: Some(Pick::Off.id()),
            state: ChoiceState::Chosen,
            received_bytes: None,
            total_bytes: None,
            problem: None,
            timestamp_ms: now_ms(),
        };
        state.emitter.emit(EventKind::Choice, &event).await;
    }
    Ok(removal)
}

/// Says that there is something else to choose from, once things settle.
#[derive(Clone, Default)]
pub struct OptionsChanged(Arc<tokio::sync::Notify>);

impl OptionsChanged {
    pub fn tell(&self) {
        self.0.notify_one();
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ChangedEvent {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangedResponse {
    pub ok: bool,
}

/// Says that there is something else to choose from.
pub(super) async fn say_options(emitter: &Emitter) {
    let event = ChoiceEvent {
        side: None,
        option: None,
        state: ChoiceState::Options,
        received_bytes: None,
        total_bytes: None,
        problem: None,
        timestamp_ms: now_ms(),
    };
    emitter.emit(EventKind::Choice, &event).await;
}

/// A provider or the model chosen for texts can change the list.
/// The observers stay pending while there is no router.
pub fn watch(iii: &IIIClient, state: &AppState) -> OptionsChanged {
    let changed = state.desk.changed.clone();
    let (heard, emitter) = (changed.clone(), state.emitter.clone());
    tokio::spawn(async move {
        loop {
            heard.0.notified().await;
            tokio::time::sleep(SETTLE).await;
            say_options(&emitter).await;
        }
    });
    let told = changed.clone();
    iii.register_function(
        CHANGED_ID,
        RegisterFunction::new(move |_: ChangedEvent| {
            told.tell();
            Ok::<_, Error>(ChangedResponse { ok: true })
        })
        .description(
            "Internal: tell who draws the choices that there is something else to choose from.",
        )
        .metadata(json!({ "title": "Look at the speech services again" })),
    );
    for event in [
        "router::provider::on-changed",
        "router::models::on-changed",
        "router::on_config_changed",
        "router::on-ready",
    ] {
        iii.observe(
            Source::function(event).capture([Capture::Output]),
            CHANGED_ID,
        );
    }
    changed
}
