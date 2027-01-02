//! Everything a function handler / loop step needs. Clients are built per
//! call from the live config snapshot so a hot-reloaded timeout takes effect
//! on the next call.

use std::sync::Arc;

use iii_sdk::IIIClient;

use crate::bindings::BindingStore;
use crate::clients::{ContextClient, EngineClient, RouterClient, SessionClient};
use crate::config::WorkerConfig;
use crate::configuration::ConfigCell;
use crate::discovery::{FunctionsCell, FunctionsSnapshot};
use crate::events::TurnEvents;
use crate::folders::FolderStore;
use crate::hooks::HookRegistry;
use crate::locks::{SessionLocks, TurnCancels};
use crate::projects::ProjectsStore;
use crate::skills::{SkillsCell, SkillsSnapshot};

#[derive(Clone)]
pub struct Deps {
    pub iii: Arc<IIIClient>,
    pub config: ConfigCell,
    pub functions: FunctionsCell,
    pub skills: SkillsCell,
    pub events: TurnEvents,
    pub hooks: HookRegistry,
    pub locks: SessionLocks,
    pub cancels: TurnCancels,
    pub topology: Arc<tokio::sync::Mutex<()>>,
    /// Taken before `topology` by a takeover of a held observer id
    /// ([`crate::bindings::gc`]), so only one at a time queues for that lock.
    pub takeovers: Arc<tokio::sync::Mutex<()>>,
    pub deletion_commands: SessionLocks,
    pub turn_activity: SessionLocks,
    pub deletion_changed: Arc<tokio::sync::Notify>,
    /// Memoized "no tombstone on this session or its ancestors" answers,
    /// invalidated by every guard write in this process; see [`crate::liveness`].
    pub liveness: crate::liveness::LivenessMemo,
    pub deletion_events: crate::deletion_events::DeletionEvents,
    /// Sessions whose step executes in this process (orphan recovery).
    pub inflight: crate::inflight::InflightSteps,
    /// Bindings, by id, whose delivery runs in this process from its claim to
    /// its retirement; the binding pass leaves those records to the delivery.
    pub deliveries: crate::inflight::InflightSteps,
    /// Conversations being named in this process ([`crate::titles`]).
    pub titling: crate::inflight::InflightSteps,
    /// Harness-owned JSON saved-folder catalogue (`harness::folders`),
    /// serialized across concurrent console requests while allowing its
    /// configured file path to hot-reload.
    pub folders: FolderStore,
    /// Harness-owned JSON chat-projects store (`harness::projects`).
    pub projects: ProjectsStore,
    /// The context pane's per-session transcript indexes
    /// (`harness::context-items`).
    pub context_items: crate::context_items::ContextIndex,
    /// What the workers know of the conversations asked about
    /// (`harness::context-widgets`).
    pub context_widgets: crate::context_widgets::Hub,
    /// Handles of the binding observers this process created; see
    /// [`crate::bindings::ObserverHandles`].
    pub observer_handles: crate::bindings::ObserverHandles,
    /// The binding re-observe tasks running; see
    /// [`crate::bindings::ObservingAgain`].
    pub observing_again: crate::bindings::ObservingAgain,
    /// One deadline timer per binding with an `expires_at`
    /// ([`crate::bindings::expiry`]); the binding store cancels a binding's
    /// timer whenever it deletes the record.
    pub expiry_timers: crate::timer::OneShots,
    /// Who observes which session's end, when a session that waits is looked at
    /// again, and one look at a time per session; see [`crate::finished`].
    pub finished: crate::finished::Observers,
    pub finished_timers: crate::timer::OneShots,
    pub finished_locks: SessionLocks,
    /// When the collected events of a standing rule go out, by binding id; see
    /// [`crate::bindings::brake`].
    pub collect_timers: crate::timer::OneShots,
    /// The rules whose collected events wait for the end of a turn; see
    /// [`crate::bindings::turn_ends`].
    pub turn_ends: crate::bindings::turn_ends::TurnEnds,
    /// One writer of a rule's brake at a time, by binding id: a flood would
    /// lose its compare-and-set again and again.
    pub brake_locks: SessionLocks,
    pub ask_timers: crate::timer::OneShots,
    /// Coalesced signals for the recovery passes the engine's worker
    /// connect/disconnect/announce feed drives; see [`crate::engine_events`].
    pub kicks: crate::engine_events::RecoveryKicks,
    /// Explicit compactions running in this process; see [`crate::compaction`].
    pub compactions: crate::compaction::Compactions,
    /// Harness id to the namespace that runs it, from the last catalogue
    /// read; see [`crate::functions::harnesses::Routes`].
    pub routes: crate::functions::harnesses::Routes,
    /// Timers and registry-absence marks of turns other harnesses run; see
    /// [`crate::functions::ext_turn`].
    pub ext_turns: crate::functions::ext_turn::ExtTurns,
    /// This harness's own connection, once proven; see [`crate::calling_chat`].
    pub own_connection: crate::calling_chat::OwnConnection,
    /// What waits on a person, across sessions; see [`crate::needs_you`].
    pub needs_you: crate::needs_you::NeedsYou,
    /// Which chats stand at a usage limit; see [`crate::limit_wait`].
    pub limit_waits: crate::limit_wait::LimitWaits,
    /// The private forms agents asked a person to fill in; see
    /// [`crate::private_form`].
    pub private_forms: crate::private_form::Forms,
    /// The jobs `shell::exec_bg` left running, by conversation; see
    /// [`crate::background`].
    pub background: crate::background::Background,
    /// The state of `harness::accounts::*` (harness-hub W1): the sign-ins,
    /// the accounts made for them, and the event's coalescing.
    pub accounts_facade: crate::accounts_facade::Hub,
    /// Which sessions are side chats that consult another harness's
    /// conversation, as read so far; see [`crate::side_chat::consult`].
    pub consults: crate::side_chat::consult::Consults,
    /// The spoken messages whose person stopped speaking; see
    /// [`crate::side_chat::consult::talk`].
    pub settled: crate::side_chat::consult::talk::Settled,
    /// The calls made outside a turn that wait for the person's yes; see
    /// [`crate::functions::outside`].
    pub outside: crate::functions::outside::Asks,
}

impl Deps {
    pub fn new(
        iii: Arc<IIIClient>,
        config: ConfigCell,
        functions: FunctionsCell,
        skills: SkillsCell,
        events: TurnEvents,
        hooks: HookRegistry,
    ) -> Self {
        let deletion_events = crate::deletion_events::DeletionEvents::new(&iii);
        let cancels = hooks.cancels.clone();
        Self {
            topology: Arc::new(tokio::sync::Mutex::new(())),
            takeovers: Arc::new(tokio::sync::Mutex::new(())),
            deletion_commands: SessionLocks::new(),
            turn_activity: SessionLocks::new(),
            deletion_changed: Arc::new(tokio::sync::Notify::new()),
            liveness: crate::liveness::LivenessMemo::new(),
            deletion_events,
            iii,
            config,
            functions,
            skills,
            events,
            hooks,
            locks: SessionLocks::new(),
            cancels,
            inflight: crate::inflight::InflightSteps::new(),
            deliveries: crate::inflight::InflightSteps::new(),
            titling: crate::inflight::InflightSteps::new(),
            folders: FolderStore::default(),
            projects: ProjectsStore::default(),
            context_items: crate::context_items::ContextIndex::default(),
            context_widgets: crate::context_widgets::Hub::default(),
            observer_handles: crate::bindings::ObserverHandles::default(),
            observing_again: crate::bindings::ObservingAgain::default(),
            expiry_timers: crate::timer::OneShots::new(),
            finished: crate::finished::Observers::default(),
            finished_timers: crate::timer::OneShots::new(),
            finished_locks: SessionLocks::new(),
            collect_timers: crate::timer::OneShots::new(),
            turn_ends: crate::bindings::turn_ends::TurnEnds::default(),
            brake_locks: SessionLocks::new(),
            ask_timers: crate::timer::OneShots::new(),
            kicks: crate::engine_events::RecoveryKicks::default(),
            compactions: crate::compaction::Compactions::default(),
            routes: crate::functions::harnesses::Routes::default(),
            ext_turns: crate::functions::ext_turn::ExtTurns::default(),
            own_connection: crate::calling_chat::OwnConnection::default(),
            needs_you: crate::needs_you::NeedsYou::default(),
            limit_waits: crate::limit_wait::LimitWaits::default(),
            private_forms: crate::private_form::Forms::default(),
            background: crate::background::Background::default(),
            accounts_facade: crate::accounts_facade::Hub::default(),
            consults: crate::side_chat::consult::Consults::default(),
            settled: crate::side_chat::consult::talk::Settled::default(),
            outside: crate::functions::outside::Asks::default(),
        }
    }

    /// The current config snapshot (cheap `Arc` clone).
    pub async fn cfg(&self) -> Arc<WorkerConfig> {
        self.config.read().await.clone()
    }

    /// The boundary stamped on a scoped call to `function_id`: the configured
    /// [`WorkerConfig::filesystem_boundary`] over the hook-detected one. A turn
    /// that asked to be held to its folder is, over both, and so is one that
    /// asks first: what it reads unasked is in its folder.
    pub async fn filesystem_boundary(
        &self,
        function_id: &str,
        turn: Option<&crate::types::turn::TurnRecord>,
    ) -> crate::filesystem_scope::FilesystemBoundary {
        if turn.is_some_and(|turn| turn.options.keeps_to_folder() || turn.asks_first().is_some()) {
            return crate::filesystem_scope::FilesystemBoundary::Workspace;
        }
        crate::filesystem_scope::effective_boundary(
            self.cfg().await.filesystem_boundary,
            self.hooks.filesystem_boundary(function_id).await,
        )
    }

    /// The current cached function-registry snapshot (cheap `Arc` clone). Kept
    /// live by the `engine::on-functions-changed` observer and by worker
    /// announces; see [`crate::discovery`].
    /// Carries both the callable set (`.functions`) and its `.generation`.
    pub async fn functions(&self) -> Arc<FunctionsSnapshot> {
        self.functions.read().await.clone()
    }

    /// True only when the registry snapshot is loaded and does not list
    /// `function_id`, internal ids included. Optional workers (the approval
    /// gate) are then skipped without a call: calling an unregistered function
    /// is an engine error every time, which Sentinel reports as an issue. An
    /// unseeded snapshot answers false, so the caller calls as before.
    pub async fn function_known_absent(&self, function_id: &str) -> bool {
        crate::discovery::known_absent(&*self.functions().await, function_id)
    }

    pub async fn skills(&self) -> Arc<SkillsSnapshot> {
        self.skills.read().await.clone()
    }

    pub async fn session(&self) -> SessionClient {
        let cfg = self.cfg().await;
        SessionClient::of(self, cfg.session_timeout_ms)
    }

    pub async fn context(&self) -> ContextClient {
        let cfg = self.cfg().await;
        ContextClient::new(self.iii.clone(), cfg.context_timeout_ms)
    }

    pub async fn router(&self) -> RouterClient {
        let cfg = self.cfg().await;
        RouterClient::new(
            self.iii.clone(),
            cfg.router_timeout_ms,
            cfg.stream_coalesce_ms,
        )
    }

    pub async fn engine(&self) -> EngineClient {
        let cfg = self.cfg().await;
        EngineClient::new(self.iii.clone(), cfg.dispatch_timeout_ms)
    }

    /// The durable observer-binding store. Built per call like the other
    /// clients so a hot-reloaded timeout applies to the next read.
    pub async fn bindings(&self) -> BindingStore {
        let cfg = self.cfg().await;
        BindingStore::new(
            self.iii.clone(),
            cfg.session_timeout_ms,
            self.events.clone(),
        )
        .with_expiry_timers(self.expiry_timers.clone())
    }
}
