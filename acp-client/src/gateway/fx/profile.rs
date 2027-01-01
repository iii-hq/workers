//! The gateway's sessions outlive a process. Only its settings are replaced.
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use super::Env;

pub(super) fn write(home: &Path, env: &Env, settings: &str) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(home)?;
    if !fs::symlink_metadata(home)?.is_dir() {
        return Err(io::Error::other("fx needs its own gateway folder."));
    }
    if let Some(own) = super::settings::profile(env)
        && own.try_exists()?
        && own.canonicalize()? == home.canonicalize()?
    {
        return Err(io::Error::other(
            "fx's own profile is in the gateway folder.",
        ));
    }
    #[cfg(unix)]
    fs::set_permissions(home, fs::Permissions::from_mode(0o700))?;
    // A second chat can start while this one is still writing. Both processes
    // read a whole file, and neither writes its relay word or its model pick.
    let mut file = tempfile::NamedTempFile::new_in(home)?;
    #[cfg(unix)]
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(settings.as_bytes())?;
    file.persist(home.join("settings.json"))
        .map_err(|e| e.error)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::symlink;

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
