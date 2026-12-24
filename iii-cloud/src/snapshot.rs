//! The git dirty-tree snapshot around a local run: set aside the changes a run wrote, put back
//! what is the person's, and tell the agent's changes from the run's leftovers.

use std::path::{Path, PathBuf};

use crate::ctx::Ctx;
use crate::redact::redact_named;
use crate::tool;
use crate::types::*;

/// The most paths a run's leftovers are kept for; beyond that none are, and the run says so.
const MAX_WROTE: usize = 500;

/// The most bytes one run's `left/` holds; beyond it the remaining files stay set aside.
const LEFT_BYTES_MAX: u64 = 64 * 1024 * 1024;

/// Over this size a file is compared by size and mtime, not read.
const HASH_LIMIT: u64 = 4 * 1024 * 1024;

/// Every changed path of the worktree (`status --porcelain -z --untracked-files=all`, so an
/// untracked directory is its files) with a fingerprint of its content now: a hash (`-` when
/// it is gone; a symlink by its target; a file over `HASH_LIMIT` by size and mtime). With
/// `Fingerprints::None` they are empty (nothing is read); `Only(record)` only the paths the record
/// holds are read (no other path can match it). None when git can't say.
async fn dirty_entries(
    ws: &Path,
    which: Fingerprints<'_>,
) -> Option<std::collections::BTreeMap<String, String>> {
    let out = tool::git(
        ws,
        &["status", "--porcelain", "-z", "--untracked-files=all"],
    )
    .await
    .ok()?;
    let mut entries = out.split('\0').filter(|e| !e.is_empty());
    let mut paths = vec![];
    while let Some(e) = entries.next() {
        if e.len() < 4 {
            return None;
        }
        // A rename or copy lists the old path next: not a path of its own.
        if e.starts_with(['R', 'C']) || e[1..2].starts_with(['R', 'C']) {
            entries.next();
        }
        paths.push(e[3..].to_string());
    }
    let wanted: Option<std::collections::BTreeSet<String>> = match which {
        Fingerprints::All => None,
        Fingerprints::None => Some(Default::default()),
        Fingerprints::Only(record) => Some(record.keys().cloned().collect()),
    };
    let ws = ws.to_path_buf();
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|p| {
                let h = if wanted.as_ref().is_none_or(|w| w.contains(&p)) {
                    fingerprint(&ws.join(&p))
                } else {
                    String::new()
                };
                (p, h)
            })
            .collect()
    })
    .await
    .ok()
}

/// Which changed paths `dirty_entries` reads.
enum Fingerprints<'a> {
    All,
    None,
    Only(&'a std::collections::BTreeMap<String, String>),
}

fn fingerprint(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return "-".to_string();
    };
    if meta.file_type().is_symlink() {
        return match std::fs::read_link(path) {
            Ok(t) => format!("link:{}", t.display()),
            Err(_) => "-".to_string(),
        };
    }
    if meta.len() > HASH_LIMIT {
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        return format!("big:{}:{mtime}", meta.len());
    }
    match crate::bounded::plain(path, HASH_LIMIT) {
        Ok(bytes) => hex::encode(Sha256::digest(bytes)),
        Err(_) => "-".to_string(),
    }
}

/// The one info line for what a run changed in the copy and the worker undid: tracked files put
/// back as committed, and files the run created moved out. Never their content.
pub fn restored_problem(restored: &[String], moved: &[String], dir: &Path) -> Problem {
    let n = restored.len() + moved.len();
    // Up to five paths in all, the put-back ones first.
    let mut left = 5usize;
    let mut take = |list: &[String]| -> String {
        let shown: Vec<String> = list.iter().take(left).cloned().collect();
        left -= shown.len();
        shown.join(", ")
    };
    let mut parts: Vec<String> = vec![];
    let put_back = take(restored);
    if !put_back.is_empty() {
        parts.push(format!("Put back as committed: {put_back}."));
    }
    let taken_out = take(moved);
    if !taken_out.is_empty() {
        parts.push(format!(
            "Moved out of the copy (created during the run): {taken_out}."
        ));
    }
    let more = if n > 5 {
        format!(" And {} more.", n - 5)
    } else {
        String::new()
    };
    let mut p = crate::local::here(
        "RUN_FILES_RESTORED",
        format!(
            "The local run changed {n} file{} in the agent's copy; the copy is as it was before the run",
            if n == 1 { "" } else { "s" }
        ),
        Some(format!(
            "{}{more} The versions the run left are in {}; values of secrets are replaced in those copies (a value that came from a variable reads `[redacted:NAME]`, so an ordinary one is recovered from its name). If one of them was your own edit made during the run, apply it again and commit it. Read a version with `iii-cloud::check::read` (`left: \"<path>\"`) and compare it with the file.",
            parts.join(" "),
            dir.display()
        )),
        Owner::None,
        None,
    );
    p.severity = Severity::Info;
    p
}

/// What the worktree has changed now, to compare with when a run ends (`set_aside`).
/// None when git can't say: without a snapshot the run's end records nothing new.
///
/// Besides the changed files, the snapshot lists the directories that exist then, under the key
/// `DIR_KEY<dir>` (every folder with a tracked or visible untracked file in it, and every untracked
/// folder, empty ones too): a file the run creates in a folder that was not there is the run's own data.
pub async fn dirty_snapshot(ws: &Path) -> Option<std::collections::BTreeMap<String, String>> {
    let mut snapshot = dirty_entries(ws, Fingerprints::All).await?;
    let mut dirs: std::collections::BTreeSet<String> = Default::default();
    // Every parent folder of a path.
    fn parents(dirs: &mut std::collections::BTreeSet<String>, path: &str) {
        let mut at = Path::new(path).parent();
        while let Some(d) = at.filter(|d| !d.as_os_str().is_empty()) {
            dirs.insert(d.to_string_lossy().into_owned());
            at = d.parent();
        }
    }
    if let Ok(listed) = tool::git(
        ws,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .await
    {
        for p in listed.split('\0').filter(|p| !p.is_empty()) {
            parents(&mut dirs, p);
        }
    }
    if let Ok(listed) = tool::git(
        ws,
        &[
            "ls-files",
            "-z",
            "--others",
            "--directory",
            "--exclude-standard",
        ],
    )
    .await
    {
        let tops: Vec<String> = listed
            .split('\0')
            .filter(|p| p.ends_with('/'))
            .map(|p| p.trim_end_matches('/').to_string())
            .collect();
        for dir in &tops {
            dirs.insert(dir.clone());
            parents(&mut dirs, dir);
        }
        // git collapses an untracked folder to its top: every folder under it was there too. One
        // bound for the whole walk, and the ignored folders (`node_modules`, build output) are not entered.
        let ignored: std::collections::BTreeSet<String> = tool::git(
            ws,
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
        )
        .await
        .map(|o| {
            o.split('\0')
                .filter(|p| p.ends_with('/'))
                .map(|p| p.trim_end_matches('/').to_string())
                .collect()
        })
        .unwrap_or_default();
        let root = ws.to_path_buf();
        let below = tokio::task::spawn_blocking(move || {
            let mut found: Vec<String> = vec![];
            let mut todo: Vec<String> = tops;
            while let Some(d) = todo.pop() {
                if found.len() > 5000 {
                    break;
                }
                let Ok(read) = std::fs::read_dir(root.join(&d)) else {
                    continue;
                };
                for e in read.flatten() {
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        let sub = format!("{d}/{}", e.file_name().to_string_lossy());
                        if ignored.contains(&sub) {
                            continue;
                        }
                        found.push(sub.clone());
                        todo.push(sub);
                    }
                }
            }
            found
        })
        .await
        .unwrap_or_default();
        dirs.extend(below);
    }
    snapshot.extend(
        dirs.into_iter()
            .map(|d| (format!("{DIR_KEY}{d}"), String::new())),
    );
    Some(snapshot)
}

/// The prefix of a snapshot entry that is a directory, not a changed file.
const DIR_KEY: &str = "\0dir:";

/// In a run's record (`RunWrote::files`), `<SET_ASIDE_DIR><top dir>` says the whole directory
/// is the run's, whatever its file count; its files are not listed.
const SET_ASIDE_DIR: &str = "\0all:";

/// In a run's record, `<DEP_KEY><top dir>`: a dependency directory the run left that the repo does
/// not ignore (`unignored_deps`).
const DEP_KEY: &str = "\0dep:";

/// Every folder above a path, the highest first: `a/b/c.txt` is `a`, `a/b`.
fn ancestors(path: &str) -> Vec<&str> {
    path.match_indices('/').map(|(i, _)| &path[..i]).collect()
}

/// The dependency directories a run installs into.
const DEP_DIRS: [&str; 3] = ["node_modules", ".venv", "target"];

/// A run ended: what it changed or added since `before` is its own, not the agent's, as long as the
/// content stays what it left; what an earlier run left and is still there with that content stays
/// the run's (a run that writes nothing, or the same bytes again, drops nothing). A path that was
/// dirty before the run with content that was not the run's stays the agent's, even if the run
/// rewrote it. Nothing is deleted or restored. A file the agent edited WHILE the run went is
/// set aside too (the run can't tell it from its own): the check names every set-aside path
/// (`RUN_LEFT_FILES`) so one that is the agent's own work is seen. More than `MAX_WROTE` paths
/// keep none, and the line to put in the run's record says so (returned).
pub async fn set_aside(
    ctx: &Ctx,
    ws: &Path,
    before: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    set_aside_run(ctx, ws, before, None).await.note
}

/// What a run's end did to its worktree.
#[derive(Default)]
pub struct SetAside {
    /// A line for the run's record (more than `MAX_WROTE` paths).
    pub note: Option<String>,
    /// The tracked files put back as committed.
    pub restored: Vec<String>,
    /// The untracked files the run created, moved out of the copy.
    pub moved: Vec<String>,
    /// Where their rewritten versions were kept.
    pub saved_in: Option<PathBuf>,
    /// Of those, the ones kept as their bytes because they are not text.
    pub binary: Vec<String>,
}

/// `set_aside`, and with the run's folder: each tracked file that was clean when the run began and
/// that it rewrote or deleted is saved under `<run folder>/left/<path>` (0600, folders 0700) and
/// put back with `git checkout -- <path>`, only once the save worked. Never in the person's own
/// folder; a file over `HASH_LIMIT`, or more than `MAX_WROTE` files, stay set aside as they are;
/// a path dirty before the run is never touched; untracked files are not deleted. What a run kept in
/// its `left/` goes with its folder (the prune of old run folders), not before: the agent's next run
/// must not take away a version it has not looked at yet.
pub async fn set_aside_run(
    ctx: &Ctx,
    ws: &Path,
    before: &std::collections::BTreeMap<String, String>,
    run_dir: Option<&Path>,
) -> SetAside {
    set_aside_run_with(ctx, ws, before, run_dir, &crate::handoff::env_pairs(ctx)).await
}

/// The index of a run's kept files, beside its `left/` folder: what a listed (redacted) name is
/// on disk and whether the kept copy is text.
pub const LEFT_INDEX: &str = "left.paths.json";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct LeftEntry {
    pub path: String,
    pub text: bool,
}

/// A secret value and the variable it came from, when it came from one.
pub type Named = (Option<String>, String);

/// `set_aside_run` with the secret values to replace in the kept copies: the run's own full set.
pub async fn set_aside_run_with(
    ctx: &Ctx,
    ws: &Path,
    before: &std::collections::BTreeMap<String, String>,
    run_dir: Option<&Path>,
    secrets: &[Named],
) -> SetAside {
    // The person's own folder: every change in it is theirs to judge, none is the run's.
    if is_persons_folder(ctx, ws) {
        return SetAside::default();
    }
    let Some(mut after) = dirty_entries(ws, Fingerprints::All).await else {
        mark_unrecorded(ctx, ws);
        return SetAside::default();
    };
    let previous = ctx
        .store
        .read(|s| s.run_wrote.get(&ws.to_string_lossy().into_owned()).cloned())
        .unwrap_or_default();
    // Dependency directories the repo does not ignore (`status` never lists an ignored path).
    let dep_dir = |p: &str| {
        ancestors(p)
            .into_iter()
            .find(|d| DEP_DIRS.contains(&d.rsplit('/').next().unwrap_or(d)))
            .map(str::to_owned)
    };
    // A folder the run did not create (a tracked source folder named `target`) is not its install.
    let is_new = |d: &str| !before.contains_key(&format!("{DIR_KEY}{d}"));
    let deps: std::collections::BTreeSet<String> = after
        .keys()
        .filter_map(|p| dep_dir(p))
        .filter(|d| is_new(d))
        .collect();
    // Directories an earlier run set aside whole.
    let prev_dirs: std::collections::BTreeSet<String> = previous
        .files
        .keys()
        .filter_map(|k| k.strip_prefix(SET_ASIDE_DIR).map(str::to_owned))
        .collect();
    let in_prev = |p: &str| ancestors(p).iter().any(|d| prev_dirs.contains(*d));
    // Tracked files the run rewrote or deleted, clean when it began: back as committed.
    let mut restored: Vec<String> = vec![];
    let mut moved: Vec<String> = vec![];
    let mut left_dir: Option<PathBuf> = None;
    let mut binary: Vec<String> = vec![];
    if let Some(run_dir) = run_dir {
        let tracked: std::collections::BTreeSet<String> =
            tool::git(ws, &["ls-files", "-z", "--modified", "--deleted"])
                .await
                .map(|o| {
                    o.split('\0')
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
        let candidates: Vec<String> = after
            .keys()
            .filter(|p| !before.contains_key(*p) && tracked.contains(*p))
            .cloned()
            .collect();
        let candidates = if candidates.len() <= MAX_WROTE {
            candidates
        } else {
            vec![]
        };
        let dir = run_dir.join("left");
        let before_dirs: std::collections::BTreeSet<String> = before
            .keys()
            .map(|k| k.strip_prefix(DIR_KEY).unwrap_or(k).to_string())
            .collect();
        // One byte budget for the put-back and the moved files together.
        let mut budget = LEFT_BYTES_MAX;
        // Tracked files: save each, check it again, then put it back.
        let (ws2, dir2, secrets2) = (ws.to_path_buf(), dir.clone(), secrets.to_vec());
        let (saved, left_over, binary_saved) = tokio::task::spawn_blocking(move || {
            let mut budget = budget;
            let mut binary = vec![];
            let kept = keep_files(&ws2, &dir2, candidates, &mut budget, &secrets2, &mut binary);
            (kept, budget, binary)
        })
        .await
        .unwrap_or_default();
        binary.extend(binary_saved);
        budget = left_over;
        restored = put_back(ws, &saved).await;
        for p in &restored {
            after.remove(p);
        }
        // Untracked, not ignored files the run created, listed AFTER the put-back (a `.gitignore` the
        // run changed is back by now): moved out of the copy, or the agent's staging would sweep them
        // into a commit.
        let untracked: std::collections::BTreeSet<String> =
            tool::git(ws, &["ls-files", "-z", "--others", "--exclude-standard"])
                .await
                .map(|o| {
                    o.split('\0')
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
        let existing_dir = |d: &str| before.contains_key(&format!("{DIR_KEY}{d}"));
        // Moved only when it is the run's own data: the file lies under a folder that was not there
        // when the run began, or an earlier run of this worktree already moved or set aside that
        // path. A new file beside existing ones (the agent's or a subagent's source) stays.
        let is_runs = |p: &str| {
            let mut at = Path::new(p).parent();
            while let Some(d) = at.filter(|d| !d.as_os_str().is_empty()) {
                if !existing_dir(&d.to_string_lossy()) {
                    return true;
                }
                at = d.parent();
            }
            previous.files.contains_key(p) || previous.moved.iter().any(|m| m == p)
        };
        let created: Vec<String> = after
            .keys()
            .filter(|p| !before.contains_key(*p) && untracked.contains(*p) && is_runs(p))
            .cloned()
            .collect();
        let created = if created.len() <= MAX_WROTE {
            created
        } else {
            vec![]
        };
        if !created.is_empty() {
            let (ws3, dir3, secrets3) = (ws.to_path_buf(), dir.clone(), secrets.to_vec());
            let (gone, binary_moved) = tokio::task::spawn_blocking(move || {
                let mut budget = budget;
                let mut binary = vec![];
                let kept = keep_files(&ws3, &dir3, created, &mut budget, &secrets3, &mut binary);
                // The moved files leave the copy now (their copies are in `left/`).
                let gone = kept
                    .into_iter()
                    .filter(|p| remove_moved(&ws3, p, &before_dirs))
                    .collect::<Vec<String>>();
                (gone, binary)
            })
            .await
            .unwrap_or_default();
            moved = gone;
            binary.extend(binary_moved);
            for p in &moved {
                after.remove(p);
            }
        }
        if !restored.is_empty() || !moved.is_empty() {
            left_dir = Some(dir);
        }
    }
    let mut files: std::collections::BTreeMap<String, String> = after
        .into_iter()
        .filter(|(p, _)| {
            before
                .get(p)
                .is_none_or(|b| previous.files.get(p) == Some(b) || in_prev(p))
        })
        .collect();
    // What the run created (untracked, and not there when it began): the agent never guesses
    // whether a left file is the run's. A file an earlier run created and left stays marked.
    let untracked: std::collections::BTreeSet<String> =
        tool::git(ws, &["ls-files", "-z", "--others", "--exclude-standard"])
            .await
            .map(|o| {
                o.split('\0')
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
    let mut created: Vec<String> = files
        .keys()
        .filter(|p| {
            untracked.contains(*p)
                && (!before.contains_key(*p) || previous.created.contains(*p) || in_prev(p))
        })
        .cloned()
        .collect();
    // A folder set aside whole is one entry, not one per file (`npm ci` writes thousands): a
    // dependency folder the run made, one that an earlier run set aside whole and still holds
    // files, and the lowest new folder that alone passes the cap. A folder with fewer files may
    // hold the agent's own work beside the run's, so its files stay listed.
    let mut whole: std::collections::BTreeSet<String> = prev_dirs
        .iter()
        .filter(|d| files.keys().any(|p| ancestors(p).contains(&d.as_str())))
        .cloned()
        .collect();
    whole.extend(
        created
            .iter()
            .filter_map(|p| dep_dir(p))
            .filter(|d| is_new(d)),
    );
    let mut per_dir: std::collections::BTreeMap<&str, usize> = Default::default();
    for p in &created {
        if ancestors(p).iter().any(|d| whole.contains(*d)) {
            continue;
        }
        for d in ancestors(p).into_iter().filter(|d| is_new(d)) {
            *per_dir.entry(d).or_default() += 1;
        }
    }
    // The lowest folder that alone passes the cap: a higher one may hold the agent's own files.
    let over: Vec<&str> = per_dir
        .iter()
        .filter(|(_, n)| **n > MAX_WROTE)
        .map(|(d, _)| *d)
        .collect();
    let big: Vec<String> = over
        .iter()
        .filter(|d| !over.iter().any(|o| o.starts_with(&format!("{d}/"))))
        .map(|d| (*d).to_owned())
        .collect();
    whole.extend(big);
    let under = |p: &str| ancestors(p).iter().any(|d| whole.contains(*d));
    files.retain(|p, _| !under(p));
    created.retain(|p| !under(p));
    files.extend(
        whole
            .iter()
            .map(|d| (format!("{SET_ASIDE_DIR}{d}"), String::new())),
    );
    let note = (files.len() > MAX_WROTE).then(|| {
        format!(
            "The run left more than {MAX_WROTE} changed files in the worktree; none are set aside, so all of them count as uncommitted changes."
        )
    });
    if note.is_some() {
        files.clear();
        created.clear();
        // Nothing is recorded as the run's: what is dirty may be partly its, so the check must not
        // call these the agent's own.
        mark_unrecorded(ctx, ws);
    }
    files.extend(
        deps.iter()
            .map(|d| (format!("{DEP_KEY}{d}"), String::new())),
    );
    let mut gone = ctx.store.read(crate::store::State::folders);
    gone.retain(|p| !Path::new(p).exists());
    ctx.store.update(|s| {
        // A record of a worktree that is gone goes with it.
        s.run_wrote.retain(|p, _| !gone.contains(p));
        s.run_unrecorded.retain(|p| !gone.contains(p));
        s.run_wrote.insert(
            ws.to_string_lossy().into_owned(),
            crate::store::RunWrote {
                files,
                created,
                restored: restored.clone(),
                moved: moved.clone(),
                left_dir: left_dir.as_ref().map(|d| d.to_string_lossy().into_owned()),
            },
        );
    });
    SetAside {
        note,
        restored,
        moved,
        saved_in: left_dir,
        binary,
    }
}

/// Save each file of `list` under `dir`, within the byte budget, and keep those that still are what
/// was saved when looked at again (`recheck`).
fn keep_files(
    ws: &Path,
    dir: &Path,
    list: Vec<String>,
    budget: &mut u64,
    secrets: &[Named],
    binary: &mut Vec<String>,
) -> Vec<String> {
    let mut kept: Vec<(String, String)> = vec![];
    for p in list {
        let Some((hash, len, text)) = save_left(ws, dir, &p, secrets) else {
            continue;
        };
        if len > *budget {
            // Over the cap: left as it is, stays set aside.
            let _ = std::fs::remove_file(dir.join(&p));
            continue;
        }
        *budget -= len;
        if !text {
            binary.push(p.clone());
        }
        kept.push((p, hash));
    }
    recheck(ws, dir, kept, secrets)
}

/// Take a moved file out of the copy (its saved copy is in `left/`), and the directories it leaves
/// empty, unless the run's snapshot had a file in them. False when it could not be removed.
fn remove_moved(ws: &Path, rel: &str, before: &std::collections::BTreeSet<String>) -> bool {
    if std::fs::remove_file(ws.join(rel)).is_err() {
        return false;
    }
    let mut dir = Path::new(rel).parent();
    while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
        let prefix = format!("{}/", d.display());
        // A folder that was there when the run began (even empty) stays. A range query: the first
        // entry at or after the prefix is the only one that can start with it.
        if before.contains(d.to_string_lossy().as_ref())
            || before
                .range(prefix.clone()..)
                .next()
                .is_some_and(|b| b.starts_with(&prefix))
            || std::fs::remove_dir(ws.join(d)).is_err()
        {
            break;
        }
        dir = d.parent();
    }
    true
}

/// Right before the checkout: each saved file is hashed again. One whose content changed since its
/// save is saved again, and put back only if it holds still: `left/` always has the bytes that
/// the checkout replaces.
fn recheck(ws: &Path, dir: &Path, kept: Vec<(String, String)>, secrets: &[Named]) -> Vec<String> {
    kept.into_iter()
        .filter_map(|(p, hash)| {
            if fingerprint(&ws.join(&p)) == hash {
                return Some(p);
            }
            let (again, ..) = save_left(ws, dir, &p, secrets)?;
            (fingerprint(&ws.join(&p)) == again).then_some(p)
        })
        .collect()
}

/// Put the saved files back as committed: ONE `git checkout` with literal pathspecs (a name with
/// `[`, `*`, `?` or a leading `:` is a name, not a pattern), the paths on stdin. An old git without
/// `--pathspec-from-file`, or a refusal of the batch, falls back to one literal checkout per file.
/// The paths that are back.
async fn put_back(ws: &Path, paths: &[String]) -> Vec<String> {
    if paths.is_empty() {
        return vec![];
    }
    let mut list = paths.join("\0").into_bytes();
    list.push(0);
    let batch = tool::run(
        "git",
        &[
            "--literal-pathspecs",
            "checkout",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        Some(ws),
        Some(&list),
        "TOOL_MISSING",
    )
    .await;
    if batch.is_ok_and(|o| o.ok()) {
        return paths.to_vec();
    }
    for p in paths {
        let _ = tool::git(ws, &["--literal-pathspecs", "checkout", "--", p]).await;
    }
    // Which are back, whatever the batch or the single checkouts answered: the ones git no longer
    // lists as modified or deleted.
    let still: std::collections::BTreeSet<String> =
        tool::git(ws, &["ls-files", "-z", "--modified", "--deleted"])
            .await
            .map(|o| o.split('\0').map(str::to_owned).collect())
            .unwrap_or_default();
    paths
        .iter()
        .filter(|p| !still.contains(*p))
        .cloned()
        .collect()
}

/// Every parent of `rel` that exists in `ws` is a real directory (not a file, not a symlink).
fn parents_are_directories(ws: &Path, rel: &str) -> bool {
    let mut at = ws.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts[..parts.len().saturating_sub(1)] {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return false,
            // A parent that is gone too: the whole directory was deleted.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    true
}

/// Keep what the run left of one tracked file under `dir` (0600, folders 0700): the hash of what was
/// kept (`-` for a deletion: nothing to keep) and its size. None when it can't be kept: the file
/// then stays as the run left it.
/// The copy is WRITTEN with the run's secret values replaced (a `${…}` the run resolved would
/// otherwise sit there in the clear, for anyone who reads `left/`); putting a file back uses
/// `git checkout`, never this copy. The hash returned is of the SOURCE bytes, so the guard that
/// looks at the file again compares what is really there. A file that is not text is kept as its
/// bytes (nothing to replace in them; `check::read` refuses it, and the folder is 0700): the run's
/// binary data still leaves the copy, and a tracked one is still put back. The last value says
/// whether it is text.
fn save_left(ws: &Path, dir: &Path, rel: &str, secrets: &[Named]) -> Option<(String, u64, bool)> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let from = ws.join(rel);
    let meta = match std::fs::symlink_metadata(&from) {
        Ok(m) => m,
        // Deleted: only when it is NotFound and no parent that exists is a file or a link (a file
        // where a directory was is the run's own data: it is not for a checkout to remove).
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && parents_are_directories(ws, rel) => {
            return Some(("-".to_string(), 0, true));
        }
        Err(_) => return None,
    };
    if !meta.is_file() || meta.len() > HASH_LIMIT {
        return None;
    }
    let to = dir.join(rel);
    let mut dirs = std::fs::DirBuilder::new();
    dirs.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dirs, 0o700);
    dirs.create(to.parent()?).ok()?;
    let bytes = crate::bounded::plain(&from, HASH_LIMIT).ok()?;
    let text = std::str::from_utf8(&bytes).ok();
    let kept = match text {
        Some(t) => redact_named(
            t,
            &secrets
                .iter()
                .map(|(n, v)| (n.as_deref(), v.as_str()))
                .collect::<Vec<_>>(),
        )
        .into_bytes(),
        None => bytes.clone(),
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&to)
        .and_then(|mut f| f.write_all(&kept))
        .ok()?;
    Some((
        hex::encode(Sha256::digest(&bytes)),
        bytes.len() as u64,
        text.is_some(),
    ))
}

/// The changed paths of the worktree that are the agent's: not what the last local run left
/// there (a path counts again once its content is not what the run left). None when git
/// can't say: that counts as dirty.
pub async fn dirty_paths(ctx: &Ctx, ws: &Path) -> Option<Vec<String>> {
    dirty_split(ctx, ws).await.map(|(agent, _)| agent)
}

/// A run ended in `ws` without its leftovers recorded: until the worktree is clean, what is
/// dirty there may be partly the run's.
pub(crate) fn mark_unrecorded(ctx: &Ctx, ws: &Path) {
    ctx.store
        .update(|s| s.run_unrecorded.insert(ws.to_string_lossy().into_owned()));
}

/// Set-aside paths that are tracked and modified or deleted now (a rebase, merge or checkout
/// would stop on them).
pub async fn tracked_aside_dirty(ctx: &Ctx, ws: &Path) -> bool {
    let aside: Vec<String> = ctx.store.read(|s| {
        s.run_wrote
            .get(&ws.to_string_lossy().into_owned())
            .map(|w| w.files.keys().cloned().collect())
            .unwrap_or_default()
    });
    if aside.is_empty() {
        return false;
    }
    tool::git(ws, &["ls-files", "-z", "--modified", "--deleted"])
        .await
        .is_ok_and(|o| o.split('\0').any(|p| aside.iter().any(|a| a == p)))
}

/// The folders the last run's record sets aside whole.
pub fn whole_dirs(ctx: &Ctx, ws: &Path) -> Vec<String> {
    ctx.store.read(|s| {
        s.run_wrote
            .get(&ws.to_string_lossy().into_owned())
            .map(|w| {
                w.files
                    .keys()
                    .filter_map(|k| k.strip_prefix(SET_ASIDE_DIR).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The dependency directories the last run left in `ws` that the repo does not ignore.
pub async fn unignored_deps(ctx: &Ctx, ws: &Path) -> Vec<String> {
    let recorded: Vec<String> = ctx.store.read(|s| {
        s.run_wrote
            .get(&ws.to_string_lossy().into_owned())
            .map(|w| {
                w.files
                    .keys()
                    .filter_map(|k| k.strip_prefix(DEP_KEY).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    });
    let mut out = vec![];
    for d in recorded {
        let seen = tool::git(
            ws,
            &["ls-files", "--others", "--exclude-standard", "--", &d],
        )
        .await;
        if seen.is_ok_and(|o| !o.trim().is_empty()) {
            out.push(d);
        }
    }
    out
}

/// The worktree has a run's unrecorded leftovers (see `mark_unrecorded`).
pub fn unrecorded(ctx: &Ctx, ws: &Path) -> bool {
    ctx.store.read(|s| {
        s.run_unrecorded
            .contains(&ws.to_string_lossy().into_owned())
    })
}

/// The workspace is the person's own folder (checkout mode), not a worktree of the worker's.
pub(crate) fn is_persons_folder(ctx: &Ctx, ws: &Path) -> bool {
    ctx.store
        .read(|s| s.project.as_ref().is_some_and(|p| Path::new(&p.path) == ws))
}

/// `(the agent's changed paths, the paths set aside as the last run's)`; None when git can't say.
pub async fn dirty_split(ctx: &Ctx, ws: &Path) -> Option<(Vec<String>, Vec<String>)> {
    let left = ctx
        .store
        .read(|s| s.run_wrote.get(&ws.to_string_lossy().into_owned()).cloned())
        .filter(|_| !is_persons_folder(ctx, ws));
    // A worktree no run has left anything in (an empty record is none): every changed path is the
    // agent's, and nothing is read. With a record, only its paths are.
    let left = left.filter(|l| !l.files.is_empty());
    let now = match &left {
        Some(l) => dirty_entries(ws, Fingerprints::Only(&l.files)).await?,
        None => dirty_entries(ws, Fingerprints::None).await?,
    };
    let left = left.unwrap_or_default();
    let (aside, agent): (Vec<_>, Vec<_>) = now.into_iter().partition(|(p, h)| {
        left.files.get(p) == Some(h)
            || ancestors(p)
                .iter()
                .any(|d| left.files.contains_key(&format!("{SET_ASIDE_DIR}{d}")))
    });
    // Nothing of the agent's is dirty: whatever a run left unrecorded is gone or set aside.
    if agent.is_empty() && unrecorded(ctx, ws) {
        ctx.store
            .update(|s| s.run_unrecorded.remove(&ws.to_string_lossy().into_owned()));
    }
    Some((
        agent.into_iter().map(|(p, _)| p).collect(),
        aside.into_iter().map(|(p, _)| p).collect(),
    ))
}
#[cfg(test)]
mod tests {
    use super::{recheck, save_left};
    use crate::redact::redact;

    #[test]
    fn a_kept_copy_names_the_variable_a_value_came_from() {
        let ws = tempfile::tempdir().unwrap();
        let left = tempfile::tempdir().unwrap();
        std::fs::write(
            ws.path().join("c.yaml"),
            "level: info\nsee the info page\nkey: sk_live_abcdef\n",
        )
        .unwrap();
        let secrets = vec![
            (Some("LOG_LEVEL".to_string()), "info".to_string()),
            (None, "sk_live_abcdef".to_string()),
        ];
        save_left(ws.path(), left.path(), "c.yaml", &secrets).unwrap();
        assert_eq!(
            std::fs::read_to_string(left.path().join("c.yaml")).unwrap(),
            "level: [redacted:LOG_LEVEL]\nsee the [redacted:LOG_LEVEL] page\nkey: [redacted]\n"
        );
    }

    #[test]
    fn a_short_value_inside_a_longer_secret_does_not_leave_the_secret_in_the_clear() {
        let key = "sk_test_51NabcSECRETPART";
        let secrets = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let text = format!("key: {key}");
        assert_eq!(redact(&text, &secrets(&["test", key])), "key: [redacted]");
        let url = "postgres://app:Hunter2pw@db.example.com/app";
        assert_eq!(
            redact(&format!("url: {url}"), &secrets(&["app", url, "app"])),
            "url: [redacted]"
        );
        // The same through a kept copy.
        let ws = tempfile::tempdir().unwrap();
        let left = tempfile::tempdir().unwrap();
        std::fs::write(
            ws.path().join("c.yaml"),
            format!("key: {key}\nurl: {url}\n"),
        )
        .unwrap();
        save_left(
            ws.path(),
            left.path(),
            "c.yaml",
            &secrets(&["test", "app", key, url])
                .into_iter()
                .map(|v| (None, v))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(left.path().join("c.yaml")).unwrap(),
            "key: [redacted]\nurl: [redacted]\n"
        );
    }

    #[test]
    fn a_file_changed_between_its_save_and_the_checkout_is_saved_again() {
        let ws = tempfile::tempdir().unwrap();
        let left = tempfile::tempdir().unwrap();
        std::fs::write(ws.path().join("a.yaml"), "as the run left it\n").unwrap();
        std::fs::write(ws.path().join("b.yaml"), "unchanged\n").unwrap();
        let kept: Vec<(String, String)> = ["a.yaml", "b.yaml"]
            .iter()
            .map(|p| {
                (
                    p.to_string(),
                    save_left(ws.path(), left.path(), p, &[]).unwrap().0,
                )
            })
            .collect();
        // The agent edits one of them after it was saved.
        std::fs::write(ws.path().join("a.yaml"), "the agent's edit\n").unwrap();
        let back = recheck(ws.path(), left.path(), kept, &[]);
        assert_eq!(back, vec!["a.yaml", "b.yaml"]);
        // What the checkout will replace is what `left/` holds.
        assert_eq!(
            std::fs::read_to_string(left.path().join("a.yaml")).unwrap(),
            "the agent's edit\n"
        );
    }

    #[test]
    fn the_kept_copy_has_secrets_replaced_and_the_guard_compares_the_source() {
        let ws = tempfile::tempdir().unwrap();
        let left = tempfile::tempdir().unwrap();
        let secrets = vec![(None, "pg-pass-xyz".to_string())];
        std::fs::write(
            ws.path().join("c.yaml"),
            "url: postgres://u:pg-pass-xyz@h/db\n",
        )
        .unwrap();
        let (hash, ..) = save_left(ws.path(), left.path(), "c.yaml", &secrets).unwrap();
        let kept = std::fs::read_to_string(left.path().join("c.yaml")).unwrap();
        assert!(!kept.contains("pg-pass-xyz"), "{kept}");
        // The source is unchanged: the guard passes, though the copy differs from it.
        let back = recheck(
            ws.path(),
            left.path(),
            vec![("c.yaml".into(), hash.clone())],
            &secrets,
        );
        assert_eq!(back, vec!["c.yaml"]);
        // The source changed since the save: caught, saved again (still redacted).
        std::fs::write(ws.path().join("c.yaml"), "url: other pg-pass-xyz\n").unwrap();
        let back = recheck(
            ws.path(),
            left.path(),
            vec![("c.yaml".into(), hash)],
            &secrets,
        );
        assert_eq!(back, vec!["c.yaml"]);
        let kept = std::fs::read_to_string(left.path().join("c.yaml")).unwrap();
        assert!(kept.contains("other") && !kept.contains("pg-pass-xyz"));
    }
}
