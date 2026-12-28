//! Who listens and who reads: what a person can choose, and what each choice
//! writes in the settings.
//!
//! Two choices, apart. Each is one of a service, a model on this engine, or
//! off. Everything here is worked out from [`Facts`] gathered before, so an
//! app draws one answer and composes no setting by itself.

use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::address::{self, Server};
use crate::cleanup::Tidier;
use crate::compose::{Added, Standing};
use crate::config::{SttBackend, TtsBackend, WorkerConfig};
use crate::host_voices::HostVoice;
use crate::language_choice::{
    closeness, listening_is_set, plan_among, voice_for, whisper_writes, with_region,
};
use crate::memory;
use crate::models::{self, ModelKind, ModelSpec};
use crate::problem::{Fault, Problem, Service, Side, WayOut, known};
use crate::router::{Accents, ModelTrait, RouterSpeechModel};
use crate::store::StoreWorker;
use crate::tts::{HOST_MISSING, PIPER_MISSING};

/// The live model alone, a small one for every language, an accurate one.
const ENGINE_LISTENS: [&str; 3] = [
    models::DEFAULT_MODEL,
    "whisper-base",
    "parakeet-tdt-0.6b-v3",
];
/// It tells languages apart, and is offered only to who chose it.
const DETECTOR: &str = "whisper-tiny";
/// A Whisper file of the person's own.
const CUSTOM: &str = "custom";
pub const HOST: &str = "host";
pub const PIPER: &str = "piper";
/// The part of a download that runs a model on the graphics card.
pub const GPU_PART: &str = "gpu";

/// One of the things to choose, by what its id means.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Pick {
    /// A provider of llm-router.
    Service(String),
    /// A server of the person's own.
    Address,
    /// A model or a program on the engine's machine.
    Engine(String),
    Off,
}

impl Pick {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "off" => Some(Pick::Off),
            address::ID => Some(Pick::Address),
            _ => {
                let (kind, rest) = id.split_once(':')?;
                let rest = Some(rest).filter(|rest| !rest.is_empty())?.to_string();
                match kind {
                    "service" => Some(Pick::Service(rest)),
                    "engine" => Some(Pick::Engine(rest)),
                    _ => None,
                }
            }
        }
    }

    pub fn id(&self) -> String {
        match self {
            Pick::Service(provider) => format!("service:{provider}"),
            Pick::Address => address::ID.to_string(),
            Pick::Engine(what) => format!("engine:{what}"),
            Pick::Off => "off".to_string(),
        }
    }
}

/// A speech provider that serves its functions on this engine.
#[derive(Debug, Clone, Default)]
pub struct Provider {
    pub id: String,
    /// What the router calls it; empty until it is registered there.
    pub name: String,
    pub registered: bool,
    /// It has its key, or needs none.
    pub configured: bool,
    /// It runs on the engine's machine.
    pub local: bool,
    pub key_name: Option<String>,
    pub icon_svg: Option<String>,
    pub listens: bool,
    pub reads: bool,
    pub lists_voices: bool,
    /// It writes words while they are said.
    pub listens_live: bool,
}

impl Removal {
    /// The sides that go off.
    pub fn sides(&self) -> Vec<Side> {
        let of = |going: &Going| match going {
            Going::Choice { sides, .. } => sides.clone(),
            _ => Vec::new(),
        };
        self.goes.iter().flat_map(of).collect()
    }
}

impl Provider {
    fn service(&self) -> Service {
        let mut service = Service::of(&self.id);
        if !self.name.is_empty() {
            service.name = self.name.clone();
        }
        service
    }
}

/// How the engine stands, read once for one answer.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Models whole on disk.
    pub installed: HashSet<&'static str>,
    /// Bytes this computer's graphics card still needs, by model.
    pub faster: HashMap<&'static str, u64>,
    pub in_memory: Vec<String>,
    pub free_memory: Option<u64>,
    /// Embedded Whisper runs on this processor, or an external one is set.
    pub whisper: bool,
    /// The Whisper file of the person's own is there.
    pub custom_whisper: bool,
    pub router: bool,
    pub providers: Vec<Provider>,
    /// Those of the registry.
    pub store: Vec<StoreWorker>,
    /// Names of the workers that run on the engine.
    pub workers: HashSet<String>,
    /// What Compose says of those that do not.
    pub added: Added,
    /// Providers the router knows, also while they do not run, and whether each
    /// has its key.
    pub listed: HashMap<String, bool>,
    pub listens: Vec<RouterSpeechModel>,
    pub reads: Vec<RouterSpeechModel>,
    /// Providers the Chat has models of. `None`: nobody could say.
    pub chats: Option<HashSet<String>>,
    /// The chat model that would tidy a dictation.
    pub tidies: Option<Tidier>,
    /// The one chosen to summarize a message before it is read.
    pub summarizes: Option<Tidier>,
    /// The countries that providers of reading know, by provider.
    pub accents: HashMap<String, Accents>,
    pub host: bool,
    pub host_voices: Vec<HostVoice>,
    pub piper: bool,
}

impl Facts {
    /// `worker` was added to the engine, whether it runs or not.
    fn has(&self, worker: &str) -> bool {
        self.workers.contains(worker) || self.added.has(worker)
    }

    /// `worker`, which does not do its part. `adds`: what is said of one that
    /// is not on the engine.
    fn worker(&self, worker: &str, name: &str, brings: Vec<String>, adds: String) -> Need {
        let standing = match self.workers.contains(worker) {
            true => Some(Standing::Coming),
            false => self.added.standing(worker),
        };
        let is = |at| (standing == Some(at)).then_some(true);
        Need::Worker {
            worker: worker.to_string(),
            name: name.to_string(),
            brings,
            installed: is(Standing::Coming),
            stopped: is(Standing::Stopped),
            says: match standing {
                Some(Standing::Coming) => format!("{name} is starting on the engine."),
                Some(Standing::Stopped) => {
                    format!("{name} stopped on the engine. Adding it again starts it.")
                }
                Some(Standing::Overdue) => {
                    format!("{name} does not answer on the engine. Adding it again may start it.")
                }
                _ => adds,
            },
        }
    }

    /// Workers that do not run and that the list would offer to add.
    pub fn missing(&self, cfg: &WorkerConfig) -> HashSet<String> {
        let runs = |id: &str| self.providers.iter().any(|provider| provider.id == id);
        let chosen = [chosen_listening(cfg, self), chosen_reading(cfg, self)];
        let chosen = chosen.into_iter().flatten().filter_map(|pick| match pick {
            Pick::Service(id) if !runs(&id) => Some(format!("provider-{id}")),
            _ => None,
        });
        let store = self.store.iter().filter(|worker| !runs(&worker.provider));
        let store = store.flat_map(|it| std::iter::once(&it.worker).chain(&it.brings));
        let router = (!self.router).then(|| "llm-router".to_string());
        chosen
            .chain(store.cloned())
            .chain(router)
            .filter(|worker| !self.workers.contains(worker))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Choices {
    /// Who writes what is said.
    pub listening: SideChoices,
    /// Who reads aloud.
    pub reading: SideChoices,
    pub memory: MemoryReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MemoryReport {
    /// Minutes without use after which models leave memory; 0: never.
    pub unload_after_minutes: u64,
    /// The models in memory now.
    pub loaded: Vec<Named>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// A model of a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ModelName {
    pub id: String,
    pub name: String,
    /// At most one `better` and one `faster` among the models of an option:
    /// a person picks between two words. Absent when the service does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#trait: Option<ModelTrait>,
    /// What it is for, in a few words, where this worker knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Reading, where a country can be chosen: who makes the accent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<AccentBy>,
}

/// Who makes the accent of a country.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccentBy {
    /// The model is told it, whatever the voice.
    Asked,
    /// Only the voice decides: one from there has it.
    Voice,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SideChoices {
    /// The `id` of an option; null: nobody chose yet, and nothing works by
    /// itself.
    pub chosen: Option<String>,
    /// The chosen one works now.
    pub ready: bool,
    /// In the order to draw them; the chosen one is always there.
    pub options: Vec<Choice>,
    /// A choice on its way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub getting: Option<Getting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_words: Option<LiveWords>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<Cleanup>,
    /// Reading: the countries chosen, as `pt-BR`, one for each language at
    /// most. Absent from a worker that keeps none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accents: Option<Vec<String>>,
    /// Reading: the chat model that shortens a message before it is read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
}

/// What voice::speech::summarize does with a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Summary {
    pub on: bool,
    /// As voice::choices::set takes it, `provider::model`. Absent: nobody was
    /// chosen, and messages are read as they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<TidiedBy>,
    /// Where the messages go, or that they go nowhere.
    pub says: String,
    /// The person's own, in place of `default_instructions`; empty: those.
    pub instructions: String,
    pub default_instructions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Getting {
    pub option: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
}

/// Words shown while they are said, before the sentence ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LiveWords {
    pub on: bool,
    /// The source in use, when on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub sources: Vec<LiveSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LiveSource {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub says: String,
    pub ready: bool,
    /// Empty: the service decides.
    pub languages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// What the service charges for, to be read before it is turned on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charges: Option<String>,
}

/// The pass that tidies a finished dictation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Cleanup {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Who tidies, also while it is off. Absent: there is no chat model, or
    /// nobody can tell whose it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<TidiedBy>,
    pub says: String,
}

/// The provider of the model that tidies a dictation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TidiedBy {
    /// What `agreed` of voice::dictation::stop and voice::cleanup takes.
    pub id: String,
    pub name: String,
    /// It runs on the engine's own machine: the text does not leave, and there
    /// is no yes to ask for.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Service,
    Engine,
    #[default]
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Light,
    Accurate,
}

/// Whether the voices of an option can be listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Voices {
    /// `voice::voices::list` lists them.
    List,
    /// The service does not list its voices: the person types an id.
    Type,
}

/// One option. Every sentence in it is made for the screen.
#[derive(Debug, Clone, PartialEq, Default, Serialize, JsonSchema)]
pub struct Choice {
    /// Opaque; what `voice::choices::set` takes.
    pub id: String,
    pub kind: Kind,
    /// Only a service: who it is, as `agreed` of voice::dictation::start,
    /// voice::transcribe, voice::speak and voice::call::start takes it and a
    /// `not_agreed` names it. `address:<host>` for `address`, and absent there
    /// while none is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub name: String,
    pub about: String,
    /// Nothing is missing.
    pub ready: bool,
    /// What is missing, in the order to do it.
    pub needs: Vec<Need>,
    /// Where the sound or the text goes; to be on the screen before a service
    /// is chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goes_to: Option<GoesTo>,
    /// Who publishes its worker, for a service that is not on this engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Publisher>,
    /// The provider's own mark.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    /// Only `address`: what is set now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Only `address`: the reference of its key, never a key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_ref: Option<String>,
    /// Only `address`: a key is kept for it. Without `key_ref` it is one of
    /// the settings, in clear or from a variable, which is not shown; it stays
    /// while voice::choices::set brings neither `key_ref` nor another address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_kept: Option<bool>,
    /// Only `address`: the id of the model is typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub types_model: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// While in use, on the processor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Only when the engine's computer has less free than it takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_note: Option<String>,
    /// It works, and would be faster with the program for this computer's
    /// graphics card: choosing it again with `download` brings it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faster: Option<Faster>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// The sources of live words it may have: the engine's, then its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub live_from: Vec<String>,
    /// Empty: the service decides.
    pub languages: Vec<String>,
    /// About the `language` of the request, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaks_language: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelName>,
    /// Reading: absent, the option's own default reads. Of Piper while another
    /// reads, the one for the `language` of the request, and the sizes are its
    /// own: name it in `set`, which keeps the configured one otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<Named>,
    /// Reading: absent, there is nothing to pick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voices: Option<Voices>,
    /// Reading: a country can be chosen, one of `countries`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub accents: bool,
    /// As `pt-BR`, those of one language together. Another one does nothing
    /// here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub countries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GoesTo {
    pub place: Place,
    pub name: String,
    pub says: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Service,
    Address,
    Engine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Publisher {
    pub worker: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Faster {
    pub size_bytes: u64,
    pub says: String,
}

/// Something to do before an option works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Need {
    /// A worker to add with `compose::add`, which brings what it needs.
    Worker {
        worker: String,
        name: String,
        /// Workers it brings that are not on the engine yet.
        brings: Vec<String>,
        /// It is on the engine and starts by itself: there is nothing to add.
        #[serde(skip_serializing_if = "Option::is_none")]
        installed: Option<bool>,
        /// It failed, or somebody stopped it: adding it again starts it.
        #[serde(skip_serializing_if = "Option::is_none")]
        stopped: Option<bool>,
        says: String,
    },
    /// A key, kept by the app where llm-router reads it.
    Key {
        provider: String,
        /// The name to keep it by; absent: it is set up where the provider is.
        #[serde(skip_serializing_if = "Option::is_none")]
        key_name: Option<String>,
        /// The page of the service where a key is made, when it is known.
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// What to switch on for the key there, by the names on that page.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        allow: Vec<String>,
        says: String,
    },
    /// The address of the person's own server.
    Address { says: String },
    /// A download, with a yes to its size.
    Download {
        size_bytes: u64,
        parts: Vec<Part>,
        says: String,
    },
    /// A program to install by hand on the engine's machine.
    Program { program: String, says: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Part {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
}

/// What is missing and nobody can wait for: the refusal of a choice.
pub fn refusal(facts: &Facts, side: Side, choice: &Choice) -> Option<Problem> {
    let mut service = match Pick::parse(&choice.id) {
        Some(Pick::Service(provider)) => Service::of(&provider),
        _ => Service {
            id: choice.id.clone(),
            name: choice.name.clone(),
            url: None,
        },
    };
    service.name = choice.name.clone();
    // The router knows it: it was taken out, or runs without Compose.
    let was_here = facts.listed.contains_key(&service.id);
    choice.needs.iter().find_map(|need| match need {
        Need::Worker {
            worker, installed, ..
        } => {
            let standing = match installed {
                Some(_) => Some(Standing::Coming),
                None => facts.added.standing(worker),
            };
            let standing = standing.filter(|at| *at != Standing::NeverAdded || !was_here);
            Some(Problem::not_here(side, Some(service.clone()), standing))
        }
        Need::Key { .. } => Some(Problem::service(side, service.clone(), Fault::KeyMissing)),
        Need::Program { says, .. } => Some(address::program_missing(side, says)),
        // The call brings the address, and the yes to a download.
        Need::Address { .. } | Need::Download { .. } => None,
    })
}

fn speaks(languages: &[&str], tag: Option<&str>) -> Option<bool> {
    tag.map(|tag| closeness(languages, tag) > 0)
}

fn strings(languages: &[&str]) -> Vec<String> {
    languages.iter().map(|tag| tag.to_string()).collect()
}

/// What still comes for `spec`: the model, the graphics card's program, both,
/// or nothing.
pub fn parts(facts: &Facts, spec: &ModelSpec) -> Vec<Part> {
    let mut parts = Vec::new();
    if !facts.installed.contains(spec.id) {
        parts.push(Part {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            size_bytes: spec.size_bytes(),
        });
    }
    if let Some(bytes) = facts.faster.get(spec.id) {
        parts.push(Part {
            id: GPU_PART.to_string(),
            name: "Faster on this computer's graphics card".to_string(),
            size_bytes: *bytes,
        });
    }
    parts
}

fn total(parts: &[Part]) -> u64 {
    parts.iter().map(|part| part.size_bytes).sum()
}

fn download(parts: Vec<Part>) -> Need {
    let size_bytes = total(&parts);
    Need::Download {
        says: format!("Downloads {} to the engine.", memory::said(size_bytes)),
        size_bytes,
        parts,
    }
}

fn stays(side: Side) -> GoesTo {
    GoesTo {
        place: Place::Engine,
        name: "This engine".to_string(),
        says: match side {
            Side::Listening => "What you say stays on your engine.".to_string(),
            Side::Reading => "The text read aloud stays on your engine.".to_string(),
        },
    }
}

fn goes(side: Side, place: Place, name: &str) -> GoesTo {
    let under = match place {
        Place::Service => ", under your own account",
        // Its first stop: what answers there may send it on.
        Place::Engine => ", at an address of the engine's own computer",
        Place::Address => "",
    };
    GoesTo {
        place,
        name: name.to_string(),
        says: match side {
            Side::Listening => format!("What you say goes to {name}{under}."),
            Side::Reading => format!("The text read aloud goes to {name}{under}."),
        },
    }
}

/// The id of `provider::model` that the provider knows, whichever way the
/// router wrote it.
pub(crate) fn bare<'a>(provider: &str, model: &'a str) -> &'a str {
    model
        .trim()
        .strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix("::"))
        .unwrap_or(model.trim())
}

/// The model a router setting without a provider goes to: the router picks
/// among those that have it, and any will do for an empty one.
pub(crate) fn owner_of<'a>(
    model: &str,
    models: &'a [RouterSpeechModel],
) -> Option<&'a RouterSpeechModel> {
    models
        .iter()
        .find(|m| model.is_empty() || bare(&m.provider, &m.id) == model)
}

/// The provider a router setting goes to.
fn provider_of(model: &str, models: &[RouterSpeechModel]) -> String {
    let model = model.trim();
    if let Some((provider, _)) = model.split_once("::") {
        return provider.to_string();
    }
    owner_of(model, models).map_or_else(|| "router".to_string(), |m| m.provider.clone())
}

/// Who listens now. `None`: nobody chose, and nothing here writes by itself.
pub fn chosen_listening(cfg: &WorkerConfig, facts: &Facts) -> Option<Pick> {
    let whisper = |id: &str| match models::find(id.trim()) {
        Some(spec) if spec.kind == ModelKind::WhisperGgml => Pick::Engine(spec.id.to_string()),
        _ => Pick::Engine(CUSTOM.to_string()),
    };
    match cfg.stt.backend {
        SttBackend::Off => Some(Pick::Off),
        SttBackend::Openai => Some(Pick::Address),
        SttBackend::Router => Some(Pick::Service(provider_of(
            &cfg.stt.router.model,
            &facts.listens,
        ))),
        SttBackend::WhisperCpp => Some(whisper(&cfg.stt.whisper_cpp.model)),
        SttBackend::Local => {
            let written = |cfg: &WorkerConfig| {
                Pick::Engine(match cfg.stt.final_model.trim() {
                    "" => cfg.stt.model.clone(),
                    last => last.to_string(),
                })
            };
            if cfg.stt.chosen {
                return Some(written(cfg));
            }
            // Settings of before there was a choice: what writes today is it.
            match plan_among(cfg, None, &|spec| facts.installed.contains(spec.id)) {
                Ok(plan) if plan.cfg.stt.backend == SttBackend::WhisperCpp => {
                    Some(whisper(&plan.cfg.stt.whisper_cpp.model))
                }
                Ok(plan) => Some(written(&plan.cfg)),
                Err(_) if listening_is_set(cfg) => Some(written(cfg)),
                Err(_) => None,
            }
        }
    }
}

/// Who reads now.
pub fn chosen_reading(cfg: &WorkerConfig, facts: &Facts) -> Option<Pick> {
    match cfg.tts.backend {
        TtsBackend::Off => Some(Pick::Off),
        TtsBackend::Openai => Some(Pick::Address),
        TtsBackend::Router => Some(Pick::Service(provider_of(
            &cfg.tts.router.model,
            &facts.reads,
        ))),
        TtsBackend::Piper => Some(Pick::Engine(PIPER.to_string())),
        // The default. It reads where there is a voice, and a machine without
        // one has nobody until somebody chooses.
        TtsBackend::Host => (facts.host || cfg.tts.chosen || cfg.set_up_as_one())
            .then(|| Pick::Engine(HOST.to_string())),
    }
}

/// The option `pick` names, also a model of the catalogue that the list does
/// not draw.
pub fn option(cfg: &WorkerConfig, facts: &Facts, side: Side, pick: &Pick) -> Option<Choice> {
    let choices = match side {
        Side::Listening => listening(cfg, facts, None),
        Side::Reading => reading(cfg, facts, None),
    };
    let id = pick.id();
    let drawn = choices.options.into_iter().find(|option| option.id == id);
    drawn.or_else(|| match pick {
        Pick::Engine(id) if side == Side::Listening => models::find(id)
            .filter(|spec| spec.kind != ModelKind::PiperOnnx)
            .map(|spec| engine_listener(facts, spec, None)),
        _ => None,
    })
}

/// The voice that reads with `pick`, when it is the one that reads.
pub fn reading_voice(cfg: &WorkerConfig, pick: &Pick) -> Option<String> {
    let voice = match (pick, cfg.tts.backend) {
        (Pick::Service(provider), TtsBackend::Router) => {
            let (owner, _) = cfg.tts.router.model.split_once("::")?;
            (owner.trim() == provider).then_some(&cfg.tts.router.voice)?
        }
        (Pick::Address, TtsBackend::Openai) => &cfg.tts.openai.voice,
        (Pick::Engine(what), TtsBackend::Piper) if what == PIPER => &cfg.tts.piper.model,
        (Pick::Engine(what), TtsBackend::Host) if what == HOST => &cfg.tts.voice,
        _ => return None,
    };
    Some(voice.trim().to_string()).filter(|voice| !voice.is_empty())
}

/// The model that shows words as they are said.
pub fn live_model(cfg: &WorkerConfig) -> Option<&'static ModelSpec> {
    models::find(&cfg.stt.model).filter(|spec| spec.kind == ModelKind::StreamingTransducer)
}

pub fn listening(cfg: &WorkerConfig, facts: &Facts, language: Option<&str>) -> SideChoices {
    let chosen = chosen_listening(cfg, facts);
    let mut options = services(cfg, facts, Side::Listening, chosen.as_ref(), language);
    options.push(own_server(cfg, Side::Listening, chosen.as_ref()));
    options.extend(engine_listeners(cfg, facts, chosen.as_ref(), language));
    options.push(Choice {
        id: Pick::Off.id(),
        name: "Off".into(),
        about: "Nothing listens. Dictation and voice conversations are not available.".into(),
        ready: true,
        ..Choice::default()
    });

    let mut live = Vec::from_iter(live_source(cfg, facts));
    let language_models = cfg
        .speech
        .languages
        .values()
        .any(|l| l.transcribe.is_some());
    for option in &mut options {
        if language_models
            && option.kind == Kind::Service
            && option.types_model != Some(true)
            && let Some(where_to) = &mut option.goes_to
        {
            where_to.says.push_str(
                " A language-specific transcription model can send audio to another provider instead.",
            );
        }
        let alone = models::find(option.id.trim_start_matches("engine:"))
            .is_some_and(|spec| spec.kind == ModelKind::StreamingTransducer);
        if option.kind != Kind::Off && !alone {
            option.live_from = live
                .iter()
                .filter(|source| source.kind == Kind::Engine)
                .map(|source| source.id.clone())
                .collect();
        }
        if let Some(source) = live_service(facts, option) {
            option.live_from.push(source.id.clone());
            live.push(source);
        }
    }
    let by_service = cfg.live_service().map(|id| Pick::Service(id.into()).id());
    let from = live.iter().find(|source| match &by_service {
        Some(id) => source.id == *id,
        // Left on and never brought, it shows nothing.
        None => source.kind == Kind::Engine && (source.ready || chosen.is_none()),
    });
    let from = from.filter(|_| cfg.stt.live_words);
    let live_words = LiveWords {
        on: from.is_some(),
        from: from.map(|source| source.id.clone()),
        sources: live,
    };
    SideChoices {
        live_words: Some(live_words),
        cleanup: Some(cleanup(cfg, facts)),
        ..side(chosen, options)
    }
}

pub fn reading(cfg: &WorkerConfig, facts: &Facts, language: Option<&str>) -> SideChoices {
    let chosen = chosen_reading(cfg, facts);
    let mut options = services(cfg, facts, Side::Reading, chosen.as_ref(), language);
    options.push(own_server(cfg, Side::Reading, chosen.as_ref()));
    options.push(host(cfg, facts, language));
    options.push(piper(cfg, facts, language));
    if cfg.speech.languages.values().any(|l| l.speak.is_some()) {
        for option in &mut options {
            if let Some(where_to) = &mut option.goes_to {
                where_to.says.push_str(
                    " A matching language preset can send text to a speech provider instead.",
                );
            }
        }
    }
    options.push(Choice {
        id: Pick::Off.id(),
        name: "Off".into(),
        about: "Nothing is read aloud, and voice conversations are not available.".into(),
        ready: true,
        ..Choice::default()
    });
    SideChoices {
        accents: Some(
            cfg.tts
                .accents
                .iter()
                .filter_map(|it| with_region(it))
                .collect(),
        ),
        summary: Some(summary(cfg, facts)),
        ..side(chosen, options)
    }
}

fn side(chosen: Option<Pick>, options: Vec<Choice>) -> SideChoices {
    let chosen = chosen.map(|pick| pick.id());
    let is_chosen = |option: &&Choice| Some(&option.id) == chosen.as_ref();
    SideChoices {
        ready: options.iter().find(is_chosen).is_some_and(|it| it.ready),
        chosen,
        options,
        getting: None,
        live_words: None,
        cleanup: None,
        accents: None,
        summary: None,
    }
}

/// The countries among `tags`, once each.
fn countries<'a>(tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for accent in tags.into_iter().filter_map(with_region) {
        if !found.contains(&accent) {
            found.push(accent);
        }
    }
    found
}

/// Every provider on the engine that does `side`, then those of the registry.
fn services(
    cfg: &WorkerConfig,
    facts: &Facts,
    side: Side,
    chosen: Option<&Pick>,
    language: Option<&str>,
) -> Vec<Choice> {
    let does = |listens: bool, reads: bool| match side {
        Side::Listening => listens,
        Side::Reading => reads,
    };
    let mut options: Vec<Choice> = Vec::new();
    for provider in facts.providers.iter().filter(|p| does(p.listens, p.reads)) {
        options.push(on_the_engine(cfg, facts, side, provider, chosen, language));
    }
    // One that works is offered before one that needs something.
    options.sort_by_key(|option| option.needs.len());
    for worker in facts.store.iter().filter(|w| does(w.listens, w.reads)) {
        if !facts.providers.iter().any(|p| p.id == worker.provider) {
            options.push(from_the_store(facts, side, worker));
        }
    }
    // Chosen before and gone since: it stays on the list, so that it is seen.
    if let Some(Pick::Service(id)) = chosen
        && !options
            .iter()
            .any(|o| o.id == Pick::Service(id.clone()).id())
    {
        let service = Service::of(id);
        let worker = format!("provider-{id}");
        options.insert(
            0,
            Choice {
                needs: vec![facts.worker(
                    &worker,
                    &service.name,
                    Vec::new(),
                    format!("Adds {worker} to the engine."),
                )],
                ..service_choice(side, &service, false)
            },
        );
    }
    options
}

fn service_choice(side: Side, service: &Service, local: bool) -> Choice {
    Choice {
        id: Pick::Service(service.id.clone()).id(),
        kind: Kind::Service,
        provider: Some(service.id.clone()),
        name: service.name.clone(),
        about: match side {
            Side::Listening => "Writes each sentence when it ends.".into(),
            Side::Reading => "Reads aloud with the service's own voices.".into(),
        },
        goes_to: Some(goes(
            side,
            if local { Place::Engine } else { Place::Service },
            &service.name,
        )),
        ..Choice::default()
    }
}

fn on_the_engine(
    cfg: &WorkerConfig,
    facts: &Facts,
    side: Side,
    provider: &Provider,
    chosen: Option<&Pick>,
    language: Option<&str>,
) -> Choice {
    let service = provider.service();
    let (models, set) = match side {
        Side::Listening => (&facts.listens, &cfg.stt.router.model),
        Side::Reading => (&facts.reads, &cfg.tts.router.model),
    };
    let own: Vec<&RouterSpeechModel> = models
        .iter()
        .filter(|model| model.provider == provider.id)
        .collect();
    let is_chosen = chosen == Some(&Pick::Service(provider.id.clone()));
    let kept = Some(bare(&provider.id, set)).filter(|model| is_chosen && !model.is_empty());
    let model = kept
        .map(str::to_string)
        .or_else(|| best_model(side, &provider.id, &own));
    let languages: Vec<&str> = own
        .iter()
        .find(|m| Some(bare(&provider.id, &m.id)) == model.as_deref())
        .map(|m| m.speech.languages.iter().map(String::as_str).collect())
        .unwrap_or_default();

    let mut needs = Vec::new();
    if !facts.router {
        needs.push(facts.worker(
            "llm-router",
            "llm-router",
            Vec::new(),
            "Adds llm-router to the engine: Voice reaches services through it.".into(),
        ));
    } else if !provider.registered {
        needs.push(Need::Worker {
            worker: format!("provider-{}", provider.id),
            name: service.name.clone(),
            brings: Vec::new(),
            installed: Some(true),
            stopped: None,
            says: format!("{} is starting on the engine.", service.name),
        });
    } else if !provider.configured {
        needs.push(key_need(&service, provider.key_name.clone()));
    }
    let voice = (side == Side::Reading && is_chosen)
        .then(|| cfg.tts.router.voice.trim())
        .filter(|id| !id.is_empty())
        .map(|id| Named {
            id: id.to_string(),
            name: Some(cfg.tts.router.voice_name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or(id)
                .to_string(),
        });
    let accents = facts.accents.get(&provider.id);
    let accents = accents.filter(|_| side == Side::Reading);
    let countries = countries(
        accents
            .iter()
            .flat_map(|it| &it.accents)
            .map(|it| it.tag.as_str()),
    );
    let mut choice = service_choice(side, &service, provider.local);
    if side == Side::Reading && provider.lists_voices && !provider.local {
        choice.about = "Reads with the voices of your account.".into();
    }
    Choice {
        ready: needs.is_empty(),
        needs,
        icon_svg: provider.icon_svg.clone(),
        speaks_language: (!languages.is_empty())
            .then(|| speaks(&languages, language))
            .flatten(),
        languages: strings(&languages),
        model,
        models: names_of(&provider.id, &own, accents),
        voice,
        voices: (side == Side::Reading).then_some(match provider.lists_voices {
            true => Voices::List,
            false => Voices::Type,
        }),
        accents: !countries.is_empty(),
        countries,
        ..choice
    }
}

fn names_of(
    provider: &str,
    own: &[&RouterSpeechModel],
    accents: Option<&Accents>,
) -> Vec<ModelName> {
    let mut said: Vec<ModelTrait> = Vec::new();
    let mut first = |word: ModelTrait| {
        let new = !said.contains(&word);
        said.push(word);
        new
    };
    own.iter()
        .map(|model| {
            let id = bare(provider, &model.id);
            ModelName {
                id: id.to_string(),
                name: model.display_name.clone().unwrap_or_else(|| id.to_string()),
                r#trait: model.speech.r#trait.filter(|word| first(*word)),
                about: about_of(provider, id).map(str::to_string),
                accent: accents.map(|it| match it.told.iter().any(|told| told == id) {
                    true => AccentBy::Asked,
                    false => AccentBy::Voice,
                }),
            }
        })
        .collect()
}

/// What ElevenLabs' models page says of those that read, for a person who picks
/// one: a `trait` is for the first of its word alone.
fn about_of(provider: &str, model: &str) -> Option<&'static str> {
    match (provider, model) {
        ("elevenlabs", "eleven_multilingual_v2") => Some("Even and natural, for long texts."),
        ("elevenlabs", "eleven_flash_v2_5") => Some("Answers soonest, and is plainer."),
        ("elevenlabs", "eleven_v3") => Some("Expressive, and slower to answer."),
        ("elevenlabs", "eleven_v4") => Some("The newest, and the closest to the voice."),
        ("elevenlabs", "eleven_v4_turbo") => Some("The newest one that answers soon."),
        _ => None,
    }
}

fn key_need(service: &Service, key_name: Option<String>) -> Need {
    Need::Key {
        provider: service.id.clone(),
        says: match key_name {
            Some(_) => format!("Add your {} key.", service.name),
            None => format!("Set {} up in Models & providers.", service.name),
        },
        key_name,
        url: service.url.clone(),
        allow: strings(known(&service.id).map_or(&[], |it| it.allow)),
    }
}

/// The model to begin with: the one this worker knows to be the service's
/// best for every day, else the first it lists.
fn best_model(side: Side, provider: &str, own: &[&RouterSpeechModel]) -> Option<String> {
    let preferred: &[&str] = match (provider, side) {
        ("elevenlabs", Side::Listening) => &["scribe_v3", "scribe_v2"],
        ("elevenlabs", Side::Reading) => &["eleven_multilingual_v2"],
        _ => &[],
    };
    let ids: Vec<&str> = own.iter().map(|m| bare(provider, &m.id)).collect();
    preferred
        .iter()
        .find(|id| ids.contains(id))
        .or(ids.first())
        .map(|id| id.to_string())
}

fn from_the_store(facts: &Facts, side: Side, worker: &StoreWorker) -> Choice {
    let service = Service::of(&worker.provider);
    let brings: Vec<String> = worker
        .brings
        .iter()
        .filter(|name| !facts.has(name))
        .cloned()
        .collect();
    let adds = match brings.as_slice() {
        [] => format!("Adds {} to the engine.", worker.worker),
        [only] => format!("Adds {} to the engine, with {only}.", worker.worker),
        [first @ .., last] => format!(
            "Adds {} to the engine, with {} and {last}.",
            worker.worker,
            first.join(", ")
        ),
    };
    let mut needs = vec![facts.worker(&worker.worker, &service.name, brings, adds)];
    let has_key = facts.has(&worker.worker) && facts.listed.get(&worker.provider) == Some(&true);
    let key = known(&worker.provider).filter(|_| !has_key);
    needs.extend(key.map(|it| key_need(&service, Some(it.key.to_string()))));
    Choice {
        needs,
        by: Some(Publisher {
            worker: worker.worker.clone(),
            author: worker.author.clone(),
            verified: worker.verified,
        }),
        voices: (side == Side::Reading).then_some(Voices::Type),
        ..service_choice(side, &service, false)
    }
}

fn own_server(cfg: &WorkerConfig, side: Side, chosen: Option<&Pick>) -> Choice {
    let server = Server::of(cfg, side);
    let default = WorkerConfig::default();
    let is_chosen = chosen == Some(&Pick::Address);
    let is_set = !server.base_url.is_empty()
        && (is_chosen || server.base_url != Server::of(&default, side).base_url);
    let service = address::service(server.base_url);
    let voice = cfg.tts.openai.voice.trim();
    let mut needs = Vec::new();
    if !is_set {
        needs.push(Need::Address {
            says: "Type the address of a server that speaks as OpenAI's does.".into(),
        });
    }
    let name = match is_set {
        true => service.name.as_str(),
        false => "the address you type",
    };
    Choice {
        id: Pick::Address.id(),
        kind: Kind::Service,
        name: "Another address".into(),
        about: "A server of your own, or any that speaks as OpenAI's does.".into(),
        ready: needs.is_empty(),
        needs,
        provider: is_set.then(|| service.id.clone()),
        goes_to: Some(goes(side, Place::Address, name)),
        address: is_set.then(|| server.base_url.to_string()),
        // One in clear or from a variable, as older versions kept it, is told
        // of and not shown.
        key_kept: (is_set && !server.api_key.is_empty()).then_some(true),
        key_ref: (is_set && address::is_reference(server.api_key))
            .then(|| server.api_key.to_string()),
        types_model: Some(true),
        model: (is_set && !server.model.is_empty()).then(|| server.model.to_string()),
        voice: (side == Side::Reading && is_set && !voice.is_empty()).then(|| Named {
            id: voice.to_string(),
            name: voice.to_string(),
        }),
        voices: (side == Side::Reading).then_some(match is_set && server.is_openai() {
            true => Voices::List,
            false => Voices::Type,
        }),
        ..Choice::default()
    }
}

fn engine_listeners(
    cfg: &WorkerConfig,
    facts: &Facts,
    chosen: Option<&Pick>,
    language: Option<&str>,
) -> Vec<Choice> {
    let chosen = match chosen {
        Some(Pick::Engine(id)) => Some(id.as_str()),
        _ => None,
    };
    let mut ids: Vec<&str> = ENGINE_LISTENS.to_vec();
    let others = models::catalog().iter().filter(|spec| {
        spec.kind != ModelKind::PiperOnnx
            && !ENGINE_LISTENS.contains(&spec.id)
            && (chosen == Some(spec.id)
                || (facts.installed.contains(spec.id) && spec.id != DETECTOR))
    });
    ids.extend(others.map(|spec| spec.id));
    let mut options: Vec<Choice> = ids
        .into_iter()
        .filter_map(models::find)
        .filter(|spec| {
            facts.whisper || spec.kind != ModelKind::WhisperGgml || chosen == Some(spec.id)
        })
        .map(|spec| engine_listener(facts, spec, language))
        .collect();
    if chosen == Some(CUSTOM) {
        options.push(custom_whisper(cfg, facts));
    } else if let Some(gone) = chosen
        && models::find(gone).is_none()
    {
        // Named by hand in the settings, and nothing this worker has.
        options.push(Choice {
            id: Pick::Engine(gone.to_string()).id(),
            kind: Kind::Engine,
            name: gone.to_string(),
            about: "This worker does not know this model. Choose another.".into(),
            needs: vec![Need::Program {
                program: gone.to_string(),
                says: "This worker does not know this model. Choose another.".into(),
            }],
            goes_to: Some(stays(Side::Listening)),
            ..Choice::default()
        });
    }
    options
}

fn engine_listener(facts: &Facts, spec: &'static ModelSpec, language: Option<&str>) -> Choice {
    let (name, about, size) = match (spec.kind, spec.id) {
        (ModelKind::StreamingTransducer, models::DEFAULT_MODEL) => (
            "Light, English only".to_string(),
            "Words as you speak, without punctuation. Less exact than the accurate one.",
            Some(Size::Light),
        ),
        (ModelKind::StreamingTransducer, _) => (
            spec.name.to_string(),
            "Words as you speak, without punctuation. Less exact than the accurate one.",
            None,
        ),
        (ModelKind::WhisperGgml, "whisper-base") => (
            "Light, any language".to_string(),
            "Writes each sentence when it ends. Slower, and less exact than the accurate one.",
            Some(Size::Light),
        ),
        (ModelKind::WhisperGgml, _) => (
            spec.name.to_string(),
            "Writes each sentence when it ends.",
            None,
        ),
        (_, "parakeet-tdt-0.6b-v3") => (
            format!("Accurate, {} languages", spec.languages.len()),
            "Writes each sentence when it ends, with punctuation.",
            Some(Size::Accurate),
        ),
        (_, models::DEFAULT_FINAL_MODEL) => (
            "Accurate, English only".to_string(),
            "Writes each sentence when it ends, with punctuation.",
            Some(Size::Accurate),
        ),
        _ => (
            spec.name.to_string(),
            "Writes each sentence when it ends, with punctuation.",
            Some(Size::Accurate),
        ),
    };
    let whisper = spec.kind == ModelKind::WhisperGgml;
    let installed = facts.installed.contains(spec.id);
    let parts = parts(facts, spec);
    let faster = (installed && !parts.is_empty()).then(|| Faster {
        size_bytes: total(&parts),
        says: format!(
            "Faster with this computer's graphics card. Downloads {} more.",
            memory::said(total(&parts))
        ),
    });
    let mut needs = Vec::new();
    if whisper && !facts.whisper {
        needs.push(Need::Program {
            program: "whisper-cli".into(),
            says: "This computer's processor is too old for the Whisper that comes with Voice. Choose another.".into(),
        });
    }
    let download_bytes = (!installed).then(|| total(&parts));
    if !installed {
        needs.push(download(parts));
    }
    let memory_bytes = memory::taken_by(spec.id);
    let in_memory = facts.in_memory.iter().any(|id| id == spec.id);
    Choice {
        id: Pick::Engine(spec.id.to_string()).id(),
        kind: Kind::Engine,
        name,
        about: about.into(),
        ready: needs.is_empty(),
        needs,
        goes_to: Some(stays(Side::Listening)),
        download_bytes,
        disk_bytes: Some(spec.size_bytes()),
        memory_bytes,
        memory_note: memory_bytes
            .zip(facts.free_memory)
            .filter(|_| !in_memory)
            .and_then(|(takes, free)| memory::note(takes, free)),
        faster,
        size,
        languages: if whisper {
            Vec::new()
        } else {
            strings(spec.languages)
        },
        speaks_language: if whisper {
            language.map(whisper_writes)
        } else {
            speaks(spec.languages, language)
        },
        ..Choice::default()
    }
}

fn custom_whisper(cfg: &WorkerConfig, facts: &Facts) -> Choice {
    let path = cfg.stt.whisper_cpp.model.trim();
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ready = facts.custom_whisper;
    Choice {
        id: Pick::Engine(CUSTOM.to_string()).id(),
        kind: Kind::Engine,
        name: name.to_string(),
        about: "A Whisper file of your own.".into(),
        ready,
        needs: if ready {
            Vec::new()
        } else {
            vec![Need::Program {
                program: name.to_string(),
                says: "This Whisper file is not on the engine's machine, or cannot be read.".into(),
            }]
        },
        goes_to: Some(stays(Side::Listening)),
        ..Choice::default()
    }
}

fn host(cfg: &WorkerConfig, facts: &Facts, language: Option<&str>) -> Choice {
    let set = cfg.tts.voice.trim();
    let voices = &facts.host_voices;
    let mut tags: Vec<&str> = voices.iter().map(|v| v.language.as_str()).collect();
    tags.sort_unstable();
    tags.dedup();
    // Only where a voice would come from there.
    let mut there: Vec<&str> = voices
        .iter()
        .filter(|voice| crate::language_choice::is_for_a_country(voice))
        .map(|voice| voice.language.as_str())
        .collect();
    there.sort_unstable();
    let from = countries(there);
    Choice {
        id: Pick::Engine(HOST.to_string()).id(),
        kind: Kind::Engine,
        name: "The computer's own voice".into(),
        about: "Built in, nothing to download.".into(),
        ready: facts.host,
        needs: if facts.host {
            Vec::new()
        } else {
            vec![Need::Program {
                program: if cfg!(target_os = "macos") {
                    "say".into()
                } else {
                    "espeak-ng".into()
                },
                says: HOST_MISSING.into(),
            }]
        },
        goes_to: Some(stays(Side::Reading)),
        speaks_language: (!tags.is_empty())
            .then(|| speaks(&tags, language))
            .flatten(),
        languages: strings(&tags),
        accents: !from.is_empty(),
        countries: from,
        voice: (!set.is_empty()).then(|| Named {
            id: set.to_string(),
            name: voices
                .iter()
                .find(|voice| voice.id == set)
                .map_or(set, |voice| voice.name.as_str())
                .to_string(),
        }),
        voices: Some(Voices::List),
        ..Choice::default()
    }
}

fn piper(cfg: &WorkerConfig, facts: &Facts, language: Option<&str>) -> Choice {
    let is_piper = |spec: &&ModelSpec| spec.kind == ModelKind::PiperOnnx;
    // While Piper reads, the voice is the one that reads.
    let voice = language
        .filter(|_| cfg.tts.backend != TtsBackend::Piper)
        .and_then(|tag| voice_for(cfg, tag, |spec| facts.installed.contains(spec.id)))
        .or_else(|| models::find(cfg.tts.piper.model.trim()).filter(is_piper));
    let mut tags: Vec<&str> = models::catalog()
        .iter()
        .filter(is_piper)
        .flat_map(|spec| spec.languages.iter().copied())
        .collect();
    tags.sort_unstable();
    tags.dedup();
    let mut needs = Vec::new();
    if !facts.piper {
        needs.push(Need::Program {
            program: "piper".into(),
            says: PIPER_MISSING.into(),
        });
    }
    let coming = voice.map(|spec| parts(facts, spec)).unwrap_or_default();
    let download_bytes = (!coming.is_empty()).then(|| total(&coming));
    if !coming.is_empty() {
        needs.push(download(coming));
    }
    let memory_bytes = voice.and_then(|spec| memory::taken_by(spec.id));
    Choice {
        id: Pick::Engine(PIPER.to_string()).id(),
        kind: Kind::Engine,
        name: "Piper".into(),
        about: "A natural voice that runs on your engine.".into(),
        ready: needs.is_empty(),
        needs,
        goes_to: Some(stays(Side::Reading)),
        download_bytes,
        disk_bytes: voice.map(ModelSpec::size_bytes),
        memory_bytes,
        memory_note: memory_bytes
            .zip(facts.free_memory)
            .and_then(|(takes, free)| memory::note(takes, free)),
        speaks_language: speaks(&tags, language),
        languages: strings(&tags),
        accents: true,
        countries: countries(tags.iter().copied()),
        voice: voice.map(|spec| Named {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
        }),
        voices: Some(Voices::List),
        ..Choice::default()
    }
}

/// The live words of a service that listens, once its key is there.
fn live_service(facts: &Facts, option: &Choice) -> Option<LiveSource> {
    let id = option
        .id
        .strip_prefix("service:")
        .filter(|_| option.ready)?;
    let provider = facts.providers.iter().find(|p| p.id == id)?;
    let model = option.model.as_deref()?;
    if !provider.listens_live || !crate::router::is_live(&facts.listens, id, model) {
        return None;
    }
    let name = &option.name;
    // One with an account charges behind an address of this computer too.
    let charges = !provider.local || provider.service().url.is_some();
    Some(LiveSource {
        id: option.id.clone(),
        kind: Kind::Service,
        name: name.clone(),
        says: format!("Shows your words as you speak, in the languages {name} writes."),
        ready: true,
        languages: option.languages.clone(),
        download_bytes: None,
        memory_bytes: None,
        charges: charges.then(|| {
            format!(
                "{name} charges for all the sound sent, silence too. \
                 Voice sends it only while you speak."
            )
        }),
    })
}

/// The engine's own source of live words.
fn live_source(cfg: &WorkerConfig, facts: &Facts) -> Option<LiveSource> {
    let spec = live_model(cfg)?;
    let ready = facts.installed.contains(spec.id);
    let mut says = "Shows English words as you speak, on your engine.".to_string();
    if !ready {
        says.push_str(&format!(" Downloads {}.", memory::said(spec.size_bytes())));
    }
    Some(LiveSource {
        id: Pick::Engine(spec.id.to_string()).id(),
        kind: Kind::Engine,
        name: "On this engine".into(),
        says,
        ready,
        languages: strings(spec.languages),
        download_bytes: (!ready).then(|| spec.size_bytes()),
        memory_bytes: memory::taken_by(spec.id),
        charges: None,
    })
}

fn cleanup(cfg: &WorkerConfig, facts: &Facts) -> Cleanup {
    let on = cfg.stt.cleanup.enabled;
    let who = facts.tidies.as_ref();
    Cleanup {
        on,
        says: match (who, on) {
            (_, false) => "The text stays as it was heard.".to_string(),
            (None, true) => "The text is then tidied by a chat model, once you have one.".into(),
            (Some(Tidier { id, model, .. }), true) if id.is_empty() => {
                format!("The text then goes to {model}, a chat model that tidies it.")
            }
            (Some(Tidier { name, model, .. }), true) => {
                format!("The text then goes to {name}, whose model {model} tidies it.")
            }
        },
        model: who.map(|it| it.model.clone()),
        provider: who.filter(|it| !it.id.is_empty()).map(|it| TidiedBy {
            id: it.id.clone(),
            name: it.name.clone(),
            local: it.local,
        }),
    }
}

/// The one chosen, by its name; nobody takes its place, so without one the
/// messages go nowhere.
fn summary(cfg: &WorkerConfig, facts: &Facts) -> Summary {
    let set = &cfg.tts.summary;
    let who = facts.summarizes.as_ref().filter(|it| !it.id.is_empty());
    let says = match (set.enabled, who) {
        (false, _) => "Messages are read as they were written.".to_string(),
        (true, None) => {
            "Messages are read as they were written, until you choose who summarizes them.".into()
        }
        (
            true,
            Some(Tidier {
                name,
                model,
                local: true,
                ..
            }),
        ) => format!(
            "Each message is first summarized by {name} on your engine, with its model {model}."
        ),
        (true, Some(Tidier { name, model, .. })) => format!(
            "Each message goes to {name} first, whole, and its model {model} summarizes it."
        ),
    };
    let model = set.model.trim();
    Summary {
        on: set.enabled,
        model: (!model.is_empty()).then(|| who.map_or(model.to_string(), Tidier::model)),
        provider: who.map(|it| TidiedBy {
            id: it.id.clone(),
            name: it.name.clone(),
            local: it.local,
        }),
        says,
        instructions: set.instructions.clone(),
        default_instructions: crate::summary::PROMPT.to_string(),
    }
}

/// Longest prompt of a person's own, in characters.
const MOST_INSTRUCTIONS: usize = 8_000;

/// How messages are read, beside who reads them: what
/// `voice::choices::set` changes without a choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manner {
    /// In place of all that were chosen.
    pub accents: Option<Vec<String>>,
    pub summary: SummaryWish,
}

/// What to change of the summary; what is left out stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SummaryWish {
    #[serde(default)]
    pub on: Option<bool>,
    /// `provider::model` of a chat model of router::models::list; empty for
    /// nobody.
    #[serde(default)]
    pub model: Option<String>,
    /// What the model is asked to do, in place of `default_instructions`; empty
    /// for those.
    #[serde(default)]
    pub instructions: Option<String>,
}

impl SummaryWish {
    fn checked(self) -> Result<Self, String> {
        let trimmed = |text: Option<String>| text.map(|it| it.trim().to_string());
        let (model, instructions) = (trimmed(self.model), trimmed(self.instructions));
        if let Some(model) = model.as_deref().filter(|it| !it.is_empty()) {
            let whole = model.split_once("::");
            let whole = whole.is_some_and(|(id, model)| !id.is_empty() && !model.is_empty());
            let plain = model.chars().count() <= 200 && !model.contains(char::is_control);
            if !whole || !plain || model.contains("${") {
                return Err("`summary.model` must be provider::model".into());
            }
        }
        if let Some(asked) = &instructions {
            if asked.chars().count() > MOST_INSTRUCTIONS {
                return Err(format!(
                    "`summary.instructions` must be at most {MOST_INSTRUCTIONS} characters"
                ));
            }
            // The settings put the variable of the engine in its place, and it
            // would go to a service.
            if asked.contains("${") {
                return Err("`summary.instructions` must not have `${` in it".into());
            }
        }
        // Ours, sent back as it was shown: a better one may take its place.
        let ours = |asked: &String| asked == crate::summary::PROMPT.trim();
        Ok(Self {
            on: self.on,
            model,
            instructions: instructions.map(|it| if ours(&it) { String::new() } else { it }),
        })
    }
}

impl Manner {
    pub fn checked(
        accents: Option<Vec<String>>,
        summary: Option<SummaryWish>,
    ) -> Result<Self, String> {
        let accents = accents.map(|asked| crate::language_choice::accents(&asked));
        Ok(Self {
            accents: accents
                .transpose()
                .map_err(|why| format!("`accents`: {why}"))?,
            summary: summary.unwrap_or_default().checked()?,
        })
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Without what `later` says something of: the last word holds.
    pub fn give_way(&mut self, later: &Self) {
        let summary = &mut self.summary;
        if later.accents.is_some() {
            self.accents = None;
        }
        if later.summary.on.is_some() {
            summary.on = None;
        }
        if later.summary.model.is_some() {
            summary.model = None;
        }
        if later.summary.instructions.is_some() {
            summary.instructions = None;
        }
    }

    /// Something for each part that isn't the same in both of the raw settings.
    pub fn changed(before: &Value, now: &Value) -> Self {
        let read = |settings: &Value, part: &str| {
            let of = settings["tts"].pointer(part).cloned();
            of.filter(|it| !matches!(it, Value::Bool(false)) && it != "" && it != &json!([]))
        };
        let differs = |part| read(before, part) != read(now, part);
        Self {
            accents: differs("/accents").then(Vec::new),
            summary: SummaryWish {
                on: differs("/summary/enabled").then_some(false),
                model: differs("/summary/model").then(String::new),
                instructions: differs("/summary/instructions").then(String::new),
            },
        }
    }

    /// Into `stored`, the raw settings. What says nothing is not kept there, so
    /// that a worker from before it reads them when all of it is off again.
    pub fn put(&self, stored: &mut Value) {
        if let Some(accents) = &self.accents {
            match accents.is_empty() {
                true => forget_one(stored, "tts", "accents"),
                false => put(stored, "tts", &["accents"], json!(accents)),
            }
        }
        let SummaryWish {
            on,
            model,
            instructions,
        } = &self.summary;
        for (field, value) in [
            ("enabled", on.map(Value::from)),
            ("model", model.clone().map(Value::from)),
            ("instructions", instructions.clone().map(Value::from)),
        ] {
            if let Some(value) = value {
                put(stored, "tts", &["summary", field], value);
            }
        }
        let silent = |it: &Value| it == &json!(false) || it == &json!("");
        let summary = stored["tts"]["summary"].as_object();
        if summary.is_some_and(|summary| summary.values().all(silent)) {
            forget_one(stored, "tts", "summary");
        }
    }
}

/// What a person asked for along with an option.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wish {
    pub model: Option<String>,
    /// Empty: the option's own default.
    pub voice: Option<Named>,
    pub live_words: Option<bool>,
    /// The service writes them, and not the engine's model.
    pub live_by_service: bool,
    pub address: Option<String>,
    pub key_ref: Option<String>,
    /// Reading: how, beside who.
    pub manner: Manner,
}

/// The model that must be on disk for `pick` on `side`, if any.
pub fn model_of(
    cfg: &WorkerConfig,
    side: Side,
    pick: &Pick,
    wish: &Wish,
) -> Option<&'static ModelSpec> {
    let Pick::Engine(id) = pick else {
        return None;
    };
    match side {
        Side::Listening => models::find(id),
        Side::Reading if id == PIPER => models::find(match &wish.voice {
            Some(voice) if !voice.id.is_empty() => &voice.id,
            _ => cfg.tts.piper.model.trim(),
        }),
        Side::Reading => None,
    }
}

/// `stored`, the raw settings, with the choice in them and nothing else
/// changed.
pub fn apply(
    stored: &mut Value,
    cfg: &WorkerConfig,
    side: Side,
    pick: &Pick,
    choice: &Choice,
    wish: &Wish,
) {
    let section = match side {
        Side::Listening => "stt",
        Side::Reading => "tts",
    };
    if (side, pick) == (Side::Listening, &Pick::Off) {
        forget_the_yes(stored);
    }
    let mut set = |path: &[&str], value: Value| put(stored, section, path, value);
    match (side, pick) {
        (_, Pick::Off) => set(&["backend"], json!("off")),
        (_, Pick::Service(provider)) => {
            set(&["backend"], json!("router"));
            let model = wish.model.as_deref().or(choice.model.as_deref());
            let model = bare(provider, model.unwrap_or_default());
            set(&["router", "model"], json!(format!("{provider}::{model}")));
            if side == Side::Reading {
                // The voice of another service means nothing to this one.
                let voice = wish.voice.clone().or_else(|| choice.voice.clone());
                let (id, name) = voice.map_or_else(Default::default, |v| (v.id, v.name));
                set(&["router", "voice"], json!(id));
                set(&["router", "voice_name"], json!(name));
            }
        }
        (_, Pick::Address) => {
            set(&["backend"], json!("openai"));
            let moves = |to: &String| !Server::of(cfg, side).is_at(to);
            let moved = wish.address.as_ref().is_some_and(moves);
            let key = wish.key_ref.clone().or(moved.then(String::new));
            for (field, value) in [
                ("base_url", &wish.address),
                ("model", &wish.model),
                ("api_key", &key),
            ] {
                if let Some(value) = value {
                    set(&["openai", field], json!(value));
                }
            }
            if let (Side::Reading, Some(voice)) = (side, &wish.voice) {
                set(&["openai", "voice"], json!(voice.id));
            }
        }
        (Side::Listening, Pick::Engine(id)) => match models::find(id).map(|spec| spec.kind) {
            Some(ModelKind::StreamingTransducer) => {
                set(&["backend"], json!("local"));
                set(&["model"], json!(id));
                set(&["final_model"], json!(""));
            }
            Some(ModelKind::OfflineNemoTransducer) => {
                set(&["backend"], json!("local"));
                set(&["final_model"], json!(id));
            }
            Some(ModelKind::WhisperGgml) => {
                set(&["backend"], json!("whisper_cpp"));
                set(&["whisper_cpp", "model"], json!(id));
            }
            // A file of the person's own keeps its path.
            _ => set(&["backend"], json!("whisper_cpp")),
        },
        (Side::Reading, Pick::Engine(id)) => {
            let voice = wish.voice.as_ref().map(|voice| voice.id.as_str());
            if id == PIPER {
                set(&["backend"], json!("piper"));
                let model = voice.filter(|id| !id.is_empty());
                let model = model.unwrap_or(cfg.tts.piper.model.trim());
                set(&["piper", "model"], json!(model));
            } else {
                set(&["backend"], json!("host"));
                if let Some(voice) = voice {
                    set(&["voice"], json!(voice));
                }
            }
        }
    }
    set(&["chosen"], json!(true));
    if cfg.set_up_as_one() {
        // The older setup spoke for the other side too.
        let other = if section == "stt" { "tts" } else { "stt" };
        put(stored, other, &["chosen"], json!(true));
    }
    let mut set = |path: &[&str], value: Value| put(stored, section, path, value);
    if side == Side::Listening && *pick != Pick::Off {
        let service = choice.kind == Kind::Service;
        let live = wish.live_words.unwrap_or(!service);
        set(&["live_words"], json!(live));
        let from = (live && wish.live_by_service).then(|| pick.id());
        set(&["live_words_from"], json!(from.unwrap_or_default()));
    }
    wish.manner.put(stored);
    // An older app asks this before it lets anybody dictate.
    put_root(stored, "setup_completed", json!(true));
}

pub fn put_root(stored: &mut Value, name: &str, value: Value) {
    if !stored.is_object() {
        *stored = json!({});
    }
    stored[name] = value;
}

/// Keep that Voice's screens put `name` here; `list` is `workers` or `keys`.
pub fn note_added(stored: &mut Value, list: &str, name: &str) {
    let mut names = stored["added"][list]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !names.iter().any(|it| it == name) {
        names.push(json!(name));
    }
    put(stored, "added", &[list], names.into());
}

/// That setting goes back to its default, and is not named.
fn forget_one(stored: &mut Value, section: &str, name: &str) {
    if let Some(section) = stored.get_mut(section).and_then(Value::as_object_mut) {
        section.remove(name);
    }
}

/// Those settings go back to their defaults.
fn unset(stored: &mut Value, section: &str, group: &str, names: &[&str]) {
    let group = stored.get_mut(section).and_then(|it| it.get_mut(group));
    if let Some(group) = group.and_then(Value::as_object_mut) {
        group.retain(|name, _| !names.contains(&name.as_str()));
    }
}

fn put(stored: &mut Value, section: &str, path: &[&str], value: Value) {
    let mut at = stored;
    for name in std::iter::once(&section).chain(path) {
        if !at.is_object() {
            *at = json!({});
        }
        at = at
            .as_object_mut()
            .expect("it was made one")
            .entry(name.to_string())
            .or_insert(Value::Null);
    }
    *at = value;
}

/// What taking a service out does, and what it leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Removal {
    pub option: String,
    pub name: String,
    /// Voice cleared the default choices listed in `goes`.
    pub applied: bool,
    /// What goes, in the order to do it: Voice does `choice`, the app the
    /// others.
    pub goes: Vec<Going>,
    pub stays: Vec<Staying>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Going {
    /// The sides that use it go off.
    Choice {
        #[serde(rename = "for")]
        sides: Vec<Side>,
        says: String,
    },
    /// The key, unless its record names another consumer than llm-router and
    /// voice.
    Key {
        key_name: String,
        /// Whose entry in llm-router's settings names it.
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        unless_used_by_others: String,
        says: String,
    },
    /// A worker to take out with `compose::remove`.
    Worker { worker: String, says: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Staying {
    pub kind: Kept,
    pub says: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    Worker,
    Key,
    Account,
    SpeechSettings,
    Recordings,
}

/// Unqualified models can change providers with the router catalogue.
fn speech_may_use(cfg: &WorkerConfig, provider: &str) -> bool {
    let may_use = |model: &str| {
        model
            .trim()
            .split_once("::")
            .is_none_or(|(id, _)| id == provider)
    };
    cfg.speech.languages.values().any(|language| {
        language
            .transcribe
            .as_ref()
            .is_some_and(|model| may_use(&model.final_model))
    }) || cfg.speech.presets.values().any(|preset| {
        preset.chain.iter().any(|entry| {
            entry.place != Some(crate::speech_settings::Place::Device) && may_use(&entry.model)
        })
    })
}

/// What Voice's screens put on this engine goes with the service; what was
/// there before, or serves the Chat, stays. `None`: it is not a service.
pub fn removal(cfg: &WorkerConfig, facts: &Facts, pick: &Pick) -> Option<Removal> {
    let used = |chosen: Option<Pick>| chosen.as_ref() == Some(pick);
    let mut sides = Vec::new();
    sides.extend(used(chosen_listening(cfg, facts)).then_some(Side::Listening));
    sides.extend(used(chosen_reading(cfg, facts)).then_some(Side::Reading));
    let mut goes = Vec::new();
    if !sides.is_empty() {
        let what = match sides.as_slice() {
            [Side::Listening] => "Listening is",
            [Side::Reading] => "Reading aloud is",
            _ => "Listening and reading aloud are",
        };
        goes.push(Going::Choice {
            says: format!("{what} turned off until you choose again."),
            sides,
        });
    }
    let key = |key_name: &str, provider: Option<&str>| Going::Key {
        key_name: key_name.to_string(),
        provider: provider.map(str::to_string),
        unless_used_by_others: "The key stays: other workers of this engine use it.".into(),
        says: "The key is deleted from this engine.".into(),
    };
    let mut stays = Vec::new();
    let name = match pick {
        Pick::Service(id) => {
            let on_engine = facts.providers.iter().find(|p| p.id == *id);
            let service = on_engine.map_or_else(|| Service::of(id), Provider::service);
            let worker = facts.store.iter().find(|w| w.provider == *id);
            let brought = worker.map(|w| w.brings.clone()).unwrap_or_default();
            let worker = worker.map_or_else(|| format!("provider-{id}"), |w| w.worker.clone());
            let key_name = on_engine
                .and_then(|p| p.key_name.clone())
                .or_else(|| known(id).map(|it| it.key.to_string()));
            let ours = cfg.added.workers.contains(&worker);
            let our_key = key_name.filter(|key| cfg.added.keys.contains(key));
            let there = facts.workers.contains(&worker) || on_engine.is_some();
            let mut keeps = |says: String| {
                stays.push(Staying {
                    kind: Kept::Worker,
                    says,
                });
            };
            // What the Chat may live on does not go on a guess.
            let chat = match &facts.chats {
                Some(chats) => chats.contains(id).then_some("the Chat has models of it"),
                None => there.then_some("the engine did not say whether the Chat uses them"),
            };
            if let Some(why) = chat {
                keeps(format!("{worker} and its key stay: {why}."));
            } else {
                if there && !ours {
                    keeps(match our_key {
                        Some(_) => format!(
                            "{worker} stays: it was on this engine before. You can remove it in Workers."
                        ),
                        None => format!(
                            "{worker} and its key stay: they were on this engine before. You can remove them in Workers and in Models & providers."
                        ),
                    });
                }
                goes.extend(our_key.map(|name| key(&name, Some(id))));
                if there && ours {
                    let used = brought.iter().filter(|name| facts.workers.contains(*name));
                    let used: Vec<&str> = used.map(String::as_str).collect();
                    if !used.is_empty() {
                        keeps(format!(
                            "What {worker} uses stays on this engine, other workers may need it: {}. You can remove it in Workers.",
                            used.join(", ")
                        ));
                    }
                    goes.push(Going::Worker {
                        says: format!("{worker} is removed from this engine."),
                        worker,
                    });
                }
            }
            if speech_may_use(cfg, id) {
                stays.push(Staying {
                    kind: Kept::SpeechSettings,
                    says: "Language overrides and presets stay. They may still send audio or text to this service. Check voice::settings::get.".into(),
                });
            }
            if !on_engine.is_some_and(|p| p.local) {
                stays.push(Staying {
                    kind: Kept::Account,
                    says: format!(
                        "Your {} account stays as it is, with your voices in it.",
                        service.name
                    ),
                });
            }
            service.name
        }
        Pick::Address => {
            for side in [Side::Listening, Side::Reading] {
                let name = Server::key_name(side);
                if cfg.added.keys.iter().any(|key| key == name) {
                    goes.push(key(name, None));
                }
            }
            "Another address".to_string()
        }
        Pick::Engine(_) | Pick::Off => return None,
    };
    stays.push(Staying {
        kind: Kept::Recordings,
        says: "Voice keeps no recording of what you say, so there is none to delete.".into(),
    });
    Some(Removal {
        option: pick.id(),
        name,
        applied: false,
        goes,
        stays,
    })
}

/// Nobody writes live for money until the person says yes again.
pub fn forget_the_yes(stored: &mut Value) {
    if let Some(stt) = stored.get_mut("stt").and_then(Value::as_object_mut) {
        stt.remove("live_words_from");
    }
}

/// `stored` without the service: the sides that used it are off, never
/// another service or a model by themselves.
pub fn forget(stored: &mut Value, pick: &Pick, removal: &Removal) {
    if stored["stt"]["live_words_from"] == pick.id() {
        forget_the_yes(stored);
    }
    let off = removal.sides();
    for (side, section) in [(Side::Listening, "stt"), (Side::Reading, "tts")] {
        if off.contains(&side) {
            put(stored, section, &["backend"], json!("off"));
            put(stored, section, &["chosen"], json!(true));
            if *pick != Pick::Address {
                unset(stored, section, "router", &["model", "voice", "voice_name"]);
            }
        }
        if *pick == Pick::Address {
            unset(
                stored,
                section,
                "openai",
                &["base_url", "model", "api_key", "voice"],
            );
        }
    }
    let gone: Vec<&str> = removal
        .goes
        .iter()
        .filter_map(|going| match going {
            Going::Key { key_name, .. } => Some(key_name.as_str()),
            Going::Worker { worker, .. } => Some(worker.as_str()),
            Going::Choice { .. } => None,
        })
        .collect();
    for list in ["workers", "keys"] {
        let added = stored.get_mut("added").and_then(|it| it.get_mut(list));
        if let Some(added) = added.and_then(Value::as_array_mut) {
            added.retain(|it| !it.as_str().is_some_and(|it| gone.contains(&it)));
        }
    }
}

/// The refusal of a download nobody said yes to yet. It names no language:
/// none was asked for.
pub fn needs_yes(side: Side, spec: &ModelSpec, size_bytes: u64) -> Problem {
    Problem {
        side: Some(side),
        size_bytes: Some(size_bytes),
        model: Some(spec.into()),
        ..Problem::new(
            "model_missing",
            format!(
                "{} is not on the engine yet. It takes a download of {}.",
                spec.name,
                memory::said(size_bytes)
            ),
            &[WayOut::Download, WayOut::Choose],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LIVE: &str = models::DEFAULT_MODEL;
    const V2: &str = models::DEFAULT_FINAL_MODEL;
    const V3: &str = "parakeet-tdt-0.6b-v3";

    fn with(installed: &[&'static str]) -> Facts {
        Facts {
            installed: installed.iter().copied().collect(),
            whisper: true,
            ..Facts::default()
        }
    }

    fn eleven(configured: bool) -> Provider {
        Provider {
            id: "elevenlabs".into(),
            name: "ElevenLabs".into(),
            registered: true,
            configured,
            key_name: Some("ELEVENLABS_API_KEY".into()),
            listens: true,
            reads: true,
            lists_voices: true,
            ..Provider::default()
        }
    }

    fn model(provider: &str, id: &str, word: Option<ModelTrait>) -> RouterSpeechModel {
        let mut model: RouterSpeechModel =
            serde_json::from_value(json!({ "id": id, "provider": provider })).unwrap();
        model.speech.r#trait = word;
        model
    }

    fn engine_with_eleven(configured: bool) -> Facts {
        Facts {
            router: true,
            providers: vec![eleven(configured)],
            listens: vec![
                model("elevenlabs", "scribe_v2", None),
                model("elevenlabs", "scribe_v3", None),
            ],
            reads: vec![
                model("elevenlabs", "eleven_flash_v2_5", Some(ModelTrait::Faster)),
                model(
                    "elevenlabs",
                    "eleven_multilingual_v2",
                    Some(ModelTrait::Better),
                ),
                model("elevenlabs", "eleven_v3", Some(ModelTrait::Better)),
            ],
            ..with(&[])
        }
    }

    fn find<'a>(side: &'a SideChoices, id: &str) -> &'a Choice {
        let found = side.options.iter().find(|option| option.id == id);
        found.unwrap_or_else(|| panic!("{id} is not in {side:?}"))
    }

    #[test]
    fn a_default_choice_does_not_promise_the_route_of_every_language() {
        let facts = engine_with_eleven(true);
        let cfg = WorkerConfig {
            speech: serde_json::from_value(json!({
                "languages":{"en":{"speak":"read","transcribe":{"final":"other::listen"}}},
                "presets":{"read":{"chain":[{"model":"other::read"}]}}
            }))
            .unwrap(),
            ..WorkerConfig::default()
        };
        let voices = reading(&cfg, &facts, None);
        let speech = find(&voices, "engine:host").goes_to.as_ref().unwrap();
        assert!(speech.says.contains("preset"));
        assert!(
            speech
                .says
                .starts_with("The text read aloud stays on your engine.")
        );
        let service = find(&voices, "service:elevenlabs")
            .goes_to
            .as_ref()
            .unwrap();
        assert!(
            service
                .says
                .starts_with("The text read aloud goes to ElevenLabs, under your own account.")
        );
        assert!(service.says.contains("preset"));
        let listeners = listening(&cfg, &facts, None);
        let sound = find(&listeners, "service:elevenlabs")
            .goes_to
            .as_ref()
            .unwrap();
        assert!(
            sound
                .says
                .starts_with("What you say goes to ElevenLabs, under your own account.")
        );
        assert!(sound.says.contains("another provider"));
    }

    /// Choose `pick` as the function does, from the settings of `cfg`.
    fn choose(cfg: &WorkerConfig, facts: &Facts, side: Side, id: &str, wish: Wish) -> WorkerConfig {
        let pick = Pick::parse(id).unwrap();
        let choice = option(cfg, facts, side, &pick).unwrap();
        let mut stored = cfg.to_json();
        apply(&mut stored, cfg, side, &pick, &choice, &wish);
        WorkerConfig::from_json(&stored).unwrap()
    }

    #[test]
    fn the_computer_offers_no_country_that_it_would_not_read_with() {
        let voice = |name: &str, language: &str| HostVoice {
            id: name.into(),
            name: name.into(),
            language: language.into(),
            gender: None,
        };
        let facts = Facts {
            host: true,
            host_voices: vec![
                voice("Samantha", "en-US"),
                voice("Eddy (Finnish (Finland))", "fi-FI"),
                voice("Luciana (Portuguese (Brazil))", "pt-BR"),
                voice("Eddy (Portuguese (Brazil))", "pt-BR"),
            ],
            ..Facts::default()
        };
        let offered = host(&WorkerConfig::default(), &facts, None);
        assert_eq!(offered.countries, ["en-US", "pt-BR"]);
    }

    #[test]
    fn an_engine_of_today_comes_out_with_what_it_has_chosen_and_ready() {
        // The defaults, never touched: nobody pressed anything.
        let cfg = WorkerConfig::default();
        for (installed, chosen, live) in [
            (&[LIVE, V2, V3][..], format!("engine:{V2}"), true),
            (&[LIVE, V2], format!("engine:{V2}"), true),
            (&[LIVE], format!("engine:{LIVE}"), true),
            (&[V2], format!("engine:{V2}"), false),
            (&[V3], format!("engine:{V3}"), false),
        ] {
            let side = listening(&cfg, &with(installed), None);
            assert_eq!(side.chosen.as_ref(), Some(&chosen), "{installed:?}");
            assert!(side.ready, "{installed:?}");
            assert!(find(&side, &chosen).ready);
            let live_words = side.live_words.unwrap();
            assert_eq!(live_words.on, live, "{installed:?}");
            assert_eq!(live_words.sources[0].ready, live);
        }
        let facts = Facts {
            host: true,
            ..with(&[])
        };
        let side = reading(&cfg, &facts, None);
        assert_eq!(
            (side.chosen.as_deref(), side.ready),
            (Some("engine:host"), true)
        );
    }

    #[test]
    fn a_fresh_engine_has_nobody_and_says_what_each_takes() {
        let cfg = WorkerConfig::default();
        let mut facts = with(&[]);
        facts.store = vec![StoreWorker {
            worker: "provider-elevenlabs".into(),
            provider: "elevenlabs".into(),
            listens: true,
            reads: true,
            brings: vec!["llm-router".into(), "state".into()],
            author: Some("iii".into()),
            verified: true,
        }];
        facts.workers = HashSet::from(["state".to_string()]);
        facts.faster = HashMap::from([(V3, 239_093_227)]);
        let side = listening(&cfg, &facts, Some("pt-BR"));
        assert_eq!((side.chosen.as_deref(), side.ready), (None, false));
        let ids: Vec<&str> = side.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "service:elevenlabs",
                "address",
                "engine:zipformer-en-20m",
                "engine:whisper-base",
                "engine:parakeet-tdt-0.6b-v3",
                "off"
            ]
        );
        let service = find(&side, "service:elevenlabs");
        assert_eq!(
            serde_json::to_value(&service.needs).unwrap(),
            json!([
                { "kind": "worker", "worker": "provider-elevenlabs", "name": "ElevenLabs",
                  "brings": ["llm-router"],
                  "says": "Adds provider-elevenlabs to the engine, with llm-router." },
                { "kind": "key", "provider": "elevenlabs", "key_name": "ELEVENLABS_API_KEY",
                  "says": "Add your ElevenLabs key.",
                  "url": "https://elevenlabs.io/app/developers/api-keys",
                  "allow": ["Text to Speech", "Speech to Text", "Voices", "Models", "User"] }
            ])
        );
        assert!(service.by.as_ref().unwrap().verified);
        assert_eq!(
            service.goes_to.as_ref().unwrap().says,
            "What you say goes to ElevenLabs, under your own account."
        );
        // The graphics card's program is in the size.
        let accurate = find(&side, "engine:parakeet-tdt-0.6b-v3");
        let whole = models::find(V3).unwrap().size_bytes() + 239_093_227;
        assert_eq!(accurate.download_bytes, Some(whole));
        assert_eq!(accurate.speaks_language, Some(true));
        assert_eq!(
            find(&side, "engine:zipformer-en-20m").speaks_language,
            Some(false)
        );
        assert_eq!(
            find(&side, "engine:whisper-base").speaks_language,
            Some(true)
        );
        assert!(find(&side, "off").ready);
        // A computer that is small for the accurate one is told so, on that
        // one alone, and not while it is what fills the memory.
        let note = |facts: &Facts, id: &str| {
            let side = listening(&cfg, facts, None);
            find(&side, id).memory_note.clone()
        };
        let mut small = facts.clone();
        small.free_memory = Some(912_000_000);
        assert!(
            note(&small, "engine:parakeet-tdt-0.6b-v3")
                .is_some_and(|note| note.starts_with("Needs about 1.1 GB of memory;"))
        );
        assert_eq!(note(&small, "engine:zipformer-en-20m"), None);
        small.in_memory = vec![V3.to_string()];
        assert_eq!(note(&small, "engine:parakeet-tdt-0.6b-v3"), None);

        let side = reading(&cfg, &facts, None);
        assert_eq!((side.chosen.as_deref(), side.ready), (None, false));
        assert!(matches!(
            find(&side, "engine:host").needs[..],
            [Need::Program { .. }]
        ));
    }

    #[test]
    fn piper_offers_a_voice_for_the_language_until_it_reads() {
        const JOE: &str = "piper-en-us-joe-medium";
        let mut cfg = WorkerConfig::default();
        let offered = |cfg: &WorkerConfig, facts: &Facts, language| {
            let side = reading(cfg, facts, language);
            let piper = find(&side, "engine:piper").clone();
            let id = piper.voice.unwrap().id;
            let size = models::find(&id).unwrap().size_bytes();
            assert_eq!(piper.disk_bytes, Some(size), "{id}");
            let there = facts.installed.contains(id.as_str());
            assert_eq!(piper.download_bytes, (!there).then_some(size), "{id}");
            id
        };
        let nothing = Facts::default();
        for (language, id) in [
            (None, "piper-pt-br-faber-medium"),
            (Some("pt"), "piper-pt-br-faber-medium"),
            (Some("pt-PT"), "piper-pt-pt-tugão-medium"),
            (Some("en"), "piper-en-us-amy-medium"),
            (Some("en-GB"), "piper-en-gb-alan-medium"),
            (Some("de-DE"), "piper-de-de-thorsten-medium"),
            (Some("fr"), "piper-fr-fr-siwis-medium"),
            // Nobody reads it: the configured one, and `speaks_language` says no.
            (Some("tlh"), "piper-pt-br-faber-medium"),
        ] {
            assert_eq!(offered(&cfg, &nothing, language), id, "{language:?}");
        }
        // One that is there needs no download.
        let there = Facts {
            installed: HashSet::from([JOE]),
            ..Facts::default()
        };
        assert_eq!(offered(&cfg, &there, Some("en")), JOE);
        // The person's own of before, and the one that reads.
        cfg.tts.piper.model = JOE.into();
        assert_eq!(offered(&cfg, &nothing, Some("en")), JOE);
        cfg.tts.backend = TtsBackend::Piper;
        assert_eq!(offered(&cfg, &nothing, Some("pt-BR")), JOE);
    }

    #[test]
    fn a_provider_somebody_made_appears_by_itself() {
        let facts = Facts {
            router: true,
            providers: vec![
                Provider {
                    id: "acme".into(),
                    name: "Acme Speech".into(),
                    registered: true,
                    configured: true,
                    local: true,
                    reads: true,
                    ..Provider::default()
                },
                eleven(false),
            ],
            reads: vec![model("acme", "acme::one", None)],
            ..with(&[])
        };
        let cfg = WorkerConfig::default();
        let side = reading(&cfg, &facts, None);
        // One that works stands before one that needs a key.
        assert_eq!(side.options[0].id, "service:acme");
        let acme = &side.options[0];
        assert!(acme.ready);
        assert_eq!(acme.model.as_deref(), Some("one"));
        assert_eq!(acme.voices, Some(Voices::Type));
        let goes_to = acme.goes_to.as_ref().unwrap();
        assert_eq!(goes_to.place, Place::Engine);
        assert_eq!(
            goes_to.says,
            "The text read aloud goes to Acme Speech, at an address of the engine's own computer."
        );
        assert!(
            !listening(&cfg, &facts, None)
                .options
                .iter()
                .any(|o| o.id == "service:acme")
        );
        assert!(matches!(side.options[1].needs[..], [Need::Key { .. }]));

        let cfg = choose(&cfg, &facts, Side::Reading, "service:acme", Wish::default());
        assert_eq!(cfg.tts.router.model, "acme::one");
    }

    #[test]
    fn two_words_stand_for_two_models_and_never_for_three() {
        let side = reading(&WorkerConfig::default(), &engine_with_eleven(true), None);
        let option = find(&side, "service:elevenlabs");
        assert_eq!(option.model.as_deref(), Some("eleven_multilingual_v2"));
        let words: Vec<_> = option.models.iter().map(|model| model.r#trait).collect();
        assert_eq!(
            words,
            [Some(ModelTrait::Faster), Some(ModelTrait::Better), None]
        );
        let side = listening(&WorkerConfig::default(), &engine_with_eleven(true), None);
        let option = find(&side, "service:elevenlabs");
        assert_eq!(option.model.as_deref(), Some("scribe_v3"));
    }

    #[test]
    fn a_service_is_chosen_with_its_voice_and_the_other_side_stays() {
        let facts = engine_with_eleven(true);
        let mira = Named {
            id: "Demo0Voice0Id0000001".into(),
            name: "Mira".into(),
        };
        let wish = Wish {
            voice: Some(mira.clone()),
            ..Wish::default()
        };
        let before = WorkerConfig::default();
        let cfg = choose(&before, &facts, Side::Reading, "service:elevenlabs", wish);
        assert_eq!(cfg.stt, before.stt);
        assert_eq!(cfg.tts.router.model, "elevenlabs::eleven_multilingual_v2");
        let side = reading(&cfg, &facts, None);
        assert_eq!(side.chosen.as_deref(), Some("service:elevenlabs"));
        assert!(side.ready);
        assert_eq!(find(&side, "service:elevenlabs").voice, Some(mira.clone()));

        // Another model keeps the voice, and no wish keeps both.
        let wish = Wish {
            model: Some("eleven_flash_v2_5".into()),
            ..Wish::default()
        };
        let cfg = choose(&cfg, &facts, Side::Reading, "service:elevenlabs", wish);
        let cfg = choose(
            &cfg,
            &facts,
            Side::Reading,
            "service:elevenlabs",
            Wish::default(),
        );
        assert_eq!(cfg.tts.router.model, "elevenlabs::eleven_flash_v2_5");
        assert_eq!(cfg.tts.router.voice_name, "Mira");
        assert_eq!(
            reading_voice(&cfg, &Pick::Service("elevenlabs".into())),
            Some(mira.id)
        );
        assert_eq!(reading_voice(&cfg, &Pick::Service("acme".into())), None);
    }

    #[test]
    fn live_words_are_off_with_a_service_unless_the_person_left_them_on() {
        let mut facts = engine_with_eleven(true);
        facts.installed = HashSet::from([LIVE]);
        let cfg = WorkerConfig::default();
        let id = "service:elevenlabs";
        let chosen = choose(&cfg, &facts, Side::Listening, id, Wish::default());
        assert!(!chosen.stt.live_words);
        let side = listening(&chosen, &facts, None);
        assert!(!side.live_words.as_ref().unwrap().on);
        assert_eq!(find(&side, id).live_from, ["engine:zipformer-en-20m"]);
        assert!(find(&side, "engine:zipformer-en-20m").live_from.is_empty());

        let on = Wish {
            live_words: Some(true),
            ..Wish::default()
        };
        let chosen = choose(&cfg, &facts, Side::Listening, id, on);
        let live = listening(&chosen, &facts, None).live_words.unwrap();
        assert_eq!(
            (live.on, live.from.as_deref()),
            (true, Some("engine:zipformer-en-20m"))
        );
        // Back on the engine they are on by themselves, as today.
        let back = choose(
            &chosen,
            &facts,
            Side::Listening,
            "engine:whisper-base",
            Wish::default(),
        );
        assert!(back.stt.live_words);
        assert_eq!(back.stt.whisper_cpp.model, "whisper-base");
    }

    #[test]
    fn a_service_shows_live_words_when_it_can_and_was_asked_to() {
        const ENGINE: &str = "engine:zipformer-en-20m";
        let id = "service:elevenlabs";
        let asked = |by_service| Wish {
            live_words: Some(true),
            live_by_service: by_service,
            ..Wish::default()
        };
        let mut facts = engine_with_eleven(true);
        facts.installed = HashSet::from([LIVE]);
        let cfg = WorkerConfig::default();
        let sources = |facts: &Facts, cfg: &WorkerConfig| {
            let side = listening(cfg, facts, None);
            let others = side.options.iter().filter(|option| option.id != id);
            assert!(others.flat_map(|o| &o.live_from).all(|from| from == ENGINE));
            (find(&side, id).live_from.clone(), side.live_words.unwrap())
        };
        // Its worker is of before there were any, or its models are.
        assert_eq!(sources(&facts, &cfg).0, [ENGINE]);
        facts.providers[0].listens_live = true;
        assert_eq!(sources(&facts, &cfg).0, [ENGINE]);
        for model in &mut facts.listens {
            model.speech.streaming = true;
        }

        let (from, live) = sources(&facts, &cfg);
        assert_eq!(from, [ENGINE, id]);
        let its = &live.sources[1];
        assert_eq!(
            (its.id.as_str(), its.kind, its.ready),
            (id, Kind::Service, true)
        );
        assert!(its.charges.as_ref().unwrap().contains("silence too"));
        assert_eq!(live.sources[0].charges, None);
        // A model that can says nothing of the worker that is here.
        facts.providers[0].listens_live = false;
        assert_eq!(sources(&facts, &cfg).0, [ENGINE]);
        facts.providers[0].listens_live = true;
        facts.providers[0].local = true;
        assert!(sources(&facts, &cfg).1.sources[1].charges.is_some());
        facts.providers[0].local = false;

        let on = choose(&cfg, &facts, Side::Listening, id, asked(true));
        assert_eq!(on.live_service(), Some("elevenlabs"));
        let (_, live) = sources(&facts, &on);
        assert_eq!((live.on, live.from.as_deref()), (true, Some(id)));
        // Nothing of the engine is loaded for it.
        assert!(!plan_among(&on, Some("en"), &|_| true).unwrap().live);

        // Another source, or another service: it hears nothing more live.
        let by_engine = choose(&on, &facts, Side::Listening, id, asked(false));
        assert_eq!(by_engine.live_service(), None);
        let (_, live) = sources(&facts, &by_engine);
        assert_eq!(live.from.as_deref(), Some(ENGINE));
        let off = choose(&on, &facts, Side::Listening, id, Wish::default());
        assert!(off.live_service().is_none() && !off.stt.live_words);
        let mut other = on.clone();
        other.stt.router.model = "acme::one".into();
        assert_eq!(other.live_service(), None);
        // Turned off by another screen, which knows nothing of who wrote them.
        let mut quiet = on.clone();
        quiet.stt.live_words = false;
        assert_eq!(quiet.live_service(), None);
        assert!(!sources(&facts, &quiet).1.on);
        // What is left of the yes in these is told from one that holds.
        let old = [&on, &by_engine, &off, &other, &quiet].map(WorkerConfig::has_an_old_yes);
        assert_eq!(old, [false, false, false, true, true]);

        // Its key is gone: it is not offered, and nothing says it is on.
        facts.providers[0].configured = false;
        let (from, live) = sources(&facts, &on);
        assert_eq!((from.len(), live.on, live.from), (1, false, None));
    }

    #[test]
    fn each_model_of_the_engine_is_kept_as_the_settings_know_it() {
        let cfg = WorkerConfig::default();
        let facts = with(&[LIVE, V3, "whisper-base"]);
        for id in [
            "engine:zipformer-en-20m",
            "engine:parakeet-tdt-0.6b-v3",
            "engine:whisper-base",
        ] {
            let chosen = choose(&cfg, &facts, Side::Listening, id, Wish::default());
            let side = listening(&chosen, &facts, None);
            assert_eq!((side.chosen.as_deref(), side.ready), (Some(id), true));
            // Gone from the disk since: it stays the choice, and says so.
            let side = listening(&chosen, &with(&[]), None);
            assert_eq!((side.chosen.as_deref(), side.ready), (Some(id), false));
            assert!(matches!(find(&side, id).needs[..], [Need::Download { .. }]));
        }
        let off = choose(&cfg, &facts, Side::Listening, "off", Wish::default());
        let side = listening(&off, &facts, None);
        assert_eq!((side.chosen.as_deref(), side.ready), (Some("off"), true));
    }

    #[test]
    fn a_server_of_the_person_s_own_shows_its_reference_and_never_a_key() {
        let facts = with(&[]);
        let cfg = WorkerConfig::default();
        let side = reading(&cfg, &facts, None);
        assert!(matches!(
            find(&side, "address").needs[..],
            [Need::Address { .. }]
        ));
        let wish = Wish {
            model: Some("kokoro".into()),
            address: Some("https://speech.example.com/v1".into()),
            key_ref: Some("secret://VOICE_READING_KEY".into()),
            voice: Some(Named {
                id: "mira".into(),
                name: "mira".into(),
            }),
            ..Wish::default()
        };
        let cfg = choose(&cfg, &facts, Side::Reading, "address", wish);
        let side = reading(&cfg, &facts, None);
        let option = find(&side, "address");
        assert!(side.ready && option.ready);
        assert_eq!(
            option.key_ref.as_deref(),
            Some("secret://VOICE_READING_KEY")
        );
        assert_eq!(option.voices, Some(Voices::Type));
        assert_eq!(
            option.goes_to.as_ref().unwrap().says,
            "The text read aloud goes to speech.example.com."
        );
        // Kept in clear by an older version.
        let mut old = cfg.clone();
        old.tts.openai.api_key = "sk-secret-tail".into();
        let shown = serde_json::to_string(&reading(&old, &facts, None)).unwrap();
        assert!(!shown.contains("secret-tail"));
    }

    #[test]
    fn a_service_whose_worker_went_stays_on_the_list() {
        let eleven = "provider-elevenlabs";
        let facts = engine_with_eleven(true);
        let cfg = WorkerConfig::default();
        let cfg = choose(
            &cfg,
            &facts,
            Side::Listening,
            "service:elevenlabs",
            Wish::default(),
        );
        let (adds, comes, stopped) = (
            "Adds provider-elevenlabs to the engine.",
            "ElevenLabs is starting on the engine.",
            "ElevenLabs stopped on the engine. Adding it again starts it.",
        );
        use Standing::{Coming, Stopped};
        use WayOut::{Again, Choose, Install};
        let any: &[WayOut] = &[Again, Install, Choose];
        // Compose answers now, what it says of the worker, the router knows it.
        for (now, standing, listed, says, code, ways_out) in [
            (false, None, false, adds, "worker_away", any),
            (
                true,
                None,
                false,
                adds,
                "worker_missing",
                &[Install, Choose],
            ),
            (true, None, true, adds, "worker_away", any),
            (
                true,
                Some(Coming),
                true,
                comes,
                "worker_away",
                &[Again, Choose],
            ),
            (
                false,
                Some(Coming),
                false,
                comes,
                "worker_away",
                &[Again, Choose],
            ),
            (
                true,
                Some(Stopped),
                true,
                stopped,
                "worker_away",
                &[Install, Choose],
            ),
            (
                false,
                Some(Stopped),
                false,
                stopped,
                "worker_away",
                &[Install, Choose],
            ),
        ] {
            let mut facts = with(&[LIVE, V2]);
            // The registry does not have it here: one the person wrote.
            assert!(facts.missing(&cfg).contains(eleven));
            facts.listed = listed
                .then(|| ("elevenlabs".into(), true))
                .into_iter()
                .collect();
            facts.added = Added::of(&Vec::from_iter(standing.map(|at| (eleven, at))), now);
            let side = listening(&cfg, &facts, None);
            assert_eq!(
                (side.chosen.as_deref(), side.ready),
                (Some("service:elevenlabs"), false)
            );
            let choice = find(&side, "service:elevenlabs");
            let need = serde_json::to_value(&choice.needs[0]).unwrap();
            assert_eq!(need["says"], says);
            assert_eq!(need["installed"] == true, standing == Some(Coming));
            assert_eq!(need["stopped"] == true, standing == Some(Stopped));
            let problem = refusal(&facts, Side::Listening, choice).unwrap();
            assert_eq!((&*problem.code, &*problem.ways_out), (code, ways_out));
            assert!(problem.message.starts_with("ElevenLabs "));
            let stops = problem.message.contains("stopped");
            assert_eq!(stops, standing == Some(Stopped), "{}", problem.message);
        }
    }

    #[test]
    fn a_worker_that_comes_back_is_not_offered_and_one_that_stopped_is() {
        let cfg = WorkerConfig::default();
        let mut facts = with(&[]);
        facts.store = vec![StoreWorker {
            worker: "provider-elevenlabs".into(),
            provider: "elevenlabs".into(),
            listens: true,
            reads: true,
            brings: vec!["llm-router".into(), "state".into()],
            author: None,
            verified: true,
        }];
        let names = |names: &[&str]| -> HashSet<String> {
            names.iter().map(|name| name.to_string()).collect()
        };
        facts.workers = names(&["state"]);
        let missing = facts.missing(&cfg);
        assert_eq!(missing, names(&["provider-elevenlabs", "llm-router"]));

        let all = |standing| {
            Added::of(
                &[("provider-elevenlabs", standing), ("llm-router", standing)],
                true,
            )
        };
        facts.added = all(Standing::Coming);
        let needs = |facts: &Facts| {
            let side = reading(&cfg, facts, None);
            serde_json::to_value(&find(&side, "service:elevenlabs").needs).unwrap()
        };
        let away = json!({ "kind": "worker", "worker": "provider-elevenlabs", "name": "ElevenLabs",
            "brings": [], "installed": true,
            "says": "ElevenLabs is starting on the engine." });
        let shown = needs(&facts);
        assert_eq!((&shown[0], &shown[1]["kind"]), (&away, &json!("key")));
        // The router has its key all the while.
        facts.listed = HashMap::from([("elevenlabs".into(), true)]);
        assert_eq!(needs(&facts), json!([away]));
        // Nor does one that stopped ask for it, or bring what was added.
        facts.added = all(Standing::Stopped);
        let stopped = json!({ "kind": "worker", "worker": "provider-elevenlabs", "name": "ElevenLabs",
            "brings": [], "stopped": true,
            "says": "ElevenLabs stopped on the engine. Adding it again starts it." });
        assert_eq!(needs(&facts), json!([stopped]));
        // One that was never added asks for the key of before.
        let router = |standing| Added::of(&[("llm-router", standing)], true);
        facts.added = router(Standing::Coming);
        let shown = needs(&facts);
        assert_eq!(shown[0]["says"], "Adds provider-elevenlabs to the engine.");
        assert_eq!(shown[1]["kind"], "key");

        // The router alone is away.
        let mut facts = Facts {
            router: false,
            added: router(Standing::Coming),
            ..engine_with_eleven(true)
        };
        assert_eq!(facts.missing(&cfg), names(&["llm-router"]));
        let need = json!({ "kind": "worker", "worker": "llm-router", "name": "llm-router", "brings": [],
            "installed": true, "says": "llm-router is starting on the engine." });
        assert_eq!(needs(&facts), json!([need]));
        facts.added = router(Standing::Stopped);
        let need = json!({ "kind": "worker", "worker": "llm-router", "name": "llm-router", "brings": [],
            "stopped": true, "says": "llm-router stopped on the engine. Adding it again starts it." });
        assert_eq!(needs(&facts), json!([need]));
        facts.router = true;
        assert_eq!(facts.missing(&cfg), names(&[]));
    }

    fn told(removal: &Removal) -> Vec<String> {
        let value = serde_json::to_value(removal).unwrap();
        let kinds = |list: &str| {
            let rows = value[list].as_array().unwrap().iter();
            rows.map(|row| format!("{list} {}", row["kind"].as_str().unwrap()))
                .collect::<Vec<_>>()
        };
        [kinds("goes"), kinds("stays")].concat()
    }

    #[test]
    fn what_voice_put_there_goes_with_the_service_and_the_rest_stays() {
        let mut facts = engine_with_eleven(true);
        facts.workers = HashSet::from(["provider-elevenlabs".to_string()]);
        facts.chats = Some(HashSet::new());
        facts.installed = HashSet::from([LIVE, V2]);
        let pick = Pick::Service("elevenlabs".into());
        let id = "service:elevenlabs";
        let cfg = WorkerConfig::default();
        let cfg = choose(&cfg, &facts, Side::Listening, id, Wish::default());
        let mut stored = choose(&cfg, &facts, Side::Reading, id, Wish::default()).to_json();
        note_added(&mut stored, "workers", "provider-elevenlabs");
        note_added(&mut stored, "keys", "ELEVENLABS_API_KEY");
        note_added(&mut stored, "keys", "ELEVENLABS_API_KEY");
        let cfg = WorkerConfig::from_json(&stored).unwrap();
        assert_eq!(cfg.added.keys.len(), 1);

        let all = removal(&cfg, &facts, &pick).unwrap();
        assert_eq!(
            told(&all),
            [
                "goes choice",
                "goes key",
                "goes worker",
                "stays account",
                "stays recordings"
            ]
        );
        forget(&mut stored, &pick, &all);
        let after = WorkerConfig::from_json(&stored).unwrap();
        assert_eq!(after.added, Default::default());
        assert_eq!(after.tts.router.model, "");
        // Off, though a model of the engine could do it: that is the
        // person's to choose.
        for side in [
            listening(&after, &facts, None),
            reading(&after, &facts, None),
        ] {
            assert_eq!(side.chosen.as_deref(), Some("off"));
        }

        // It was there before Voice.
        let mut before = cfg.clone();
        before.added = Default::default();
        let removal_of = |cfg: &WorkerConfig, facts: &Facts| removal(cfg, facts, &pick).unwrap();
        let kept = removal_of(&before, &facts);
        assert_eq!(
            told(&kept),
            [
                "goes choice",
                "stays worker",
                "stays account",
                "stays recordings"
            ]
        );
        // The Chat has models of it.
        facts.chats = Some(HashSet::from(["elevenlabs".to_string()]));
        let kept = removal_of(&cfg, &facts);
        assert_eq!(told(&kept)[..2], ["goes choice", "stays worker"]);
        assert!(kept.stays[0].says.contains("the Chat has models of it"));
        // The router was slow: nothing the Chat may need goes.
        facts.chats = None;
        let kept = removal_of(&cfg, &facts);
        assert_eq!(told(&kept)[..2], ["goes choice", "stays worker"]);
        assert!(kept.stays[0].says.contains("did not say whether the Chat"));
        // What came with the worker stays, and is named.
        facts.chats = Some(HashSet::new());
        facts.store = vec![StoreWorker {
            worker: "provider-elevenlabs".into(),
            provider: "elevenlabs".into(),
            listens: true,
            reads: true,
            brings: vec!["llm-router".into(), "state".into(), "other".into()],
            author: None,
            verified: true,
        }];
        for name in ["llm-router", "state"] {
            facts.workers.insert(name.to_string());
        }
        let gone = removal_of(&cfg, &facts);
        assert_eq!(told(&gone)[2..4], ["goes worker", "stays worker"]);
        assert!(gone.stays[0].says.contains(": llm-router, state."));
        assert_eq!(removal(&cfg, &facts, &Pick::Engine(HOST.into())), None);
    }

    #[test]
    fn the_address_goes_with_its_key() {
        let facts = with(&[]);
        let wish = Wish {
            model: Some("whisper-1".into()),
            address: Some("https://speech.example.com/v1".into()),
            key_ref: Some("secret://VOICE_LISTENING_KEY".into()),
            ..Wish::default()
        };
        let cfg = choose(
            &WorkerConfig::default(),
            &facts,
            Side::Listening,
            "address",
            wish,
        );
        let mut stored = cfg.to_json();
        note_added(&mut stored, "keys", "VOICE_LISTENING_KEY");
        let cfg = WorkerConfig::from_json(&stored).unwrap();
        let gone = removal(&cfg, &facts, &Pick::Address).unwrap();
        assert_eq!(told(&gone), ["goes choice", "goes key", "stays recordings"]);
        forget(&mut stored, &Pick::Address, &gone);
        let after = WorkerConfig::from_json(&stored).unwrap();
        assert_eq!(after.stt.openai, WorkerConfig::default().stt.openai);
        assert_eq!(after.stt.backend, SttBackend::Off);
        assert_eq!(after.tts, WorkerConfig::default().tts);
    }

    #[test]
    fn the_clean_up_says_where_the_text_goes() {
        let mut facts = with(&[]);
        let cfg = WorkerConfig::default();
        let says = |cfg: &WorkerConfig, facts: &Facts| cleanup(cfg, facts).says;
        assert!(says(&cfg, &facts).contains("once you have one"));
        let acme = Tidier {
            id: "acme".into(),
            name: "Acme".into(),
            model: "small-1".into(),
            local: false,
        };
        facts.tidies = Some(acme.clone());
        assert_eq!(
            says(&cfg, &facts),
            "The text then goes to Acme, whose model small-1 tidies it."
        );
        let mut off = cfg.clone();
        off.stt.cleanup.enabled = false;
        assert_eq!(says(&off, &facts), "The text stays as it was heard.");
        // Who it would be is told before it is turned on, and whether to ask.
        let by =
            |facts: &Facts| serde_json::to_value(cleanup(&off, facts)).unwrap()["provider"].take();
        assert_eq!(by(&facts), json!({ "id": "acme", "name": "Acme" }));
        facts.tidies = Some(Tidier {
            local: true,
            ..acme.clone()
        });
        assert_eq!(by(&facts)["local"], true);
        facts.tidies = Some(Tidier {
            id: String::new(),
            ..acme
        });
        assert_eq!(by(&facts), Value::Null);
        assert_eq!(
            says(&cfg, &facts),
            "The text then goes to small-1, a chat model that tidies it."
        );
    }

    #[test]
    fn a_choice_changes_nothing_else_in_the_settings() {
        let facts = engine_with_eleven(true);
        let cfg = WorkerConfig::default();
        let pick = Pick::parse("service:elevenlabs").unwrap();
        let choice = option(&cfg, &facts, Side::Reading, &pick).unwrap();
        let mut stored =
            json!({ "models_dir": "${MODELS}", "tts": { "router": { "format": "wav" } } });
        apply(
            &mut stored,
            &cfg,
            Side::Reading,
            &pick,
            &choice,
            &Wish::default(),
        );
        assert_eq!(
            stored,
            json!({ "models_dir": "${MODELS}", "setup_completed": true, "tts": {
                "backend": "router", "chosen": true,
                "router": { "format": "wav", "model": "elevenlabs::eleven_multilingual_v2", "voice": "", "voice_name": "" } } })
        );
    }

    #[test]
    fn choosing_one_side_does_not_choose_the_other() {
        let facts = engine_with_eleven(true);
        let pick = Pick::parse("service:elevenlabs").unwrap();
        let after = |setup_completed: bool, side: Side| {
            let cfg = WorkerConfig {
                setup_completed,
                ..WorkerConfig::default()
            };
            let mut stored = json!({ "setup_completed": setup_completed });
            let choice = option(&cfg, &facts, side, &pick).unwrap();
            apply(&mut stored, &cfg, side, &pick, &choice, &Wish::default());
            WorkerConfig::from_json(&stored).unwrap()
        };
        let cfg = after(false, Side::Reading);
        assert_eq!(chosen_listening(&cfg, &facts), None);
        let cfg = after(false, Side::Listening);
        assert_eq!(chosen_reading(&cfg, &facts), None);
        // The setup of an older version chose both, and they stay chosen.
        let v2 = Pick::Engine(V2.to_string());
        let cfg = after(true, Side::Reading);
        assert_eq!(chosen_listening(&cfg, &facts), Some(v2));
        let cfg = after(true, Side::Listening);
        let host = Pick::Engine(HOST.to_string());
        assert_eq!(chosen_reading(&cfg, &facts), Some(host));
    }

    #[test]
    fn an_id_is_read_whole_or_not_at_all() {
        for id in ["off", "address", "service:acme", "engine:host"] {
            assert_eq!(Pick::parse(id).unwrap().id(), id);
        }
        for bad in ["", "acme", "service:", "engine:", "model:acme"] {
            assert_eq!(Pick::parse(bad), None, "{bad}");
        }
    }
}
