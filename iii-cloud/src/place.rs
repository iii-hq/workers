//! An environment by its id, whichever project is in use: the screens name the environment in
//! every call (decision D9). Its team, and its project's folder on this machine when it has one.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::check::{Selected, selected, selected_for, selected_of};
use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::pipe::Look;
use crate::secret::Written;
use crate::store::State;
use crate::types::{ConnStatus, EnvironmentBrief, LocalOutcome, Project, WorkspaceMode};
use crate::veil;

/// An environment one of the person's teams has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub team: String,
    pub environment: String,
}

impl Place {
    /// The route `rest` of the environment.
    pub fn route(&self, rest: &str) -> String {
        format!(
            "/teams/{}/environments/{}{rest}",
            self.team, self.environment
        )
    }
}

/// Letters, digits, `-` and `_`: an id that is safe in a path.
pub fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// `id` as it goes into a path, or a refusal that names the field.
pub fn id<'a>(field: &str, id: &'a str) -> Res<&'a str> {
    if plain(id) {
        Ok(id)
    } else {
        Err(CloudError::invalid(format!("{field} is not an id")))
    }
}

fn connected(s: &crate::store::State) -> Option<&crate::types::Connection> {
    (s.connection.as_ref()).filter(|c| c.status == ConnStatus::Connected)
}

/// The teams to ask for something: the person's, then the ones of what they used here.
fn teams(s: &crate::store::State) -> Vec<String> {
    let mut teams: Vec<String> = Vec::new();
    let conn = connected(s);
    let mine = conn.into_iter().flat_map(|c| c.teams.iter().map(|t| &t.id));
    let key = conn.and_then(|c| c.api_key.as_ref()).map(|k| &k.team_id);
    let recent = s.recent_projects.iter().filter_map(|r| r.team_id.as_ref());
    for team in mine.chain(key).chain(recent) {
        if plain(team) && !teams.contains(team) {
            teams.push(team.clone());
        }
    }
    teams
}

/// A cloud project the person can open, as iii cloud has it now, and its team.
pub async fn project(ctx: &Ctx, project_id: &str) -> Res<(String, Value)> {
    let project = id("cloud_project_id", project_id)?;
    for team in ctx.store.read(teams) {
        let asked = Req::get(format!("/teams/{team}/projects/{project}"));
        match ctx.call(&asked).await {
            Ok(body) if crate::project::is_removed(&body) => {
                return Err(CloudError::new(
                    "PROJECT_DELETED",
                    "That project no longer exists in iii cloud.",
                ));
            }
            Ok(body) => return Ok((team, body)),
            // Another team's, or none of the person's: ask the next.
            Err(e) if matches!(e.status, Some(403 | 404)) => {}
            Err(e) => return Err(owner(e)),
        }
    }
    // Signed out, no team was asked: say that, not that the project isn't there.
    ctx.credential().await?;
    Err(CloudError::new(
        "NO_ACCESS",
        "You can't open that project in iii cloud.",
    ))
}

/// Where `environment_id` is: among what this machine knows, else in the person's teams.
pub async fn find(ctx: &Ctx, environment_id: &str) -> Res<Place> {
    let environment = id("environment_id", environment_id)?;
    let (known, teams) = ctx.store.read(|s| {
        let key = connected(s).and_then(|c| c.api_key.as_ref());
        let here = s.project.as_ref().filter(|p| {
            p.environments.iter().any(|e| e.id == environment)
                || p.environment.as_ref().is_some_and(|e| e.id == environment)
        });
        let known = here
            .and_then(|p| p.team.as_ref().map(|t| t.id.clone()))
            .or_else(|| {
                s.recent_projects
                    .iter()
                    .find(|r| r.environment_id.as_deref() == Some(environment))
                    .and_then(|r| r.team_id.clone())
            })
            .or_else(|| {
                key.filter(|k| k.environment_id == environment)
                    .map(|k| k.team_id.clone())
            })
            .or_else(|| {
                let mut worked = s.handoffs.iter().rev();
                worked
                    .find(|h| h.environment_id == environment)
                    .map(|h| h.team_id.clone())
            })
            .filter(|team| plain(team));
        (known, teams(s))
    });
    let at = |team: String| Place {
        team,
        environment: environment.to_string(),
    };
    if let Some(team) = known {
        return Ok(at(team));
    }
    for team in teams {
        let place = at(team);
        match ctx.call(&Req::get(place.route(""))).await {
            Ok(_) => return Ok(place),
            // Another team's, or none of the person's: ask the next.
            Err(e) if matches!(e.status, Some(403 | 404)) => {}
            Err(e) => return Err(owner(e)),
        }
    }
    // Signed out, no team was asked: say that, not that the environment isn't there.
    ctx.credential().await?;
    Err(no_environment())
}

fn unreadable() -> CloudError {
    CloudError::new(
        "CLOUD_UNREADABLE",
        "iii cloud's answer about that environment can't be read.",
    )
}

fn no_environment() -> CloudError {
    CloudError::new("NO_ENVIRONMENT", "None of your teams has that environment.")
}

/// The environment as iii cloud has it now. One that is gone, or of a team the person left, is
/// `NO_ENVIRONMENT`: what this machine remembers of it is old.
pub async fn environment(ctx: &Ctx, place: &Place) -> Res<Value> {
    match ctx.call(&Req::get(place.route(""))).await.map_err(owner) {
        Ok(found) if crate::project::is_removed(&found) => Err(no_environment()),
        // Another one's answer is none.
        Ok(found)
            if found
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id != place.environment) =>
        {
            Err(unreadable())
        }
        Ok(found) => {
            let file = found.get("manifest").and_then(Value::as_str);
            let known = |s: &State| {
                let known = s.compose_files.get(&place.environment);
                known.is_some_and(|known| known == file.unwrap_or_default())
            };
            if !ctx.store.read(known) {
                ctx.store
                    .update(|s| s.note_compose_file(&place.environment, file));
            }
            Ok(found)
        }
        Err(e) if matches!(e.status, Some(403 | 404)) => Err(no_environment()),
        answer => answer,
    }
}

// ── The environment a call acts on ──────────────────────────────────────────────────────────────

/// What a call acts on: the environment it names, else the one in use, which stays in use.
pub struct Chosen {
    /// Its `workspace` is empty when nothing here runs this environment: no `.env` is written then.
    pub sel: Selected,
    /// The project's folder here, when it has one.
    pub folder: Option<PathBuf>,
    /// The project's environments; null when iii cloud has to be asked ([`Chosen::environments`]).
    known: Option<Vec<EnvironmentBrief>>,
    project: Option<String>,
    /// It is the one in use.
    pub in_use: bool,
}

impl Chosen {
    /// Its project's id in iii cloud.
    pub fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Where its compose file is read: where it runs, else the person's folder.
    pub fn compose_dir(&self) -> Option<&Path> {
        let run = Some(self.sel.workspace.as_path()).filter(|w| !w.as_os_str().is_empty());
        run.or(self.folder.as_deref())
    }

    /// What a write did, as it is told: that the project has no folder here, when it hasn't.
    pub fn told(&self, mut written: Written) -> Written {
        if self.folder.is_none() {
            written.local = LocalOutcome::NoFolder;
            written.skipped = None;
        }
        written
    }

    /// The one in use, from one reading: another project may be taken into use at any moment.
    pub fn here(ctx: &Ctx) -> Res<Chosen> {
        let project = ctx.store.read(|s| s.project.clone());
        let project = project.ok_or_else(CloudError::no_project)?;
        let sel = selected_of(ctx, &project)?;
        Ok(Chosen::of(project, sel))
    }

    /// The one in use, or a hand-off's: of the project it is of, which may be another than the one in use.
    pub fn in_use(sel: Selected) -> Res<Chosen> {
        let project = sel.project.clone().ok_or_else(CloudError::no_project)?;
        Ok(Chosen::of(*project, sel))
    }

    fn of(project: Project, sel: Selected) -> Chosen {
        Chosen {
            sel,
            folder: Some(PathBuf::from(project.path)),
            known: Some(project.environments),
            project: project.cloud_project.map(|p| p.id),
            in_use: true,
        }
    }

    /// The environments of its project, this one included.
    pub async fn environments(&self, ctx: &Ctx) -> Res<Vec<EnvironmentBrief>> {
        if let Some(known) = &self.known {
            return Ok(known.clone());
        }
        let Some(project) = &self.project else {
            return Ok(Vec::new());
        };
        let found = crate::project::read_environments(ctx, &self.sel.team_id, project)
            .await
            .map_err(owner)?;
        let brief = |e: crate::types::EnvironmentInfo| EnvironmentBrief {
            id: e.id,
            name: e.name,
            production: e.production,
            branch: e.branch,
        };
        Ok(found.into_iter().map(brief).collect())
    }
}

/// The environment `environment_id` names, as iii cloud has it now; without one, or when it is the
/// one in use, what is in use.
pub async fn chosen(ctx: &Ctx, environment_id: Option<&str>) -> Res<Chosen> {
    chosen_from(ctx, environment_id, Chosen::here(ctx)).await
}

async fn chosen_from(ctx: &Ctx, environment_id: Option<&str>, here: Res<Chosen>) -> Res<Chosen> {
    let named = match (environment_id, here) {
        (None, here) => return here,
        (Some(id), Ok(here)) if id == here.sel.env.id => return Ok(here),
        (Some(id), _) => id,
    };
    let place = find(ctx, named).await?;
    let mut found = environment(ctx, &place).await?;
    // One that is deployed from uploads has no branch.
    if found.get("branch").is_none_or(Value::is_null) {
        found["branch"] = Value::from("");
    }
    let env = crate::project::env_info(&found).ok_or_else(unreadable)?;
    let project = found
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|p| plain(p))
        .map(str::to_owned);
    let folder = project.as_deref().and_then(|p| folder(ctx, p));
    // One value goes beside the environment's compose file, and those saved together beside the one its last check named.
    let file = env.manifest.as_deref();
    let work = ctx.store.read(|s| s.work_file(named, file));
    let mut run = None;
    if let Some(folder) = &folder {
        run = run_of(ctx, named, file, folder).await;
        if let (None, Some(_)) = (&run, &work) {
            run = run_of(ctx, named, work.as_deref(), folder).await;
        }
    }
    let workspace = run.unwrap_or_default();
    Ok(Chosen {
        sel: Selected {
            workspace,
            env,
            team_id: place.team,
            project: None,
        },
        folder,
        known: None,
        project,
        in_use: false,
    })
}

/// Where this machine runs an environment that isn't in use: its hand-off's worktree, else the
/// person's own folder when they chose to work in it for this environment. A folder whose `.env` is another
/// environment's by now is not one: production's key would replace the one the person develops with.
async fn run_of(
    ctx: &Ctx,
    environment: &str,
    manifest: Option<&str>,
    folder: &Path,
) -> Option<PathBuf> {
    let handoff = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().rev();
        all.find(|h| h.environment_id == environment && !h.workspace_path.is_empty())
            .map(|h| h.id.clone())
    });
    if let Some(id) = handoff
        && let Ok(sel) = selected_for(ctx, Some(&id)).await
        && sel.env.id == environment
        && sel.workspace.is_dir()
        && !runs_another(ctx, environment, manifest, &sel.workspace).await
    {
        return Some(sel.workspace);
    }
    let owner = owner_of(ctx, environment, manifest, folder).await;
    let own = owner.is_some_and(|id| id == environment);
    own.then(|| folder.to_path_buf())
}

/// Where this machine runs an environment: the workspace in use, else [`run_of`].
pub async fn run_here(
    ctx: &Ctx,
    environment: &str,
    manifest: Option<&str>,
    folder: Option<&Path>,
) -> Option<PathBuf> {
    if let Ok(sel) = selected(ctx)
        && sel.env.id == environment
    {
        return Some(sel.workspace);
    }
    run_of(ctx, environment, manifest, folder?).await
}

/// The `.env` of what runs in `dir`: next to its compose file.
pub fn env_file(dir: &Path, manifest: Option<&str>) -> PathBuf {
    let manifest = manifest.and_then(crate::local::confined).map(Path::new);
    let at = manifest.and_then(Path::parent).unwrap_or(Path::new(""));
    dir.join(at).join(".env")
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// What whose a `.env` is rests on, as the records have it: the folders here that were used for an environment, the last
/// one first. The one in use, then the ones the person chose to work in. One folder may have been used for several:
/// another project's of the same repository, or before a key's. Taken out of the records, to be asked about without
/// holding them: that reads the disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Used(Vec<Use>);

#[derive(Debug, Clone, PartialEq)]
struct Use {
    folder: String,
    environment: String,
    /// The compose files beside which its values are written, each alone or several together ([`chosen`]): the one iii
    /// cloud said it has, and the one its last check named. None when neither is known.
    files: Option<[String; 2]>,
}

impl Used {
    pub fn of(s: &State) -> Used {
        let here = s.projects_in_use().filter_map(|p| {
            let workspace = p.workspace.as_ref()?;
            Some((&workspace.path, &p.environment.as_ref()?.id))
        });
        let recent = s.recent_projects.iter();
        let recent = recent.filter(|r| r.mode == WorkspaceMode::Checkout);
        let recent = recent.filter_map(|r| Some((&r.path, r.environment_id.as_ref()?)));
        let used = here.chain(recent);
        let used = used.map(|(folder, environment)| Use {
            folder: folder.clone(),
            environment: environment.clone(),
            files: s.compose_files.get(environment).map(|file| {
                let now = Some(file.as_str()).filter(|f| !f.is_empty());
                let written = s.work_file(environment, now);
                [file.clone(), written.unwrap_or_else(|| file.clone())]
            }),
        });
        Used(used.collect())
    }

    /// Those of `dir`.
    fn in_folder(&self, dir: &Path) -> impl Iterator<Item = &Use> {
        let dir = real(dir);
        let here = move |u: &&Use| real(Path::new(&u.folder)) == dir;
        self.0.iter().filter(here)
    }

    /// Whose the `.env` is that `environment` has in `dir`: the last one that was used there and has the same file. One
    /// whose compose file isn't known counts as having it.
    fn owner(&self, environment: &str, manifest: Option<&str>, dir: &Path) -> Option<&str> {
        let file = |manifest: Option<&str>| real(&env_file(&real(dir), manifest));
        let own = file(manifest);
        let has = |files: &[String; 2]| files.iter().any(|other| file(Some(other)) == own);
        let mut here = self.in_folder(dir);
        here.find(|u| u.environment == environment || u.files.as_ref().is_none_or(has))
            .map(|u| u.environment.as_str())
    }

    /// The `.env` that `environment` has in `dir` is another one's.
    pub fn is_anothers(&self, environment: &str, manifest: Option<&str>, dir: &Path) -> bool {
        self.owner(environment, manifest, dir)
            .is_some_and(|id| id != environment)
    }
}

/// [`Used::owner`], once iii cloud was asked for the compose files of those that were used later: they may have another
/// one by now.
async fn owner_of(
    ctx: &Ctx,
    environment: &str,
    manifest: Option<&str>,
    dir: &Path,
) -> Option<String> {
    let used = ctx.store.read(Used::of);
    let before = used.in_folder(dir);
    let before = before.take_while(|u| u.environment != environment);
    for other in before {
        // Of one that isn't answered, what was known stays.
        if let Ok(place) = find(ctx, &other.environment).await {
            let _ = self::environment(ctx, &place).await;
        }
    }
    let used = ctx.store.read(Used::of);
    used.owner(environment, manifest, dir).map(str::to_owned)
}

/// The `.env` in `dir` is another environment's by now: what is given for `environment` stays out of it.
pub async fn runs_another(
    ctx: &Ctx,
    environment: &str,
    manifest: Option<&str>,
    dir: &Path,
) -> bool {
    let owner = owner_of(ctx, environment, manifest, dir).await;
    owner.is_some_and(|id| id != environment)
}

/// The folder of a cloud project on this machine: the one in use, else the last one used that is
/// still there.
pub fn folder(ctx: &Ctx, cloud_project_id: &str) -> Option<PathBuf> {
    let folders: Vec<String> = ctx.store.read(|s| {
        let here = s
            .project
            .as_ref()
            .filter(|p| {
                p.cloud_project
                    .as_ref()
                    .is_some_and(|c| c.id == cloud_project_id)
            })
            .map(|p| p.path.clone());
        let recent = s
            .recent_projects
            .iter()
            .filter(|r| r.cloud_project_id == cloud_project_id && !r.missing)
            .map(|r| r.path.clone());
        here.into_iter().chain(recent).collect()
    });
    folders
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.join(".git").exists())
}

/// The folder of the project `environment_id` belongs to, from what this machine knows.
pub fn folder_of(ctx: &Ctx, environment_id: &str) -> Option<PathBuf> {
    let project = ctx.store.read(|s| {
        let here = s.project.as_ref().filter(|p| {
            p.environments.iter().any(|e| e.id == environment_id)
                || p.environment
                    .as_ref()
                    .is_some_and(|e| e.id == environment_id)
        });
        here.and_then(|p| p.cloud_project.as_ref().map(|c| c.id.clone()))
            .or_else(|| {
                s.recent_projects
                    .iter()
                    .find(|r| r.environment_id.as_deref() == Some(environment_id))
                    .map(|r| r.cloud_project_id.clone())
            })
    })?;
    folder(ctx, &project)
}

/// Where an environment is on this machine.
#[derive(Debug, Clone, Default)]
pub struct Here {
    /// The folder of its project.
    pub folder: Option<PathBuf>,
    /// Where it runs, which may be a worktree of it.
    pub run: Option<PathBuf>,
    /// Its compose file, in both.
    pub manifest: Option<String>,
}

/// Of the environment in use it is known; else iii cloud says which project it is of, and which compose file it has:
/// this machine remembers only the environment each project was last used for.
pub async fn here(ctx: &Ctx, place: &Place) -> Res<Here> {
    if let Ok(sel) = selected(ctx)
        && sel.env.id == place.environment
    {
        return Ok(Here {
            folder: folder_of(ctx, &place.environment),
            run: Some(sel.workspace),
            manifest: sel.env.manifest,
        });
    }
    Ok(here_of(ctx, place, &environment(ctx, place).await?).await)
}

/// `here`, with the environment as iii cloud answered it.
pub async fn here_of(ctx: &Ctx, place: &Place, environment: &Value) -> Here {
    let folder = home_of(ctx, place, environment);
    let manifest = environment.get("manifest").and_then(Value::as_str);
    Here {
        run: run_here(ctx, &place.environment, manifest, folder.as_deref()).await,
        folder,
        manifest: manifest.map(str::to_owned),
    }
}

/// The folder of its project, with the environment as iii cloud answered it.
pub fn home_of(ctx: &Ctx, place: &Place, environment: &Value) -> Option<PathBuf> {
    match environment.get("project_id").and_then(Value::as_str) {
        Some(project) => folder(ctx, project),
        None => folder_of(ctx, &place.environment),
    }
}

/// `here`, as far as this machine's own records say it: nobody is asked.
pub fn here_known(ctx: &Ctx, environment: &str) -> Here {
    if let Ok(sel) = selected(ctx)
        && sel.env.id == environment
    {
        return Here {
            folder: folder_of(ctx, environment),
            run: Some(sel.workspace),
            manifest: sel.env.manifest,
        };
    }
    let path = |p: &str| (!p.is_empty()).then(|| PathBuf::from(p));
    let own = ctx.store.read(|s| {
        let mut worked = s.handoffs.iter().rev();
        let h = worked.find(|h| h.environment_id == environment)?;
        Some(Here {
            folder: h
                .live
                .home
                .as_ref()
                .and_then(|p| path(p.checkout.as_deref()?)),
            run: path(&h.workspace_path),
            manifest: h.env.as_ref().and_then(|e| e.manifest.clone()),
        })
    });
    let own = own.unwrap_or_default();
    // Where a deployment of it was made from.
    let made = || {
        ctx.store.read(|s| {
            let of = |d: &&crate::types::Deploy| d.environment_id == environment;
            let from = |d: &crate::types::Deploy| path(&s.deploy_origins.get(&d.id)?.path);
            s.deploys.iter().filter(of).find_map(from)
        })
    };
    let folder = own.folder.or_else(|| folder_of(ctx, environment));
    Here {
        folder: folder.or_else(made),
        ..own
    }
}

/// Bytes read of all the `.env` files of a project, how many of them, the folders in it that are looked in, all that
/// is looked at to find those, the names looked at in each, and how long all of that may take.
const ENV_BYTES: u64 = 2 << 20;
const ENV_FILES: usize = 200;
const FOLDERS: usize = 1_000;
const ENTRIES: usize = 10_000;
const NAMES: usize = 5_000;
const LOOKS: std::time::Duration = std::time::Duration::from_secs(2);

/// What is hidden in the lines and the files of an environment.
#[derive(Default)]
pub struct Hidden {
    pub values: Vec<String>,
    /// The `.env` files that are there and weren't read, or not to their end, in plain words: what
    /// they hold may be shown.
    pub unread: Option<String>,
}

/// How `Hidden::unread` ends: for the person, whose screens show what a log says all the same.
pub(crate) const SHOWN: &str = "so a value kept there may be shown here.";

/// The values never shown in a line or a file of the environment: the ones the person gave, and
/// those of the project's `.env` files (`.env.local`, `.env.production`), but for the ordinary ones (`LOG_LEVEL=info`), which would
/// hide the words of half the lines. And what couldn't be read of them. `look`: whether a pipe is opened for it.
pub fn hidden(ctx: &Ctx, here: &Here, look: Look) -> Hidden {
    crate::pipe::waiting(|| look_for_hidden(ctx, here, look))
}

fn look_for_hidden(ctx: &Ctx, here: &Here, look: Look) -> Hidden {
    use crate::bounded::{Own, held, own};
    let folder = here.folder.as_deref();
    let until = std::time::Instant::now() + LOOKS;
    let mut out: Vec<String> = ctx.known_secrets.lock().unwrap().clone();
    let mut unread: Vec<String> = Vec::new();
    // Only pipes that nobody asked to open: it isn't said that they couldn't be read.
    let mut unopened = true;
    let mut room = ENV_BYTES;
    let mut files = 0;
    let (dirs, mut more) = env_dirs(ctx, here);
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in &dirs {
        // A slow disk, or folders full of files: those that are left count as not read.
        if std::time::Instant::now() >= until {
            more = true;
            break;
        }
        found.extend(env_files(dir));
    }
    if more {
        unread.push(format!("`{EVERY_FOLDER}`"));
        unopened = false;
    }
    let mut secret = |text: &[u8]| {
        let pairs = crate::local::parse_env(&String::from_utf8_lossy(text));
        let secret = pairs.into_iter().filter(|(n, v)| !ordinary(n, v));
        out.extend(secret.map(|(_, value)| value));
    };
    crate::pipe::read_all(&found[..found.len().min(ENV_FILES)], look);
    for file in found {
        let max = room.min(crate::values::MAX_ENV_FILE);
        let (text, more) = match file.ends_with(EVERY) || files >= ENV_FILES {
            true => (Vec::new(), true),
            false => {
                let (now, before) = held(&file, max, look, own);
                before.iter().for_each(|text| secret(text));
                match now {
                    Own::Absent => continue,
                    Own::Bytes(text, more) => (text, more),
                    Own::Unread => (Vec::new(), true),
                }
            }
        };
        files += 1;
        if more {
            let name = folder.and_then(|f| file.strip_prefix(f).ok());
            let name = name.or(file.file_name().map(Path::new));
            let name = name.unwrap_or(Path::new(".env")).to_string_lossy();
            unread.push(crate::error::cut(&format!("`{name}`"), 100));
            unopened &= crate::pipe::is_unopened(&file, look);
        }
        room -= text.len() as u64;
        secret(&text);
    }
    out.sort();
    out.dedup();
    unread.sort();
    unread.dedup();
    let unread = unread.split_first().map(|(one, rest)| {
        let more = match rest.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let why = match unopened {
            true => "wasn't opened",
            false => "couldn't be read whole",
        };
        format!("{one}{more} {why}, {SHOWN}")
    });
    Hidden {
        values: out,
        unread,
    }
}

/// Stands for the files of a folder with more names than are looked at.
const EVERY: &str = ".env.*";
/// Stands for the files of the folders of a project with more of them than are looked at.
const EVERY_FOLDER: &str = "*/.env";

/// The `.env` files of a folder: that one, and those for one environment or one machine beside it. Not a
/// sample, which holds nothing.
fn env_files(dir: &Path) -> Vec<PathBuf> {
    let mut names = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = names
        .by_ref()
        .take(NAMES)
        .map(|e| e.file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name.to_ascii_lowercase().contains(".env")
                && name != ".env"
                && crate::version::holds_secrets(&name)
        })
        .map(|name| dir.join(name))
        .collect();
    found.sort();
    if names.next().is_some() {
        found.push(dir.join(EVERY));
    }
    found.insert(0, dir.join(".env"));
    found
}

/// The secrets of the env files beside the `.env` of each folder, which is read elsewhere: every value of that one is
/// hidden, and of these only what is no ordinary word.
pub(crate) fn secrets_beside(dirs: &[PathBuf]) -> Vec<String> {
    let files = dirs
        .iter()
        .flat_map(|dir| env_files(dir).into_iter().skip(1));
    let texts = files.take(ENV_FILES).filter_map(|file| {
        match crate::bounded::own(&file, crate::values::MAX_ENV_FILE) {
            crate::bounded::Own::Bytes(text, _) => Some(text),
            _ => None,
        }
    });
    let pairs = texts.flat_map(|text| crate::local::parse_env(&String::from_utf8_lossy(&text)));
    let secret = pairs.filter(|(name, value)| !ordinary(name, value));
    secret.map(|(_, value)| value).collect()
}

/// The folders whose `.env` is the project's: its own, those in it, where the environment runs and has its compose
/// file, and where the one in use does. None is a link, nor behind one. And whether there are more in it than are looked
/// at.
fn env_dirs(ctx: &Ctx, here: &Here) -> (Vec<PathBuf>, bool) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let real = |path: &Path| path.canonicalize().ok();
    let beside = |root: &Path, manifest: &str| {
        let inner = Path::new(manifest).parent()?;
        let dir = root.join(inner);
        (real(&dir)? == real(root)?.join(inner)).then_some(dir)
    };
    let manifest = here.manifest.as_deref();
    for root in [&here.folder, &here.run].into_iter().flatten() {
        dirs.push(root.clone());
        dirs.extend(manifest.and_then(|m| beside(root, m)));
    }
    if let Ok(sel) = selected(ctx) {
        let checked = ctx
            .store
            .read(|s| s.check.as_ref().and_then(|c| c.manifest.clone()));
        dirs.push(sel.workspace.clone());
        for manifest in [sel.env.manifest, checked].into_iter().flatten() {
            dirs.extend(beside(&sel.workspace, &manifest));
        }
    }
    let mut more = false;
    if let Some(folder) = &here.folder {
        let mut entries = std::fs::read_dir(folder).into_iter().flatten();
        let mut nested: Vec<PathBuf> = entries
            .by_ref()
            .take(ENTRIES)
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        nested.sort();
        more = nested.len() > FOLDERS || entries.next().is_some();
        dirs.extend(nested.into_iter().take(FOLDERS));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    (dirs, more)
}

/// The name of a variable, a setting or a flag that holds a secret.
pub fn secret_name(name: &str) -> bool {
    const SIGNS: [&str; 5] = ["PASS", "PWD", "AUTH", "DSN", "SALT"];
    // Whole words of a name: `PIN` is in `SHIPPING` too.
    const WORDS: [&str; 17] = [
        "CERT",
        "COOKIE",
        "CRED",
        "CREDS",
        "HASH",
        "JWT",
        "LOGIN",
        "NONCE",
        "OTP",
        "PAT",
        "PEM",
        "PEPPER",
        "PIN",
        "PW",
        "SEED",
        "SESSION",
        "SIGNATURE",
    ];
    // Who wrote it is no secret.
    let name = name.to_uppercase();
    let name = name.replace("AUTHORIZ", "AUTH").replace("AUTHOR", "");
    crate::console::secret_key(&name)
        || SIGNS.iter().any(|s| name.contains(s))
        || name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| WORDS.contains(&w))
}

/// A value that is no secret: neither its name nor its look says so. A word everybody has, a port
/// and a plain address never are.
pub fn ordinary(name: &str, value: &str) -> bool {
    let value = value.trim();
    if veil::common(value) {
        return true;
    }
    if crate::console::credential_like(&Value::String(value.to_string())) || veil::tells(value) {
        return false;
    }
    (!secret_name(name) || veil::about_one(name) || veil::plain_address(value))
        && !veil::random(value)
}

/// The code of an answer about the team's account.
pub const ASK_AN_OWNER: &str = "ASK_AN_OWNER";

/// iii cloud's refusal as the person may read it: one about the team's account is for an owner of
/// the team, and says nothing more.
pub fn owner(e: CloudError) -> CloudError {
    const CODES: [&str; 6] = [
        "BILLING_FROZEN",
        "LARGER_THAN_MACHINE",
        "LIMIT_EXCEEDED",
        "PLAN_LIMIT_REACHED",
        "TEAM_SUSPENDED",
        "TRIAL_ENDED",
    ];
    const WORDS: [&str; 15] = [
        " billing",
        " invoice",
        " past due",
        " payment",
        " plan limit",
        " pricing",
        " subscription",
        " suspended",
        " team's plan",
        " trial",
        " upgrade the plan",
        " upgrade the team",
        " upgrade this team",
        " upgrade your",
        " your plan",
    ];
    // A name in it is no word of iii cloud's: `PAYMENT_KEY`, `"trial"`.
    let name = |w: &&str| {
        w.contains(['_', '"', '`'])
            || w.starts_with('\'')
            || w.chars().any(char::is_uppercase) && !w.chars().any(char::is_lowercase)
    };
    let words = e.message.split_whitespace().filter(|w| !name(w));
    let text = words.fold(String::new(), |text, w| {
        format!("{text} {}", w.to_lowercase())
    });
    let about = e.status == Some(402)
        || CODES.iter().any(|c| e.message.contains(c))
        || WORDS.iter().any(|w| text.contains(w));
    if about && e.status.is_some() {
        let mut asked = CloudError::new(ASK_AN_OWNER, "Ask an owner of the team.");
        asked.status = None;
        asked
    } else {
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_never_a_path() {
        for bad in ["", "..", "a/b", "a?b", "a%2fb", "é", &"a".repeat(65)] {
            assert!(!plain(bad), "{bad}");
        }
        assert!(plain("22222222-2222-4222-8222-222222222222"));
    }

    #[test]
    fn an_answer_about_the_account_is_for_an_owner_without_the_reason() {
        let cloud = |status, message: &str| {
            owner(CloudError::new("CLOUD_ERROR", message).with_status(status))
        };
        for (status, message) in [
            (402, "No."),
            (409, "Reached (PLAN_LIMIT_REACHED)"),
            (403, "This team is suspended. (TEAM_SUSPENDED)"),
            (409, "More than the team's machine. (LARGER_THAN_MACHINE)"),
            (403, "Upgrade your team first."),
        ] {
            let e = cloud(status, message);
            assert_eq!(
                (e.code.as_str(), e.message.as_str()),
                ("ASK_AN_OWNER", "Ask an owner of the team.")
            );
            assert_eq!((e.status, e.fix), (None, None));
        }
        assert_eq!(cloud(403, "The team is suspended.").code, ASK_AN_OWNER);
        // A name isn't what iii cloud says.
        for message in [
            "Not found. (NOT_FOUND)",
            "SUSPENDED_KEY can't be stored.",
            "\"suspended\" is no environment of this project.",
            "The branch `suspended` isn't there.",
            "The branch has no upgrade path.",
        ] {
            let e = cloud(404, message);
            assert_eq!((e.code.as_str(), e.status), ("CLOUD_ERROR", Some(404)));
        }
    }

    #[test]
    fn an_ordinary_value_stays_a_word() {
        for (name, value) in [
            ("LOG_LEVEL", "info"),
            ("PORT", "8080"),
            ("SHIPPING", "482913"),
            ("AWS_REGION", "us-east-1"),
            ("DB_HOST", "db1"),
            ("FEATURE", "on"),
            ("AUTH_ENABLED", "true"),
            ("COOKIE_SECURE", "true"),
            ("SESSION_DRIVER", "redis"),
            ("HASH_ALGORITHM", "sha256"),
            ("TOKEN_TTL", "3600"),
            ("AUTH_PROVIDER", "github"),
            ("STAGE", "dev2"),
            ("QUEUE", "labels-v2"),
            ("API_VERSION", "2024-06-20"),
            ("JWT_ISSUER", "courier"),
            ("SESSION_COOKIE_NAME", "courier_session"),
            ("PASSWORD_MIN_LENGTH", "12"),
            ("S3_BUCKET", "acme-labels1"),
            ("PUBLIC_URL", "https://courier.acme.test/orders"),
            ("AUTH_URL", "http://auth:3000/login"),
            ("APP_NAME", "Courier for Acme"),
            ("FEATURES", "a,b"),
            ("CORS", "*"),
            ("DB_PASSWORD", "postgres"),
            ("AUTH", "http://auth:3000"),
            ("DB_PASSWORD_FILE", "/run/secrets/db"),
        ] {
            assert!(ordinary(name, value), "{name}");
        }
        for (name, value) in [
            ("ADMIN_LOGIN", "hunter"),
            ("VAULT_PIN", "482913"),
            ("PEPPER", "natal"),
            ("SMTP_PW", "natal"),
            ("VAULT_PIN", "Natal"),
            ("SMTP_PW", "Natal-2026"),
            ("GH_PAT", "natal57"),
            ("STRIPE", "aB3xK9mQ2vL7"),
            ("SHOP_DB", "Server=db;User=ana;Password=natal"),
            ("SENTRY_DSN", "https://8f14e45fceea167a@o1.test/2"),
            ("SHOP_URL", "https://8f14e45fceea167a@o1.test/2"),
            ("ALERTS_URL", "https://hooks.acme.test/T0A1/aB3xK9mQ2vL7"),
            ("API_KEY", "abc"),
            ("DB_PASS", "hunter2"),
            ("DATABASE_URL", "postgres://a:b@db/x"),
            ("ADMIN_PASSWORD", "two words"),
            ("THING", "ghp_0123456789"),
        ] {
            assert!(!ordinary(name, value), "{name}");
        }
    }
}
