//! The first index of a session. HEAD decides which paths are tracked, even
//! when the checkout's index can tell us which files need no reading.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use tempfile::{NamedTempFile, TempPath};

use super::SnapshotRepo;
use crate::worktree::Index;

const REFRESH: &[&str] = &["update-index", "-q", "--refresh"];
// quiet_git always sets fsmonitor, so even an otherwise empty result exits 0.
const SETTINGS: &str = r"^(core\.(fsmonitor|filemode|symlinks|ignorecase|precomposeunicode|autocrlf|eol|safecrlf|checkstat|trustctime|ignorestat|attributesfile|checkroundtripencoding|sparsecheckout|splitindex)$|filter\.|attr\.tree$|extensions\.(objectformat|partialclone)$|remote\..*\.promisor$)";

impl SnapshotRepo {
    pub(super) async fn seed(&self, index: &Path, tree: &str, top: bool) {
        if top && self.seed_from_checkout(index, tree).await.is_some() {
            return;
        }
        // A bare tree carries no stat data. Record it once so add doesn't
        // hash every file again. As before, a failed seed is best effort.
        let _ = self.git(Some(index), &["read-tree", tree]).await;
        let _ = self.git(Some(index), REFRESH).await;
    }

    async fn seed_from_checkout(&self, index: &Path, tree: &str) -> Option<()> {
        let temp = self.checkout_seed(tree).await?;
        self.git(Some(&temp), REFRESH).await.ok()?;
        temp.persist(index).ok()
    }

    async fn checkout_seed(&self, tree: &str) -> Option<TempPath> {
        let paths = self
            .plain(&[
                "rev-parse",
                "--show-object-format",
                "--show-toplevel",
                "--absolute-git-dir",
                "--path-format=absolute",
                "--git-path",
                "index",
                "--git-path",
                "info/attributes",
            ])
            .await
            .ok()?;
        let lines: Vec<_> = paths.lines().collect();
        let ["sha1", root, git_dir, source, attributes] = lines[..] else {
            return None;
        };
        if tree.len() != 40
            || Path::new(root) != self.root
            || paths.contains('\u{fffd}')
            || Path::new(attributes).try_exists().ok()?
        {
            return None;
        }
        let args = ["config", "-z", "--get-regexp", SETTINGS];
        let checkout = self.plain(&args).await.ok()?;
        let private = String::from_utf8(self.git(None, &args).await.ok()?).ok()?;
        if checkout.contains('\u{fffd}') || shared_rules(&checkout)? != shared_rules(&private)? {
            return None;
        }

        let dir = self.git_dir.clone();
        let source = source.to_owned();
        let temp = tokio::task::spawn_blocking(move || copy_index(Path::new(&source), &dir))
            .await
            .ok()??;
        let reset = ["read-tree", "--reset", "-i", tree];
        // Single-tree merge keeps stats only for matching names, modes and
        // object IDs. No -u: it must never update the working tree.
        self.git(Some(&temp), &reset).await.ok()?;
        self.reseed_paths(&temp, git_dir, &reset).await?;
        Some(temp)
    }

    // Drop entries whose stats or flags cannot be reused, then put their
    // HEAD entries back just as a cold seed does.
    async fn reseed_paths(&self, temp: &Path, git_dir: &str, reset: &[&str]) -> Option<()> {
        let entries = self
            .git(Some(temp), &["ls-files", "--stage", "-z"])
            .await
            .ok()?;
        let mut paths = BTreeSet::new();
        let mut files = Vec::new();
        // An intent-to-add entry can match HEAD when both name the empty
        // blob. Git keeps the flag in that case. Reseed empty files too.
        const EMPTY: &[u8] = b" e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 0";
        for entry in entries.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let mut fields = entry.splitn(2, |b| *b == b'\t');
            let (stage, path) = (fields.next()?, fields.next()?);
            if stage.ends_with(EMPTY) {
                paths.insert(path.to_vec());
            }
            files.extend_from_slice(path);
            files.push(0);
        }

        // A changed .gitattributes can change a blob without touching the file.
        // Check both what the snapshot sees now and what HEAD recorded.
        // A deleted rule or a private info/attributes can turn off a conversion.
        // Only check-attr (read only) gets the checkout's git directory.
        // It still reads the temporary index.
        let current = ["check-attr", "--all", "-z", "--stdin"];
        let cached = [
            "--git-dir",
            git_dir,
            "check-attr",
            "--cached",
            "--all",
            "-z",
            "--stdin",
        ];
        let checkout = ["--git-dir", git_dir, "check-attr", "--all", "-z", "--stdin"];
        let mut commands = vec![&current[..], &cached[..]];
        if self.git_dir.join("info/attributes").try_exists().ok()? {
            commands.push(&checkout);
        }
        for command in commands {
            let out = self
                .run_with_stdin(Some(temp), command, Some(files.clone()))
                .await
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let mut fields = out.stdout.split(|b| *b == 0);
            while let Some(path) = fields.next().filter(|p| !p.is_empty()) {
                let (name, value) = (fields.next()?, fields.next()?);
                if matches!(
                    name,
                    b"text" | b"eol" | b"crlf" | b"ident" | b"working-tree-encoding" | b"filter"
                ) && value != b"unset"
                {
                    paths.insert(path.to_vec());
                }
            }
        }
        if !paths.is_empty() {
            let paths: Vec<_> = paths.into_iter().collect();
            let remove = ["update-index", "--force-remove", "-z", "--stdin"];
            if !self
                .run_with_stdin(Some(temp), &remove, Some(paths.join(&0u8)))
                .await
                .ok()?
                .status
                .success()
            {
                return None;
            }
            self.git(Some(temp), reset).await.ok()?;
        }
        Some(())
    }
}

// Accept only the ordinary comparison rules, including git init's explicit
// filemode=true. Answers those that may differ from git's defaults if they are
// the same in both repositories, such as the filters of Git LFS.
fn shared_rules(settings: &str) -> Option<Vec<&str>> {
    let mut shared = Vec::new();
    for setting in settings.split_terminator('\0') {
        let (key, value) = setting.split_once('\n').unwrap_or((setting, "true"));
        match key {
            "core.fsmonitor" => {}
            "core.filemode" | "core.symlinks" | "core.trustctime" if value == "true" => {}
            "core.autocrlf"
            | "core.ignorestat"
            | "core.ignorecase"
            | "core.splitindex"
            | "core.precomposeunicode"
            | "core.sparsecheckout"
                if value == "false" => {}
            // What `git init` finds out about a Mac's or Windows' disk. Both
            // repositories have to read names alike.
            "core.ignorecase" | "core.precomposeunicode" if value == "true" => shared.push(setting),
            "core.checkstat" if value == "default" => {}
            k if k.starts_with("filter.") => shared.push(setting),
            _ => return None,
        }
    }
    Some(shared)
}

fn copy_index(source: &Path, dir: &Path) -> Option<TempPath> {
    // Git replaces the index by rename. Take both the bytes and the time
    // from one open file, even when another git stages something meanwhile.
    if !source.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut file = File::open(source).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let index = Index::parse(bytes)?;
    let mut temp = NamedTempFile::new_in(dir).ok()?;
    temp.write_all(index.bytes()).ok()?;
    // Git checks same-size edits at or after the index's own mtime by
    // content. A newer timestamp on the copy would hide a racily clean file.
    temp.as_file().set_modified(modified).ok()?;
    if temp.as_file().metadata().ok()?.modified().ok()? != modified {
        return None;
    }
    Some(temp.into_temp_path())
}

#[cfg(all(test, unix))]
mod tests;
