//! `shell::workspace::project-file`: what a repository says about itself in
//! `iii.project.json`, or in T3 Code's `t3.json`: a name, a colour and an icon
//! for the project made from it.
//!
//! The repository can be a stranger's. So the file is read like any other of a
//! folder nobody has looked at yet ([`super::project_folder`]), it only ever
//! suggests, and whatever else stands in it does nothing. What isn't known is
//! named.

mod fields;
mod hidden;
mod json;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::project_folder::{FOLDER_LIMIT, LIMIT, MAX_FOLDERS, Project, Slow};
use super::workspace_icon::is_icon;
use crate::config::ShellConfig;
use fields::{Fields, Format};

/// The first that is there counts, also when it is broken.
static FORMATS: [Format; 2] = [fields::OURS, fields::T3];
const MAX_KILOBYTES: u64 = 64;
const MAX_BYTES: u64 = MAX_KILOBYTES * 1024;
/// Folders that are read at the same time, each on a thread of its own.
const MAX_READS: usize = 8;
/// A file can have thousands of fields nobody knows.
const MAX_IGNORED: usize = 20;
const NO_ICON: &str = "no picture inside the repository that can be an icon";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectFileRequest {
    /// A project's folders, absolute. The first one with an
    /// `iii.project.json` wins, then the first one with a `t3.json`.
    pub folders: Vec<String>,
}

/// All null and empty when no folder has such a file.
#[derive(Debug, Default, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ProjectFileResponse {
    /// The file that was read.
    pub path: Option<String>,
    pub name: Option<String>,
    /// One of the project colours.
    pub color: Option<String>,
    /// A picture's path in the file's folder.
    pub icon: Option<String>,
    /// What stands in the file and doesn't count, the known fields first.
    pub ignored: Vec<IgnoredField>,
    /// How many more there are.
    pub more_ignored: usize,
    /// Why nothing in the file counts.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct IgnoredField {
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    is_ours: bool,
    says: ProjectFileResponse,
}

type Answer = Result<Option<Found>, Slow>;
/// None until the folder has answered.
type Coming = watch::Receiver<Option<Answer>>;

/// The folders that are being read. One that never answers (a network drive
/// that is gone) holds one thread, however often it is asked for.
#[derive(Default)]
pub struct ProjectFiles {
    reading: Mutex<HashMap<String, Coming>>,
}

/// A folder that is being read, until this is dropped, however that ends.
struct Reading {
    files: Arc<ProjectFiles>,
    folder: String,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.files.reading().remove(&self.folder);
    }
}

/// `shell::workspace::project-file`. An error when no folder has a file as far
/// as it is known, and one of them didn't answer.
pub async fn handle_project_file(
    req: ProjectFileRequest,
    cfg: Arc<ShellConfig>,
    files: Arc<ProjectFiles>,
) -> Result<ProjectFileResponse, Slow> {
    let end = tokio::time::Instant::now() + LIMIT;
    let (mut other, mut slow) = (None, false);
    for folder in req.folders.into_iter().take(MAX_FOLDERS) {
        match files.file_in(folder, &cfg, end).await {
            Ok(Some(found)) if found.is_ours => return Ok(found.says),
            Ok(Some(found)) => other = other.or(Some(found.says)),
            Ok(None) => {}
            Err(Slow) => slow = true,
        }
    }
    match other {
        None if slow => Err(Slow),
        other => Ok(other.unwrap_or_default()),
    }
}

impl ProjectFiles {
    fn reading(&self) -> MutexGuard<'_, HashMap<String, Coming>> {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn file_in(
        self: &Arc<Self>,
        folder: String,
        cfg: &Arc<ShellConfig>,
        end: tokio::time::Instant,
    ) -> Answer {
        let end = end.min(tokio::time::Instant::now() + FOLDER_LIMIT);
        let mut coming = self.read(folder, cfg)?;
        let answer = tokio::time::timeout_at(end, coming.wait_for(Option::is_some)).await;
        let answer = match answer {
            Ok(Ok(answer)) => answer.clone(),
            // Too late, or the thread broke off.
            _ => None,
        };
        answer.unwrap_or(Err(Slow))
    }

    /// Starts to read a folder, unless somebody does already.
    fn read(self: &Arc<Self>, folder: String, cfg: &Arc<ShellConfig>) -> Result<Coming, Slow> {
        let mut reading = self.reading();
        if let Some(coming) = reading.get(&folder) {
            return Ok(coming.clone());
        }
        if reading.len() >= MAX_READS {
            return Err(Slow);
        }
        let (answer, coming) = watch::channel(None);
        reading.insert(folder.clone(), coming.clone());
        drop(reading);
        let read = Reading {
            files: self.clone(),
            folder,
        };
        let cfg = cfg.clone();
        // A thread of its own: one that never comes back holds up neither the
        // others' files nor the worker's end.
        let thread = std::thread::Builder::new().name("project-file".into());
        let started = thread.spawn(move || {
            let found = find(&read.folder, &cfg, Instant::now() + FOLDER_LIMIT);
            // Whoever asks from now on gets the file as it is then.
            drop(read);
            answer.send_replace(Some(found));
        });
        if let Err(error) = started {
            tracing::warn!(%error, "no thread to read what a repository says about itself");
        }
        Ok(coming)
    }
}

fn find(folder: &str, cfg: &ShellConfig, deadline: Instant) -> Answer {
    let Some(project) = Project::open(folder, cfg, deadline)? else {
        return Ok(None);
    };
    let found = read(&project).map(|(format, said)| {
        // Not where a link leads: this is the file somebody can look for.
        let path = project.root.join(format.file);
        let mut says = ProjectFileResponse {
            path: Some(path.to_string_lossy().into_owned()),
            ..ProjectFileResponse::default()
        };
        match said {
            Ok(fields) => {
                says.name = fields.name;
                says.color = fields.color;
                says.ignored = fields.ignored;
                match fields.icon {
                    Some(icon) if !is_icon(&project, &icon) => {
                        let one = IgnoredField {
                            field: format.icon.to_string(),
                            // One reason for all, so nothing is said of a file
                            // that is outside or denied.
                            reason: NO_ICON.to_string(),
                        };
                        says.ignored.insert(0, one);
                    }
                    icon => says.icon = icon,
                }
                says.more_ignored = says.ignored.len().saturating_sub(MAX_IGNORED);
                says.ignored.truncate(MAX_IGNORED);
            }
            Err(error) => says.error = Some(error),
        }
        let is_ours = format.file == fields::OURS.file;
        Found { is_ours, says }
    });
    // Whatever wasn't read by then would count as not there.
    if project.is_over() {
        return Err(Slow);
    }
    Ok(found)
}

/// The picture the project's file names, whether it is one or not.
pub(super) fn icon_named_in_the_file(project: &Project) -> Option<String> {
    let (_, said) = read(project)?;
    said.ok()?.icon
}

/// The project's file, and what it says or why nothing in it counts.
fn read(project: &Project) -> Option<(&'static Format, Result<Fields, String>)> {
    FORMATS.iter().find_map(|format| {
        let (_, bytes) = project.read(format.file, MAX_BYTES + 1)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Some((format, Err(format!("larger than {MAX_KILOBYTES} KB"))));
        }
        let object = json::object(&bytes);
        Some((format, object.map(|object| fields::read(&object, format))))
    })
}

#[cfg(test)]
mod tests;
