//! Whether the packages pnpm installed in the main checkout are the ones a
//! worktree asks for, and which folders they are in. Reads only.

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) const MODULES: &str = "node_modules";
pub(super) const LOCK: &str = "pnpm-lock.yaml";
/// pnpm's own note of what it installed, which the checkout's lockfile can be
/// ahead of.
pub(super) const INSTALLED: &str = "node_modules/.pnpm/lock.yaml";
const WORKSPACE: &str = "pnpm-workspace.yaml";
const DEPENDENCIES: [&str; 3] = ["dependencies", "devDependencies", "optionalDependencies"];
/// No lockfile or patch is this large.
const LARGEST: u64 = 64 * 1024 * 1024;

/// Why the packages stay where they are.
#[derive(Debug)]
pub(super) enum Stop {
    /// Nothing is wrong: an install has to do it. One sentence.
    Leave(String),
    /// So many folders got theirs and keep them; then a reason as above.
    Partly(usize, String),
    Failed(io::Error),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Stop::Failed(error)
    }
}

pub(super) fn leave<T>(why: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Leave(why.into()))
}

/// Which packages a worktree gets, and where.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fit {
    /// Stands for the lockfile, pnpm's settings and the worktree's path, which
    /// the copies have in their start scripts.
    pub(super) packages: String,
    /// The folders of the main checkout whose `node_modules` belong to the
    /// worktree too, the top one last.
    pub(super) folders: Vec<PathBuf>,
}

pub(super) fn fitting(main: &Path, worktree: &Path) -> Result<Fit, Stop> {
    let Some(wanted) = read(worktree, LOCK)? else {
        return leave("There is no pnpm-lock.yaml at the top of this repository.");
    };
    let Some(installed) = read(main, INSTALLED)? else {
        return leave("pnpm has installed no packages in the main checkout.");
    };
    // The main checkout's own lockfile has to agree too: pnpm notes what it
    // installed only at the end, so an older note can stand beside newer
    // packages.
    if read(main, LOCK)?.as_ref() != Some(&wanted) || last_document(&wanted) != installed {
        return leave("The main checkout has the packages of another pnpm-lock.yaml.");
    }
    let mut packages = Sha256::new_with_prefix(&wanted);
    packages.update(Sha256::digest(worktree.as_os_str().as_encoded_bytes()));
    for name in [WORKSPACE, ".npmrc", ".pnpmfile.cjs", ".pnpmfile.mjs"] {
        let text = read(worktree, name)?;
        if read(main, name)? != text {
            return leave(format!("{name} is not the same as in the main checkout."));
        }
        packages.update(Sha256::digest(text.unwrap_or_default()));
    }
    let settings: Value = parsed(main, WORKSPACE, |text| serde_yaml_ng::from_slice(text))?;
    let npmrc = read(main, ".npmrc")?.unwrap_or_default();
    if settings.get("pnpmfile").is_some() || npmrc.windows(8).any(|part| part == b"pnpmfile") {
        return leave("This repository names a pnpmfile of its own, which is not looked into.");
    }
    // Overrides and patches can stand in the top `package.json` as well.
    let json = |checkout| {
        parsed(checkout, "package.json", |text| {
            serde_json::from_slice(text)
        })
    };
    let (own, other): (Value, Value) = (json(main)?, json(worktree)?);
    for part in ["pnpm", "resolutions"] {
        if own.get(part) != other.get(part) {
            return leave(
                "The pnpm settings in package.json are not the same as in the main checkout.",
            );
        }
        let text = own.get(part).map(Value::to_string).unwrap_or_default();
        packages.update(Sha256::digest(text));
    }

    let lock: Value = parsed(main, INSTALLED, |text| serde_yaml_ng::from_slice(text))?;
    // The lockfile only has a hash of each patch, noted when it was written.
    let of_pnpm = own.get("pnpm").cloned().unwrap_or_default();
    for patch in [&lock, &settings, &of_pnpm].into_iter().flat_map(patches) {
        let there = is_plain(&patch).then(|| read(main, &patch)).transpose()?;
        match there.flatten() {
            Some(text) if read(worktree, &patch)?.as_ref() == Some(&text) => {
                packages.update(Sha256::digest(text));
            }
            _ => return leave(format!("{patch} is not the same as in the main checkout.")),
        }
    }
    // Packages made of a folder of the repository: the lockfile does not say
    // which state of that folder they have.
    let of_a_folder = |package: &Value| package["resolution"]["type"] == "directory";
    if entries(&lock, "packages").any(|(_, package)| of_a_folder(package)) {
        return leave("Some packages are copies of folders of this repository.");
    }

    let mut folders = Vec::new();
    for (name, project) in entries(&lock, "importers").filter(|(name, _)| *name != ".") {
        if !is_plain(name) {
            return leave(format!("The project {name} is not in this repository."));
        }
        let folder = PathBuf::from(name);
        if is_folder(&main.join(&folder).join(MODULES)) {
            let mut on_the_way = folder.ancestors().filter(|p| !p.as_os_str().is_empty());
            if !on_the_way.all(|p| is_folder(&worktree.join(p))) {
                return leave(format!("The worktree has no folder {name}."));
            }
            folders.push(folder);
        } else if DEPENDENCIES
            .iter()
            .any(|kind| entries(project, kind).next().is_some())
        {
            return leave(format!("{name} has no packages in the main checkout."));
        }
    }
    folders.push(PathBuf::new());
    Ok(Fit {
        packages: format!("{:x}", packages.finalize()),
        folders,
    })
}

/// pnpm 11 and newer can put a document about itself in front; its note of
/// what is installed has only the last one.
fn last_document(lock: &[u8]) -> &[u8] {
    const NEXT: &[u8] = b"\n---\n";
    let next = lock.windows(NEXT.len()).rposition(|part| part == NEXT);
    next.map_or(lock, |at| &lock[at + NEXT.len()..])
}

/// A path that only goes down.
fn is_plain(path: &str) -> bool {
    let plain = |part| matches!(part, Component::Normal(_));
    !path.is_empty() && Path::new(path).components().all(plain)
}

/// The names and values of the map `name` in `of`; none when there is none.
fn entries<'a>(of: &'a Value, name: &str) -> impl Iterator<Item = (&'a str, &'a Value)> {
    let map = of.get(name).and_then(Value::as_object);
    map.into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
}

/// The patch files named under `patchedDependencies`: as the entry itself in
/// settings, as its `path` in a lockfile, which can also have only a hash.
fn patches(from: &Value) -> Vec<String> {
    entries(from, "patchedDependencies")
        .filter_map(|(_, entry)| entry.get("path").unwrap_or(entry).as_str())
        .filter(|path| path.contains(['/', '.']))
        .map(str::to_string)
        .collect()
}

/// Nothing when there is no such file. One that does not parse could say
/// anything, so nothing is decided from it.
fn parsed<E>(
    checkout: &Path,
    name: &str,
    parse: impl Fn(&[u8]) -> Result<Value, E>,
) -> Result<Value, Stop> {
    let text = read(checkout, name)?;
    text.map_or(Ok(Value::Null), |text| {
        parse(&text).or_else(|_| leave(format!("{name} could not be read.")))
    })
}

/// `None` when there is no such file. Only an ordinary one of a sensible size.
pub(super) fn read(checkout: &Path, name: &str) -> Result<Option<Vec<u8>>, Stop> {
    let path = checkout.join(name);
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut text = Vec::new();
    if meta.is_file() {
        fs::File::open(&path)?
            .take(LARGEST + 1)
            .read_to_end(&mut text)?;
    }
    if !meta.is_file() || text.len() as u64 > LARGEST {
        return leave(format!("{name} is not an ordinary file, or too large."));
    }
    Ok(Some(text))
}

/// A link to a folder is none.
pub(super) fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}
