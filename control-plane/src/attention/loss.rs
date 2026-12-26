//! What a held delete would take off the disk, and whether git has all of it. Only read: nothing of
//! the call runs, and nothing the repository configures does either. `git status` and `git diff` run
//! the filters and the file monitor a repository names, and here nobody has allowed anything yet, so
//! git only lists what the commit has and the files are compared by their own hash.
//!
//! What cannot be told for certain is not told.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha256;

/// The most entries that are looked at. A folder with more is not counted.
const ENTRIES_MAX: usize = 100_000;
/// The largest file that is compared with the commit's. A larger one is not known.
const FILE_MAX: u64 = 64 << 20;

/// Whether what goes comes back from git.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Undo {
    Git,
    No,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Folder,
    Several,
}

/// What goes, counted on the disk. A link counts as one file, a folder as none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    pub kind: Kind,
    pub count: u64,
    pub bytes: u64,
    /// `None` when nothing goes: the folder is empty.
    pub undo: Option<Undo>,
    /// How many do not come back; `None` with [`Undo::No`] when that is certain only of some.
    pub not_in_git: Option<u64>,
}

struct File {
    path: PathBuf,
    bytes: u64,
    link: bool,
}

/// What the files of a call are to git.
#[derive(Default)]
struct Tally {
    kept: u64,
    lost: u64,
    unsure: u64,
}

/// Counts `paths`. `None` when what goes is not certain: a link in the place of a path, a folder the
/// call would refuse to take, one that cannot be read, or more than there is time to count.
pub fn count(paths: &[String], recursive: bool, until: Instant) -> Option<Loss> {
    let mut targets: Vec<PathBuf> = Vec::new();
    for path in paths {
        let path = Path::new(path);
        // The folder of the path is where its links lead; the path itself is not followed.
        let whole = match std::fs::canonicalize(path.parent()?) {
            Ok(folder) => folder.join(path.file_name()?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        match std::fs::symlink_metadata(&whole) {
            Ok(meta) if meta.file_type().is_symlink() => return None,
            Ok(_) => targets.push(whole),
            // What is not there takes nothing with it.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    targets.sort();
    // A path inside another goes with it. The order puts a folder before what is in it.
    let mut apart: Vec<PathBuf> = Vec::new();
    for target in targets {
        if !apart.iter().any(|other| target.starts_with(other)) {
            apart.push(target);
        }
    }
    if apart.is_empty() {
        return None;
    }
    let mut looked = 0;
    let (mut count, mut bytes) = (0, 0);
    let mut tally = Tally::default();
    // The files each repository has to answer for.
    let mut asked: BTreeMap<PathBuf, Vec<File>> = BTreeMap::new();
    let mut folder = false;
    for target in &apart {
        let own = std::fs::symlink_metadata(target).ok()?;
        folder = own.is_dir();
        let mut found = Found::default();
        if own.is_dir() {
            if !recursive && std::fs::read_dir(target).ok()?.next().is_some() {
                return None;
            }
            walk(target, &mut looked, until, &mut found)?;
        } else {
            found.files.push(File {
                path: target.clone(),
                bytes: own.len(),
                link: false,
            });
        }
        count += found.files.len() as u64;
        bytes += found.files.iter().map(|file| file.bytes).sum::<u64>();
        let of = repository(target.parent()?);
        for file in found.files {
            match &of {
                Repository::None => tally.lost += 1,
                _ if found.apart.iter().any(|f| file.path.starts_with(f)) => tally.unsure += 1,
                Repository::At(root) => asked.entry(root.clone()).or_default().push(file),
            }
        }
    }
    for (root, files) in asked {
        compare(&root, files, until, &mut tally);
    }
    if Instant::now() >= until {
        return None;
    }
    let undo = match tally {
        _ if count == 0 => None,
        Tally { lost: 1.., .. } => Some(Undo::No),
        Tally { unsure: 1.., .. } => Some(Undo::Unknown),
        _ => Some(Undo::Git),
    };
    Some(Loss {
        kind: match (paths.len(), folder) {
            (2.., _) => Kind::Several,
            (_, true) => Kind::Folder,
            (_, false) => Kind::File,
        },
        count,
        bytes,
        undo,
        not_in_git: (undo == Some(Undo::No) && tally.unsure == 0).then_some(tally.lost),
    })
}

#[derive(Default)]
struct Found {
    files: Vec<File>,
    /// Folders whose history is somewhere else: a submodule, a worktree.
    apart: Vec<PathBuf>,
}

/// Every file under `top`, links not followed. `None` when a folder cannot be read, or there are too
/// many.
fn walk(top: &Path, looked: &mut usize, until: Instant, found: &mut Found) -> Option<()> {
    let mut left = vec![top.to_owned()];
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(&folder).ok()? {
            *looked += 1;
            if *looked > ENTRIES_MAX || (looked.is_multiple_of(256) && Instant::now() >= until) {
                return None;
            }
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            if entry.file_name() == ".git" && !kind.is_dir() {
                found.apart.push(folder.clone());
            }
            if kind.is_dir() {
                left.push(entry.path());
                continue;
            }
            found.files.push(File {
                path: entry.path(),
                bytes: entry.metadata().ok()?.len(),
                link: kind.is_symlink(),
            });
        }
    }
    Some(())
}

#[derive(PartialEq, Eq)]
enum Repository {
    /// The folder is in no repository, or in the history of one.
    None,
    At(PathBuf),
}

/// The repository `folder` is in: the nearest folder above with a `.git`.
fn repository(folder: &Path) -> Repository {
    if folder.components().any(|part| part.as_os_str() == ".git") {
        return Repository::None;
    }
    folder
        .ancestors()
        .find(|above| std::fs::symlink_metadata(above.join(".git")).is_ok())
        .map_or(Repository::None, |root| Repository::At(root.to_owned()))
}

/// A git that only reads, runs nothing of the repository and asks nobody for what is missing.
fn git(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "none")
        .env("GIT_TERMINAL_PROMPT", "0")
        // A `.git` that is not a repository is not a reason to answer for the one above it.
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap_or(root))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for inherited in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        command.env_remove(inherited);
    }
    command
}

/// Its answer, with `input` given to it; `None` when it failed or there was no time left.
fn answer(mut command: Command, input: Vec<u8>, until: Instant) -> Option<(bool, Vec<u8>)> {
    let mut child = command.stdin(Stdio::piped()).spawn().ok()?;
    let (mut to, mut from) = (child.stdin.take()?, child.stdout.take()?);
    let write = std::thread::spawn(move || {
        let _ = to.write_all(&input);
    });
    let read = std::thread::spawn(move || {
        let mut out = Vec::new();
        from.read_to_end(&mut out).map(|_| out)
    });
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let _ = write.join();
    let out = read.join().ok()?.ok()?;
    Some((status.success(), out))
}

/// A path as git writes it. Only where the two are the same bytes: elsewhere it is not known.
fn bytes_of(path: &Path) -> Option<Vec<u8>> {
    #[cfg(unix)]
    return Some(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec());
    #[cfg(not(unix))]
    return path.to_str().and(None);
}

/// Tells which of `files` the commit of `root` has as they are now.
fn compare(root: &Path, files: Vec<File>, until: Instant, tally: &mut Tally) {
    let all = files.len() as u64;
    let Some(commit) = committed(root, &files, until) else {
        tally.unsure += all;
        return;
    };
    // Its bytes are not the commit's: changed, unless git changes them on their way in.
    let mut differ: Vec<Vec<u8>> = Vec::new();
    for file in files {
        let Some(name) = file.path.strip_prefix(root).ok().and_then(bytes_of) else {
            tally.unsure += 1;
            continue;
        };
        let Some(id) = commit.get(&name) else {
            // A Mac may write a name in other bytes than the commit has.
            match cfg!(target_os = "macos") && !name.is_ascii() {
                true => tally.unsure += 1,
                false => tally.lost += 1,
            }
            continue;
        };
        if Instant::now() >= until {
            return;
        }
        match hashed(&file, id.len()) {
            None => tally.unsure += 1,
            Some(found) if found.raw == *id => tally.kept += 1,
            // The same but for the line ends, which git may give back.
            Some(found) if found.lines.as_ref() == Some(id) => tally.unsure += 1,
            Some(_) => differ.push(name),
        }
    }
    let changed = differ.len() as u64;
    match (changed > 0).then(|| transformed(root, &differ, until)) {
        None => {}
        Some(Some(transformed)) => {
            tally.unsure += transformed;
            tally.lost += changed - transformed;
        }
        Some(None) => tally.unsure += changed,
    }
}

/// The files under what is deleted that the commit has, with their ids in hexadecimal; empty in a
/// repository with no commit, `None` when git does not say.
fn committed(root: &Path, files: &[File], until: Instant) -> Option<HashMap<Vec<u8>, String>> {
    let head = git(root, &["rev-parse", "-q", "--verify", "HEAD"]);
    let (found, id) = answer(head, vec![], until)?;
    if !found {
        // No commit yet and "I will not read this repository" fail alike: only the first knows where it is.
        let (known, _) = answer(git(root, &["rev-parse", "--git-dir"]), vec![], until)?;
        let (named, _) = answer(git(root, &["symbolic-ref", "-q", "HEAD"]), vec![], until)?;
        return (known && named).then(HashMap::new);
    }
    let id = String::from_utf8(id).ok()?;
    // The folder all of them are in: git lists no more than it.
    let mut under = files.first()?.path.parent()?;
    while !files.iter().all(|file| file.path.starts_with(under)) {
        under = under.parent()?;
    }
    let under = under.strip_prefix(root).ok()?;
    let mut list = git(root, &["ls-tree", "-r", "-z", "--full-tree", id.trim()]);
    list.env("GIT_LITERAL_PATHSPECS", "1");
    if under != Path::new("") {
        // With the slash that ends it: what is in the folder.
        list.arg("--").arg(under.join(""));
    }
    let (read, out) = answer(list, vec![], until)?;
    let mut commit = HashMap::new();
    // `<mode> <type> <id>\t<path>`
    for entry in out
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let tab = entry.iter().position(|byte| *byte == b'\t')?;
        let mut said = entry[..tab].split(|byte| *byte == b' ');
        let (kind, id) = (said.nth(1)?, said.next()?);
        if kind == b"blob" {
            let id = String::from_utf8(id.to_vec()).ok()?;
            commit.insert(entry[tab + 1..].to_vec(), id);
        }
    }
    read.then_some(commit)
}

/// The ids git would give a file: with its bytes as they are and, when it has any `\r\n`, with `\n`.
struct Hashed {
    raw: String,
    lines: Option<String>,
}

fn hashed(file: &File, id_len: usize) -> Option<Hashed> {
    let hash = |content: &[u8]| {
        let head = format!("blob {}\0", content.len());
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect();
        match id_len {
            40 => Some(hex(&Sha1::new()
                .chain_update(head)
                .chain_update(content)
                .finalize())),
            64 => Some(hex(&Sha256::new()
                .chain_update(head)
                .chain_update(content)
                .finalize())),
            _ => None,
        }
    };
    if file.link {
        let to = std::fs::read_link(&file.path).ok()?;
        return Some(Hashed {
            raw: hash(&bytes_of(&to)?)?,
            lines: None,
        });
    }
    // Only a file has bytes to read: a pipe would wait for somebody to write.
    let now = std::fs::symlink_metadata(&file.path).ok()?;
    if !now.is_file() || now.len() > FILE_MAX {
        return None;
    }
    let content = std::fs::read(&file.path).ok()?;
    let ends = content.windows(2).any(|two| two == b"\r\n");
    let lines = ends.then(|| {
        let mut out = Vec::with_capacity(content.len());
        let mut rest = content.iter().copied().peekable();
        while let Some(byte) = rest.next() {
            if byte != b'\r' || rest.peek() != Some(&b'\n') {
                out.push(byte);
            }
        }
        out
    });
    Some(Hashed {
        raw: hash(&content)?,
        lines: lines.and_then(|lines| hash(&lines)),
    })
}

/// How many of `names` git writes in other bytes than the file has (a filter as LFS, an encoding).
/// Reads the attributes only: no filter runs.
fn transformed(root: &Path, names: &[Vec<u8>], until: Instant) -> Option<u64> {
    let ask = [
        "check-attr",
        "-z",
        "--stdin",
        "filter",
        "ident",
        "working-tree-encoding",
    ];
    let mut input = Vec::new();
    for name in names {
        input.extend_from_slice(name);
        input.push(0);
    }
    let (read, out) = answer(git(root, &ask), input, until)?;
    let said: Vec<&[u8]> = out.split(|byte| *byte == 0).collect();
    // `<path> <attribute> <value>` over and over.
    let mut found: Vec<&[u8]> = said
        .chunks_exact(3)
        .filter(|one| one[2] != b"unspecified" && one[2] != b"unset")
        .map(|one| one[0])
        .collect();
    found.dedup();
    read.then_some(found.len() as u64)
}

#[cfg(all(test, unix))]
#[path = "loss_tests.rs"]
mod tests;
