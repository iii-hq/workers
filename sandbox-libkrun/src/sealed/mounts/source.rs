// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Source-copy authority, never mount authority. Keep protected objects pinned
//! across staging, including namespaces belonging to non-selected host roots.
use super::*;

pub(crate) struct SourceRoots {
    roots: Vec<ProjectMountRoot>,
    selected: usize,
    /// The sealed mount authority: `project` when given, else the one root.
    mount: usize,
    without_mounts: bool,
}

impl ProjectMountRoot {
    /// `project` (`III_SANDBOX_PROJECT_ROOT`), when set, must be one of
    /// `roots` by identity; it is the mount authority, and the source may be
    /// in any root. Without it, a run with mounts needs exactly one root.
    ///
    /// With `project` only: a root that does not exist is skipped, and a
    /// root under `project` is part of it (Compose sends the package cache,
    /// often missing, and each VM worker's folder, often inside the
    /// project). The other roots must still be disjoint.
    pub(crate) fn for_source(
        roots: &[PathBuf],
        source: &Path,
        has_mounts: bool,
        project: Option<&Path>,
    ) -> Result<SourceRoots> {
        if has_mounts && project.is_none() && roots.len() != 1 {
            return Err(MountError::OutsideRoot);
        }
        let project = project
            .map(|p| Self::open(p).and_then(|r| identity(&r.dir)))
            .transpose()
            .map_err(|_| MountError::ProjectRootNotHostRoot)?;
        let mut opened: Vec<Self> = Vec::new();
        let mut selected = None;
        let mut mount = None;
        for label in roots {
            let root = match Self::open(label) {
                Ok(root) => root,
                Err(_) if project.is_some() && missing(label) => continue,
                Err(e) => return Err(e),
            };
            if let Some(project) = project
                && identity(&root.dir)? != project
                && inside(&root.dir, project)?
            {
                continue;
            }
            for other in &opened {
                require_disjoint(&root.dir, &other.dir)?;
            }
            if source.starts_with(label) && selected.replace(opened.len()).is_some() {
                return Err(MountError::OutsideRoot);
            }
            if project.is_some() && project == Some(identity(&root.dir)?) {
                mount = Some(opened.len());
            }
            opened.push(root);
        }
        if project.is_some() && mount.is_none() {
            return Err(MountError::ProjectRootNotHostRoot);
        }
        let selected = selected.ok_or(MountError::OutsideRoot)?;
        Ok(SourceRoots {
            roots: opened,
            selected,
            mount: mount.unwrap_or(selected),
            without_mounts: !has_mounts,
        })
    }
}

/// Only "not found": any other failure keeps the root and fails closed.
fn missing(label: &Path) -> bool {
    std::fs::symlink_metadata(label).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Whether `dir` is strictly below the folder `ancestor`.
fn inside(dir: &File, ancestor: ObjectIdentity) -> Result<bool> {
    let mut found = false;
    walk_up(dir, |id| {
        found = id == ancestor;
        Ok(!found)
    })?;
    Ok(found)
}

fn child(parent: &File, name: &Path) -> Result<File> {
    open_relative(parent, name, dir_flags(), true).map_err(|_| MountError::Unavailable)
}
fn duplicate(file: &File) -> Result<File> {
    file.try_clone().map_err(|_| MountError::Unavailable)
}
fn parent_matches(dir: &File, parent: &File) -> Result<()> {
    let observed = File::from(
        openat(dir, "..", dir_flags() | OFlag::O_CLOEXEC, Mode::empty())
            .map_err(|_| MountError::Unavailable)?,
    );
    if identity(&observed)? == identity(parent)? {
        Ok(())
    } else {
        Err(MountError::Reserved)
    }
}

struct PackageParents {
    iii: File,
    workers: File,
}

pub(crate) struct PinnedSource {
    file: File,
    project: File,
    state: ReservedState,
    package: Option<PackageParents>,
}

impl SourceRoots {
    pub(crate) fn selected(&self) -> &ProjectMountRoot {
        &self.roots[self.selected]
    }

    /// The root that every sealed mount must be under.
    pub(crate) fn mount_root(&self) -> &ProjectMountRoot {
        &self.roots[self.mount]
    }

    pub(crate) fn pin_source(&self, label: &Path, manager: &File) -> Result<PinnedSource> {
        let root = self.selected();
        let rel = label
            .strip_prefix(&root.label)
            .map_err(|_| MountError::OutsideRoot)?;
        let mut state = ReservedState::default();
        for (i, other) in self.roots.iter().enumerate() {
            if i != self.selected {
                state.collect_project(&other.dir)?;
            }
        }
        state.reserve(duplicate(manager)?)?;
        let parts: Vec<_> = rel.components().collect();
        let (file, package) = match parts.as_slice() {
            [] => (duplicate(&root.dir)?, None),
            p if p.iter().copied().all(plain) => (child(&root.dir, rel)?, None),
            [
                Component::Normal(i),
                Component::Normal(w),
                Component::Normal(n),
            ] if self.without_mounts
                && *i == OsStr::new(".iii")
                && *w == OsStr::new("workers")
                && !n.as_bytes().starts_with(b".")
                && !n.as_bytes().contains(&b'\\') =>
            {
                // Resolve each fixed component separately without links or mount crossings.
                // Only this root's own .iii may be an ancestor; it may not alias
                // another project's protected object. Never expose this exception to grants.
                let iii = child(&root.dir, Path::new(".iii"))?;
                if state.hidden.contains_key(&identity(&iii)?) {
                    return Err(MountError::Reserved);
                }
                let workers = child(&iii, Path::new("workers"))?;
                (
                    child(&workers, Path::new(n))?,
                    Some(PackageParents { iii, workers }),
                )
            }
            _ => return Err(MountError::Reserved),
        };
        state.collect_project(&root.dir)?;
        require_disjoint(&file, manager)?;
        let pinned = PinnedSource {
            file,
            project: duplicate(&root.dir)?,
            state,
            package,
        };
        pinned.check_directory(pinned.dir())?;
        Ok(pinned)
    }
}

impl PinnedSource {
    pub(crate) fn dir(&self) -> &File {
        &self.file
    }

    fn not_reserved(&self, id: ObjectIdentity) -> Result<()> {
        if self.state.hidden.contains_key(&id) {
            Err(MountError::Reserved)
        } else {
            Ok(())
        }
    }
    /// Validate both the directory being enumerated and its current ancestry.
    /// Compare opened objects, not candidate-supplied names; reject on uncertainty.
    pub(crate) fn check_directory(&self, directory: &File) -> Result<()> {
        let source_id = identity(&self.file)?;
        let mut under_source = false;
        walk_up(directory, |id| {
            self.not_reserved(id)?;
            under_source = id == source_id;
            Ok(!under_source)
        })?;
        if !under_source {
            return Err(MountError::OutsideRoot);
        }
        let start = if let Some(p) = &self.package {
            self.not_reserved(identity(&p.workers)?)?;
            if !self.state.hidden.contains_key(&identity(&p.iii)?) {
                return Err(MountError::Reserved);
            }
            // The package leaf itself stays pinned across a label change, but
            // the two administrative ancestors must still be the fixed entries
            // under this project. Never use these corroborating opens for copy.
            if identity(&child(&self.project, Path::new(".iii"))?)? != identity(&p.iii)?
                || identity(&child(&p.iii, Path::new("workers"))?)? != identity(&p.workers)?
            {
                return Err(MountError::Reserved);
            }
            parent_matches(&self.file, &p.workers)?;
            parent_matches(&p.workers, &p.iii)?;
            parent_matches(&p.iii, &self.project)?;
            &self.project
        } else {
            &self.file
        };
        let project = identity(&self.project)?;
        let mut under_project = false;
        walk_up(start, |id| {
            self.not_reserved(id)?;
            under_project |= id == project;
            Ok(true)
        })?;
        if under_project {
            Ok(())
        } else {
            Err(MountError::OutsideRoot)
        }
    }
}
