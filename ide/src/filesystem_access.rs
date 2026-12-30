use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::path::canonicalize_with_fallback;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesystemAccessRequest {
    pub v: u8,
    pub requested_root: String,
    pub attempted_path: String,
    pub error_code: String,
}

impl FilesystemAccessRequest {
    pub fn new(code: &str, raw_path: &str, resolved_path: &Path) -> Self {
        Self {
            v: 1,
            requested_root: nearest_existing_dir(resolved_path).display().to_string(),
            attempted_path: raw_path.to_string(),
            error_code: code.to_string(),
        }
    }

    pub fn suffix(&self) -> String {
        let json = serde_json::to_string(self).expect("FilesystemAccessRequest serializes");
        format!(" filesystem_access_request={json}")
    }
}

pub fn request_suffix(code: &str, raw_path: &str, resolved_path: &Path) -> String {
    FilesystemAccessRequest::new(code, raw_path, resolved_path).suffix()
}

fn nearest_existing_dir(path: &Path) -> PathBuf {
    if path.is_dir() {
        return path.to_path_buf();
    }
    for ancestor in path.ancestors().skip(1) {
        if ancestor.is_dir() {
            return ancestor.to_path_buf();
        }
    }
    path.parent().unwrap_or(path).to_path_buf()
}

/// What iii and its workers keep in the folder they run in, besides `config/`:
/// the chat projects, the saved folders, the chats with what was allowed in
/// them, the queued work, this worker's change history, and the settings the
/// engine moves into `config/` when it starts.
const OWN_DATA: [&str; 7] = [
    "data/harness-projects.json",
    "data/harness-folders.json",
    "data/state",
    "data/session-manager",
    "data/queue",
    "data/shell",
    "data/configuration",
];

/// The settings that say what an agent may do: approval-gate's, the
/// harness's and the Chat settings.
const PERMISSION_ENTRIES: [&str; 3] = ["approval-gate", "harness", "harness-chat"];

/// Whether the settings entry `id` is a permission entry: its name alone or
/// after `<namespace>-`, also with the `-<16 hex digits>` of its older name,
/// which Compose moves to the current one when the worker starts. The harness
/// has the same rule for calls (`harness/src/limits/mod.rs`): keep both alike.
fn is_permission_entry(id: &str) -> bool {
    let id = match id.rsplit_once('-') {
        Some((name, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            name
        }
        _ => id,
    };
    PERMISSION_ENTRIES.iter().any(|entry| {
        id.strip_suffix(entry)
            .is_some_and(|namespace| namespace.is_empty() || namespace.ends_with('-'))
    })
}

/// The files of the project folder that only a person changes, in the console.
/// An agent's file calls leave them alone, whatever its folder and its grants
/// are. Other settings files in `config/` stay the agent's to edit.
///
/// shortcut: only the default places and names are known here; read them from
/// the settings when somebody needs it.
pub struct OwnFiles {
    /// Kept whole, with everything in them.
    kept: Vec<PathBuf>,
    /// `config/`: as named, and where it leads.
    config: Vec<PathBuf>,
    /// The files elsewhere that links in `config/` lead to.
    linked: Vec<PathBuf>,
}

impl OwnFiles {
    pub fn at(project_dir: &Path) -> Self {
        let mut own = Self {
            kept: OWN_DATA
                .iter()
                .flat_map(|name| spellings(&project_dir.join(name)))
                .collect(),
            config: spellings(&project_dir.join("config")),
            linked: Vec::new(),
        };
        let entries = std::fs::read_dir(project_dir.join("config"));
        for entry in entries.into_iter().flatten().flatten() {
            let name = folded(Path::new(&entry.file_name()));
            let Some(id) = settings_id(&name) else {
                continue;
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                continue;
            }
            let target = leads_to(&entry.path()).map(|target| folded(&target));
            if is_permission_entry(id) {
                own.kept.extend(target);
            } else {
                own.linked.extend(target);
            }
        }
        own
    }

    /// Whether a write to `path` reaches one of these files. With `tree` the
    /// call takes a whole folder along (a delete, a move, a chmod), so a folder
    /// that holds one counts too.
    pub fn holds(&self, path: &Path, tree: bool) -> bool {
        spellings(path).iter().any(|at| {
            let around = |own: &PathBuf| tree && own.starts_with(at);
            self.kept
                .iter()
                .any(|own| at.starts_with(own) || around(own))
                || self.config.iter().any(around)
                || self.linked.iter().any(|own| own != at && around(own))
                || self.in_config(at).is_some_and(is_permission_entry)
        }) || self.holds_entry(path, || std::fs::read(path))
    }

    /// Whether `path` with this content is a permission entry: the engine knows
    /// a settings file by the `id` in it, whatever the file is called. Text
    /// that isn't YAML with an `id` is none, the engine skips it too; content
    /// that can't be read may be one.
    pub fn holds_entry(
        &self,
        path: &Path,
        content: impl FnOnce() -> std::io::Result<Vec<u8>>,
    ) -> bool {
        #[derive(Deserialize)]
        struct Entry {
            id: String,
        }
        let is_settings =
            |at: &PathBuf| self.in_config(at).is_some() || self.linked.iter().any(|own| own == at);
        spellings(path).iter().any(is_settings)
            && match content() {
                Ok(bytes) => serde_yaml_ng::from_slice::<Entry>(&bytes)
                    .is_ok_and(|entry| is_permission_entry(&entry.id)),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
    }

    /// The name of the settings file `at`, when it lies directly in `config/`.
    fn in_config<'a>(&self, at: &'a Path) -> Option<&'a str> {
        let parent = at.parent()?;
        self.config.iter().any(|dir| dir == parent).then_some(())?;
        settings_id(Path::new(at.file_name()?))
    }
}

/// The name of a settings file without its ending: `*.yaml`, and not one of
/// the backups, as the engine loads them.
fn settings_id(name: &Path) -> Option<&str> {
    let id = name.to_str()?.strip_suffix(".yaml")?;
    (!id.ends_with(".bak") && !id.ends_with(".bkup")).then_some(id)
}

/// `path` by its own name in the real folder it lies in, and where it leads.
/// For a link these differ, and a call may act on either.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let named = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => leads_to(parent)
            .unwrap_or_else(|| parent.to_path_buf())
            .join(name),
        _ => path.to_path_buf(),
    };
    let real = leads_to(path).filter(|real| *real != named);
    std::iter::once(named)
        .chain(real)
        .map(|path| folded(&path))
        .collect()
}

/// The real path of `path`, also when it is a link, or a link to a link, to
/// something that is not there: writing that would make it be there.
fn leads_to(path: &Path) -> Option<PathBuf> {
    let mut at = path.to_path_buf();
    // 40 links in a row are the most Linux follows, and links can form a circle.
    for _ in 0..=40 {
        if let Ok(real) = canonicalize_with_fallback(&at) {
            return Some(real);
        }
        at = at.parent()?.join(std::fs::read_link(&at).ok()?);
    }
    None
}

/// `path` as a file system that ignores letter case compares it. Upper case
/// first: only that takes a letter like `\u{fb01}` apart into the `fi` it equals.
fn folded(path: &Path) -> PathBuf {
    path.to_string_lossy().to_uppercase().to_lowercase().into()
}

/// What an agent reads when [`OwnFiles`] refuses its call. It asks for no
/// folder, so it must not end with `path`: what stands at the end is read as
/// such a request ([`request_suffix`]).
pub fn own_files_refusal(path: &str) -> String {
    format!(
        "nothing was changed at {path}: it is or holds iii's own files (the permission and Chat \
         settings, the chat projects, the stored chats), and only a person changes those, in the \
         console. No approval and no folder grant lets an agent do it, so don't try another way. \
         Tell the person what to change there."
    )
}

/// A project folder with iii's own files in it, for the tests of every write.
#[cfg(test)]
pub(crate) mod fixture {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use crate::fs::{FsBoundary, FsScope};

    /// A settings file as the engine writes it.
    pub fn entry(id: &str) -> String {
        format!("id: {id}\nname: {id}\ndescription: settings\nvalue:\n  mode: manual\n")
    }

    pub fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["config", "data/state", "notes"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        for id in ["approval-gate", "harness", "harness-chat", "database"] {
            let id = format!("default-{id}");
            let file = dir.path().join(format!("config/{id}.yaml"));
            std::fs::write(file, entry(&id)).unwrap();
        }
        std::fs::write(dir.path().join("data/harness-projects.json"), "{}").unwrap();
        std::fs::write(dir.path().join("data/state/kept.json"), "{}").unwrap();
        std::fs::write(dir.path().join("notes/a.md"), "mode: manual\n").unwrap();
        dir
    }

    /// The stamp of an agent's call from a chat in `root`.
    pub fn agent(root: &Path, grants: &[&Path], boundary: FsBoundary) -> Option<FsScope> {
        let grants = grants.iter().map(|grant| grant.display().to_string());
        Some(FsScope {
            root: root.display().to_string(),
            grants: grants.collect(),
            boundary,
        })
    }

    /// Everything under `dir`: each path with its mode, and a file's text.
    pub fn everything(dir: &Path) -> BTreeMap<PathBuf, (u32, Option<String>)> {
        let entries = walkdir::WalkDir::new(dir).into_iter().map(Result::unwrap);
        let seen = entries.map(|entry| {
            #[cfg(unix)]
            let mode = std::os::unix::fs::MetadataExt::mode(&entry.metadata().unwrap());
            #[cfg(not(unix))]
            let mode = 0;
            let text = std::fs::read_to_string(entry.path()).ok();
            (entry.into_path(), (mode, text))
        });
        seen.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The harness's test of the same rule has the same table.
    #[test]
    fn a_permission_entry_is_known_by_its_name() {
        for id in [
            "approval-gate",
            "harness",
            "harness-chat",
            "default-approval-gate",
            "default-harness",
            "my-app-harness-chat",
            "default-harness-a14f3656efb8d5ea",
        ] {
            assert!(is_permission_entry(id), "{id}");
        }
        for id in [
            "default-database",
            "myharness-chat",
            "my-harness-chats",
            "harness-tui",
            "default-harness-backup",
            "default-database-a14f3656efb8d5ea",
        ] {
            assert!(!is_permission_entry(id), "{id}");
        }
    }

    #[test]
    fn own_files_are_recognised_by_every_spelling() {
        let dir = fixture::project();
        let own = OwnFiles::at(dir.path());
        let at = |name: &str| dir.path().join(name);
        for name in [
            "config/default-approval-gate.yaml",
            "config/default-harness.yaml",
            "config/default-harness-chat.yaml",
            "config/approval-gate.yaml",
            "config/my-app-harness.yaml",
            "config/default-harness-a14f3656efb8d5ea.yaml",
            "notes/../config/default-harness.yaml",
            "missing/../config/default-harness.yaml",
            "Config/Default-Harness.YAML",
            "con\u{fb01}g/default-harness.yaml",
            "data/harness-projects.json",
            "data/harness-folders.json",
            "DATA/harness-projects.json",
            "data/state",
            "data/state/new/file.json",
            "data/session-manager/s_1.jsonl",
            "data/queue/q.json",
            "data/shell/turns/s_1.json",
            "data/configuration/default-database.yaml",
        ] {
            assert!(own.holds(&at(name), false), "{name}");
            assert!(own.holds(&at(name), true), "{name}");
        }
        for folder in ["", "config", "data", "notes/.."] {
            assert!(own.holds(&at(folder), true), "{folder}");
            assert!(!own.holds(&at(folder), false), "{folder}");
        }
        for name in [
            "config/default-database.yaml",
            "config/app.yml",
            "config/sub/default-harness.yaml",
            "config/default-approval-gate.bak.yaml",
            "config/default-harness.yaml.bak",
            "data/mine.csv",
            "data/state-of-things.csv",
            "notes",
            "worker-compose.yaml",
        ] {
            assert!(!own.holds(&at(name), true), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn own_files_are_recognised_behind_links() {
        use std::os::unix::fs::symlink;
        let dir = fixture::project();
        let elsewhere = tempfile::tempdir().unwrap();
        let there = |name: &str| elsewhere.path().join(name);
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(there("shared")).unwrap();

        // Settings files that are links: one permission entry, one other
        // worker's, and two to a file that is not there yet, the second
        // through one more link.
        std::fs::remove_file(at("config/default-harness.yaml")).unwrap();
        std::fs::write(there("mine.yaml"), fixture::entry("default-harness")).unwrap();
        symlink(there("mine.yaml"), at("config/default-harness.yaml")).unwrap();
        symlink(there("shared/state.yaml"), at("config/default-state.yaml")).unwrap();
        symlink(there("gone.yaml"), at("config/approval-gate.yaml")).unwrap();
        symlink(there("hop.yaml"), at("config/harness-chat.yaml")).unwrap();
        symlink("gone-too.yaml", there("hop.yaml")).unwrap();
        symlink(at("config"), at("settings")).unwrap();
        let own = OwnFiles::at(dir.path());
        for path in [
            at("config/default-harness.yaml"),
            at("settings/default-harness.yaml"),
            there("mine.yaml"),
            there("gone.yaml"),
            there("hop.yaml"),
            there("gone-too.yaml"),
        ] {
            assert!(own.holds(&path, false), "{}", path.display());
        }
        assert!(own.holds(&at("settings"), true));
        assert!(!own.holds(&there("shared/state.yaml"), true));
        assert!(own.holds(&there("shared"), true));
        let content = || Ok(fixture::entry("default-harness").into_bytes());
        assert!(own.holds_entry(&there("shared/state.yaml"), content));

        // The folders themselves are links, one of them broken.
        std::fs::rename(at("config"), there("config")).unwrap();
        symlink(there("config"), at("config")).unwrap();
        std::fs::remove_dir_all(at("data")).unwrap();
        symlink(there("no-disk"), at("data")).unwrap();
        let own = OwnFiles::at(dir.path());
        for path in [
            at("config/default-approval-gate.yaml"),
            there("config/default-approval-gate.yaml"),
            at("data/harness-projects.json"),
            there("no-disk/harness-projects.json"),
        ] {
            assert!(own.holds(&path, false), "{}", path.display());
        }
        for folder in [at("config"), there("config"), at("data")] {
            assert!(own.holds(&folder, true), "{}", folder.display());
        }
    }

    #[test]
    fn a_settings_entry_is_known_by_the_id_inside_it() {
        let dir = fixture::project();
        let own = OwnFiles::at(dir.path());
        let notes = dir.path().join("config/notes.yaml");
        let holds = |path: &Path, text: &[u8]| own.holds_entry(path, || Ok(text.to_vec()));
        for text in [
            &b"id: default-approval-gate\nvalue: {}\n"[..],
            b"value: {}\nid: \"default-approval-gate\"\n",
            b"\"i\\x64\": \"default\\x2dapproval-gate\"\n",
            b"{id: 'harness-chat', value: 1}",
            b"x: &name default-harness\nid: *name\n",
            b"id: default-harness-a14f3656efb8d5ea\n",
        ] {
            let said = String::from_utf8_lossy(text);
            assert!(holds(&notes, text), "{said}");
            assert!(!holds(&dir.path().join("notes/a.yaml"), text), "{said}");
            assert!(!holds(&dir.path().join("config/a.yml"), text), "{said}");
        }
        for text in [
            &b"id: default-database\nvalue: {id: default-harness}\n"[..],
            b"name: default-harness\n",
            b"id: [default-harness\n",
            b"id: default-harness\n--- \nid: other\n",
            b"\xff\xfe not text",
            b"",
        ] {
            assert!(!holds(&notes, text), "{}", String::from_utf8_lossy(text));
        }
        // Content that can't be read may be an entry; a file that isn't there is none.
        let unread = |kind: std::io::ErrorKind| own.holds_entry(&notes, || Err(kind.into()));
        assert!(unread(std::io::ErrorKind::PermissionDenied));
        assert!(!unread(std::io::ErrorKind::NotFound));

        // A file somebody gave another name is that entry's file all the same.
        std::fs::write(&notes, fixture::entry("default-harness")).unwrap();
        assert!(own.holds(&notes, false));
    }

    /// approval-gate reads a folder request from the end of a refusal, and this
    /// one asks for none, whatever the path says.
    #[test]
    fn the_refusal_never_ends_with_the_path() {
        let request = request_suffix("C220", "x", Path::new("/"));
        let refusal = own_files_refusal(&format!("a{request}"));
        let (_, after) = refusal.rsplit_once("filesystem_access_request=").unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(after).is_err());
    }

    #[test]
    fn nearest_existing_dir_uses_parent_for_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("dir/file.txt");
        std::fs::create_dir(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();

        assert_eq!(nearest_existing_dir(&file), file.parent().unwrap());
    }

    #[test]
    fn nearest_existing_dir_uses_existing_ancestor_for_missing_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dir");
        std::fs::create_dir(&dir).unwrap();
        let missing = dir.join("missing/file.txt");

        assert_eq!(nearest_existing_dir(&missing), dir);
    }
}
