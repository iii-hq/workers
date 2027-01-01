//! What a person does with the agents of the list: installs one, looks at
//! it, goes back to the version before, removes it.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;

use super::bring::{Arrived, Unfinished, bring};
use super::page::{Page, Program, Way};
pub use super::record::Yes;
use super::record::{Version, Versions, folder_of, key};
use super::seal::{Look, Seal};
use super::shelf::ShowRequest;
use super::updates::{Source, Updates};
use super::{Agent, Platform, own, unpack};
use crate::builtin::iii_cli_env;
use crate::cache::ProbeStatus;
use crate::functions::REGISTRY_ON_CHANGED;
use crate::host::Host;
use crate::manager::Manager;
use crate::probe::probe;
use crate::writer::now_ms;

mod automatic;
mod priority;
pub use automatic::UpdatesRequest;

/// For a look into iii's `secrets` worker.
const SECRET_MS: u64 = 10_000;
/// The second yes is waited for this long; then the download goes.
const SECOND_YES: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InstallRequest {
    /// The agent's id in the list.
    pub id: String,
    /// The fingerprint of the page the person said yes to.
    pub fingerprint: String,
    /// Set by iii for a call from a conversation.
    #[serde(default)]
    pub session_id: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerRequest {
    /// The agent's id in the list.
    pub id: String,
    /// The fingerprint the install has, which says what is meant.
    pub fingerprint: String,
    /// Whether to start the program although nobody signed it.
    pub start: bool,
    /// Set by iii for a call from a conversation.
    #[serde(default)]
    pub session_id: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct VersionRequest {
    /// The agent's id in the list.
    pub id: String,
    /// The fingerprint of the version that is meant, as `installed` lists it.
    pub fingerprint: String,
    /// Set by iii for a call from a conversation.
    #[serde(default)]
    pub session_id: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentRequest {
    /// The agent's id in the list.
    pub id: String,
    /// Set by iii for a call from a conversation.
    #[serde(default)]
    pub session_id: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Downloading,
    Checking,
    /// Nobody signed it: it waits for a second yes.
    Unsigned,
    Starting,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Of the page that was said yes to.
    pub fingerprint: String,
    pub step: Step,
    /// How much of the download is here.
    pub bytes: u64,
    pub size: Option<u64>,
    /// Why it failed, for the person.
    pub problem: Option<String>,
    /// The person ended it: no failure to tell them of.
    pub stopped: bool,
    /// It comes from npm.
    pub npm: bool,
}

/// What `status` answers.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Latest {
    Known(Progress),
    /// None of this agent that the worker knows of: it started anew, or the
    /// install was dismissed or removed.
    Unknown {
        id: String,
        step: UnknownStep,
    },
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnknownStep {
    Unknown,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct InstalledAgents {
    pub agents: Vec<InstalledAgent>,
    /// The installs that run, and since the worker started the last one of
    /// each agent that failed. Also of agents not listed above.
    pub installs: Vec<Progress>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct InstalledAgent {
    pub id: String,
    /// The key of its entry; its harness is `acp-<agent>`.
    pub agent: String,
    /// The version that starts. None while nobody has seen the first one.
    pub now: Option<InstalledVersion>,
    /// The version to go back to.
    pub before: Option<InstalledVersion>,
    /// Installed and not seen yet: `seen` lets it take over.
    pub new: Option<InstalledVersion>,
    /// Another version the list has, when the list was read before.
    pub listed: Option<String>,
    /// That one, or else the installed one, comes from npm.
    pub npm: bool,
    /// The files of the version that starts aren't the ones that were
    /// installed any more, so it doesn't: it has to be installed again.
    pub changed: bool,
    pub update_by_itself: bool,
    /// Who last turned automatic updates on. None when off or unknown.
    pub updates_agreed: Option<Yes>,
    pub update_note: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct InstalledVersion {
    pub name: String,
    pub version: String,
    /// Which version is meant in `seen` and `back`.
    pub fingerprint: String,
    pub address: String,
    /// Who signed it, on a Mac.
    pub signed: Option<String>,
    pub installed_at_ms: i64,
    pub updated_from: Option<String>,
    /// Who agreed to the page or to automatic updates, and to its use in chats.
    pub agreed: Option<Yes>,
    pub taken: Option<Yes>,
}

impl InstalledVersion {
    fn of(version: &Version) -> Self {
        Self {
            name: version.name.clone(),
            version: version.version.clone(),
            fingerprint: version.fingerprint.clone(),
            address: version.program.address.clone(),
            signed: version.signed.clone(),
            installed_at_ms: version.installed_at_ms,
            updated_from: version.updated_from.clone(),
            agreed: version.agreed.clone(),
            taken: version.taken.clone(),
        }
    }
}

/// The installs since the worker started, by the agent's id.
#[derive(Default)]
pub(crate) struct Installs {
    runs: Mutex<HashMap<String, Arc<Run>>>,
    /// Manual installs can run together. A background check needs the worker to itself.
    priority: priority::Priority,
    starts: Mutex<HashMap<String, Arc<tokio::sync::RwLock<()>>>>,
    last_check: Mutex<Option<i64>>,
    /// Held while old folders go, and while an install begins: none loses its
    /// folder to the other.
    folders: tokio::sync::Mutex<()>,
    /// The last look at each folder that starts.
    looks: Mutex<HashMap<PathBuf, Look>>,
}

struct Run {
    progress: watch::Sender<Progress>,
    /// Set while it waits for the second yes.
    answer: Mutex<Option<oneshot::Sender<bool>>>,
    /// The person stopped it.
    stopped: watch::Sender<bool>,
}

impl Step {
    fn is_last(self) -> bool {
        matches!(self, Step::Done | Step::Failed)
    }
}

impl Run {
    fn new(page: &Page, program: &Program) -> Self {
        Self {
            progress: watch::Sender::new(Progress {
                id: page.id.clone(),
                name: page.name.clone(),
                version: page.version.clone(),
                fingerprint: page.fingerprint.clone(),
                step: Step::Downloading,
                bytes: 0,
                size: program.size,
                problem: None,
                stopped: false,
                npm: program.npm.is_some(),
            }),
            answer: Mutex::default(),
            stopped: watch::Sender::new(false),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Progress)) {
        self.progress.send_modify(change);
    }

    fn now(&self) -> Progress {
        self.progress.borrow().clone()
    }

    fn ended(&self) -> bool {
        self.progress.borrow().step.is_last()
    }

    /// Ends it, and waits until it ended: nothing of it starts after this.
    /// One that was just being written down is done instead.
    async fn stop(&self) {
        self.stopped.send_replace(true);
        let mut progress = self.progress.subscribe();
        // Its sender is this one's own, so it can't be gone.
        let _ = progress.wait_for(|progress| progress.step.is_last()).await;
    }

    /// What `work` gives, unless the person stops the install first: then
    /// `work` is dropped, and its download or its process with it.
    async fn unless_stopped<T>(
        &self,
        work: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        priority::interruptible(&self.stopped, work)
            .await
            .unwrap_or_else(|| Err(STOPPED.into()))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells whoever observes it each step of an install, not each byte. Of steps
/// that follow at once only the last.
async fn tell_steps(host: Arc<dyn Host>, mut progress: watch::Receiver<Progress>) {
    let mut told = None;
    loop {
        let now = progress.borrow_and_update().clone();
        if told != Some(now.step) {
            told = Some(now.step);
            host.emit(REGISTRY_ON_CHANGED, json!(now)).await;
        }
        if now.step.is_last() || progress.changed().await.is_err() {
            return;
        }
    }
}

/// Refuses a call that says it comes from a conversation.
fn persons(session_id: &Option<Value>) -> Result<(), String> {
    match session_id {
        None | Some(Value::Null) => Ok(()),
        Some(_) => Err("Only a person installs, changes or removes agents: ask them to.".into()),
    }
}

const STOPPED: &str = "The install was stopped.";
const CHANGED: &str = "Something about this agent changed since you looked at it. Look at it again before you install it.";
const UNKNOWN: &str = "No such agent is installed.";
const ANOTHER: &str = "Another version came meanwhile. Look at it first.";

impl Manager {
    /// Starts to install the agent as its page showed it, and answers at
    /// once. One that runs for the agent already is answered instead.
    pub async fn registry_install(
        self: &Arc<Self>,
        req: InstallRequest,
    ) -> Result<Progress, String> {
        persons(&req.session_id)?;
        let manual = self.installs.priority.by_hand().await?;
        let yes = Yes::now();
        let page = self.registry_show(ShowRequest { id: req.id }).await?;
        if let Some(refusal) = &page.refusal {
            return Err(refusal.clone());
        }
        if page.fingerprint != req.fingerprint {
            return Err(CHANGED.into());
        }
        let program = page.program.clone().ok_or("There is nothing to install.")?;
        let run = Arc::new(Run::new(&page, &program));
        {
            let _none_goes = self.installs.folders.lock().await;
            let mut runs = lock(&self.installs.runs);
            if let Some(other) = runs.get(&page.id).filter(|run| !run.ended()) {
                return Ok(other.now());
            }
            runs.insert(page.id.clone(), run.clone());
        }
        tokio::spawn(tell_steps(self.host().clone(), run.progress.subscribe()));
        let (manager, started) = (self.clone(), run.now());
        tokio::spawn(async move {
            let _manual = manual;
            let ended = manager.install(&run, &page, program, yes).await;
            if let Err(why) = &ended {
                tracing::warn!(agent = %page.id, %why, "an agent was not installed");
            }
            // Before it counts as ended: the next one can begin right after.
            manager.sweep(&page.id, true, None).await;
            run.change(|p| {
                p.step = if ended.is_ok() {
                    Step::Done
                } else {
                    Step::Failed
                };
                p.stopped = ended.is_err() && *run.stopped.borrow();
                p.problem = ended.err();
            });
        });
        Ok(started)
    }

    /// How the latest install of the agent stands.
    pub fn registry_status(&self, id: &str) -> Latest {
        match lock(&self.installs.runs).get(id) {
            Some(run) => Latest::Known(run.now()),
            None => Latest::Unknown {
                id: id.to_string(),
                step: UnknownStep::Unknown,
            },
        }
    }

    /// The person's answer for a program nobody signed.
    pub fn registry_answer(&self, req: AnswerRequest) -> Result<Progress, String> {
        persons(&req.session_id)?;
        let run = lock(&self.installs.runs).get(&req.id).cloned();
        let run = run.ok_or("Nothing was installed lately.")?;
        if run.now().fingerprint != req.fingerprint {
            return Err(ANOTHER.into());
        }
        let waits = lock(&run.answer).take();
        let waits = waits.ok_or("This install doesn't wait for an answer.")?;
        // Nobody waits for it any more once the install was stopped.
        waits.send(req.start).map_err(|_| STOPPED)?;
        Ok(run.now())
    }

    /// Ends the running install of this version, whatever it is at; one that
    /// failed is listed no more. The versions installed before stay.
    pub async fn registry_stop(&self, req: VersionRequest) -> Result<Progress, String> {
        persons(&req.session_id)?;
        let run = lock(&self.installs.runs).get(&req.id).cloned();
        let run = run.ok_or("Nothing is being installed.")?;
        if run.now().fingerprint != req.fingerprint {
            return Err(ANOTHER.into());
        }
        if run.now().step == Step::Failed {
            let mut runs = lock(&self.installs.runs);
            // Another one can have begun since.
            if runs.get(&req.id).is_some_and(|now| Arc::ptr_eq(now, &run)) {
                runs.remove(&req.id);
            }
            return Ok(run.now());
        }
        run.stop().await;
        Ok(run.now())
    }

    async fn install(
        self: &Arc<Self>,
        run: &Run,
        page: &Page,
        program: Program,
        yes: Yes,
    ) -> Result<(), String> {
        let mut version = self.prepare(run, page, program, None).await?;
        version.agreed = Some(yes);
        self.try_start(run, &page.id, &version).await?;
        // From here on it ends by itself: what stops it takes away what it
        // wrote down.
        self.goes_on(run)?;
        let host = self.host().as_ref();
        self.installed
            .change(host, |all| {
                all.entry(page.id.clone()).or_default().new = Some(version);
                Ok(())
            })
            .await
    }

    async fn prepare(
        &self,
        run: &Run,
        page: &Page,
        program: Program,
        previous: Option<&Source>,
    ) -> Result<Version, String> {
        let place = &self.options.registry;
        let fetch = place.fetch.as_ref().ok_or("There is no way to it.")?;
        let arrived = |bytes: u64| run.change(|p| p.bytes += bytes);
        let mut source = Source {
            repository: page.repository.clone(),
            npm: None,
            team: None,
            script: false,
        };
        let Arrived { new, seal } = match &program.npm {
            None => {
                let brought = bring(fetch.as_ref(), &program, &arrived);
                run.unless_stopped(brought).await?
            }
            Some(npm) => {
                let locked = self.shelf.listed(&page.id, &npm.list);
                let (locked, npm) = (locked.ok_or(CHANGED)?, self.npm()?);
                source.npm = Some(locked.identity());
                if let Some(old) = previous
                    && !old.same_packages(&source)
                {
                    return Err(CHANGED.into());
                }
                let brought = npm.bring(&program, &locked, &arrived);
                let arrived = run.unless_stopped(brought).await?;
                if let Some(identity) = &mut source.npm {
                    identity.hooks = locked.hooks(arrived.new.files()).await;
                }
                arrived
            }
        };

        run.change(|p| p.step = Step::Checking);
        // A library has none.
        let command = program.command.first();
        let command = command.map(|command| new.files().join(command));
        source.script = command.as_deref().is_some_and(is_script);
        let signed = match place.signer.as_ref().zip(command) {
            // Nobody signs a script, as nearly every program from npm is one.
            // Its page says so.
            Some((signer, command)) if program.npm.is_none() || !source.script => {
                match run.unless_stopped(signer(command)).await? {
                    Some(signed) => {
                        source.team = signed.team;
                        Some(signed.name)
                    }
                    None if previous.is_some() => return Err(CHANGED.into()),
                    None => run
                        .unless_stopped(self.second_yes(run))
                        .await
                        .map(|()| None)?,
                }
            }
            _ => None,
        };

        if let Some(old) = previous
            && !old.permits(&source, place.signer.is_some())
        {
            return Err(CHANGED.into());
        }
        self.goes_on(run)?;
        run.change(|p| p.step = Step::Starting);
        let folder = PathBuf::from(&program.folder);
        let name = folder.file_name().and_then(|name| name.to_str());
        let name = name.ok_or("It has no folder to go to.")?.to_string();
        let put = tokio::task::spawn_blocking(move || put(&new, &folder, seal)).await;
        Ok(Version {
            source: Some(source),
            updated_from: None,
            name: page.name.clone(),
            version: page.version.clone(),
            program,
            fingerprint: page.fingerprint.clone(),
            folder: name,
            seal: put.map_err(|e| e.to_string())??,
            signed,
            installed_at_ms: now_ms(),
            agreed: None,
            taken: None,
        })
    }

    async fn try_start(&self, run: &Run, id: &str, version: &Version) -> Result<(), String> {
        self.goes_on(run)?;
        run.unless_stopped(self.starts(id, version)).await?;
        // Else it would be installed, and refused at every start after this.
        let (seal, at) = (version.seal.clone(), self.agents().join(id));
        let at = at.join(&version.folder);
        let held = tokio::task::spawn_blocking(move || seal.holds(&at)).await;
        if !held.map_err(io::Error::other).flatten().unwrap_or(false) {
            return Err(format!(
                "{} changed its own files when it started, so iii can't keep it as it was installed.",
                version.name
            ));
        }
        Ok(())
    }

    /// Nothing starts, and nothing is recorded, once the worker stops or the
    /// person stops the install.
    fn goes_on(&self, run: &Run) -> Result<(), String> {
        if self.is_closing() {
            return Err("The acp-client worker is shutting down.".into());
        }
        match *run.stopped.borrow() {
            true => Err(STOPPED.into()),
            false => Ok(()),
        }
    }

    /// The folder of all installed agents.
    fn agents(&self) -> PathBuf {
        self.options.registry.folder.clone().unwrap_or_default()
    }

    /// Waits until the person says yes to a program nobody signed.
    async fn second_yes(&self, run: &Run) -> Result<(), String> {
        let (answer, waits) = oneshot::channel();
        *lock(&run.answer) = Some(answer);
        run.change(|p| p.step = Step::Unsigned);
        let answered = timeout(SECOND_YES, waits).await;
        lock(&run.answer).take();
        match answered {
            Ok(Ok(true)) => Ok(()),
            Ok(_) => {
                run.stopped.send_replace(true);
                Err("Nobody signed it, and you chose not to start it.".into())
            }
            Err(_) => Err("Nobody signed it, and nobody said whether to start it.".into()),
        }
    }

    /// Starts the program once, as every agent is probed. One that has to be
    /// signed in to first did start.
    async fn starts(&self, id: &str, version: &Version) -> Result<(), String> {
        let entry = version.entry(id, &self.agents(), self.options.registry.own);
        let entry = entry.ok_or("It names no program.")?;
        let (engine_url, path) = (self.iii_url(), self.agent_path_for(&entry));
        let tried = probe(
            self.host().as_ref(),
            &entry,
            engine_url.as_deref(),
            iii_cli_env(self.options.builtins, &entry),
            path.as_deref(),
            &self.options.probe,
        )
        .await;
        match tried.status {
            ProbeStatus::Ready | ProbeStatus::SignIn => Ok(()),
            _ => {
                let why = tried.detail.unwrap_or_default();
                Err(format!(
                    "{} was downloaded, but didn't start: {why}",
                    version.name
                ))
            }
        }
    }

    pub async fn registry_installed(&self) -> Result<InstalledAgents, String> {
        let all = self.installed.all(self.host().as_ref()).await?;
        let own = self.options.registry.own;
        let mut agents = Vec::new();
        for (id, versions) in all {
            let of = |version: &Option<Version>| version.as_ref().map(InstalledVersion::of);
            let newest = versions.new.as_ref().or(versions.now.as_ref());
            let listed = self.known(&id);
            let npm = |agent: &Agent| matches!(agent.way(Platform::here()), Ok(Way::Npm(_)));
            agents.push(InstalledAgent {
                changed: matches!(self.damaged(&id, &versions).await, Ok(Some(_))),
                update_by_itself: versions.updates.enabled,
                updates_agreed: versions.updates.agreed.clone(),
                update_note: versions.updates.note.clone(),
                agent: key(&id),
                now: of(&versions.now),
                before: of(&versions.before.clone().filter(|v| v.can_start(&id, own))),
                new: of(&versions.new),
                npm: (listed.as_ref())
                    .map_or_else(|| newest.is_some_and(|v| v.program.npm.is_some()), npm),
                listed: (listed.map(|listed| listed.version))
                    .filter(|v| newest.is_none_or(|newest| newest.version != *v)),
                id,
            });
        }
        let runs = lock(&self.installs.runs);
        let installs = runs.values().map(|run| run.now());
        let told = |p: &Progress| p.step != Step::Done && !p.stopped;
        let mut installs: Vec<Progress> = installs.filter(told).collect();
        installs.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(InstalledAgents { agents, installs })
    }

    /// The person saw the entry of this version: it takes over.
    pub async fn registry_seen(self: &Arc<Self>, req: VersionRequest) -> Result<(), String> {
        persons(&req.session_id)?;
        let _manual = self.installs.priority.by_hand().await?;
        let meant =
            |v: &Option<Version>| v.as_ref().is_some_and(|v| v.fingerprint == req.fingerprint);
        let yes = Yes::now();
        let damaged = self.damaged_now(&req.id).await;
        self.change_installed(&req.id, |versions| {
            if meant(&versions.new) {
                let damaged = match damaged {
                    Err(why) if versions.has_to_drop_one() => return Err(why),
                    known => known.unwrap_or_default(),
                };
                versions.take_over(damaged.as_deref(), yes);
                return Ok(());
            }
            // Said twice.
            meant(&versions.now).then_some(()).ok_or(ANOTHER.into())
        })
        .await
    }

    /// `damaged`, by what the state has now.
    async fn damaged_now(&self, id: &str) -> Result<Option<String>, String> {
        let all = self.installed.all(self.host().as_ref()).await?;
        match all.get(id) {
            Some(versions) => self.damaged(id, versions).await,
            None => Ok(None),
        }
    }

    /// The folder of the version that starts, when its files aren't the ones
    /// that were installed any more. An error when nobody can tell right now.
    async fn damaged(&self, id: &str, versions: &Versions) -> Result<Option<String>, String> {
        let Some(now) = versions.now.as_ref() else {
            return Ok(None);
        };
        let folder = self.agents().join(id).join(&now.folder);
        let last = lock(&self.installs.looks).get(&folder).cloned();
        let (seal, at) = (now.seal.clone(), folder.clone());
        let look = tokio::task::spawn_blocking(move || seal.look(&at, last)).await;
        let holds = match look.map_err(io::Error::other).flatten() {
            Ok(look) => {
                let holds = look.holds;
                lock(&self.installs.looks).insert(folder, look);
                holds
            }
            // Gone, or something in it that no install brings.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                false
            }
            Err(error) => {
                let name = &now.name;
                return Err(format!(
                    "The files of {name} {} can't be read right now, so nothing was changed: {error}. Try again, go back to the version before, or remove {name} and add it anew.",
                    now.version
                ));
            }
        };
        Ok((!holds).then(|| now.folder.clone()))
    }

    /// Back to this version, the one before, which was started once already.
    pub async fn registry_back(self: &Arc<Self>, req: VersionRequest) -> Result<(), String> {
        persons(&req.session_id)?;
        let _manual = self.installs.priority.by_hand().await?;
        let own = self.options.registry.own;
        // Both stay when nobody can tell: nothing is lost with that.
        let damaged = self.damaged_now(&req.id).await.unwrap_or_default();
        self.change_installed(&req.id, |versions| {
            let before = versions
                .before
                .take()
                .ok_or("There is no version before.")?;
            if before.fingerprint != req.fingerprint {
                return Err(ANOTHER.into());
            }
            if !before.can_start(&req.id, own) {
                return Err("This version of iii can't start the version before.".into());
            }
            versions.updates = Updates::default();
            let old = versions.now.replace(before);
            versions.before = old.filter(|old| Some(&old.folder) != damaged.as_ref());
            Ok(())
        })
        .await
    }

    /// Takes away iii's copy, and stops it, and an install of it that runs.
    /// What the agent keeps itself, its settings and its sign-in, stays, and so
    /// does a key that iii keeps for it: then the person is told where.
    pub async fn registry_remove(
        self: &Arc<Self>,
        req: AgentRequest,
    ) -> Result<Option<String>, String> {
        persons(&req.session_id)?;
        let _manual = self.installs.priority.by_hand().await?;
        let own = own::find(self.options.registry.own, &req.id);
        let kept = own.and_then(|own| own.key.as_ref());
        let run = {
            let mut runs = lock(&self.installs.runs);
            let run = runs.get(&req.id).filter(|run| !run.ended()).cloned();
            if run.is_none() {
                // What an earlier one failed of is told no more.
                runs.remove(&req.id);
            }
            run
        };
        if let Some(run) = &run {
            run.stop().await;
        }
        let removed = self.change_installed(&req.id, |versions| {
            *versions = Default::default();
            Ok(())
        });
        let removed = removed.await;
        if removed.is_err() {
            // What an install left that the worker didn't live to end.
            self.sweep(&req.id, false, None).await;
        }
        match removed {
            // There was only the install, and that one is gone.
            Err(why) if run.is_some() && why == UNKNOWN => {}
            removed => removed?,
        }
        let Some(kept) = kept else {
            return Ok(None);
        };
        let asked = json!({"name": kept.secret});
        let secret = self.host().call("secrets::get", asked, SECRET_MS).await;
        let there = secret.is_ok_and(|secret| !secret.is_null());
        Ok(there.then(|| {
            format!(
                "Its key stays in iii's secrets, as {}. Delete it there if you don't want to use the agent again.",
                kept.secret
            )
        }))
    }

    async fn change_installed(
        self: &Arc<Self>,
        id: &str,
        change: impl FnOnce(&mut Versions) -> Result<(), String>,
    ) -> Result<(), String> {
        let host = self.host().as_ref();
        self.installed
            .change(host, |all| change(all.get_mut(id).ok_or(UNKNOWN)?))
            .await?;
        // Ends what ran and is no more, and offers what is new.
        self.reapply().await;
        self.sweep(id, false, None).await;
        Ok(())
    }

    /// While a chat runs, only the unused trial folder can go. `own` is
    /// for the install that is about to end.
    async fn sweep(&self, id: &str, own: bool, trial: Option<String>) {
        let agents = self.options.registry.folder.as_deref();
        let Some(agent) = agents.and_then(|agents| folder_of(agents, id)) else {
            return;
        };
        let _none_begins = self.installs.folders.lock().await;
        let installing = lock(&self.installs.runs)
            .get(id)
            .is_some_and(|run| !run.ended());
        let live = self.runs.live_sessions(&key(id)) > 0;
        if (installing && !own) || (live && trial.is_none()) {
            return;
        }
        // Unread, or not surely what the state has, it may name them all.
        let Ok(all) = self.installed.all(self.host().as_ref()).await else {
            return;
        };
        if !self.installed.is_sure() {
            return;
        }
        let named: Vec<String> = match all.get(id) {
            Some(versions) => versions.all().map(|v| v.folder.clone()).collect(),
            None => Vec::new(),
        };
        let only = trial.filter(|_| live);
        let swept =
            tokio::task::spawn_blocking(move || sweep(&agent, &named, only.as_deref())).await;
        if let Ok(Err(error)) = swept {
            tracing::warn!(agent = %id, %error, "could not remove all old files of an agent");
        }
    }
}

fn is_script(program: &Path) -> bool {
    let mut start = [0; 2];
    let read = fs::File::open(program).and_then(|mut file| file.read_exact(&mut start));
    read.is_ok() && &start == b"#!"
}

/// Removes everything in `agent` but the folders `named`, and `agent` itself
/// when none is. Goes on after an error, and gives the last one. A link in its
/// place is somebody else's: what it leads to stays.
fn sweep(agent: &Path, named: &[String], only: Option<&str>) -> io::Result<()> {
    let about = match agent.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        about => about?,
    };
    if !about.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(agent)?;
    let mut done = Ok(());
    for entry in entries {
        let entry = entry?;
        if only.is_some_and(|name| entry.file_name() != name) {
            continue;
        }
        let kept = named.iter().any(|name| entry.file_name() == name.as_str());
        if !kept && let Err(error) = unpack::remove(&entry.path()) {
            done = Err(error);
        }
    }
    if only.is_none() && named.is_empty() && done.is_ok() {
        fs::remove_dir(agent)?;
    }
    done
}

/// Moves the unpacked program to its own folder. It has to be what it was
/// right after it was unpacked: who signed it was asked since then, and a
/// person may have thought about it for a while.
fn put(new: &Unfinished, folder: &Path, seal: Seal) -> Result<Seal, String> {
    let failed = |e: io::Error| format!("Could not put the program in its folder: {e}.");
    unpack::rename(&new.files(), folder).map_err(failed)?;
    match seal.holds(folder).map_err(failed)? {
        true => Ok(seal),
        false => Err("The program was changed after it was downloaded.".into()),
    }
}
