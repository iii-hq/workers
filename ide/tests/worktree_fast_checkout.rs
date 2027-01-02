// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! The fast checkout against what plain `git worktree add` writes, on real
//! repositories. Without copy-on-write (`TMPDIR` on ext4, say) the tests that
//! need a clone skip themselves; those for the way back to plain git run. With
//! `III_TEST_MUST_CLONE` set, as in CI, a skip is a failure, and the
//! disk space is measured too.
#![cfg(unix)]

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use ide::config::ShellConfig;
use ide::worktree::{CheckoutCache, Filled};

/// The worker's own defaults: git gets PATH, HOME and the locale.
fn cfg() -> ShellConfig {
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn git(cwd: &Path, args: &[&str]) -> String {
    let mut git = Command::new("git");
    // A hook that starts these tests has some, and they name its repository.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let out = git
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        // `status` must not put an index right before it was looked at.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn write(path: &Path, text: &str, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Asks the system's own `cp`, not the code under test.
fn copy_on_write(dir: &Path) -> bool {
    let (from, to) = (dir.join("cow"), dir.join("cow-copy"));
    fs::write(&from, "x").unwrap();
    let mac = cfg!(target_os = "macos");
    let mut cp = Command::new("cp");
    cp.arg(if mac { "-c" } else { "--reflink=always" });
    let done = cp.args([&from, &to]).output();
    let _ = fs::remove_file(&from);
    let _ = fs::remove_file(&to);
    done.is_ok_and(|out| out.status.success())
}

fn must_clone() -> bool {
    std::env::var_os("III_TEST_MUST_CLONE").is_some()
}

/// How many KiB of the disk `make` takes, and how long. Asks `df`: a clone shows
/// its full size everywhere else.
async fn cost(dir: &Path, make: impl Future<Output = ()>) -> (i64, Duration) {
    let free = || {
        assert!(Command::new("sync").status().unwrap().success());
        let out = Command::new("df").arg("-kP").arg(dir).output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        let free = out.lines().last().unwrap().split_whitespace().nth(3);
        free.unwrap().parse::<i64>().unwrap()
    };
    let before = free();
    let start = Instant::now();
    make.await;
    let took = start.elapsed();
    (before - free(), took)
}

struct Fixture {
    _dir: tempfile::TempDir,
    top: PathBuf,
    repo: PathBuf,
    kept: PathBuf,
    cache: CheckoutCache,
    clones: bool,
}

impl Fixture {
    fn new() -> Self {
        Self::with(&[])
    }

    fn with(init: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let repo = top.join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &[&["init", "-q", "-b", "main"][..], init].concat());
        git(&repo, &["config", "filter.probe.smudge", "cat"]);
        git(&repo, &["config", "filter.probe.clean", "cat"]);
        let attributes = "*.bat text eol=crlf\n*.gen filter=probe\n";
        write(&repo.join(".gitattributes"), attributes, 0o644);
        write(&repo.join("README.md"), "# test\n", 0o644);
        write(&repo.join("run.bat"), "echo hi\r\n", 0o644);
        write(&repo.join("src/tool.sh"), "#!/bin/sh\n", 0o755);
        write(&repo.join("src/deep/ünï code.txt"), "", 0o644);
        symlink("README.md", repo.join("link")).unwrap();
        symlink("no/such/file", repo.join("src/dangling")).unwrap();
        let this = Self {
            clones: copy_on_write(&top),
            cache: CheckoutCache::new(top.join("kept")),
            kept: top.join("kept"),
            _dir: dir,
            top,
            repo,
        };
        this.commit();
        this
    }

    fn commit(&self) {
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-qm", "change"]);
    }

    /// `false`, and says so, where the disk cannot clone.
    fn can_clone(&self) -> bool {
        assert!(self.clones || !must_clone(), "no copy-on-write here");
        if !self.clones {
            eprintln!("skipped: no copy-on-write in {}", self.top.display());
        }
        self.clones
    }

    fn plain(&self, name: &str) -> PathBuf {
        let path = self.top.join(name);
        let folder = path.to_str().unwrap();
        let add = ["worktree", "add", "-q", "-b", name];
        git(&self.repo, &[&add[..], &[folder, "main"]].concat());
        path
    }

    async fn fill(&self, name: &str) -> (PathBuf, Filled) {
        let path = self.top.join(name);
        let folder = path.to_str().unwrap();
        let add = ["worktree", "add", "-q", "--no-checkout", "-b", name];
        git(&self.repo, &[&add[..], &[folder, "main"]].concat());
        let filled = self.cache.fill(&path, &cfg()).await;
        (path, filled)
    }

    async fn remember_main(&self) {
        self.cache.remember(&self.plain("first"), &cfg()).await;
    }

    /// A filled worktree that is what plain git makes.
    async fn assert_fills(&self, name: &str) -> PathBuf {
        let (path, filled) = self.fill(name).await;
        assert!(matches!(filled, Filled::Yes { .. }));
        self.assert_like_plain(&path, name);
        path
    }

    fn assert_like_plain(&self, path: &Path, name: &str) {
        let plain = self.plain(&format!("{name}-plain"));
        assert_eq!(git(path, &["status", "--porcelain", "--ignored"]), "");
        assert_eq!(snapshot(path), snapshot(&plain));
        assert_eq!(git(path, &["rev-parse", "--abbrev-ref", "HEAD"]), name);
        let listed = |path: &Path| git(path, &["ls-files", "--stage"]);
        assert_eq!(listed(path), listed(&plain));
    }

    /// Nothing is handed out, and the worktree can be taken back.
    async fn assert_falls_back(&self, name: &str) {
        let (path, filled) = self.fill(name).await;
        assert_eq!(filled, Filled::No);
        let folder = path.to_str().unwrap();
        git(&self.repo, &["worktree", "remove", "--force", folder]);
        git(&self.repo, &["branch", "-qD", name]);
        assert!(!path.exists());
        assert_eq!(git(&self.plain(name), &["status", "--porcelain"]), "");
    }

    /// The folder of the one repository in the cache.
    fn bucket(&self) -> Option<PathBuf> {
        let mut buckets = names(&self.kept);
        buckets.retain(|name| !name.contains(".trash-"));
        assert!(buckets.len() < 2, "{buckets:?}");
        Some(self.kept.join(buckets.pop()?))
    }

    fn entries(&self) -> Vec<PathBuf> {
        let Some(bucket) = self.bucket() else {
            return Vec::new();
        };
        let mut kept = names(&bucket);
        kept.retain(|name| !name.contains(".trash-") && !name.starts_with('.'));
        kept.iter().map(|name| bucket.join(name)).collect()
    }
}

fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
    entries.map(name).collect()
}

/// Every file and folder with its type, mode and content.
fn snapshot(root: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
    walkdir::WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| entry.path() != root.join(".git"))
        .map(|entry| {
            let kind = entry.file_type();
            let content = if kind.is_symlink() {
                let target = fs::read_link(entry.path()).unwrap();
                target.as_os_str().as_bytes().to_vec()
            } else if kind.is_file() {
                fs::read(entry.path()).unwrap()
            } else {
                Vec::new()
            };
            let path = entry.path().strip_prefix(root).unwrap().to_path_buf();
            (path, entry.metadata().unwrap().mode(), content)
        })
        .collect()
}

/// Git would not have to read a single file again.
fn assert_index_fits(worktree: &Path) {
    let out = git(
        worktree,
        &["-c", "core.quotePath=false", "ls-files", "--debug"],
    );
    let mut file = PathBuf::new();
    let mut seen = 0;
    for line in out.lines() {
        if !line.starts_with(' ') {
            file = worktree.join(line);
        } else if let Some((_, ino)) = line.split_once("ino: ") {
            let real = fs::symlink_metadata(&file).unwrap().ino() as u32;
            assert_eq!(ino.trim(), real.to_string(), "{}", file.display());
            seen += 1;
        }
    }
    assert!(seen > 5, "{out}");
}

fn age(path: &Path, by: Duration) {
    let file = fs::File::open(path).unwrap();
    file.set_modified(SystemTime::now() - by).unwrap();
}

#[tokio::test]
async fn a_clone_is_what_plain_git_writes() {
    let f = Fixture::new();
    f.remember_main().await;
    if !f.can_clone() {
        assert!(f.entries().is_empty());
        return f.assert_falls_back("fast").await;
    }
    let fast = f.assert_fills("fast").await;
    assert_index_fits(&fast);

    // Its own files: an edit reaches neither the kept checkout nor others.
    fs::write(fast.join("README.md"), "changed\n").unwrap();
    f.assert_fills("next").await;
}

#[tokio::test]
async fn moving_a_kept_checkout_does_not_run_the_start_branchs_index_hook() {
    let f = Fixture::new();
    if !f.can_clone() {
        return;
    }
    git(&f.repo, &["switch", "-qc", "topic"]);
    let hook = "hooks/post-index-change";
    write(&f.repo.join(hook), "#!/bin/sh\ntouch ran\n", 0o755);
    f.commit();
    git(&f.repo, &["switch", "-q", "main"]);
    git(&f.repo, &["config", "core.hooksPath", "hooks"]);
    f.remember_main().await;
    assert_eq!(f.entries().len(), 1);
    let path = f.top.join("fast");
    git(
        &f.repo,
        &[
            "worktree",
            "add",
            "-q",
            "--no-checkout",
            path.to_str().unwrap(),
            "topic",
        ],
    );
    // Only the move from main to topic writes the hook.
    let filled = f.cache.fill(&path, &cfg()).await;
    assert_eq!(filled, Filled::Yes { own: 4096 });
    assert!(path.join(hook).is_file());
    assert!(!path.join("ran").exists());
}

#[tokio::test]
async fn an_older_checkout_is_moved_to_the_new_tree() {
    let f = Fixture::new();
    f.remember_main().await;
    write(&f.repo.join("README.md"), "# newer\n", 0o755);
    write(&f.repo.join("src/new/added.txt"), "new\n", 0o644);
    fs::remove_file(f.repo.join("run.bat")).unwrap();
    f.commit();
    if f.can_clone() {
        f.assert_fills("fast").await;
        // Close enough to the kept one: no second checkout.
        f.cache.remember(&f.top.join("fast"), &cfg()).await;
        assert_eq!(f.entries().len(), 1);
        // One file is new and one has other content: they share nothing.
        let (_, filled) = f.fill("again").await;
        assert_eq!(filled, Filled::Yes { own: 2 * 4096 });
    }
}

#[tokio::test]
async fn a_far_newer_tree_is_kept_too() {
    let f = Fixture::new();
    f.remember_main().await;
    for n in 0..600 {
        write(&f.repo.join(format!("many/{n}.txt")), &n.to_string(), 0o644);
    }
    f.commit();
    if f.can_clone() {
        f.cache.remember(&f.plain("second"), &cfg()).await;
        assert_eq!(f.entries().len(), 2);
        assert_index_fits(&f.assert_fills("fast").await);
    }
}

/// What each of these changes makes the kept checkout of `main` useless.
#[tokio::test]
async fn what_no_longer_fits_is_left_to_git() {
    type Change = (&'static str, fn(&Fixture));
    let changes: [Change; 10] = [
        ("settings", |f| {
            git(&f.repo, &["config", "core.autocrlf", "true"]);
        }),
        ("attributes-of-the-repository", |f| {
            let file = f.repo.join(".git/info/attributes");
            write(&file, "*.md text eol=crlf\n", 0o644);
        }),
        ("attributes-between-trees", |f| {
            let file = f.repo.join("src/.gitattributes");
            write(&file, "*.sh text eol=crlf\n", 0o644);
            f.commit();
        }),
        ("a-new-file-with-a-filter", |f| {
            write(&f.repo.join("asset.gen"), "generated\n", 0o644);
            f.commit();
        }),
        ("sparse", |f| {
            git(&f.repo, &["config", "core.sparseCheckout", "true"]);
        }),
        ("a-hook-on-the-index", |f| {
            let hook = f.repo.join(".git/hooks/post-index-change");
            write(&hook, "#!/bin/sh\n", 0o755);
        }),
        ("a-hook-in-the-settings", |f| {
            git(&f.repo, &["config", "hook.x.event", "post-index-change"]);
            git(&f.repo, &["config", "hook.x.command", "true"]);
        }),
        ("a-hook-among-the-files", |f| {
            git(&f.repo, &["config", "core.hooksPath", "hooks"]);
            let hook = f.repo.join("hooks/post-index-change");
            write(&hook, "#!/bin/sh\n", 0o755);
            f.commit();
        }),
        ("a-hook-only-in-the-main-checkout", |f| {
            git(&f.repo, &["config", "core.hooksPath", "hooks"]);
            let hook = f.repo.join("hooks/post-index-change");
            write(&hook, "#!/bin/sh\n", 0o755);
        }),
        ("attributes-of-a-branch", |f| {
            git(&f.repo, &["config", "attr.tree", "main"]);
        }),
    ];
    for (name, change) in changes {
        let f = Fixture::new();
        f.remember_main().await;
        if f.clones {
            f.assert_fills("before").await;
        }
        change(&f);
        eprintln!("{name}");
        f.assert_falls_back(name).await;
    }
}

#[tokio::test]
async fn filters_and_git_lfs_are_never_kept() {
    let f = Fixture::new();
    let attributes = f.repo.join(".gitattributes");
    write(&attributes, "*.bin filter=lfs diff=lfs -text\n", 0o644);
    write(&f.repo.join("asset.bin"), "pointer\n", 0o644);
    git(&f.repo, &["config", "filter.lfs.smudge", "cat"]);
    git(&f.repo, &["config", "filter.lfs.clean", "cat"]);
    f.commit();
    f.remember_main().await;
    assert!(f.entries().is_empty());
    f.assert_falls_back("fast").await;
    // The same tree without the rule is kept.
    write(&attributes, "", 0o644);
    f.commit();
    f.cache.remember(&f.plain("second"), &cfg()).await;
    assert_eq!(f.entries().len(), usize::from(f.clones));
}

#[tokio::test]
async fn a_sha256_repository_is_left_to_git() {
    let f = Fixture::with(&["--object-format=sha256"]);
    f.remember_main().await;
    assert!(f.entries().is_empty());
    f.assert_falls_back("fast").await;
}

#[tokio::test]
async fn a_kept_checkout_somebody_changed_is_thrown_away() {
    let changes: [fn(&Path); 4] = [
        |files| fs::write(files.join("README.md"), "other!\n").unwrap(),
        |files| fs::write(files.join("src/extra.txt"), "extra\n").unwrap(),
        |files| fs::remove_file(files.join("src/deep/ünï code.txt")).unwrap(),
        |files| {
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(files.join("README.md"), mode).unwrap();
        },
    ];
    for change in changes {
        let f = Fixture::new();
        f.remember_main().await;
        if !f.can_clone() {
            return f.assert_falls_back("fast").await;
        }
        change(&f.entries()[0].join("files"));
        f.assert_falls_back("fast").await;
        assert!(f.entries().is_empty());
        // And the next one is whole again.
        f.cache.remember(&f.top.join("fast"), &cfg()).await;
        f.assert_fills("again").await;
    }
}

#[tokio::test]
async fn names_that_differ_only_in_case_never_mix() {
    let f = Fixture::new();
    f.remember_main().await;
    // Past the disk, which may not be able to hold both.
    let blob = git(&f.repo, &["rev-parse", "HEAD:run.bat"]);
    for name in ["readme.md", "SRC/other.txt"] {
        let entry = format!("100644,{blob},{name}");
        git(&f.repo, &["update-index", "--add", "--cacheinfo", &entry]);
    }
    git(&f.repo, &["commit", "-qm", "names"]);
    let one_name = f.repo.join("readme.MD").exists();
    let (path, filled) = f.fill("fast").await;
    if one_name || !f.clones {
        assert_eq!(filled, Filled::No);
        // Nor is such a tree kept, in a cache that has no close one.
        let other = f.top.join("other");
        let cache = CheckoutCache::new(other.clone());
        cache.remember(&f.plain("second"), &cfg()).await;
        let buckets = names(&other).into_iter();
        let mut kept = buckets.flat_map(|name| names(&other.join(name)));
        assert!(!kept.any(|name| !name.starts_with('.')));
    } else {
        assert!(matches!(filled, Filled::Yes { .. }));
        f.assert_like_plain(&path, "fast");
    }
}

#[tokio::test]
async fn a_main_checkout_is_never_touched() {
    let f = Fixture::new();
    f.remember_main().await;
    fs::write(f.repo.join("README.md"), "work\n").unwrap();
    assert_eq!(f.cache.fill(&f.repo, &cfg()).await, Filled::No);
    assert_eq!(git(&f.repo, &["status", "--short"]), "M README.md");
}

#[tokio::test]
async fn no_hook_of_the_repository_runs() {
    let f = Fixture::new();
    let plain = f.plain("first");
    let ran = f.top.join("ran");
    let script = format!("#!/bin/sh\necho \"$0\" >> '{}'\n", ran.display());
    for hook in ["post-checkout", "fsmonitor", "reference-transaction"] {
        write(&f.repo.join(".git/hooks").join(hook), &script, 0o755);
    }
    let monitor = f.repo.join(".git/hooks/fsmonitor").display().to_string();
    git(&f.repo, &["config", "core.fsmonitor", &monitor]);
    f.cache.remember(&plain, &cfg()).await;
    assert!(!ran.exists(), "{}", fs::read_to_string(&ran).unwrap());
    git(&f.repo, &["config", "--unset", "core.fsmonitor"]);
    if f.can_clone() {
        assert_eq!(f.entries().len(), 1);
        // `git worktree add` itself runs that one.
        fs::remove_file(f.repo.join(".git/hooks/reference-transaction")).unwrap();
        let (_, filled) = f.fill("fast").await;
        assert!(matches!(filled, Filled::Yes { .. }));
        assert!(!ran.exists(), "{}", fs::read_to_string(&ran).unwrap());
    }
}

#[tokio::test]
async fn at_most_three_are_kept_and_old_ones_go() {
    let f = Fixture::new();
    // Not this module's: stays whatever its age.
    fs::create_dir_all(f.kept.join("notes")).unwrap();
    age(&f.kept.join("notes"), DAY * 90);
    let unused = f.kept.join("0123456789abcdef");
    let recent = f.kept.join("fedcba9876543210");
    for (bucket, days) in [(&unused, 31), (&recent, 29)] {
        for name in [".staging-old", ".staging-new", "x.trash-old"] {
            fs::create_dir_all(bucket.join(name)).unwrap();
        }
        age(&bucket.join(".staging-old"), DAY * 2);
        age(&bucket.join("x.trash-old"), DAY);
        age(bucket, DAY * days);
    }
    f.remember_main().await;
    assert!(f.kept.join("notes").exists());
    assert!(!unused.exists());
    assert_eq!(names(&recent), [".staging-new"]);
    if !f.can_clone() {
        return;
    }
    fs::remove_dir_all(&recent).unwrap();
    fs::remove_dir(f.kept.join("notes")).unwrap();
    // Other settings each time, so that none is close to another.
    let first = f.entries().remove(0);
    for eol in ["lf", "crlf", "native"] {
        for entry in f.entries() {
            let modified = entry.metadata().unwrap().modified().unwrap();
            age(&entry, modified.elapsed().unwrap() + DAY);
        }
        git(&f.repo, &["config", "core.eol", eol]);
        f.cache.remember(&f.top.join("first"), &cfg()).await;
    }
    let left = f.entries();
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(!left.contains(&first));
}

#[tokio::test]
async fn nothing_half_done_stays_behind() {
    let f = Fixture::new();
    f.remember_main().await;
    f.fill("fast").await;
    f.fill("next").await;
    // Deleted in the background.
    let until = Instant::now() + Duration::from_secs(30);
    while let Some(bucket) = f.bucket()
        && names(&bucket).len() > f.entries().len()
    {
        assert!(Instant::now() < until, "{:?}", names(&bucket));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!names(&f.kept).iter().any(|name| name.starts_with('.')));
}

/// The budget: a quarter of the disk space a plain checkout takes. The time is
/// only printed, a busy machine says too little about it.
#[tokio::test]
async fn takes_a_quarter_of_the_disk_space_at_most() {
    // Others write to the same disk, so only where somebody asks for it.
    if !must_clone() {
        return;
    }
    let f = Fixture::new();
    assert!(f.can_clone());
    // 64 MiB no disk can compress.
    let mut noise = 0x9e37_79b9_7f4a_7c15_u64;
    for n in 0..1024 {
        let mut bytes = Vec::with_capacity(64 * 1024);
        while bytes.len() < 64 * 1024 {
            noise ^= noise << 13;
            noise ^= noise >> 7;
            noise ^= noise << 17;
            bytes.extend(noise.to_le_bytes());
        }
        let folder = f.repo.join(format!("data/{}", n % 32));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(n.to_string()), bytes).unwrap();
    }
    f.commit();
    f.remember_main().await;
    let (mut plain, mut fast) = (Vec::new(), Vec::new());
    for n in 0..3 {
        let make = async { drop(f.plain(&format!("plain-{n}"))) };
        plain.push(cost(&f.top, make).await);
        let make = async {
            let filled = f.fill(&format!("fast-{n}")).await.1;
            assert!(matches!(filled, Filled::Yes { .. }), "{filled:?}");
        };
        fast.push(cost(&f.top, make).await);
    }
    eprintln!("KiB and time, plain: {plain:?}, fast: {fast:?}");
    // The middle one of three: something else may have written meanwhile.
    plain.sort();
    fast.sort();
    let (plain, fast) = (plain[1].0, fast[1].0);
    assert!(plain > 60 * 1024, "plain took {plain} KiB");
    assert!(fast * 4 < plain, "fast {fast} KiB, plain {plain} KiB");
}
