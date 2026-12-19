// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The private child frame from the boot owner to the VMM exec (moved from
//! `linux.rs`, R8: the same frame on macOS).
use super::grants;
use super::unsupported;
use std::io;
use std::os::fd::RawFd;

// Private child frame has no host path, worker environment or command. Fds
// stay CLOEXEC everywhere except this specific single-use child exec.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::cli::sealed_vm) struct Config {
    pub(in crate::cli::sealed_vm) id: String,
    pub(in crate::cli::sealed_vm) parent: i32,
    pub(in crate::cli::sealed_vm) mib: u32,
    pub(in crate::cli::sealed_vm) cpus: u8,
    pub(in crate::cli::sealed_vm) cwd: String,
    pub(in crate::cli::sealed_vm) mac: [u8; 6],
    pub(in crate::cli::sealed_vm) ip: std::net::Ipv4Addr,
    pub(in crate::cli::sealed_vm) gw: std::net::Ipv4Addr,
    pub(in crate::cli::sealed_vm) net: RawFd,
    pub(in crate::cli::sealed_vm) gate: RawFd,
    pub(in crate::cli::sealed_vm) env: RawFd,
    /// The write end of the workload output pipe: the `iii.output` port.
    pub(in crate::cli::sealed_vm) output: RawFd,
    pub(in crate::cli::sealed_vm) hidden: Vec<(u64, u64)>,
    pub(in crate::cli::sealed_vm) lower: RawFd,
    pub(in crate::cli::sealed_vm) workspace: Option<RawFd>,
    /// One `files` device for every exact file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::cli::sealed_vm) exact: Option<grants::ExactFds>,
    /// One `folders` device for every folder: the proxy's TreeFs stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::cli::sealed_vm) folders: Option<RawFd>,
}
/// R2: the frame bound is derived from the exact file count, which leads
/// the frame: the fixed fields, then one mode (`false,`) per file.
fn cfg_max(files: u32) -> Option<usize> {
    const FIXED: usize = 64 * 1024;
    const PER_FILE: usize = "false,".len();
    usize::try_from(files)
        .ok()?
        .checked_mul(PER_FILE)?
        .checked_add(4 + FIXED)
}
impl Config {
    pub(in crate::cli::sealed_vm) fn fds(&self) -> Vec<RawFd> {
        let mut v = vec![self.net, self.gate, self.env, self.output, self.lower];
        v.extend(self.workspace);
        v.extend(self.folders);
        v.extend(self.exact.iter().flat_map(|e| e.channels));
        v
    }
    /// The folder proxy's stream: the only view the filter knows.
    fn files(&self) -> io::Result<u32> {
        let n = self.exact.as_ref().map_or(0, |e| e.read_only.len());
        u32::try_from(n).map_err(|_| unsupported("too many sealed exact files"))
    }
    /// `u32 files | json`, at most `cfg_max(files)` bytes.
    #[cfg_attr(
        not(sealed_vmm_abi),
        allow(
            dead_code,
            reason = "R8: the macOS boot owner uses it once agent A brings the handoff"
        )
    )]
    pub(in crate::cli::sealed_vm) fn encode(&self) -> io::Result<Vec<u8>> {
        let files = self.files()?;
        let mut frame = files.to_be_bytes().to_vec();
        serde_json::to_writer(&mut frame, self)
            .map_err(|_| io::Error::other("invalid private VMM frame"))?;
        if cfg_max(files).is_none_or(|max| frame.len() > max) {
            return Err(io::Error::other("private VMM frame too large"));
        }
        Ok(frame)
    }
    /// Reads one frame of `len` bytes; the bound comes from its file count.
    pub(in crate::cli::sealed_vm) fn decode(
        len: usize,
        mut input: impl io::Read,
    ) -> io::Result<Self> {
        let invalid = || io::Error::other("invalid private VMM frame size");
        let mut count = [0; 4];
        input.read_exact(&mut count)?;
        let files = u32::from_be_bytes(count);
        if !cfg_max(files).is_some_and(|max| (5..=max).contains(&len)) {
            return Err(invalid());
        }
        let mut data = vec![0; len - 4];
        input.read_exact(&mut data)?;
        let cfg: Self = serde_json::from_slice(&data)
            .map_err(|_| io::Error::other("invalid private VMM frame"))?;
        if cfg.files()? != files {
            return Err(invalid());
        }
        Ok(cfg)
    }
    pub(in crate::cli::sealed_vm) fn validate(&self) -> io::Result<()> {
        if self.parent <= 1
            || self.mib < 64
            || self.mib > 32768
            || !(1..=32).contains(&self.cpus)
            || self.id.len() != 32
            || !self
                .id
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || !self.cwd.starts_with('/')
            || self.cwd.len() > 512
            || !self
                .cwd
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/-_.".contains(&c))
            || self.exact.as_ref().is_some_and(|e| {
                e.read_only.is_empty() || e.channels.iter().any(|fd| !(3..2048).contains(fd))
            })
            || self.folders.is_some_and(|fd| !(3..2048).contains(&fd))
        {
            return Err(unsupported(
                "unsupported sealed VM shape, run identity or kernel workdir",
            ));
        }
        let mut fds = self.fds();
        let n = fds.len();
        fds.sort_unstable();
        fds.dedup();
        if fds.len() != n || fds[0] < 3 {
            return Err(io::Error::other("invalid private VMM descriptors"));
        }
        Ok(())
    }
}
