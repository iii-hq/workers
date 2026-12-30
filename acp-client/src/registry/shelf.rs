//! The list as the worker holds it: fetched when a person looks, kept on
//! disk for when there is no network. Automatic updates need a live list.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::timeout;

use super::fetch::Fetch;
use super::npm::{Locked, Npm};
use super::own::{self, Own};
use super::page::{Asked, Page, Way, page};
use super::record::PREFIX;
use super::signature::Signed;
use super::{Agent, MAX_LIST, Package, Platform, Registry};
use crate::manager::Manager;
use crate::writer::now_ms;

const ADDRESS: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
const FRESH: Duration = Duration::from_secs(60 * 60);
/// After a failure the list is not asked for again this soon.
const RETRY: Duration = Duration::from_secs(60);
/// The whole list may take this long. A server that sends a little now and
/// then would hold up everybody who looks.
const WHOLE: Duration = Duration::from_secs(60);
/// How long what npm wrote down counts. It would write down another list
/// when any package of it has a new version, and the person is still reading.
const LOCKED: Duration = Duration::from_secs(30 * 60);
const FILE: &str = "registry.json";
const MAX_ROWS: usize = 200;

/// Where the worker gets agents, and where it puts them. The default has
/// neither, so a test never reaches the network or the person's folder.
#[derive(Clone, Default)]
pub struct Place {
    pub fetch: Option<Arc<dyn Fetch>>,
    pub folder: Option<PathBuf>,
    /// iii's own agents, offered beside those of the list.
    pub own: &'static [Own],
    /// Tells who signed a program, where the computer's system knows that.
    pub signer: Option<Signer>,
    /// How long a list counts as fresh; `None` is an hour.
    pub fresh: Option<Duration>,
    /// How long after the first failure to read the record of installed
    /// agents it is tried again; `None` is 5 s.
    pub retry: Option<Duration>,
}

/// Who signed the program at a path. None: nobody.
pub type Signer = Arc<
    dyn Fn(PathBuf) -> Pin<Box<dyn Future<Output = Result<Option<Signed>, String>> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
pub(crate) struct Shelf {
    held: Mutex<Option<Held>>,
    /// One fetch at a time; what comes meanwhile waits for it.
    fetching: tokio::sync::Mutex<Option<Failed>>,
    /// What npm wrote down for the pages of its agents, by their ids.
    locked: Mutex<HashMap<String, (i64, Arc<Locked>)>>,
    /// npm runs once at a time.
    locking: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Held {
    registry: Arc<Registry>,
    live: bool,
    read_at_ms: i64,
}

struct Failed {
    at_ms: i64,
    why: String,
}

/// The list on disk, as the registry sent it: it is read and checked again.
#[derive(Serialize, Deserialize)]
struct Kept {
    read_at_ms: i64,
    list: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Words to look for. They are never sent anywhere. Without any, the whole list.
    #[serde(default)]
    pub search: String,
    /// At most this many rows, 1 to 200. Default 50.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShowRequest {
    /// The agent's id in the list.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct List {
    /// When the list was read from the registry, in milliseconds since 1970.
    pub read_at_ms: i64,
    /// Why the list is an older one, for the person. None: it is not.
    pub problem: Option<String>,
    /// The best fit first.
    pub agents: Vec<Row>,
    /// How many more fit than are listed.
    pub more: usize,
    /// How many entries of the registry are left out because iii can't use them.
    pub left_out: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    /// The iii harness that runs this agent.
    pub harness: Option<String>,
    /// Why it can't be installed here, for the person. None: it may be.
    pub refusal: Option<String>,
    /// It would come from npm, which first has to look inside its packages:
    /// its page takes up to a few minutes.
    pub npm: bool,
    /// The computer has this agent without iii, which runs it already.
    pub present: bool,
}

impl Row {
    fn of(agent: &Agent, here: Option<Platform>, present: &BTreeSet<&str>) -> Self {
        Self {
            id: agent.id.clone(),
            name: agent.name.clone(),
            version: agent.version.clone(),
            description: agent.description.clone(),
            authors: agent.authors.clone(),
            harness: agent.harness.map(str::to_string),
            refusal: agent.refusal(here),
            npm: matches!(agent.way(here), Ok(Way::Npm(_))),
            present: present.contains(agent.id.as_str()),
        }
    }
}

impl Manager {
    /// The agents of the public list that fit the words.
    pub async fn registry_list(&self, req: ListRequest) -> Result<List, String> {
        let (held, problem) = self.shelf.list(&self.options.registry).await?;
        if problem.is_none() && held.live {
            self.note_updates(&held.registry, None).await;
        }
        let limit = req.limit.unwrap_or(50).clamp(1, MAX_ROWS);
        let found = held.registry.search(&req.search, limit);
        let here = Platform::here();
        let entries = self.entry_keys();
        let present = entries.iter().filter_map(|key| registry_id(key)).collect();
        Ok(List {
            read_at_ms: held.read_at_ms,
            problem,
            agents: found
                .agents
                .iter()
                .map(|a| Row::of(a, here, &present))
                .collect(),
            more: found.more,
            left_out: held.registry.left_out.len(),
        })
    }

    /// The page of one agent. Asks its publisher's server about the
    /// download, or npm what comes along, so it is for a person who opened
    /// that agent.
    pub async fn registry_show(&self, req: ShowRequest) -> Result<Page, String> {
        let place = &self.options.registry;
        if let Some(own) = own::find(place.own, &req.id) {
            // It needs no list.
            return Ok(self.page_for(&own.agent(), false).await);
        }
        let (held, problem) = self.shelf.list(place).await?;
        let agent = held.registry.agent(&req.id);
        let agent = agent.ok_or("The registry has no such agent, or not any more.")?;
        let page = self.page_for(agent, false).await;
        if problem.is_none() && held.live {
            self.note_updates(&held.registry, Some(&page)).await;
        }
        Ok(page)
    }

    async fn note_updates(&self, list: &Registry, page: Option<&Page>) {
        if let Err(error) = self.observe_updates(list, page).await {
            tracing::warn!(%error, "could not save when an agent update was seen");
        }
    }

    pub(super) async fn update_page(&self, agent: &Agent) -> Page {
        self.page_for(agent, true).await
    }

    async fn page_for(&self, agent: &Agent, automatic: bool) -> Page {
        let place = &self.options.registry;
        let here = Platform::here();
        let asked = match (agent.way(here), &place.fetch) {
            (Ok(Way::Download(download)), Some(fetch)) => {
                Some(Asked::Publisher(fetch.look(&download.address).await))
            }
            (Ok(Way::Npm(package)), _) => {
                Some(Asked::Npm(self.brings(agent, package, automatic).await))
            }
            _ => None,
        };
        let folder = place.folder.as_deref().unwrap_or(Path::new(""));
        page(agent, here, asked.as_ref(), folder, computer(), automatic)
    }

    /// The npm of this computer.
    pub(super) fn npm(&self) -> Result<Npm, String> {
        let npm = Npm::find(self.agent_path().as_deref());
        npm.ok_or("It comes from npm, and there is no npm on this computer.".into())
    }

    async fn brings(
        &self,
        agent: &Agent,
        package: &Package,
        automatic: bool,
    ) -> Result<Arc<Locked>, String> {
        if let Some(own) = agent.own {
            own.fits(self.agent_path().as_deref()).await?;
        }
        self.locked(&agent.id, package, automatic).await
    }

    /// The agent, when it is iii's own or the list was read before.
    pub(super) fn known(&self, id: &str) -> Option<Agent> {
        match own::find(self.options.registry.own, id) {
            Some(own) => Some(own.agent()),
            None => self.shelf.held()?.registry.agent(id).cloned(),
        }
    }

    /// What `package` brings: as npm wrote it down lately, or asks npm.
    async fn locked(
        &self,
        id: &str,
        package: &Package,
        refresh: bool,
    ) -> Result<Arc<Locked>, String> {
        if !refresh && let Some(held) = self.shelf.locked(id, package) {
            return Ok(held);
        }
        let _one = self.shelf.locking.lock().await;
        if !refresh && let Some(held) = self.shelf.locked(id, package) {
            return Ok(held);
        }
        let locked = Arc::new(self.npm()?.lock(package).await?);
        let mut all = self.shelf.all_locked();
        all.retain(|_, (at_ms, _)| recent(*at_ms, LOCKED));
        all.insert(id.to_string(), (now_ms(), locked.clone()));
        Ok(locked)
    }
}

impl Shelf {
    /// The list, and why it is an older one than asked for. An error only
    /// when there is none at all.
    async fn list(&self, place: &Place) -> Result<(Held, Option<String>), String> {
        if let Some(held) = self.held().filter(|held| held.is_fresh(place)) {
            return Ok((held, None));
        }
        let mut failed = self.fetching.lock().await;
        if let Some(held) = self.held().filter(|held| held.is_fresh(place)) {
            return Ok((held, None));
        }
        let soon = |failed: &&Failed| recent(failed.at_ms, RETRY);
        let why = match failed.as_ref().filter(soon) {
            Some(failed) => failed.why.clone(),
            None => match self.fetch(place).await {
                Ok(held) => {
                    *failed = None;
                    return Ok((held, None));
                }
                Err(why) => {
                    tracing::warn!(%why, "could not read the list of ACP agents");
                    let at_ms = now_ms();
                    *failed = Some(Failed {
                        at_ms,
                        why: why.clone(),
                    });
                    why
                }
            },
        };
        let old = match self.held() {
            Some(held) => Some(held),
            None => read(place).await,
        };
        let old = old.ok_or_else(|| format!("The list of agents can't be read. {why}"))?;
        self.hold(old.clone());
        Ok((old, Some(why)))
    }

    async fn fetch(&self, place: &Place) -> Result<Held, String> {
        // One kept by the worker before a restart may still be fresh.
        if self.held().is_none()
            && let Some(kept) = read(place).await.filter(|held| held.is_fresh(place))
        {
            self.hold(kept.clone());
            return Ok(kept);
        }
        self.download(place).await
    }

    pub(super) async fn current(&self, place: &Place) -> Option<Arc<Registry>> {
        let mut failed = self.fetching.lock().await;
        let held = self.download(place).await.ok()?;
        *failed = None;
        Some(held.registry)
    }

    async fn download(&self, place: &Place) -> Result<Held, String> {
        let fetch = place.fetch.as_ref().ok_or("There is no way to it.")?;
        let text = timeout(WHOLE, fetch.get(ADDRESS, MAX_LIST)).await;
        let text = text.map_err(|_| "The registry took too long.")??;
        let registry = Registry::read(&text)?;
        // An empty list says that something is wrong there, not that all
        // agents are gone.
        if registry.agents.is_empty() {
            return Err("The registry sent an empty list.".into());
        }
        let held = Held {
            registry: Arc::new(registry.with(place.own)),
            live: true,
            read_at_ms: now_ms(),
        };
        self.hold(held.clone());
        if let Err(error) = keep(place, held.read_at_ms, text).await {
            tracing::warn!(%error, "could not keep the list of ACP agents");
        }
        Ok(held)
    }

    /// What npm wrote down for `package`, when that is not long ago. A list
    /// that lacks something counts only until npm can be asked again.
    pub(super) fn locked(&self, id: &str, package: &Package) -> Option<Arc<Locked>> {
        let all = self.all_locked();
        let (at_ms, locked) = all.get(id)?;
        let counts = match locked.missing().next() {
            Some(_) => RETRY,
            None => LOCKED,
        };
        (recent(*at_ms, counts) && locked.is_for(package)).then(|| locked.clone())
    }

    /// What the page of `id` was made of: the one whose fingerprint is `list`.
    pub(super) fn listed(&self, id: &str, list: &str) -> Option<Arc<Locked>> {
        let held = self.all_locked().get(id).map(|(_, locked)| locked.clone());
        held.filter(|locked| locked.shown().list == list)
    }

    fn all_locked(&self) -> MutexGuard<'_, HashMap<String, (i64, Arc<Locked>)>> {
        self.locked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held(&self) -> Option<Held> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone()
    }

    fn hold(&self, held: Held) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(held);
    }
}

impl Held {
    fn is_fresh(&self, place: &Place) -> bool {
        recent(self.read_at_ms, place.fresh.unwrap_or(FRESH))
    }
}

/// Less than `limit` ago. A time to come is of a clock that was set back.
fn recent(at_ms: i64, limit: Duration) -> bool {
    let ago = now_ms() - at_ms;
    u128::try_from(ago).is_ok_and(|ago| ago < limit.as_millis())
}

async fn read(place: &Place) -> Option<Held> {
    let file = place.folder.as_ref()?.join(FILE);
    let read = tokio::task::spawn_blocking(move || std::fs::read(file));
    let kept: Kept = serde_json::from_slice(&read.await.ok()?.ok()?).ok()?;
    let registry = Registry::read(kept.list.as_bytes()).ok()?;
    Some(Held {
        registry: Arc::new(registry.with(place.own)),
        live: false,
        read_at_ms: kept.read_at_ms,
    })
}

async fn keep(place: &Place, read_at_ms: i64, text: Vec<u8>) -> Result<(), String> {
    let Some(folder) = place.folder.clone() else {
        return Ok(());
    };
    let list = String::from_utf8(text).map_err(|e| e.to_string())?;
    let kept = serde_json::to_vec(&Kept { read_at_ms, list }).map_err(|e| e.to_string())?;
    let write = move || -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        let mut file = tempfile::NamedTempFile::new_in(&folder)?;
        std::io::Write::write_all(&mut file, &kept)?;
        file.persist(folder.join(FILE))?;
        Ok(())
    };
    let written = tokio::task::spawn_blocking(write).await;
    written
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// The registry's id for the agent of an entry's key, as the table of known
/// agents has it. None for an agent iii installed: it is no other copy.
fn registry_id(key: &str) -> Option<&str> {
    if key.starts_with(PREFIX) {
        return None;
    }
    Some(match key {
        "antigravity" => "antigravity-acp",
        "codebuddy" => "codebuddy-code",
        "copilot" => "github-copilot-cli",
        "corust" => "corust-agent",
        "crow" => "crow-cli",
        "droid" => "factory-droid",
        "glm-acp" => "glm-acp-agent",
        "grok" => "grok-build",
        // The registry's `kimi` is the older Kimi CLI.
        "kimi" => "kimi-code",
        "minimax" => "minimax-code",
        "pi" => "pi-acp",
        "qwen" => "qwen-code",
        "vibe" => "mistral-vibe",
        same => same,
    })
}

/// This computer's name, as the page says where an agent goes.
fn computer() -> Option<String> {
    #[cfg(unix)]
    let name = {
        let mut name = [0u8; 256];
        // SAFETY: the buffer is `name.len()` bytes long, and one byte is
        // left for the end that a cut name may lack.
        let done = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
        let end = name.iter().position(|b| *b == 0).unwrap_or(0);
        (done == 0).then(|| String::from_utf8_lossy(&name[..end]).into_owned())
    };
    #[cfg(not(unix))]
    let name = std::env::var("COMPUTERNAME").ok();
    name.map(|name| super::check::shown(&name, 100))
        .filter(|name| !name.is_empty())
}
