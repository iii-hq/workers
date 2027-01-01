//! Where the `secrets` worker keeps what it holds. `shell::fs::*`, `coder::*`
//! and a command's `cwd` are denied these folders whatever `fs.denylist_paths`
//! says: a list of one's own cannot lose them by accident.
//!
//! They are its default places. A `data_dir` or a `key_file` set to another one
//! goes in `fs.denylist_paths`. A command is not held back by any of this: it
//! runs as the person, and reads what they can.

use std::ffi::OsString;
use std::path::PathBuf;

/// The key files and the manager token, under the configuration folder
/// (`secrets/src/keys.rs`).
const KEYS: &str = "iii/secrets";
/// The vault and what private forms hold, under the project's folder
/// (`secrets/src/config.rs`).
const VAULT: &str = "data/secrets";

pub fn folders() -> Vec<PathBuf> {
    let env = |name| std::env::var_os(name).filter(|value: &OsString| !value.is_empty());
    folders_with(
        env("XDG_CONFIG_HOME"),
        env("HOME").or_else(|| env("USERPROFILE")),
        iii_worker_paths::resolve_path(VAULT),
    )
}

fn folders_with(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
    vault: PathBuf,
) -> Vec<PathBuf> {
    // The XDG spec ignores relative values.
    let config = xdg_config_home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| PathBuf::from(home).join(".config")));
    config
        .map(|config| config.join(KEYS))
        .into_iter()
        .chain([vault])
        // One that cannot be reached (its link leads nowhere) has nothing to
        // read, and must not keep the worker from starting.
        .filter(|path| crate::path::canonicalize_with_fallback(path).is_ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::code::path::PathResolver;
    use crate::config::ShellConfig;

    #[test]
    fn they_are_where_secrets_puts_them() {
        let vault = PathBuf::from("/work/acme/data/secrets");
        let of = |xdg: Option<&str>, home: Option<&str>| {
            folders_with(xdg.map(Into::into), home.map(Into::into), vault.clone())
        };
        let keys = PathBuf::from("/home/leo/.config/iii/secrets");
        assert_eq!(of(None, Some("/home/leo")), [keys.clone(), vault.clone()]);
        assert_eq!(of(Some("odd"), Some("/home/leo")), [keys, vault.clone()]);
        assert_eq!(
            of(Some("/xdg"), Some("/home/leo")),
            [PathBuf::from("/xdg/iii/secrets"), vault.clone()]
        );
        assert_eq!(of(None, None), std::slice::from_ref(&vault));
    }

    #[cfg(unix)]
    #[test]
    fn one_whose_link_leads_nowhere_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("secrets");
        std::os::unix::fs::symlink(dir.path().join("unmounted"), &vault).unwrap();
        assert_eq!(folders_with(None, None, vault), Vec::<PathBuf>::new());
    }

    /// Lists of one's own, and even empty ones, in place of the shipped.
    #[test]
    fn a_list_of_ones_own_does_not_lose_them() {
        let config = ShellConfig::from_json(&json!({
            "fs": { "allow_unjailed": true, "denylist_paths": ["/srv/acme"] },
            "code": { "non_accessible_globs": [] },
        }))
        .unwrap();
        let denied = config.fs.denied_paths();
        assert_eq!(denied[0], Path::new("/srv/acme"));
        assert_eq!(denied[1..], folders());
        assert!(!folders().is_empty());

        // Both surfaces, and a command's folder.
        let resolver = Arc::new(PathResolver::new(&config.code_resolver_config()).unwrap());
        let (_, for_commands) = crate::exec::policy::jail_inputs(&config).unwrap();
        for folder in folders() {
            let file = folder.join("vault.json").display().to_string();
            assert_eq!(resolver.resolve(&file).unwrap_err().code(), "C211");
            let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
            assert!(for_commands.contains(&folder));
        }
        // What the person set is what they see again.
        assert_eq!(config.fs.denylist_paths, [Path::new("/srv/acme")]);
    }
}
