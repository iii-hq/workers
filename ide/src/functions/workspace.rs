use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::path::canonicalize_with_fallback;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceRootsRequest {}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceRootsResponse {
    pub roots: Vec<String>,
    /// The home folder of the user this worker runs as: what `~/` stands for
    /// on this machine. Canonical like the roots; `null` when it isn't known.
    pub home: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceValidateRequest {
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceValidateResponse {
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceListRequest {
    pub path: String,
    #[serde(default)]
    pub page_size: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceEntryKind {
    Dir,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub name: String,
    pub path: String,
    pub kind: WorkspaceEntryKind,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceListResponse {
    pub path: String,
    pub entries: Vec<WorkspaceEntry>,
}

/// Runs a picker's filesystem work on the blocking pool.
///
/// Handlers run on the SDK's connection thread, which also sends the
/// keepalive pings. macOS holds an `open` of a protected folder (Downloads,
/// Documents, Desktop) until the person answers its permission prompt: on
/// that thread, the engine stops hearing from the worker and drops every
/// function it registered.
async fn off_connection_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, FsError> + Send + 'static,
) -> Result<T, FsError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| FsError::new("S216", format!("workspace task join failed: {e}")))?
}

/// `shell::workspace::roots`.
pub async fn handle_roots(cfg: Arc<ShellConfig>) -> Result<WorkspaceRootsResponse, FsError> {
    off_connection_thread(move || Ok(workspace_roots(&cfg))).await
}

/// `shell::workspace::validate`.
pub async fn handle_validate(
    req: WorkspaceValidateRequest,
    cfg: Arc<ShellConfig>,
) -> Result<WorkspaceValidateResponse, FsError> {
    off_connection_thread(move || validate_workspace_path(req, &cfg)).await
}

/// `shell::workspace::list`.
pub async fn handle_list(
    req: WorkspaceListRequest,
    cfg: Arc<ShellConfig>,
) -> Result<WorkspaceListResponse, FsError> {
    off_connection_thread(move || list_workspace_dirs(req, &cfg)).await
}

fn workspace_roots(cfg: &ShellConfig) -> WorkspaceRootsResponse {
    let mut candidates = cfg.fs.roots();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    let home = home_folder(std::env::var_os("HOME"), cfg);
    candidates.extend(home.clone());
    candidates.push(PathBuf::from("/"));

    let mut roots = BTreeSet::new();
    for candidate in candidates {
        let Ok(canon) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        if !canon.is_dir() || is_denylisted(&canon, cfg) {
            continue;
        }
        roots.insert(path_string(&canon));
    }
    WorkspaceRootsResponse {
        roots: roots.into_iter().collect(),
        home: home.as_deref().map(path_string),
    }
}

/// `HOME` as the folder it really is, or none: a relative or missing one says
/// nothing about where the files are, and a denylisted one is not named.
fn home_folder(home: Option<OsString>, cfg: &ShellConfig) -> Option<PathBuf> {
    let home = PathBuf::from(home?);
    let canon = home
        .is_absolute()
        .then(|| std::fs::canonicalize(home).ok())??;
    (canon.is_dir() && !is_denylisted(&canon, cfg)).then_some(canon)
}

fn validate_workspace_path(
    req: WorkspaceValidateRequest,
    cfg: &ShellConfig,
) -> Result<WorkspaceValidateResponse, FsError> {
    let path = canonical_workspace_dir(&req.path, cfg)?;
    Ok(WorkspaceValidateResponse {
        path: path_string(&path),
    })
}

fn list_workspace_dirs(
    req: WorkspaceListRequest,
    cfg: &ShellConfig,
) -> Result<WorkspaceListResponse, FsError> {
    let root = canonical_workspace_dir(&req.path, cfg)?;
    let page_size = req.page_size.unwrap_or(200).clamp(1, 1_000);
    let rd = std::fs::read_dir(&root).map_err(|e| FsError::from_io(&req.path, e))?;
    let mut entries = Vec::new();
    for ent in rd {
        let Ok(ent) = ent else {
            continue;
        };
        let name = ent.file_name().to_string_lossy().into_owned();
        let path = ent.path();
        let Ok(md) = std::fs::metadata(&path) else {
            continue;
        };
        if !md.is_dir() {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&path) else {
            continue;
        };
        if is_denylisted(&canon, cfg) {
            continue;
        }
        entries.push(WorkspaceEntry {
            name,
            path: path_string(&canon),
            kind: WorkspaceEntryKind::Dir,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries.truncate(page_size);
    Ok(WorkspaceListResponse {
        path: path_string(&root),
        entries,
    })
}

pub(crate) fn canonical_workspace_dir(path: &str, cfg: &ShellConfig) -> Result<PathBuf, FsError> {
    if path.is_empty() {
        return Err(FsError::new("S210", "path must not be empty"));
    }
    let canon = std::fs::canonicalize(path).map_err(|e| FsError::from_io(path, e))?;
    if !canon.is_dir() {
        return Err(FsError::new("S212", format!("not a directory: {path}")));
    }
    if is_denylisted(&canon, cfg) {
        // REDACTION INVARIANT: denylisted folds into the same S211 as
        // missing (see fs::error::S211_REDACTED_SUFFIX).
        return Err(FsError::not_found_or_denied(path));
    }
    Ok(canon)
}

pub(crate) fn is_denylisted(path: &Path, cfg: &ShellConfig) -> bool {
    cfg.fs.denied_paths().iter().any(|deny| {
        canonicalize_with_fallback(deny)
            .map(|canon| path.starts_with(canon))
            .unwrap_or(false)
    })
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use tempfile::tempdir;

    fn cfg_with_root(root: PathBuf) -> ShellConfig {
        let mut cfg = ShellConfig::default();
        cfg.fs.host_roots = vec![root];
        cfg
    }

    fn canon(p: &Path) -> String {
        std::fs::canonicalize(p)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    /// Polls `call` while the only blocking thread is held, as a pending
    /// macOS permission prompt holds it. A handler that touches the
    /// filesystem inline finishes here; one that offloads it stays pending
    /// and leaves this thread free, then finishes once the pool is released.
    fn assert_offloads<T>(call: impl std::future::Future<Output = Result<T, FsError>>) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            let (release, held) = std::sync::mpsc::channel::<()>();
            let holder = tokio::task::spawn_blocking(move || {
                let _ = held.recv();
            });
            let mut call = std::pin::pin!(call);
            let early = std::future::poll_fn(|cx| {
                std::task::Poll::Ready(call.as_mut().poll(cx).is_ready())
            })
            .await;
            drop(release);
            assert!(!early, "filesystem work ran on the calling thread");
            holder.await.unwrap();
            assert!(call.await.is_ok());
        });
    }

    #[test]
    fn handlers_keep_filesystem_work_off_the_connection_thread() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let cfg = Arc::new(cfg_with_root(dir.path().to_path_buf()));

        assert_offloads(handle_roots(cfg.clone()));
        assert_offloads(handle_validate(
            WorkspaceValidateRequest { path: path.clone() },
            cfg.clone(),
        ));
        assert_offloads(handle_list(
            WorkspaceListRequest {
                path,
                page_size: None,
            },
            cfg,
        ));
    }

    #[test]
    fn home_is_the_folder_a_link_leads_to_or_unknown() {
        let tmp = tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap().join("ada");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("home");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut cfg = ShellConfig::default();
        let home = |path: PathBuf, cfg: &ShellConfig| home_folder(Some(path.into()), cfg);
        assert_eq!(home(link.clone(), &cfg), Some(real.clone()));
        assert_eq!(home(real.join("gone"), &cfg), None);
        assert_eq!(home("ada".into(), &cfg), None);
        assert_eq!(home("".into(), &cfg), None);
        assert_eq!(home_folder(None, &cfg), None);
        // Denied reads like missing: its path is not told.
        cfg.fs.denylist_paths = vec![real];
        assert_eq!(home(link, &cfg), None);
    }

    #[test]
    fn roots_include_configured_jail_root_and_operator_anchors() {
        let jail = tempdir().unwrap();
        let cfg = cfg_with_root(jail.path().to_path_buf());

        let roots = workspace_roots(&cfg).roots;

        assert!(roots.contains(&canon(jail.path())));
        assert!(roots.iter().any(|r| r == "/"));
    }

    #[test]
    fn validate_accepts_existing_directory_outside_configured_roots() {
        let jail = tempdir().unwrap();
        let selected = tempdir().unwrap();
        let cfg = cfg_with_root(jail.path().to_path_buf());

        let resp = validate_workspace_path(
            WorkspaceValidateRequest {
                path: selected.path().to_string_lossy().into_owned(),
            },
            &cfg,
        )
        .unwrap();

        assert_eq!(resp.path, canon(selected.path()));
    }

    #[test]
    fn validate_rejects_denylisted_directory() {
        let jail = tempdir().unwrap();
        let denied = tempdir().unwrap();
        let mut cfg = cfg_with_root(jail.path().to_path_buf());
        cfg.fs.denylist_paths = vec![denied.path().to_path_buf()];

        let err = validate_workspace_path(
            WorkspaceValidateRequest {
                path: denied.path().to_string_lossy().into_owned(),
            },
            &cfg,
        )
        .unwrap_err();

        // REDACTION INVARIANT: denylisted reads exactly like missing.
        assert_eq!(err.code, "S211");
        assert!(
            err.message.contains("not found or not accessible"),
            "{}",
            err.message
        );
    }

    #[test]
    fn list_returns_directories_only_sorted_with_canonical_paths() {
        let jail = tempdir().unwrap();
        let selected = tempdir().unwrap();
        std::fs::create_dir(selected.path().join("b")).unwrap();
        std::fs::create_dir(selected.path().join("a")).unwrap();
        std::fs::write(selected.path().join("file.txt"), "x").unwrap();
        let cfg = cfg_with_root(jail.path().to_path_buf());

        let resp = list_workspace_dirs(
            WorkspaceListRequest {
                path: selected.path().to_string_lossy().into_owned(),
                page_size: Some(20),
            },
            &cfg,
        )
        .unwrap();

        assert_eq!(resp.path, canon(selected.path()));
        assert_eq!(
            resp.entries,
            vec![
                WorkspaceEntry {
                    name: "a".into(),
                    path: canon(&selected.path().join("a")),
                    kind: WorkspaceEntryKind::Dir,
                },
                WorkspaceEntry {
                    name: "b".into(),
                    path: canon(&selected.path().join("b")),
                    kind: WorkspaceEntryKind::Dir,
                },
            ]
        );
    }
}

// ── shell::workspace::read-bytes ──────────────────────────────────────
//
// The explorer's image preview. `coder::read-file` returns a whole file
// as one base64 string, which for a 10 MiB picture is a 14 MiB JSON frame
// through the engine socket. This reads one bounded byte range at a
// time so the page can stream chunks into a Blob and never hold the
// whole encoding twice. Jailed through the same resolver as `coder::*`.

/// Largest raw byte range one call returns; longer requests are clamped.
pub const READ_BYTES_MAX_CHUNK: u64 = 4 * 1024 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceReadBytesRequest {
    /// Absolute path, or relative to the primary root (same rules as
    /// coder::read-file).
    pub path: String,
    /// First byte of the range (default 0).
    #[serde(default)]
    pub offset: u64,
    /// Bytes to return; omitted or over the cap = `READ_BYTES_MAX_CHUNK`.
    #[serde(default)]
    pub length: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceReadBytesResponse {
    /// Canonical absolute path.
    pub path: String,
    /// Size of the whole file in bytes.
    pub size: u64,
    /// Offset the returned range starts at.
    pub offset: u64,
    /// Raw bytes in this chunk (before base64).
    pub length: u64,
    /// The chunk, base64 (standard alphabet, padded).
    pub content: String,
    /// Last-modified time as a Unix epoch in seconds.
    pub mtime: i64,
    /// True when `offset + length` reached the end of the file.
    pub eof: bool,
}

pub fn read_workspace_bytes(
    req: WorkspaceReadBytesRequest,
    resolver: &crate::code::path::PathResolver,
) -> Result<WorkspaceReadBytesResponse, crate::code::error::CoderError> {
    use base64::Engine as _;
    use std::io::{Read, Seek, SeekFrom};

    use crate::code::error::CoderError;

    let abs = resolver.require_writable_scope(None, &req.path)?;
    let md = std::fs::metadata(&abs).map_err(|e| CoderError::io_for_path(e, &req.path))?;
    if !md.is_file() {
        return Err(CoderError::BadInput(format!(
            "not a regular file: {}",
            req.path
        )));
    }
    let size = md.len();
    let offset = req.offset.min(size);
    let length = req
        .length
        .unwrap_or(READ_BYTES_MAX_CHUNK)
        .min(READ_BYTES_MAX_CHUNK)
        .min(size - offset);
    let mut file = std::fs::File::open(&abs).map_err(|e| CoderError::io_for_path(e, &req.path))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| CoderError::Io(format!("seek {}: {e}", req.path)))?;
    let mut bytes = vec![0u8; length as usize];
    file.read_exact(&mut bytes)
        .map_err(|e| CoderError::Io(format!("read {}: {e}", req.path)))?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok(WorkspaceReadBytesResponse {
        path: abs.display().to_string(),
        size,
        offset,
        length,
        content: base64::engine::general_purpose::STANDARD.encode(&bytes),
        mtime,
        eof: offset + length >= size,
    })
}

#[cfg(test)]
mod read_bytes_tests {
    use super::*;
    use crate::code::config::CoderConfig;
    use crate::code::path::PathResolver;
    use base64::Engine as _;

    fn resolver_for(tmp: &tempfile::TempDir) -> PathResolver {
        let cfg = CoderConfig {
            base_paths: vec![tmp.path().to_path_buf()],
            ..CoderConfig::default()
        };
        PathResolver::new(&cfg).unwrap()
    }

    #[test]
    fn chunks_cover_the_file_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("blob.bin");
        let body: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &body).unwrap();
        let resolver = resolver_for(&tmp);
        let mut got = Vec::new();
        let mut offset = 0;
        loop {
            let out = read_workspace_bytes(
                WorkspaceReadBytesRequest {
                    path: path.display().to_string(),
                    offset,
                    length: Some(4_096),
                },
                &resolver,
            )
            .unwrap();
            assert_eq!(out.size, body.len() as u64);
            assert_eq!(out.offset, offset);
            got.extend(
                base64::engine::general_purpose::STANDARD
                    .decode(out.content.as_bytes())
                    .unwrap(),
            );
            offset += out.length;
            if out.eof {
                break;
            }
        }
        assert_eq!(got, body);
    }

    #[test]
    fn offset_past_the_end_is_an_empty_eof_chunk() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("small.txt");
        std::fs::write(&path, b"abc").unwrap();
        let out = read_workspace_bytes(
            WorkspaceReadBytesRequest {
                path: path.display().to_string(),
                offset: 99,
                length: None,
            },
            &resolver_for(&tmp),
        )
        .unwrap();
        assert_eq!(out.offset, 3);
        assert_eq!(out.length, 0);
        assert!(out.eof);
        assert_eq!(out.content, "");
    }

    #[test]
    fn directories_and_outside_paths_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let resolver = resolver_for(&tmp);
        let dir = read_workspace_bytes(
            WorkspaceReadBytesRequest {
                path: tmp.path().display().to_string(),
                offset: 0,
                length: None,
            },
            &resolver,
        );
        assert!(dir.is_err());
        let outside = read_workspace_bytes(
            WorkspaceReadBytesRequest {
                path: "/etc/hosts".into(),
                offset: 0,
                length: None,
            },
            &resolver,
        );
        assert!(outside.is_err());
    }
}
