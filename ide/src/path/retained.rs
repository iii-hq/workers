//! Internal retained-output paths are inaccessible through host file tools.
//!
//! This is an API guard, not isolation from arbitrary host shell execution.
//! Keep registered roots for the worker lifetime, including after hot reload,
//! so changing/disabling retention does not expose the previous store.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

use super::canonicalize_with_fallback;

static ROOTS: LazyLock<RwLock<BTreeSet<PathBuf>>> = LazyLock::new(|| RwLock::new(BTreeSet::new()));

pub(crate) fn protect(path: &Path) -> std::io::Result<()> {
    let canon = canonicalize_with_fallback(path)?;
    let mut roots = ROOTS
        .write()
        .map_err(|_| std::io::Error::other("private path lock poisoned"))?;
    roots.insert(canon);
    Ok(())
}

/// Register an enabled store before file APIs can see it. A disabled store
/// still needs protection when its directory remains from a previous run.
pub(crate) fn configure(cfg: &crate::exec::output::OutputRetentionConfig) -> std::io::Result<()> {
    if cfg.enabled {
        cfg.validate()
            .map_err(|e| std::io::Error::other(e.message))?;
    }
    let dir = cfg.directory();
    if cfg.enabled || dir.exists() {
        protect(&dir)?;
    }
    let default = crate::exec::output::OutputRetentionConfig::default().directory();
    if default.exists() {
        protect(&default)?;
    }
    Ok(())
}

/// Canonicalize even directory-walk entries: a symlink alias must not expose
/// store metadata. Unresolvable entries cannot be read; poisoned locks fail closed.
pub(crate) fn contains(path: &Path) -> bool {
    let Ok(roots) = ROOTS.read() else { return true };
    if roots.is_empty() {
        return false;
    }
    let Ok(canon) = canonicalize_with_fallback(path) else {
        return false;
    };
    roots.iter().any(|root| canon.starts_with(root))
}

/// Moving/deleting/changing permissions of a store's ancestor can expose or
/// destroy records without ever naming the store itself. Refuse such writes.
pub(crate) fn overlaps(path: &Path) -> bool {
    let Ok(roots) = ROOTS.read() else { return true };
    if roots.is_empty() {
        return false;
    }
    let Ok(canon) = canonicalize_with_fallback(path) else {
        return true;
    };
    roots
        .iter()
        .any(|root| canon.starts_with(root) || root.starts_with(&canon))
}
