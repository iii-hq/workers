//! The settings of a gateway profile, shared by chats and refreshed before each launch.
use std::fs;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

pub(super) fn directory(home: &Path, own: Option<&Path>) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(home)?;
    if !fs::symlink_metadata(home)?.is_dir() {
        return Err(io::Error::other("The agent needs its own gateway folder."));
    }
    if let Some(own) = own
        && own.try_exists()?
        && own.canonicalize()? == home.canonicalize()?
    {
        return Err(io::Error::other(
            "The agent's own profile is in the gateway folder.",
        ));
    }
    #[cfg(unix)]
    fs::set_permissions(home, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

pub(super) fn replace(home: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    // A second chat can start while this one is still writing. Both processes
    // read a whole file, and neither writes its relay word or its model pick.
    let mut file = tempfile::NamedTempFile::new_in(home)?;
    #[cfg(unix)]
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.persist(home.join(name)).map_err(|e| e.error)?;
    Ok(())
}
