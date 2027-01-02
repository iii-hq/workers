//! The gateway's sessions outlive a process. Refresh its settings and instructions at each start.
#[cfg(all(test, unix))]
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

#[cfg(all(test, unix))]
use std::os::unix::fs::PermissionsExt;

use super::super::files::{directory, remove, replace};
use super::Env;

fn profile(env: &Env) -> Option<PathBuf> {
    if let Some(root) = env.get("FX_HOME").filter(|root| !root.is_empty()) {
        return Some(PathBuf::from(root));
    }
    let home = env
        .get("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(home.join(".fx"))
}

pub(super) fn read_file(env: &Env, name: &str, max: usize) -> Result<Option<Vec<u8>>, String> {
    let Some(root) = profile(env) else {
        return Ok(None);
    };
    if !root.is_absolute() {
        return Err("fx needs an absolute profile folder.".into());
    }
    let path = root.join(name);
    let too_long = format!("fx needs a regular {name} of at most {max} bytes.");
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other.map_err(|e| e.to_string())?,
    };
    if !meta.is_file() || meta.len() > max as u64 {
        return Err(too_long);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(too_long);
    }
    Ok(Some(bytes))
}

pub(super) fn write(home: &Path, env: &Env, settings: &str) -> io::Result<()> {
    directory(home, profile(env).as_deref())?;
    let instructions = read_file(env, "AGENTS.md", 1024 * 1024).map_err(io::Error::other)?;
    for name in [
        "mcp.json",
        "mcp-tools",
        "mcp-credentials",
        "hooks.json",
        "hooks-trust.json",
        "agents",
        "mods",
        "skills",
        "sandbox",
        "monitors",
        "model-catalog",
        "auth.json",
        "chatgpt-auth.json",
        "grok-auth.json",
        "google-auth.json",
        "api-key",
        "gemini-api-key",
    ] {
        remove(&home.join(name))?;
    }
    match instructions {
        Some(bytes) => replace(home, "AGENTS.md", &bytes)?,
        None => remove(&home.join("AGENTS.md"))?,
    }
    replace(home, "settings.json", settings.as_bytes())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn refresh_removes_profile_tools_and_keeps_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("entry");
        let files = [
            "mcp.json",
            "mcp-tools/names",
            "mcp-credentials/credentials.json",
            "auth.json",
            "model-catalog/models.json",
            "hooks.json",
            "hooks-trust.json",
            "agents/test/profile.json",
            "skills/test/SKILL.md",
            "mods/test",
            "sandbox/config.json",
            "monitors/test",
        ];
        for name in files.into_iter().chain(["sessions/one"]) {
            let path = home.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "first").unwrap();
        }
        let env = Env::from([("FX_HOME".into(), dir.path().display().to_string())]);
        write(&home, &env, "{}").unwrap();
        assert_eq!(
            fs::read_to_string(home.join("sessions/one")).unwrap(),
            "first"
        );
        for name in files {
            assert!(!home.join(name).exists(), "{name}");
        }
    }

    #[test]
    fn replacement_keeps_an_open_reader_on_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env::from([(
            "FX_HOME".into(),
            dir.path().join("own").display().to_string(),
        )]);
        let home = dir.path().join("entry");
        let path = home.join("settings.json");
        write(&home, &env, "first").unwrap();
        let mut reader = fs::File::open(&path).unwrap();
        write(&home, &env, "second").unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "first");
        assert_eq!(fs::read_to_string(path).unwrap(), "second");
    }

    #[test]
    fn instructions_follow_the_regular_file_at_each_start() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env::from([("FX_HOME".into(), dir.path().display().to_string())]);
        let home = dir.path().join("entry");
        let own = dir.path().join("AGENTS.md");
        let copy = home.join("AGENTS.md");
        fs::write(&own, "first").unwrap();
        write(&home, &env, "{}").unwrap();
        assert_eq!(
            fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut reader = fs::File::open(&copy).unwrap();
        fs::write(&own, "second").unwrap();
        write(&home, &env, "{}").unwrap();
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "first");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "second");
        fs::remove_file(&own).unwrap();
        write(&home, &env, "{}").unwrap();
        assert!(!copy.exists());
        symlink(home.join("settings.json"), &own).unwrap();
        assert!(write(&home, &env, "{}").is_err());
        fs::remove_file(&own).unwrap();
        fs::File::create(&own)
            .unwrap()
            .set_len(1024 * 1024 + 1)
            .unwrap();
        assert!(write(&home, &env, "{}").is_err());
    }

    #[test]
    fn the_gateway_never_replaces_the_persons_own_settings() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("own");
        fs::create_dir(&home).unwrap();
        let path = home.join("settings.json");
        fs::write(&path, "mine").unwrap();
        let env = Env::from([("FX_HOME".into(), home.display().to_string())]);
        assert!(write(&home, &env, "new").is_err());
        let alias = dir.path().join("alias");
        symlink(&home, &alias).unwrap();
        assert!(write(&alias, &env, "new").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "mine");
    }
}
