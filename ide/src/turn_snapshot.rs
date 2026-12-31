//! Git-tree snapshots of a workspace at turn boundaries.
//!
//! The hooks keep a pre-image only for writes that go through a shell or
//! coder function; a `sed -i`, a `git apply` or a formatter run inside
//! `shell::exec` has none, and a review of it fell back to the last commit.
//! A snapshot of the whole root when a turn starts, and another when it
//! ends, gives every file the turn is credited with an exact before and
//! after, however the bytes got there. Which files a turn is credited with
//! is decided by the hooks, the watcher and the claims in `turns.rs`; a tree
//! never says who wrote. It only names what those can't see, a permission or a
//! link that changed, while nobody else worked in the root.
//!
//! Snapshots live in a private bare repository per root under the turn
//! store, never in the user's `.git`: `GIT_DIR` points there,
//! `GIT_WORK_TREE` at the root, `GIT_INDEX_FILE` at one index per session,
//! so two sessions in one root never contend for an index lock. The object
//! store borrows the user's objects through `objects/info/alternates`, so
//! an unchanged file costs nothing and a changed one is one blob, later
//! delta-packed by the repository's own `gc --auto`. Trees are pinned under
//! `refs/turns/<session>/<turn>/{before,after}` and dropped with the turn.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[cfg(test)]
use crate::config::DEFAULT_SNAPSHOT_MAX_FILE_BYTES;
use crate::quiet_git;

/// Untracked paths a snapshot never takes, on top of the root's own
/// ignore rules: dependency trees, build output, and the engine's own
/// runtime state. A file tracked despite a rule here is seeded into the
/// index from the root's HEAD and refreshed like any other.
const EXCLUDES: &[&str] = &[
    ".git/",
    // The engine's runtime state under a compose root, including sparse VM
    // disk images. These are rewritten between turns, so `add -A` re-reads
    // them every time: a 16 GiB `upper.ext4` cost ~50s of hashing per turn.
    // Only the runtime subtree — the rest of `.iii/` is project configuration.
    ".iii/compose/",
    "node_modules/",
    "target/",
    "dist/",
    "build/",
    "out/",
    "vendor/",
    "__pycache__/",
    ".venv/",
    ".DS_Store",
];

/// First line of every repository's `info/exclude`. Changing it migrates
/// every existing repository on its next open (see `apply_rules`), as a
/// change to the rules themselves does.
const RULES_VERSION: &str = "# ide turn snapshots, rules v3";

/// The private repository's `info/attributes`: a tree holds what is in a file, not
/// what a filter makes of it. With Git LFS set up that would be a pointer.
const ATTRIBUTES: &str = "* -filter -text -ident -working-tree-encoding\n";

/// Free space a snapshot needs on the turn store's disk. Below it the snapshot
/// is skipped: a turn without trees beats a disk at 0 B, where every worker of
/// the stack starts failing its writes.
// ponytail: a fixed floor; a share of the disk if small volumes need more.
pub const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// What a tree says of a path besides its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `100755` runs, `120000` is a link, `160000` a repository of its own.
    pub mode: u32,
    pub oid: String,
}

/// The name of a file with ignore rules for its folder.
const IGNORE_FILE: &str = ".gitignore";

/// How many left-out paths a snapshot names at most.
const MAX_LEFT_OUT: usize = 1_000;

/// A tree of the root, and what it lacks.
#[derive(Debug)]
pub struct Taken {
    pub tree: String,
    /// What was there, isn't ignored, and still isn't in the tree: files over the
    /// size cap, and what git couldn't read. A folder ends with `/`. `None` when
    /// there is too much of it to name.
    pub left_out: Option<Vec<String>>,
}

/// One side of a file in a tree.
#[derive(Debug)]
pub enum Body {
    /// The path is not in the tree, and the snapshot would have taken it:
    /// it did not exist when the tree was written.
    Missing,
    /// The path is not in the tree, and that may be because the snapshot left
    /// it out (an exclude rule of then or now, the size cap, a repository of its
    /// own, a file git couldn't read), so the tree says nothing about it. The same
    /// when the tree can't be read. Never read as "did not exist": a revert would
    /// delete a file the turn only modified.
    Excluded,
    /// The blob is larger than the caller's per-file cap, or can't be read.
    TooLarge,
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Before => "before",
            Side::After => "after",
        }
    }
}

/// `refs/turns/<session>/<turn>/<side>`, with the ids reduced to
/// characters a ref name accepts.
pub fn ref_name(session_stem: &str, turn_id: &str, side: Side) -> String {
    let safe = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    };
    format!(
        "refs/turns/{}/{}/{}",
        safe(session_stem),
        safe(turn_id),
        side.as_str()
    )
}

/// The private repository that photographs one root.
pub struct SnapshotRepo {
    git_dir: PathBuf,
    root: PathBuf,
    /// Digest of the exclude rules, part of every session index's name: an
    /// index built under other rules still holds paths those rules now
    /// leave out (`add -A` refreshes a path already in the index, ignored
    /// or not), so it is replaced rather than reused.
    rules_tag: String,
}

impl SnapshotRepo {
    /// Open the repository for `root`, creating it on first use. `store_dir`
    /// is the turn store itself, kept out of the picture when it sits under
    /// the root, like the Compose project's runtime state (`III_COMPOSE_DIR`).
    /// None when the root is not a directory or git is not here.
    pub async fn open(repos_dir: &Path, root: &Path, store_dir: &Path) -> Option<Self> {
        let compose_dir = std::env::var_os(iii_worker_paths::COMPOSE_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
        Self::open_with(repos_dir, root, store_dir, compose_dir.as_deref()).await
    }

    /// [`Self::open`] with the Compose project directory given.
    async fn open_with(
        repos_dir: &Path,
        root: &Path,
        store_dir: &Path,
        compose_dir: Option<&Path>,
    ) -> Option<Self> {
        let root = tokio::fs::canonicalize(root).await.ok()?;
        if !root.is_dir() {
            return None;
        }
        let store_dir = canonical_or_given(store_dir).await;
        let compose_dir = match compose_dir {
            Some(dir) => Some(canonical_or_given(dir).await),
            None => None,
        };
        let rules = exclude_rules(&root, &store_dir, compose_dir.as_deref());
        let key = format!("{:x}", Sha256::digest(root.to_string_lossy().as_bytes()));
        let repo = Self {
            git_dir: repos_dir.join(&key[..16]),
            root,
            rules_tag: format!("{:x}", Sha256::digest(rules.as_bytes()))[..8].to_string(),
        };
        if let Err(e) = repo.make_ready().await {
            tracing::warn!(error = %e, "turn snapshots: the repository cannot be used");
            return None;
        }
        // Without them a snapshot would hold what it shouldn't. No snapshot leaves an undo
        // with less to bring back, and it says so.
        if let Err(e) = repo.apply_rules(&rules).await {
            tracing::warn!(error = %e, "turn snapshot: its rules can't be written");
            return None;
        }
        // Refreshed on every open: a root may become a repository later.
        if let Ok(out) = repo.plain(&["rev-parse", "--git-path", "objects"]).await {
            let objects = Path::new(out.trim());
            let objects = if objects.is_absolute() {
                objects.to_path_buf()
            } else {
                repo.root.join(objects)
            };
            if objects.is_dir() {
                let _ = tokio::fs::create_dir_all(repo.git_dir.join("objects/info")).await;
                let _ = tokio::fs::write(
                    repo.git_dir.join("objects/info/alternates"),
                    format!("{}\n", objects.to_string_lossy()),
                )
                .await;
            }
        }
        Some(repo)
    }

    /// The private repository, made on first use, with [`own_settings`]. It
    /// can sit inside the root, so what is in its folder is not taken as
    /// this worker's.
    async fn make_ready(&self) -> std::io::Result<()> {
        // Behind a link the settings written would be another repository's.
        if tokio::fs::symlink_metadata(&self.git_dir)
            .await
            .is_ok_and(|meta| !meta.is_dir())
        {
            return Err(std::io::Error::other("it is not a directory"));
        }
        if !self.git_dir.join("HEAD").is_file() {
            tokio::fs::create_dir_all(&self.git_dir).await?;
            // `git init` goes by both when they are there.
            for name in ["config", "commondir"] {
                remove_if_there(&self.git_dir.join(name)).await?;
            }
            let dir = self.git_dir.to_string_lossy().into_owned();
            self.plain(&["init", "-q", "--bare", &dir])
                .await
                .map_err(std::io::Error::other)?;
        }
        own_settings(&self.git_dir).await
    }

    /// The canonical root the trees describe.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Write `rules` to `info/exclude` when they changed, so a repository
    /// created by an older build follows the current ones. The session
    /// indexes built under the old rules go with them.
    async fn apply_rules(&self, rules: &str) -> std::io::Result<()> {
        let path = self.git_dir.join("info/exclude");
        let attributes = self.git_dir.join("info/attributes");
        let holds = async |file: &Path, text: &str| {
            let there = tokio::fs::read_to_string(file).await;
            there.is_ok_and(|there| there == text)
        };
        let are_ours = holds(&attributes, ATTRIBUTES).await;
        if are_ours && holds(&path, rules).await {
            return Ok(());
        }
        tokio::fs::create_dir_all(self.git_dir.join("info")).await?;
        tokio::fs::write(&attributes, ATTRIBUTES).await?;
        tokio::fs::write(&path, rules).await?;
        let current = format!("-{}", self.rules_tag);
        if let Ok(mut entries) = tokio::fs::read_dir(&self.git_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().into_owned();
                // What an index holds was made by the attributes of then, and git
                // takes a file that didn't change from there.
                if name.starts_with("index-")
                    && !(are_ours && name.ends_with(&current))
                    && !name.ends_with(".lock")
                {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        Ok(())
    }

    /// The session's index under the current exclude rules.
    fn index_path(&self, session_stem: &str) -> PathBuf {
        self.git_dir
            .join(format!("index-{session_stem}-{}", self.rules_tag))
    }

    /// [`Self::take`], for a test that asks for the tree only.
    #[cfg(test)]
    pub async fn snapshot(
        &self,
        session_stem: &str,
        max_file_bytes: u64,
        min_free_bytes: u64,
    ) -> Result<String, String> {
        self.take(session_stem, max_file_bytes, min_free_bytes)
            .await
            .map(|taken| taken.tree)
    }

    /// The tree of the root as it is right now, written through the
    /// session's own index. Files over `max_file_bytes` are left out, and
    /// nothing is written while the turn store's disk has less than
    /// `min_free_bytes` free ([`MIN_FREE_BYTES`] outside tests).
    pub async fn take(
        &self,
        session_stem: &str,
        max_file_bytes: u64,
        min_free_bytes: u64,
    ) -> Result<Taken, String> {
        if let Some(free) = free_bytes(&self.git_dir)
            && free < min_free_bytes
        {
            return Err(format!(
                "skipped: {} MiB free on the turn store's disk, {} MiB needed",
                free >> 20,
                min_free_bytes >> 20
            ));
        }
        let index = self.index_path(session_stem);
        if !index.is_file() {
            // Seed from the root's HEAD so files tracked despite an ignore
            // rule are known to the index; `add -A` then refreshes them like
            // any other. A root that is a subdirectory of its repository
            // seeds from that subtree.
            let prefix = self
                .plain(&["rev-parse", "--show-prefix"])
                .await
                .map(|p| p.trim().trim_end_matches('/').to_string())
                .unwrap_or_default();
            let spec = if prefix.is_empty() {
                "HEAD^{tree}".to_string()
            } else {
                format!("HEAD:{prefix}")
            };
            if let Ok(tree) = self.plain(&["rev-parse", &spec]).await {
                let _ = self.git(Some(&index), &["read-tree", tree.trim()]).await;
                // A seeded entry carries no stat data, so the size check's
                // `ls-files -m` would hash every tracked file and `add -A`
                // hash them again. One refresh records the stats instead
                // (exit 1 just says some files differ).
                let _ = self
                    .command(Some(&index))
                    .args(["update-index", "-q", "--refresh"])
                    .stdin(Stdio::null())
                    .output()
                    .await;
            }
        }
        // Files over the cap stay out of the tree, and out of the index too:
        // an entry left there by the HEAD seed or an earlier snapshot would
        // keep its old body in the tree.
        let too_large = self.too_large(&index, max_file_bytes).await;
        if !too_large.is_empty() {
            let literal: Vec<Vec<u8>> = too_large
                .iter()
                .map(|rel| [b":(literal)".as_slice(), rel].concat())
                .collect();
            let removed = self
                .run_with_paths(
                    &index,
                    // `-f`: the index is the snapshot's own, and git otherwise
                    // refuses an entry staged differently from the file.
                    &["rm", "--cached", "-f", "-q", "--ignore-unmatch"],
                    &literal,
                )
                .await?;
            // A failed removal would leave the old bodies in the tree.
            if !removed.status.success() {
                return Err(String::from_utf8_lossy(&removed.stderr).trim().to_string());
            }
            tracing::debug!(
                files = too_large.len(),
                max_file_bytes,
                "turn snapshot: files over the size cap left out"
            );
        }
        let nested = self.record_nested(&index).await?;
        let mut pathspecs: Vec<Vec<u8>> = too_large
            .iter()
            .chain(&nested)
            .map(|rel| [b":(exclude,literal)".as_slice(), rel].concat())
            .collect();
        if !pathspecs.is_empty() {
            pathspecs.insert(0, b".".to_vec());
        }
        // A path git cannot index (a nested repository with no commit checked
        // out) made `add -A` abort without writing the index, so every later
        // snapshot of the session hashed the whole tree again: 1-2.5 s per
        // hook on a large checkout. `--ignore-errors` writes the index anyway
        // and exits 1; the tree then lacks only the paths git skipped.
        // The listings above can take a while, and this is what reads files.
        own_settings(&self.git_dir)
            .await
            .map_err(|e| e.to_string())?;
        let added = self
            .run_with_paths(&index, &["add", "-A", "--ignore-errors"], &pathspecs)
            .await?;
        let stderr = String::from_utf8_lossy(&added.stderr);
        match added.status.code() {
            Some(0) => {}
            Some(1) => {
                tracing::debug!(skipped = %stderr.trim(), "turn snapshot: paths git could not index")
            }
            _ => return Err(stderr.trim().to_string()),
        }
        // Asked only when there is something: it reads the folder once more.
        let left_out = if too_large.is_empty() && added.status.success() {
            Some(Vec::new())
        } else {
            self.not_in(&index).await
        };
        let tree = self.git(Some(&index), &["write-tree"]).await?;
        Ok(Taken {
            tree: String::from_utf8_lossy(&tree).trim().to_string(),
            left_out,
        })
    }

    /// What is in the root, isn't ignored, and is not in `index`. See
    /// [`Taken::left_out`].
    async fn not_in(&self, index: &Path) -> Option<Vec<String>> {
        let args = ["ls-files", "-z", "-o", "--exclude-standard"];
        let listed = self.git(Some(index), &args).await.ok()?;
        let paths: Vec<String> = listed
            .split(|b| *b == 0)
            .filter(|rel| !rel.is_empty())
            .take(MAX_LEFT_OUT + 1)
            .map(|rel| String::from_utf8_lossy(rel).into_owned())
            .collect();
        (paths.len() <= MAX_LEFT_OUT).then_some(paths)
    }

    pub async fn keep_ref(&self, name: &str, oid: &str) {
        if let Err(e) = self.git(None, &["update-ref", name, oid]).await {
            tracing::warn!(error = %e, name, "turn snapshot: ref not kept");
        }
    }

    /// Pack loose objects and drop what no turn pins any more, when the
    /// repository's own thresholds say so.
    pub async fn gc_auto(&self) {
        let _ = self.git(None, &["gc", "--auto", "-q"]).await;
    }

    /// Everything in `tree`. None when it can't be read, which is no empty tree.
    pub async fn entries(&self, tree: &str) -> Option<BTreeMap<String, Entry>> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", tree];
        let listing = self.git(None, &args).await.ok()?;
        let entries = listing
            .split(|b| *b == 0)
            .filter_map(|entry| {
                let entry = String::from_utf8_lossy(entry);
                let (meta, path) = entry.split_once('\t')?;
                let mut meta = meta.split(' ');
                let mode = u32::from_str_radix(meta.next()?, 8).ok()?;
                let oid = meta.nth(1)?.to_string();
                Some((path.to_string(), Entry { mode, oid }))
            })
            .collect();
        Some(entries)
    }

    /// The files in both trees of which no watch tells that they changed: those that
    /// hold the same and only run or don't run any more, and links that lead somewhere
    /// else. One that is only in one of the trees can have been left out of the other.
    /// `None` when git can't compare them.
    pub async fn unseen_changes(&self, before: &str, after: &str) -> Option<Vec<String>> {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--raw",
            "--no-renames",
            before,
            after,
        ];
        let listing = match self.git(None, &args).await {
            Ok(listing) => listing,
            Err(e) => {
                tracing::warn!(error = %e, "turn snapshot: trees can't be compared");
                return None;
            }
        };
        let mut fields = listing.split(|b| *b == 0).map(std::str::from_utf8);
        let mut changed = Vec::new();
        while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
            // A name that isn't text can't be on a turn's list.
            let (Ok(meta), Ok(path)) = (meta, path) else {
                continue;
            };
            let meta: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let [was, is, was_oid, oid, "M" | "T"] = meta[..] else {
                continue;
            };
            let files = [was, is].iter().all(|mode| *mode != "160000");
            if files && (was_oid == oid || was == "120000" || is == "120000") {
                changed.push(path.to_string());
            }
        }
        Some(changed)
    }

    /// Where the links `oids` lead, by oid. [`Self::bodies`] has no text for a link.
    pub async fn links(&self, oids: &HashSet<&str>) -> HashMap<String, Vec<u8>> {
        let mut led = HashMap::new();
        for oid in oids {
            if let Ok(to) = self.git(None, &["cat-file", "blob", oid]).await {
                led.insert(oid.to_string(), to);
            }
        }
        led
    }

    /// The bodies of `rels` in `tree`, read in two batched calls: one
    /// listing, one `cat-file --batch`. Blobs over `max_bytes` are not read.
    /// `left_out` is the tree's [`Taken::left_out`].
    pub async fn bodies(
        &self,
        tree: &str,
        rels: &[String],
        max_bytes: u64,
        snapshot_max_file_bytes: u64,
        left_out: Option<&[String]>,
    ) -> HashMap<String, Body> {
        let mut out: HashMap<String, Body> = HashMap::new();
        let listing = match self.git(None, &["ls-tree", "-r", "-l", "-z", tree]).await {
            Ok(listing) => listing,
            Err(e) => {
                tracing::warn!(error = %e, "turn snapshot: tree can't be read");
                let unknown = rels.iter().map(|rel| (rel.clone(), Body::Excluded));
                return unknown.collect();
            }
        };
        // Repositories of their own, of which the tree has nothing but a commit's
        // name, and the ignore rules of then.
        let mut nested: Vec<String> = Vec::new();
        let mut rules: HashMap<String, String> = HashMap::new();
        let mut cases: HashSet<String> = HashSet::new();
        let wanted: HashSet<&str> = rels.iter().map(String::as_str).collect();
        let mut to_read: Vec<(String, String)> = Vec::new();
        for entry in listing.split(|b| *b == 0) {
            let entry = String::from_utf8_lossy(entry);
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut fields = meta.split_whitespace();
            let (Some(mode), Some(kind), Some(oid), Some(size)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if kind == "commit" {
                nested.push(format!("{path}/"));
            }
            if cfg!(any(target_os = "macos", windows)) {
                cases.insert(any_case(path));
            }
            // The body of a link is where it leads, which is no text for a file.
            let is_link = mode == "120000";
            if !is_link && path.rsplit('/').next() == Some(IGNORE_FILE) {
                rules.insert(path.to_string(), oid.to_string());
            }
            if kind != "blob" || !wanted.contains(path) {
                continue;
            }
            if is_link {
                out.insert(path.to_string(), Body::Excluded);
                continue;
            }
            let size: u64 = size.parse().unwrap_or(0);
            if size > max_bytes {
                out.insert(path.to_string(), Body::TooLarge);
            } else {
                to_read.push((path.to_string(), oid.to_string()));
            }
        }
        let absent: Vec<&String> = rels
            .iter()
            .filter(|rel| !out.contains_key(*rel) && !to_read.iter().any(|(p, _)| p == *rel))
            .collect();
        let excluded = self.left_out(&absent, snapshot_max_file_bytes).await;
        let (ignored_then, untold) = self.ignored_then(&absent, &rules).await;
        nested.extend(untold);
        let unknown = |rel: &str| {
            let named = left_out.is_none_or(|paths| {
                let holds = |path: &String| path.ends_with('/') && rel.starts_with(path.as_str());
                paths.iter().any(|path| path == rel || holds(path))
            });
            // macOS can write the same name in two ways.
            let two_ways = cfg!(target_os = "macos") && !rel.is_ascii();
            // There and on Windows `a.txt` is `A.txt`.
            let any_case =
                cfg!(any(target_os = "macos", windows)) && cases.contains(&any_case(rel));
            named
                || two_ways
                || any_case
                || nested.iter().any(|folder| rel.starts_with(folder.as_str()))
        };
        for rel in absent {
            let left_out = excluded.contains(rel) || ignored_then.contains(rel) || unknown(rel);
            let body = if left_out {
                Body::Excluded
            } else {
                Body::Missing
            };
            out.insert(rel.clone(), body);
        }
        if to_read.is_empty() {
            return out;
        }
        let mut child = match self
            .command(None)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                tracing::warn!(error = %e, "turn snapshot: cat-file failed to start");
                out.extend(to_read.into_iter().map(|(path, _)| (path, Body::Excluded)));
                return out;
            }
        };
        let request: String = to_read.iter().map(|(_, oid)| format!("{oid}\n")).collect();
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(request.as_bytes()).await;
        }
        let Ok(result) = child.wait_with_output().await else {
            out.extend(to_read.into_iter().map(|(path, _)| (path, Body::Excluded)));
            return out;
        };
        let mut blobs: HashMap<String, Vec<u8>> = HashMap::new();
        let mut cursor = 0usize;
        let bytes = &result.stdout;
        while cursor < bytes.len() {
            let Some(nl) = bytes[cursor..].iter().position(|b| *b == b'\n') else {
                break;
            };
            let header = String::from_utf8_lossy(&bytes[cursor..cursor + nl]).into_owned();
            cursor += nl + 1;
            let mut fields = header.split_whitespace();
            let (Some(oid), Some(kind), size) = (fields.next(), fields.next(), fields.next())
            else {
                break;
            };
            if kind == "missing" {
                continue;
            }
            let size: usize = size.and_then(|s| s.parse().ok()).unwrap_or(0);
            let end = cursor + size;
            if end > bytes.len() {
                // Cut short: no body.
                break;
            }
            blobs.insert(oid.to_string(), bytes[cursor..end].to_vec());
            cursor = end + 1;
        }
        for (path, oid) in to_read {
            // Two files can hold the same.
            let body = match blobs.get(&oid).cloned() {
                Some(bytes) => Body::Bytes(bytes),
                None => Body::Excluded,
            };
            out.insert(path, body);
        }
        out
    }

    /// Which of `rels` the ignore files of `then` (by their paths, the blobs) left
    /// out. And the folders, each with a `/`,
    /// below which that can't be told.
    async fn ignored_then(
        &self,
        rels: &[&String],
        then: &HashMap<String, String>,
    ) -> (HashSet<String>, Vec<String>) {
        let mut folders: HashSet<&str> = HashSet::new();
        for rel in rels {
            folders.insert("");
            folders.extend(rel.match_indices('/').map(|(at, _)| &rel[..=at]));
        }
        let ignore_files: Vec<String> = folders
            .iter()
            .map(|folder| format!("{folder}{IGNORE_FILE}"))
            .collect();
        let folder_of = |file: &str| file[..file.len() - IGNORE_FILE.len()].to_string();
        // One of today that the tree lacks is new, unless it is ignored itself.
        let new: Vec<&String> = ignore_files
            .iter()
            .filter(|file| {
                let there = std::fs::symlink_metadata(self.root.join(file));
                !then.contains_key(*file) && there.is_ok_and(|meta| meta.is_file())
            })
            .collect();
        let untold = self.left_out(&new, u64::MAX).await;
        let untold = untold.iter().map(|file| folder_of(file)).collect();
        let old: Vec<(&String, &String)> = ignore_files
            .iter()
            .filter_map(|file| Some((file, then.get(file)?)))
            .collect();
        if old.is_empty() {
            return (HashSet::new(), untold);
        }
        // They are laid out in a folder of their own, and git is asked there.
        let laid_out = self
            .git_dir
            .with_extension(format!("rules-{}", uuid::Uuid::new_v4().simple()));
        let asked = self.ask_ignored(&laid_out, &old, rels).await;
        let _ = tokio::fs::remove_dir_all(&laid_out).await;
        match asked {
            Ok(ignored) => (ignored, untold),
            Err(e) => {
                tracing::warn!(error = %e, "turn snapshot: the ignore rules of then can't be asked");
                (HashSet::new(), vec![String::new()])
            }
        }
    }

    /// Which of `rels` the `files` (path and blob) ignore, laid out in `folder`.
    async fn ask_ignored(
        &self,
        folder: &Path,
        files: &[(&String, &String)],
        rels: &[&String],
    ) -> Result<HashSet<String>, String> {
        for (file, oid) in files {
            let rules = self.git(None, &["cat-file", "blob", oid]).await?;
            let path = folder.join(file);
            let made = async {
                tokio::fs::create_dir_all(path.parent().unwrap_or(folder)).await?;
                tokio::fs::write(&path, rules).await
            };
            made.await.map_err(|e| e.to_string())?;
        }
        let mut child = self
            .command(None)
            .args(["check-ignore", "-z", "--stdin", "--no-index"])
            .current_dir(folder)
            .env("GIT_WORK_TREE", folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut asked: Vec<u8> = Vec::new();
        for rel in rels {
            asked.extend(rel.as_bytes());
            asked.push(0);
        }
        // On its own task: git answers while it reads.
        if let Some(mut stdin) = child.stdin.take() {
            tokio::spawn(async move {
                let _ = stdin.write_all(&asked).await;
            });
        }
        let done = child.wait_with_output().await.map_err(|e| e.to_string())?;
        if !matches!(done.status.code(), Some(0 | 1)) {
            return Err(String::from_utf8_lossy(&done.stderr).trim().to_string());
        }
        let ignored = done.stdout.split(|b| *b == 0).filter(|rel| !rel.is_empty());
        Ok(ignored
            .map(|rel| String::from_utf8_lossy(rel).into_owned())
            .collect())
    }

    /// Which of `rels`, absent from a tree, snapshots leave out: matched by
    /// the exclude rules (`check-ignore --no-index`, the rules `add -A`
    /// applies) or bigger than the cap on disk now. A path that is big now
    /// may have been small and absent then; calling it excluded only costs a
    /// revert that reports it unavailable instead of deleting it.
    async fn left_out(&self, rels: &[&String], max_bytes: u64) -> HashSet<String> {
        if rels.is_empty() {
            return HashSet::new();
        }
        let input: Vec<u8> = rels
            .iter()
            .map(|rel| rel.as_bytes())
            .collect::<Vec<_>>()
            .join(&0u8);
        // A batch git cannot finish (a path through a symbolic link is fatal,
        // and the paths after it go unchecked) leaves every path unknown:
        // only an absence the rules confirm may read as "did not exist".
        let unknown = || rels.iter().map(|rel| rel.to_string()).collect();
        let mut out: HashSet<String> = match self
            .run_with_stdin(
                None,
                &["check-ignore", "-z", "--stdin", "--no-index"],
                Some(input),
            )
            .await
        {
            // 0: some paths are ignored, 1: none is.
            Ok(done) if matches!(done.status.code(), Some(0 | 1)) => done
                .stdout
                .split(|b| *b == 0)
                .filter(|rel| !rel.is_empty())
                .map(|rel| String::from_utf8_lossy(rel).into_owned())
                .collect(),
            Ok(done) => {
                tracing::debug!(
                    error = %String::from_utf8_lossy(&done.stderr).trim(),
                    "turn snapshot: exclude check failed"
                );
                return unknown();
            }
            Err(e) => {
                tracing::debug!(error = %e, "turn snapshot: exclude check failed");
                return unknown();
            }
        };
        for rel in rels {
            let big = std::fs::symlink_metadata(self.root.join(rel.as_str()))
                .is_ok_and(|meta| meta.is_file() && meta.len() > max_bytes);
            if big {
                out.insert(rel.to_string());
            }
        }
        out
    }

    /// Bring the entries of the repositories inside the root to the commits
    /// they are at, drop those that are gone, and return the paths of the
    /// rest for `add -A` to leave alone: it asks each one it knows whether it
    /// has changes of its own, with a `git status` in there that goes by that
    /// repository's settings.
    async fn record_nested(&self, index: &Path) -> Result<Vec<Vec<u8>>, String> {
        let listed = self.git(Some(index), &["ls-files", "-s", "-z"]).await?;
        // A path through a link counts as gone: git refuses to look behind it,
        // and stops at the first such path it is given.
        let is_folder = |rel: &Vec<u8>| {
            let path = self.root.join(path_from_bytes(rel));
            path.ancestors()
                .take_while(|dir| *dir != self.root)
                .all(|dir| std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()))
        };
        let (here, gone): (Vec<Vec<u8>>, Vec<Vec<u8>>) = listed
            .split(|b| *b == 0)
            .filter(|entry| entry.starts_with(b"160000 "))
            .filter_map(|entry| entry.splitn(2, |b| *b == b'\t').nth(1))
            .map(<[u8]>::to_vec)
            .partition(is_folder);
        for (how, paths) in [("--force-remove", &gone), ("--remove", &here)] {
            if paths.is_empty() {
                continue;
            }
            let args = ["update-index", how, "-z", "--stdin"];
            let out = self
                .run_with_stdin(Some(index), &args, Some(paths.join(&0u8)))
                .await?;
            if !out.status.success() {
                // An entry that stays as it was beats no snapshot.
                let stderr = String::from_utf8_lossy(&out.stderr);
                tracing::warn!(error = %stderr.trim(), "turn snapshot: nested repositories not followed");
            }
        }
        Ok(here)
    }

    /// The paths bigger than `max_bytes` that the tree would hold: every
    /// file in the index (seeded from HEAD or kept from an earlier snapshot)
    /// and every untracked one `add -A` would read. Listing hashes nothing;
    /// the two listings run side by side.
    async fn too_large(&self, index: &Path, max_bytes: u64) -> Vec<Vec<u8>> {
        let (indexed, untracked) = tokio::join!(
            self.git(Some(index), &["ls-files", "-z", "-c"]),
            self.git(Some(index), &["ls-files", "-z", "-o", "--exclude-standard"]),
        );
        let listed = match (indexed, untracked) {
            (Ok(mut indexed), Ok(untracked)) => {
                indexed.push(0);
                indexed.extend(untracked);
                indexed
            }
            (Err(e), _) | (_, Err(e)) => {
                tracing::debug!(error = %e, "turn snapshot: size check skipped");
                return Vec::new();
            }
        };
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut big: Vec<Vec<u8>> = listed
                .split(|b| *b == 0)
                .filter(|rel| !rel.is_empty())
                .filter(|rel| {
                    std::fs::symlink_metadata(root.join(path_from_bytes(rel)))
                        .is_ok_and(|meta| meta.is_file() && meta.len() > max_bytes)
                })
                .map(<[u8]>::to_vec)
                .collect();
            big.sort();
            big.dedup();
            big
        })
        .await
        .unwrap_or_default()
    }

    /// Run git with the session's index, reading `pathspecs` NUL-separated
    /// from stdin when there are any: a list of files can outgrow a command
    /// line.
    async fn run_with_paths(
        &self,
        index: &Path,
        args: &[&str],
        pathspecs: &[Vec<u8>],
    ) -> Result<std::process::Output, String> {
        if pathspecs.is_empty() {
            return self.run_with_stdin(Some(index), args, None).await;
        }
        let mut args = args.to_vec();
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        self.run_with_stdin(Some(index), &args, Some(pathspecs.join(&0u8)))
            .await
    }

    /// Run git, feeding `input` on stdin from its own task so a git that
    /// answers while it reads (`check-ignore --stdin`) cannot fill its
    /// output pipe and block the writer.
    async fn run_with_stdin(
        &self,
        index: Option<&Path>,
        args: &[&str],
        input: Option<Vec<u8>>,
    ) -> Result<std::process::Output, String> {
        let mut cmd = self.command(index);
        cmd.args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("git failed to start: {e}"))?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            tokio::spawn(async move {
                let _ = stdin.write_all(&input).await;
            });
        }
        child
            .wait_with_output()
            .await
            .map_err(|e| format!("git failed: {e}"))
    }

    fn command(&self, index: Option<&Path>) -> Command {
        let mut cmd = Command::new("git");
        cmd.args(quiet_git::QUIET)
            .envs(quiet_git::QUIET_ENV)
            .current_dir(&self.root)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0");
        match index {
            Some(index) => cmd.env("GIT_INDEX_FILE", index),
            None => cmd.env_remove("GIT_INDEX_FILE"),
        };
        cmd
    }

    /// Run git against the private repository.
    async fn git(&self, index: Option<&Path>, args: &[&str]) -> Result<Vec<u8>, String> {
        let out = self
            .command(index)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| format!("git failed to start: {e}"))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// Run git in the root with the root's own repository, if any: what
    /// the alternates and the index seed are read from.
    async fn plain(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("git")
            .args(quiet_git::QUIET)
            .envs(quiet_git::QUIET_ENV)
            .current_dir(&self.root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| format!("git failed to start: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

/// What the private repository goes by. Blobs of dropped turns leave at the
/// next `gc --auto` instead of after git's default two weeks (the hour still
/// covers a tree written but not yet pinned by its ref), and the untracked
/// cache spares `add -A` re-reading unchanged directories (~120 → ~80 ms per
/// snapshot of a 12k-file checkout).
const SETTINGS: &str = "[core]\n\tbare = true\n\tuntrackedcache = true\n\
                        [gc]\n\tauto = 256\n\tpruneexpire = 1.hour.ago\n";

/// What `git init` found out about the disk, or chose as the format, and wrote
/// down: kept, since the repository was built that way.
const KEPT: [(&str, &str); 6] = [
    ("core", "filemode = false"),
    ("core", "ignorecase = true"),
    ("core", "precomposeunicode = true"),
    ("core", "symlinks = false"),
    ("extensions", "objectformat = sha256"),
    ("extensions", "refstorage = reftable"),
];

/// Give the private repository at `git_dir` [`SETTINGS`], what it has of
/// [`KEPT`], and nothing else. Its folder can be written by others, so this
/// comes before every use.
pub(crate) async fn own_settings(git_dir: &Path) -> std::io::Result<()> {
    // It leads git to the settings of another folder.
    remove_if_there(&git_dir.join("commondir")).await?;
    let path = git_dir.join("config");
    let found = match tokio::fs::symlink_metadata(&path).await {
        Ok(meta) if meta.is_file() => tokio::fs::read_to_string(&path).await.unwrap_or_default(),
        _ => String::new(),
    };
    let lines: HashSet<String> = found
        .lines()
        .map(|line| line.trim().to_ascii_lowercase())
        .collect();
    let mut version = 0;
    let mut ours = SETTINGS.to_string();
    for (section, line) in KEPT.iter().filter(|(_, line)| lines.contains(*line)) {
        ours.push_str(&format!("[{section}]\n\t{line}\n"));
        if *section == "extensions" {
            version = 1;
        }
    }
    ours.push_str(&format!("[core]\n\trepositoryformatversion = {version}\n"));
    if found == ours {
        return Ok(());
    }
    // Renamed into place: writing to what is there could follow a link.
    let new = git_dir.join(format!("config.{}", uuid::Uuid::new_v4().simple()));
    let written = match tokio::fs::write(&new, &ours).await {
        Ok(()) => tokio::fs::rename(&new, &path).await,
        failed => failed,
    };
    if written.is_err() {
        let _ = tokio::fs::remove_file(&new).await;
    }
    written
}

async fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `path` relative to `root`, for a path recorded under it. A path spelled
/// differently from the canonical root is canonicalized when it still
/// exists.
pub fn rel_under(root: &str, path: &str) -> Option<String> {
    let root = Path::new(root);
    let strip = |p: &Path| {
        let rel = p.strip_prefix(root).ok()?;
        // As a tree names it: `src//a` and `src/./a` are `src/a`. With a `..` the
        // disk has to say what it is.
        let names: Option<Vec<_>> = rel
            .components()
            .map(|part| match part {
                std::path::Component::Normal(name) => Some(name.to_string_lossy()),
                _ => None,
            })
            .collect();
        names
            .map(|names| names.join("/"))
            .filter(|rel| !rel.is_empty())
    };
    // Its folder, not the file: a link is a file of its own.
    let resolved = || {
        let path = Path::new(path);
        let folder = std::fs::canonicalize(path.parent()?).ok()?;
        strip(&folder.join(path.file_name()?))
    };
    strip(Path::new(path)).or_else(resolved)
}

/// `path` for a disk that tells no upper case from lower case.
fn any_case(path: &str) -> String {
    path.to_lowercase()
}

/// `path`, canonical when it exists.
async fn canonical_or_given(path: &Path) -> PathBuf {
    tokio::fs::canonicalize(path)
        .await
        .unwrap_or_else(|_| path.to_path_buf())
}

/// The private repository's `info/exclude`: [`EXCLUDES`], the turn store
/// when it sits under the root, and the Compose project's runtime state when
/// the project sits under the root. Every worker of a Compose project keeps
/// its state under the project's `data/` (the configuration worker its files
/// under `config/`), the two folders `iii project init` ignores. A root that
/// holds the project, as the stack's launch folder does (the harness's
/// default root for a new session), otherwise re-read the databases, trace
/// store and session files the stack rewrites during every turn, and kept a
/// copy of each: ~40 s and hundreds of MB per turn on a dev stack.
fn exclude_rules(root: &Path, store_dir: &Path, compose_dir: Option<&Path>) -> String {
    let anchored = |dir: &Path| -> Option<String> {
        let rel = dir.strip_prefix(root).ok()?.to_string_lossy().into_owned();
        Some(if rel.is_empty() {
            "/".to_string()
        } else {
            format!("/{rel}/")
        })
    };
    let mut rules: Vec<String> = std::iter::once(RULES_VERSION)
        .chain(EXCLUDES.iter().copied())
        .map(str::to_string)
        .collect();
    if let Some(store) = anchored(store_dir).filter(|rule| rule != "/") {
        rules.push(store);
    }
    if let Some(project) = compose_dir.and_then(anchored) {
        rules.push(format!("{project}data/"));
        rules.push(format!("{project}config/"));
    }
    format!("{}\n", rules.join("\n"))
}

/// Bytes free for this user on the filesystem holding `path`.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // `statvfs` field widths differ between platforms.
fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` is NUL-terminated and `stat` is a valid place for the
    // call to write; it is only read after the call reports success.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(not(unix))]
fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// A path git printed with `-z`, as the filesystem spells it.
#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_names_stay_within_what_git_accepts() {
        assert_eq!(
            ref_name("s-1", "t:1/x", Side::Before),
            "refs/turns/s-1/t-1-x/before"
        );
    }

    #[test]
    fn a_name_in_another_case_is_the_same_where_the_disk_says_so() {
        assert_eq!(any_case("src/README.md"), any_case("SRC/Readme.md"));
        assert_eq!(any_case("É.txt"), any_case("é.txt"));
        assert_ne!(any_case("a.txt"), any_case("b.txt"));
    }

    #[test]
    fn rel_under_strips_the_root() {
        assert_eq!(rel_under("/w", "/w/a/b.txt").as_deref(), Some("a/b.txt"));
        assert_eq!(rel_under("/w", "/w"), None);
        assert_eq!(rel_under("/w", "/elsewhere/b.txt"), None);
    }

    /// `.iii/compose/` holds the engine's own runtime state, including sparse
    /// VM disk images: one observed root carried a 16 GiB `upper.ext4` that
    /// the VM rewrote between turns, so every `add -A` re-hashed 16 GiB
    /// (~50s) and stored another ~46MB blob of a disk image no turn will ever
    /// revert to. The rest of `.iii/` is the project's own configuration and
    /// stays in the picture.
    #[tokio::test]
    async fn compose_runtime_state_stays_out_of_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(root.join(".iii/compose/default/vm")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join(".iii/compose/default/vm/upper.ext4"), "disk").unwrap();
        std::fs::write(root.join(".iii/project.ini"), "name = w\n").unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();

        let Some(repo) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        let listed = repo
            .git(None, &["ls-tree", "-r", "--name-only", &tree])
            .await
            .unwrap();
        let listed: Vec<&str> = std::str::from_utf8(&listed).unwrap().lines().collect();

        assert!(
            !listed.iter().any(|p| p.starts_with(".iii/compose/")),
            "{listed:?}"
        );
        assert!(listed.contains(&".iii/project.ini"), "{listed:?}");
        assert!(listed.contains(&"notes.md"), "{listed:?}");
    }

    /// A nested repository with no commit checked out cannot be indexed. The
    /// snapshot still succeeds, keeps every other file, and writes the
    /// session's index so the next snapshot only stats the tree.
    #[tokio::test]
    async fn a_path_git_cannot_index_does_not_fail_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(root.join(".tmp/nested")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();

        let Some(repo) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let init = Command::new("git")
            .args(["init", "-q"])
            .current_dir(root.join(".tmp/nested"))
            .status()
            .await
            .unwrap();
        assert!(init.success());

        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        let listed = repo
            .git(None, &["ls-tree", "-r", "--name-only", &tree])
            .await
            .unwrap();
        assert_eq!(std::str::from_utf8(&listed).unwrap().trim(), "notes.md");
        assert!(repo.index_path("s1").is_file());
    }

    /// The commits a tree holds for the repositories inside the root.
    #[cfg(unix)]
    async fn commits(repo: &SnapshotRepo, tree: &str) -> HashMap<String, String> {
        let out = repo.git(None, &["ls-tree", "-r", tree]).await.unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix("160000 commit ")?.split_once('\t'))
            .map(|(commit, path)| (path.to_string(), commit.to_string()))
            .collect()
    }

    /// A repository inside the root is one entry of the tree, at the commit it
    /// is at. git does not look into it with the settings it has.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_nested_repository_runs_nothing_and_stays_in_the_tree() {
        use crate::quiet_git::testing::{ENV, Programs, git, repository};
        let dir = tempfile::tempdir().unwrap();
        let (root, store) = (dir.path().join("work"), dir.path().join("store"));
        let programs = Programs::new();
        repository(&root, &[(".gitignore", "ignored/\n"), ("a.txt", "a\n")]);
        let names = ["ignored", "tracked", "untracked"];
        for name in names {
            let nested = root.join(name);
            repository(
                &nested,
                &[(".gitattributes", "* filter=x\n"), ("b.txt", "body\n")],
            );
            if name != "untracked" {
                git(&root, &["add", "-f", name]);
            }
            let watch = programs.add(&format!("{name}-watch"), "printf '1\\0/\\0'");
            git(&nested, &["config", "core.fsmonitor", &watch]);
            let clean = programs.add(&format!("{name}-clean"), "cat");
            git(&nested, &["config", "filter.x.clean", &clean]);
            std::fs::write(nested.join("b.txt"), "edit\n").unwrap();
        }
        git(&root, &["commit", "-q", "-m", "nested"]);
        let at = |name: &str| git(&root.join(name), &["rev-parse", "HEAD"]);
        let now = || HashMap::from(names.map(|name| (name.to_string(), at(name))));

        // Plain git runs them from the second time on.
        let plain = dir.path().join("plain");
        git(
            dir.path(),
            &["init", "-q", "--bare", plain.to_str().unwrap()],
        );
        programs.ran();
        for _ in 0..2 {
            let added = std::process::Command::new("git")
                .current_dir(&root)
                .args(["add", "-A"])
                .envs(ENV)
                .env("GIT_DIR", &plain)
                .env("GIT_WORK_TREE", &root)
                .output()
                .unwrap();
            assert!(added.status.success(), "{added:?}");
        }
        assert!(programs.ran().contains(&"untracked-watch".to_string()));

        let repo = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None)
            .await
            .unwrap();
        for round in 0..3 {
            if round == 1 {
                for name in names {
                    git(&root.join(name), &["commit", "-q", "-a", "-m", "two"]);
                }
                programs.ran();
            }
            let tree = repo
                .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
                .await
                .unwrap();
            assert_eq!(programs.ran(), Vec::<String>::new(), "round {round}");
            assert_eq!(commits(&repo, &tree).await, now(), "round {round}");
        }

        // One that is gone leaves the tree.
        std::fs::remove_dir_all(root.join("untracked")).unwrap();
        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        let mut left: Vec<String> = commits(&repo, &tree).await.into_keys().collect();
        left.sort();
        assert_eq!(left, ["ignored", "tracked"]);
    }

    /// The folder above a nested repository becomes a link: the tree has the
    /// link, and the other nested repositories are still followed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_nested_repository_behind_a_link_does_not_stop_the_snapshots() {
        use crate::quiet_git::testing::{git, repository};
        let dir = tempfile::tempdir().unwrap();
        let (root, store) = (dir.path().join("work"), dir.path().join("store"));
        repository(&root.join("d/one"), &[("b.txt", "body\n")]);
        repository(&root.join("two"), &[("b.txt", "body\n")]);
        let repo = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None)
            .await
            .unwrap();
        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        assert_eq!(commits(&repo, &tree).await.len(), 2);

        std::fs::rename(root.join("d"), dir.path().join("moved")).unwrap();
        std::os::unix::fs::symlink("../moved", root.join("d")).unwrap();
        std::fs::write(root.join("two/b.txt"), "edit\n").unwrap();
        git(&root.join("two"), &["commit", "-q", "-a", "-m", "two"]);
        let head = git(&root.join("two"), &["rev-parse", "HEAD"]);
        for _ in 0..2 {
            let tree = repo
                .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
                .await
                .unwrap();
            assert_eq!(listed(&repo, &tree).await, ["d", "two"]);
            let expected = HashMap::from([("two".to_string(), head.clone())]);
            assert_eq!(commits(&repo, &tree).await, expected);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_seed_of_a_partial_clone_fetches_nothing() {
        use crate::quiet_git::testing::{Programs, partial_clone, plain, repository};
        let dir = tempfile::tempdir().unwrap();
        let (origin, root) = (dir.path().join("origin"), dir.path().join("work"));
        let store = dir.path().join("store");
        let programs = Programs::new();
        repository(&origin, &[("a.txt", "a\n")]);
        partial_clone(&origin, &root, &programs.add("fetch", "exit 1"));
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        plain(&root, &["rev-parse", "HEAD^{tree}"], "");
        assert_eq!(programs.ran(), ["fetch"]);

        let repo = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None)
            .await
            .unwrap();
        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        assert_eq!(programs.ran(), Vec::<String>::new());
        assert_eq!(listed(&repo, &tree).await, ["a.txt"]);
    }

    /// Whatever the store's settings came to say, git runs with ours.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_stores_settings_are_ours_on_every_use() {
        use crate::quiet_git::testing::{Programs, git};
        let dir = tempfile::tempdir().unwrap();
        let (root, store) = (dir.path().join("work"), dir.path().join("store"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        let repos = store.join("repos");
        let open = || SnapshotRepo::open_with(&repos, &root, &store, None);
        let snapshot = async |repo: &SnapshotRepo| {
            repo.snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
                .await
                .unwrap()
        };
        let repo = open().await.unwrap();
        let first = snapshot(&repo).await;
        let config = repo.git_dir.join("config");
        let ours = std::fs::read_to_string(&config).unwrap();

        let programs = Programs::new();
        let other = dir.path().join("other");
        git(
            dir.path(),
            &["init", "-q", "--bare", other.to_str().unwrap()],
        );
        let clean = programs.add("clean", "cat");
        let watch = programs.add("watch", "printf '1\\0/\\0'");
        std::fs::write(repo.git_dir.join("info/attributes"), "* filter=x\n").unwrap();
        for (round, place) in ["config", "include", "commondir"].into_iter().enumerate() {
            let named = match place {
                "config" => config.clone(),
                _ => other.join("config"),
            };
            for (key, value) in [("filter.x.clean", &clean), ("core.fsmonitor", &watch)] {
                git(
                    dir.path(),
                    &["config", "-f", named.to_str().unwrap(), key, value],
                );
            }
            match place {
                "include" => {
                    let include = format!("[include]\n\tpath = {}\n", named.display());
                    std::fs::write(&config, format!("{ours}{include}")).unwrap();
                }
                "commondir" => {
                    std::fs::write(repo.git_dir.join("commondir"), other.to_str().unwrap())
                        .unwrap();
                }
                _ => {}
            }
            std::fs::write(root.join("b.txt"), format!("{round}\n")).unwrap();
            let repo = open().await.unwrap();
            let tree = snapshot(&repo).await;
            assert_eq!(programs.ran(), Vec::<String>::new(), "{place}");
            assert_eq!(listed(&repo, &tree).await, ["a.txt", "b.txt"], "{place}");
            assert_eq!(listed(&repo, &first).await, ["a.txt"], "{place}");
            assert_eq!(std::fs::read_to_string(&config).unwrap(), ours, "{place}");
        }
        // Nor by what they came to say since it was opened.
        let changed = config.to_str().unwrap();
        git(
            dir.path(),
            &["config", "-f", changed, "filter.x.clean", &clean],
        );
        std::fs::write(root.join("b.txt"), "later\n").unwrap();
        snapshot(&repo).await;
        assert_eq!(programs.ran(), Vec::<String>::new());

        // The format of a repository is part of what it holds.
        std::fs::remove_dir_all(&repo.git_dir).unwrap();
        let init = ["init", "-q", "--bare", "--object-format=sha256"];
        let git_dir = repo.git_dir.to_str().unwrap();
        git(dir.path(), &[&init[..], &[git_dir]].concat());
        let tree = snapshot(&open().await.unwrap()).await;
        assert_eq!(tree.len(), 64, "{tree}");

        // A store that is a link is another folder: it is left alone.
        std::fs::remove_dir_all(&repo.git_dir).unwrap();
        std::os::unix::fs::symlink(&other, &repo.git_dir).unwrap();
        let before = std::fs::read_to_string(other.join("config")).unwrap();
        assert!(open().await.is_none());
        let after = std::fs::read_to_string(other.join("config")).unwrap();
        assert_eq!(after, before);
    }

    async fn listed(repo: &SnapshotRepo, tree: &str) -> Vec<String> {
        let out = repo
            .git(None, &["ls-tree", "-r", "--name-only", tree])
            .await
            .unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn exclude_rules_anchor_the_store_and_the_compose_projects_state() {
        let root = Path::new("/w");
        let rules = exclude_rules(root, Path::new("/w/data/shell/turns"), Some(root));
        let rules: Vec<&str> = rules.lines().collect();
        assert!(rules.contains(&"/data/shell/turns/"), "{rules:?}");
        assert!(rules.contains(&"/data/"), "{rules:?}");
        assert!(rules.contains(&"/config/"), "{rules:?}");

        // A project inside the root is anchored at its own folder.
        let nested = exclude_rules(root, Path::new("/elsewhere"), Some(Path::new("/w/app")));
        assert!(nested.lines().any(|r| r == "/app/data/"), "{nested}");
        assert!(!nested.lines().any(|r| r == "/data/"), "{nested}");

        // A project outside the root, or none, adds nothing; a store that is
        // the root itself never excludes the whole tree.
        let outside = exclude_rules(root, Path::new("/w"), Some(Path::new("/srv/app")));
        assert_eq!(
            outside,
            format!("{RULES_VERSION}\n{}\n", EXCLUDES.join("\n"))
        );
    }

    /// The stack's launch folder is the harness's default root for a new
    /// session. Its `data/` holds every worker's databases and the trace
    /// store, rewritten during each turn: on a dev stack each turn re-hashed
    /// ~13 GB and stored hundreds of MB of copies (~40 s per turn) until the
    /// disk filled. The project's own files stay in the picture.
    #[tokio::test]
    async fn the_compose_projects_runtime_state_stays_out_of_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("stack");
        let store = root.join("data/shell/turns");
        std::fs::create_dir_all(root.join("data/session-manager")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("data/iii.db"), "db").unwrap();
        std::fs::write(root.join("data/session-manager/s.json"), "{}").unwrap();
        std::fs::write(root.join("config/harness.yaml"), "x: 1\n").unwrap();
        std::fs::write(root.join("worker-compose.yaml"), "containers: {}\n").unwrap();

        let Some(repo) =
            SnapshotRepo::open_with(&store.join("repos"), &root, &store, Some(&root)).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        assert_eq!(listed(&repo, &tree).await, vec!["worker-compose.yaml"]);
    }

    /// A file over the cap is left out of the tree whether it is new or grew
    /// past the cap after an earlier snapshot took it; the rest is kept.
    #[tokio::test]
    async fn files_over_the_size_cap_stay_out_of_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();
        std::fs::write(root.join("big [1].bin"), vec![0u8; 64]).unwrap();
        std::fs::write(root.join("grows.log"), "small\n").unwrap();

        let Some(repo) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = repo.snapshot("s1", 32, 0).await.unwrap();
        assert_eq!(listed(&repo, &tree).await, vec!["grows.log", "notes.md"]);

        std::fs::write(root.join("grows.log"), vec![b'x'; 64]).unwrap();
        let tree = repo.snapshot("s1", 32, 0).await.unwrap();
        assert_eq!(listed(&repo, &tree).await, vec!["notes.md"]);
    }

    /// A repository created under older rules follows the current ones on
    /// its next open: the exclude file is rewritten, the session indexes
    /// that already hold now-excluded paths are dropped, and the blobs of
    /// dropped turns no longer wait two weeks for gc.
    #[tokio::test]
    async fn a_repository_from_older_rules_follows_the_current_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("stack");
        let store = dir.path().join("store");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("data/iii.db"), "db").unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();

        // An older build: no Compose project rules.
        let Some(old) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = old
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        assert!(
            listed(&old, &tree)
                .await
                .contains(&"data/iii.db".to_string())
        );

        let repo = SnapshotRepo::open_with(&store.join("repos"), &root, &store, Some(&root))
            .await
            .unwrap();
        assert!(!old.index_path("s1").exists());
        let exclude = std::fs::read_to_string(repo.git_dir.join("info/exclude")).unwrap();
        assert!(exclude.lines().any(|r| r == "/data/"), "{exclude}");
        for (key, value) in [
            ("gc.pruneExpire", "1.hour.ago"),
            ("core.untrackedCache", "true"),
        ] {
            let set = repo.git(None, &["config", key]).await.unwrap();
            assert_eq!(String::from_utf8(set).unwrap().trim(), value, "{key}");
        }

        let tree = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0)
            .await
            .unwrap();
        assert_eq!(listed(&repo, &tree).await, vec!["notes.md"]);
    }

    /// Without its rules a snapshot would hold what they leave out, and what a filter
    /// makes of a file. So there is none, until they can be written.
    #[tokio::test]
    async fn without_its_rules_there_is_no_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        let repos = store.join("repos");
        let open = async || SnapshotRepo::open_with(&repos, &root, &store, None).await;
        let Some(repo) = open().await else {
            eprintln!("git is not available; skipping");
            return;
        };
        let info = repo.git_dir.join("info");
        for name in ["attributes", "exclude"] {
            // As after an update of the rules, with a folder where the file goes.
            std::fs::write(info.join("exclude"), "older\n").unwrap();
            std::fs::remove_file(info.join(name)).unwrap();
            std::fs::create_dir(info.join(name)).unwrap();
            assert!(open().await.is_none(), "{name}");
            std::fs::remove_dir(info.join(name)).unwrap();
            assert!(open().await.is_some(), "{name}");
            let written = std::fs::read_to_string(info.join("attributes")).unwrap();
            assert_eq!(written, ATTRIBUTES);
        }

        // The attributes alone are gone: they come back, and no index made without them
        // stays.
        std::fs::write(root.join("notes.md"), "old\n").unwrap();
        let taken = repo.take("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, 0).await;
        taken.unwrap();
        assert!(repo.index_path("s1").exists());
        open().await.unwrap();
        assert!(repo.index_path("s1").exists(), "nothing to do");
        std::fs::remove_file(info.join("attributes")).unwrap();
        open().await.unwrap();
        assert!(info.join("attributes").exists());
        assert!(!repo.index_path("s1").exists());
    }

    #[test]
    fn free_bytes_reads_the_disk() {
        if cfg!(unix) {
            assert!(free_bytes(Path::new("/")).is_some_and(|free| free > 0));
        }
    }

    /// Below the free-space floor nothing is written: the snapshot is
    /// skipped instead of taking the disk to 0 B.
    #[tokio::test]
    async fn a_nearly_full_disk_skips_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();
        let Some(repo) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let err = repo
            .snapshot("s1", DEFAULT_SNAPSHOT_MAX_FILE_BYTES, u64::MAX)
            .await
            .unwrap_err();
        assert!(err.starts_with("skipped:"), "{err}");
        assert!(!repo.index_path("s1").exists());
    }

    /// A path absent from a tree is "did not exist" only when the snapshot
    /// would have taken it. One the rules or the cap leave out is unknown.
    #[tokio::test]
    async fn bodies_tell_a_left_out_path_from_one_that_did_not_exist() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("stack");
        let store = dir.path().join("store");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("data/iii.db"), "db").unwrap();
        std::fs::write(root.join("big.bin"), vec![0u8; 64]).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();
        let Some(repo) =
            SnapshotRepo::open_with(&store.join("repos"), &root, &store, Some(&root)).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = repo.snapshot("s1", 32, 0).await.unwrap();
        let rels: Vec<String> = ["data/iii.db", "big.bin", "gone.txt", "notes.md"]
            .map(str::to_string)
            .to_vec();
        let bodies = repo.bodies(&tree, &rels, u64::MAX, 32, Some(&[])).await;
        assert!(
            matches!(bodies["data/iii.db"], Body::Excluded),
            "{bodies:?}"
        );
        assert!(matches!(bodies["big.bin"], Body::Excluded), "{bodies:?}");
        assert!(matches!(bodies["gone.txt"], Body::Missing), "{bodies:?}");
        assert!(
            matches!(&bodies["notes.md"], Body::Bytes(b) if b == b"kept\n"),
            "{bodies:?}"
        );
    }

    /// A file committed at HEAD and over the cap is left out too, even
    /// unchanged: the cap holds for every path in the tree.
    #[tokio::test]
    async fn a_tracked_file_over_the_cap_stays_out_of_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("big.bin"), vec![0u8; 64]).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .is_ok_and(|status| status.success())
        };
        if !git(&["init", "-q"])
            || !git(&["add", "-A"])
            || !git(&[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            ])
        {
            eprintln!("git is not available; skipping");
            return;
        }
        let repo = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None)
            .await
            .unwrap();
        let tree = repo.snapshot("s1", 32, 0).await.unwrap();
        assert_eq!(listed(&repo, &tree).await, vec!["notes.md"]);
    }

    /// `check-ignore` stops at a path through a symbolic link, so the batch
    /// is unknown as a whole: no path in it may read as "did not exist".
    #[cfg(unix)]
    #[tokio::test]
    async fn an_unfinished_exclude_check_leaves_every_path_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let store = dir.path().join("store");
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(root.join("notes.md"), "kept\n").unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        let Some(repo) = SnapshotRepo::open_with(&store.join("repos"), &root, &store, None).await
        else {
            eprintln!("git is not available; skipping");
            return;
        };
        let tree = repo.snapshot("s1", 32, 0).await.unwrap();
        let rels: Vec<String> = ["link/x", "gone.txt"].map(str::to_string).to_vec();
        let bodies = repo.bodies(&tree, &rels, u64::MAX, 32, Some(&[])).await;
        assert!(matches!(bodies["link/x"], Body::Excluded), "{bodies:?}");
        assert!(matches!(bodies["gone.txt"], Body::Excluded), "{bodies:?}");
    }
}
