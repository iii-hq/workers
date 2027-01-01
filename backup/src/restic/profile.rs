//! Restic can read the AWS profile more than once per command. A private
//! FIFO supplies a fresh copy per open, without leaving credentials on disk.
use crate::fault::fault;
use anyhow::{Result, ensure};
use std::{
    ffi::CString,
    fs::OpenOptions,
    io::{Error, ErrorKind, Write},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct Profile {
    _dir: tempfile::TempDir,
    path: PathBuf,
    contents: String,
}

impl Profile {
    pub(super) fn attach(cmd: &mut Command, home: &Path, id: &str, secret: &str) -> Result<Self> {
        for field in [id, secret] {
            ensure!(
                !field.is_empty()
                    && field.len() <= 200
                    && field
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"+/=._-".contains(&c)),
                fault(
                    "SECRET_INVALID",
                    "BACKUP_ACCESS_KEY_ID and BACKUP_SECRET_ACCESS_KEY may hold up to 200 letters, digits and characters from +/=._-"
                )
            );
        }
        let dir = tempfile::tempdir_in(home)?;
        let path = dir.path().join("credentials");
        let name = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: name is a valid, NUL-terminated path for this call.
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
            return Err(Error::last_os_error().into());
        }
        cmd.env("HOME", dir.path())
            .env("AWS_SHARED_CREDENTIALS_FILE", &path)
            .env("AWS_EC2_METADATA_DISABLED", "true");
        Ok(Self {
            _dir: dir,
            path,
            contents: format!(
                "[default]\naws_access_key_id = {id}\naws_secret_access_key = {secret}\n"
            ),
        })
    }

    // Never wait on the reader. Closing each writer sends EOF to the parser.
    pub(super) fn serve(&self) -> Result<()> {
        match OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&self.path)
        {
            Ok(mut writer) => match writer.write_all(self.contents.as_bytes()) {
                // The reader has what it needs. It opens the pipe again if not.
                Err(e) if e.kind() == ErrorKind::BrokenPipe => (),
                written => written?,
            },
            Err(e) if e.raw_os_error() == Some(libc::ENXIO) => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }
}
