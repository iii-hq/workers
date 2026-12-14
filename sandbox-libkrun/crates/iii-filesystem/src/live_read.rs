//! Trusted host operations only. No pathname, inode number, cursor or open
//! handle in a reply can be used as authority for a subsequent operation.

use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;

mod authority;
pub(crate) use authority::NamespaceAuthority;
mod channel;
mod directory;
mod revoke;
#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 1024;
const MAX_NAME: usize = 255;

/// Owns an admitted directory pin, never the name it used to occupy.
pub(crate) struct DirectReader<A> {
    root: File,
    authority: A,
}

type Identity = (u64, u64);

fn id(metadata: &Metadata) -> Identity {
    (metadata.dev(), metadata.ino())
}

fn hidden() -> io::Error {
    io::ErrorKind::NotFound.into()
}

fn eligible_name(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name != b"."
        && name != b".."
        && !name.eq_ignore_ascii_case(b".iii")
        && !name.contains(&b'/')
        && !name.contains(&0)
}

struct View<'a> {
    root: &'a File,
    device: u64,
    reserved: HashSet<Identity>,
}

impl View<'_> {
    /// O_PATH inspects even non-regular objects without opening them for I/O.
    /// O_NOFOLLOW pins the link itself on Linux, so it fails the type check.
    fn inspect(&self, name: &CStr) -> io::Result<File> {
        let pin = authority::open_child(self.root, name, libc::O_PATH)?;
        if !self.eligible(&pin.metadata()?) {
            return Err(hidden());
        }
        Ok(pin)
    }

    fn eligible(&self, meta: &Metadata) -> bool {
        meta.is_file()
            && meta.nlink() == 1
            && meta.dev() == self.device
            && !self.reserved.contains(&id(meta))
    }
}

impl<A: NamespaceAuthority> DirectReader<A> {
    pub(crate) fn new(root: File, authority: A) -> io::Result<Self> {
        if !root.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self { root, authority })
    }

    fn with_view<T>(&self, op: impl FnOnce(&View<'_>) -> io::Result<T>) -> io::Result<T> {
        let guard = self.authority.enter(&self.root)?;
        let pins = guard.as_ref();
        if pins.is_empty() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let reserved: HashSet<_> = pins
            .iter()
            .map(|p| p.metadata().map(|m| id(&m)))
            .collect::<io::Result<_>>()?;
        let meta = self.root.metadata()?;
        if meta.nlink() == 0 || reserved.contains(&id(&meta)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        op(&View {
            root: &self.root,
            device: meta.dev(),
            reserved,
        })
    }

    /// Sorted native name bytes. Count scanned entries, including hidden ones;
    /// reject over-budget listings instead of returning an ambiguous prefix.
    pub(crate) fn list(&self) -> io::Result<Vec<Vec<u8>>> {
        self.with_view(|view| {
            let mut names = Vec::new();
            view.visit(|bytes, _| {
                names.push(bytes.to_owned());
                Ok(())
            })?;
            names.sort_unstable();
            Ok(names)
        })
    }

    /// Fresh lookup, not a read from the last listing. Return the entire file
    /// or an error. Concurrent content edits need not yield an atomic snapshot.
    pub(crate) fn read(&self, name: &[u8]) -> io::Result<Vec<u8>> {
        self.read_checked(name, None)
    }

    fn read_checked(&self, name: &[u8], expected: Option<&File>) -> io::Result<Vec<u8>> {
        if !eligible_name(name) {
            return Err(hidden());
        }
        let name = CString::new(name).map_err(|_| hidden())?;
        self.with_view(|view| {
            let pin = view.inspect(&name)?;
            let file = authority::open_child(
                view.root,
                &name,
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
            )?;
            let meta = file.metadata()?;
            if let Some(expected) = expected
                && id(&meta) != id(&expected.metadata()?)
            {
                return Err(hidden());
            }
            if id(&meta) != id(&pin.metadata()?) || !view.eligible(&meta) {
                return Err(hidden());
            }
            if meta.len() > MAX_BYTES as u64 {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            let mut bytes = Vec::new();
            file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > MAX_BYTES {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            Ok(bytes)
        })
    }
}

// The VMM receives only the connected peer endpoint.
pub(crate) use channel::Client;
pub use channel::{FlatRead, serve_flat_read};

impl View<'_> {
    fn visit(&self, mut emit: impl FnMut(&[u8], File) -> io::Result<()>) -> io::Result<()> {
        let mut scanned = 0;
        directory::visit(self.root, |name| {
            let bytes = name.to_bytes();
            if matches!(bytes, b"." | b"..") {
                return Ok(());
            }
            scanned += 1;
            if scanned > MAX_ENTRIES {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            if eligible_name(bytes) {
                match self.inspect(name) {
                    Ok(pin) => emit(bytes, pin)?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })
    }
}

/// Start on the trusted side; hand off only the peer, never the control.
pub(crate) fn prepare<A: NamespaceAuthority + Send + 'static>(
    root: File,
    authority: A,
) -> io::Result<(channel::Control, std::os::unix::net::UnixStream)> {
    channel::Control::prepare(root, authority)
}
