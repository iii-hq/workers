//! One-shot installer protocol on a private, per-boot stream. Both ends must be
//! trusted. The ID correlates the boot; it is not a credential. Callers must
//! deadline blocking I/O or tear down the guest and its transport on timeout.

use std::io::{self, Read, Write};

pub const PORT_NAME: &str = "iii.seal";
pub const BOOT_ID_ENV: &str = "III_SEALED_BOOT_ID";
pub const ARGV_ENV: &str = "III_SEALED_ARGV";
const MAX_ARGV_BYTES: usize = 64 * 1024;

fn validate_argv(argv: &[String]) -> io::Result<()> {
    if !argv.first().is_some_and(|s| s.starts_with('/'))
        || argv.len() > 4096
        || argv.iter().any(|s| s.contains('\0'))
        || argv.iter().map(String::len).sum::<usize>() > MAX_ARGV_BYTES
    {
        return Err(invalid("invalid sealed argv"));
    }
    Ok(())
}

pub fn encode_argv(argv: &[String]) -> io::Result<String> {
    validate_argv(argv)?;
    let payload = serde_json::to_string(argv).map_err(|_| invalid("invalid sealed argv"))?;
    if payload.len() > MAX_ARGV_BYTES {
        return Err(invalid("oversized sealed argv"));
    }
    Ok(payload)
}

pub fn decode_argv(payload: &str) -> io::Result<Vec<String>> {
    if payload.len() > MAX_ARGV_BYTES {
        return Err(invalid("oversized sealed argv"));
    }
    let argv: Vec<String> =
        serde_json::from_str(payload).map_err(|_| invalid("invalid sealed argv"))?;
    validate_argv(&argv)?;
    Ok(argv)
}
const VERSION: &str = "iii.seal/2";
/// Most exact files (read-only or read-write) in one sealed run.
pub const MAX_EXACT_FILES: usize = 1024;
/// Most read-only folders in one sealed run.
pub const MAX_FOLDERS: usize = 32;
/// The one device (VM) or stage (jail) that serves every folder of a run.
pub const FOLDERS_TAG: &str = "folders";
/// The one device (VM) or stage (jail) that serves every exact file of a run.
pub const FILES_TAG: &str = "files";
/// The name of entry `i` under a `FOLDERS_TAG` or `FILES_TAG` root.
pub fn entry_name(i: u32) -> String {
    i.to_string()
}
// Every folder and exact file, and the installer-owned workspace snapshot.
// The widest plan (every destination near 4 KiB) is about 4 MiB.
const MAX_SLOTS: usize = MAX_EXACT_FILES + MAX_FOLDERS + 1;
const MAX_PLAN: usize = 8 * 1024 * 1024;
const ID_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountSpec {
    pub tag: String,
    pub guest_path: String,
    pub file: bool,
    pub read_only: bool,
    /// `Some(i)`: bind entry `entry_name(i)` of device `tag` onto
    /// `guest_path`. `None`: mount device `tag` itself (the workspace snapshot).
    pub entry: Option<u32>,
}

impl MountSpec {
    /// Adapter-owned input for copy-in. `/workspace` remains on the private guest upper.
    pub fn source_snapshot() -> Self {
        Self {
            tag: "workspace".into(),
            guest_path: "/mnt/host-src".into(),
            file: false,
            read_only: true,
            entry: None,
        }
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn validate_id(id: &str) -> io::Result<()> {
    if id.len() != ID_BYTES
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid("invalid sealed boot id"));
    }
    Ok(())
}

/// Per slot: a safe tag and a canonical absolute destination. Per tag: one
/// device mount (`entry: None`), or entries `0..n` in order; the slots of a
/// tag are adjacent. No destination is at or under another (sorted by
/// component, a path under another follows it or a path under it).
fn validate(mounts: &[MountSpec]) -> io::Result<()> {
    if mounts.len() > MAX_SLOTS {
        return Err(invalid("too many sealed mount slots"));
    }
    let mut started = std::collections::HashSet::new();
    for (i, slot) in mounts.iter().enumerate() {
        let tag = &slot.tag;
        let path = &slot.guest_path;
        if tag.is_empty()
            || tag.len() > 36
            || tag == "."
            || tag == ".."
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(invalid("invalid sealed mount tag"));
        }
        if path.len() >= 4096
            || path.bytes().any(|b| b.is_ascii_control())
            || !path.strip_prefix('/').is_some_and(|p| {
                p.split('/')
                    .all(|c| !matches!(c, "" | "." | "..") && c.len() <= 255)
            })
        {
            return Err(invalid("invalid sealed mount destination"));
        }
        let previous = i
            .checked_sub(1)
            .map(|p| &mounts[p])
            .filter(|p| p.tag == *tag);
        let next = match previous {
            None => Some(0),
            Some(p) => p.entry.and_then(|e| e.checked_add(1)),
        };
        if (previous.is_none() && !started.insert(tag))
            || slot.entry.is_some_and(|e| Some(e) != next)
            || (slot.entry.is_none() && previous.is_some())
        {
            return Err(invalid("duplicate tag or out-of-order sealed mount entry"));
        }
    }
    let mut parts: Vec<Vec<&str>> = mounts
        .iter()
        .map(|m| m.guest_path.split('/').collect())
        .collect();
    parts.sort_unstable();
    if parts.windows(2).any(|w| w[1].starts_with(&w[0])) {
        return Err(invalid("overlapping sealed mount destinations"));
    }
    Ok(())
}

// u32 BE length + bounded JSON tuple for the plan; all three responses are
// fixed-size: a distinct phase byte followed by the exact boot ID.
fn signal(s: &mut impl Write, phase: u8, id: &str) -> io::Result<()> {
    let mut message = [phase; 1 + ID_BYTES];
    message[1..].copy_from_slice(id.as_bytes());
    s.write_all(&message)?;
    s.flush()
}

/// A private, terminal negative reply. None of these bytes can install or release a workload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum InstallRefusal {
    Mount = b'm',
    Workspace = b'w',
    Network = b'n',
    Command = b'c',
    Resources = b'l',
}
impl std::fmt::Display for InstallRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "guest refused {self:?}")
    }
}
impl std::error::Error for InstallRefusal {}

fn expect(s: &mut impl Read, phase: u8, id: &str) -> io::Result<()> {
    let mut message = [0; 1 + ID_BYTES];
    s.read_exact(&mut message)?;
    if message[1..] == *id.as_bytes() && phase == b'I' {
        use InstallRefusal::*;
        if let Some(refusal) = [Mount, Workspace, Network, Command, Resources]
            .into_iter()
            .find(|r| *r as u8 == message[0])
        {
            return Err(io::Error::other(refusal));
        }
    }
    if message[0] != phase || message[1..] != *id.as_bytes() {
        return Err(invalid("wrong sealed boot phase or id"));
    }
    Ok(())
}

/// Host has received the trusted installer's installation confirmation.
#[must_use]
pub struct HostGate<S> {
    stream: Option<S>,
    id: String,
}

impl<S: Read + Write> HostGate<S> {
    pub fn install(mut stream: S, seal_id: &str, mounts: &[MountSpec]) -> io::Result<Self> {
        validate_id(seal_id)?;
        validate(mounts)?;
        let rows: Vec<_> = mounts
            .iter()
            .map(|m| (&m.tag, &m.guest_path, m.file, m.read_only, m.entry))
            .collect();
        let frame = serde_json::to_vec(&(VERSION, seal_id, rows))?;
        if frame.len() > MAX_PLAN {
            return Err(invalid("sealed plan too large"));
        }
        stream.write_all(&(frame.len() as u32).to_be_bytes())?;
        stream.write_all(&frame)?;
        stream.flush()?;
        expect(&mut stream, b'I', seal_id)?;
        Ok(Self {
            stream: Some(stream),
            id: seal_id.to_owned(),
        })
    }

    /// Even a failed release consumes the endpoint. Never retry an ambiguous write.
    pub fn release(&mut self) -> io::Result<()> {
        let mut stream = self
            .stream
            .take()
            .ok_or_else(|| invalid("sealed release already attempted"))?;
        signal(&mut stream, b'R', &self.id)?;
        expect(&mut stream, b'A', &self.id)
    }
}

/// A validated install plan. Dropping without reporting installation refuses release.
#[must_use]
pub struct GuestGate<S> {
    stream: S,
    id: String,
    mounts: Vec<MountSpec>,
}

impl<S: Read + Write> GuestGate<S> {
    pub fn receive(mut stream: S, expected_seal_id: &str) -> io::Result<Self> {
        validate_id(expected_seal_id)?;
        let mut header = [0; 4];
        stream.read_exact(&mut header)?;
        let n = u32::from_be_bytes(header) as usize;
        if !(1..=MAX_PLAN).contains(&n) {
            return Err(invalid("invalid sealed plan length"));
        }
        let mut frame = vec![0; n];
        stream.read_exact(&mut frame)?;
        type Rows = Vec<(String, String, bool, bool, Option<u32>)>;
        let (version, id, rows): (String, String, Rows) =
            serde_json::from_slice(&frame).map_err(|_| invalid("malformed sealed plan"))?;
        if version != VERSION || id != expected_seal_id || rows.len() > MAX_SLOTS {
            return Err(invalid("wrong sealed plan version, id or slot count"));
        }
        let mounts: Vec<_> = rows
            .into_iter()
            .map(|(tag, guest_path, file, read_only, entry)| MountSpec {
                tag,
                guest_path,
                file,
                read_only,
                entry,
            })
            .collect();
        validate(&mounts)?;
        Ok(Self { stream, id, mounts })
    }

    pub fn mounts(&self) -> &[MountSpec] {
        &self.mounts
    }

    /// Report at most one refusal for a validated plan, consuming the endpoint.
    pub fn refuse(mut self, reason: InstallRefusal) -> io::Result<()> {
        signal(&mut self.stream, reason as u8, &self.id)
    }

    /// Call only after actual installation. Workload execution requires Ok.
    pub fn installed_and_wait(mut self) -> io::Result<()> {
        signal(&mut self.stream, b'I', &self.id)?;
        expect(&mut self.stream, b'R', &self.id)?;
        signal(&mut self.stream, b'A', &self.id)
    }
}

#[cfg(test)]
mod tests;
