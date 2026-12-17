// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use serde_json::Value;
use std::os::{fd::FromRawFd, unix::fs::MetadataExt};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prepare {
    v: u8,
    stage: String,
    scenario: String,
    pub state_key: String,
    pub seal_id: String,
    pub allow_port: u16,
    pub deny_port: u16,
    pub label: String,
}
pub(super) fn hex_label(value: &str, prefix: &str, n: usize) -> bool {
    value.strip_prefix(prefix).is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
/// The R7 scenario this test drives, as the verifier names it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Each platform builds the tests of its own lanes.
pub(super) enum Scenario {
    ExactFiles,
    ExactRo,
    ExactRw,
    TreeRo,
    TreeRw,
    BigFile,
    ManyFiles,
    ManyFolders,
    Mixed,
    JailBuild,
}
impl Scenario {
    fn name(self) -> &'static str {
        match self {
            Self::ExactFiles => "exact-files",
            Self::ExactRo => "exact-ro",
            Self::ExactRw => "exact-rw",
            Self::TreeRo => "tree-ro",
            Self::TreeRw => "tree-rw",
            Self::BigFile => "big-file",
            Self::ManyFiles => "many-files",
            Self::ManyFolders => "many-folders",
            Self::Mixed => "mixed",
            Self::JailBuild => "jail-build",
        }
    }
    /// Whether the run has host folders (under `R7_TREE`).
    pub(super) fn tree(self) -> bool {
        matches!(
            self,
            Self::TreeRo | Self::TreeRw | Self::BigFile | Self::ManyFolders | Self::Mixed
        )
    }
    /// Whether the base hands over an exact project.
    pub(super) fn exact(self) -> bool {
        matches!(
            self,
            Self::ExactFiles
                | Self::ExactRo
                | Self::ExactRw
                | Self::ManyFiles
                | Self::Mixed
                | Self::JailBuild
        )
    }
    /// Whether the base names a never-granted sibling of the tree.
    pub(super) fn outside(self) -> bool {
        matches!(self, Self::TreeRo | Self::TreeRw)
    }
}
impl Prepare {
    pub(super) fn validate(&self, scenario: Scenario) -> Result<()> {
        ensure!(self.v == 1 && self.stage == "prepare" && self.scenario == scenario.name());
        ensure!(
            hex_label(&self.label, "sealed-canary-", 24)
                && hex_label(&self.state_key, "r7-", 32)
                && hex_label(&self.seal_id, "", 32)
        );
        ensure!(self.allow_port != 0 && self.deny_port != 0 && self.allow_port != self.deny_port);
        Ok(())
    }
}
fn number(name: &str) -> Result<i32> {
    let n = std::env::var(name)?.parse()?;
    ensure!(n > 2);
    Ok(n)
}
// The base passes sole ownership of these distinct descriptors to this single-test process.
fn adopt(n: i32) -> Result<OwnedFd> {
    // SAFETY: fcntl validates the inherited number before ownership is constructed.
    ensure!(
        unsafe { libc::fcntl(n, libc::F_SETFD, libc::FD_CLOEXEC) } == 0,
        "invalid inherited descriptor"
    );
    Ok(unsafe { OwnedFd::from_raw_fd(n) })
}
pub(super) fn asynchronous(s: UnixStream) -> Result<AsyncStream> {
    s.set_nonblocking(true)?;
    Ok(AsyncStream::from_std(s)?)
}
/// The evidence lane and, on an exact lane, the exact project (root, held fd).
pub(super) fn inherited(exact: bool) -> Result<(AsyncStream, Option<(PathBuf, File)>)> {
    let n = number("R7_EVIDENCE_FD")?;
    let ctrl = UnixStream::from(adopt(n)?);
    let pin = if exact {
        let p = number("R7_EXACT_PROJECT_FD")?;
        ensure!(p != n);
        let file = File::from(adopt(p)?);
        let root = PathBuf::from(std::env::var("R7_EXACT_PROJECT_ROOT")?);
        ensure!(root.parent() == Some(Path::new("/dev/shm")) && root.canonicalize()? == root);
        let a = file.metadata()?;
        let b = fs::symlink_metadata(&root)?;
        ensure!(
            a.is_dir()
                && a.mode() & 0o7777 == 0o700
                && a.uid() == unsafe { libc::geteuid() }
                && (a.dev(), a.ino()) == (b.dev(), b.ino())
        );
        Some((root, file))
    } else {
        ensure!(
            std::env::var_os("R7_EXACT_PROJECT_ROOT").is_none()
                && std::env::var_os("R7_EXACT_PROJECT_FD").is_none()
        );
        None
    };
    ensure!(ctrl.local_addr()?.is_unnamed() && ctrl.peer_addr()?.is_unnamed());
    let mut kind = 0i32;
    let mut len = std::mem::size_of_val(&kind) as libc::socklen_t;
    ensure!(
        unsafe {
            libc::getsockopt(
                ctrl.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_TYPE,
                (&mut kind as *mut i32).cast(),
                &mut len,
            )
        } == 0
            && kind == libc::SOCK_STREAM
    );
    Ok((asynchronous(ctrl)?, pin))
}
/// `R7_TREE`: the canonical host root of every folder of the run, not in
/// `/dev/shm`. With `outside`, `R7_OUTSIDE` must be a sibling that the run
/// never names.
pub(super) fn tree_root(scenario: Scenario) -> Result<Option<PathBuf>> {
    if !scenario.tree() {
        ensure!(std::env::var_os("R7_TREE").is_none());
        return Ok(None);
    }
    let root = PathBuf::from(std::env::var("R7_TREE")?);
    ensure!(
        root.is_absolute()
            && root.canonicalize()? == root
            && fs::symlink_metadata(&root)?.is_dir()
            && !root.starts_with("/dev/shm")
    );
    if scenario.outside() {
        let outside = PathBuf::from(std::env::var("R7_OUTSIDE")?);
        ensure!(
            outside.canonicalize()? == outside
                && outside.parent() == root.parent()
                && outside != root
                && fs::metadata(&outside)?.dev() == fs::metadata(&root)?.dev()
        );
    }
    Ok(Some(root))
}
pub(super) async fn receive<T: serde::de::DeserializeOwned>(s: &mut AsyncStream) -> Result<T> {
    let n = s.read_u32().await? as usize;
    ensure!((1..=4096).contains(&n));
    let mut body = vec![0; n];
    s.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}
pub(super) async fn transmit(s: &mut AsyncStream, v: Value) -> Result<()> {
    let b = serde_json::to_vec(&v)?;
    ensure!((1..=4096).contains(&b.len()));
    s.write_u32(b.len() as u32).await?;
    s.write_all(&b).await?;
    Ok(())
}
pub(super) async fn expect(s: &mut AsyncStream, v: Value) -> Result<()> {
    ensure!(receive::<Value>(s).await? == v, "unexpected verifier stage");
    Ok(())
}
#[tokio::test]
async fn rejects_oversize_without_reading_body() {
    let (mut a, mut b) = AsyncStream::pair().unwrap();
    a.write_u32(4097).await.unwrap();
    assert!(receive::<Prepare>(&mut b).await.is_err());
}
