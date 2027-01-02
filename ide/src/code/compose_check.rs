//! A `worker-compose.yaml` written through `coder::create-file` or
//! `coder::update-file` is checked with `compose::validate` in the same call,
//! and the file's result says what the validator refused. An agent told to
//! validate the file itself reads the instruction and skips the call
//! (MOT-6272); the answer to its own write it does read.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use iii_sdk::errors::Error;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::time::Instant;

use crate::calls::CallFwd;
use crate::code::change_journal::ChangeJournal;
use crate::code::config::CoderConfig;
use crate::code::functions::create_file::{CreateFileInput, CreateFileOutput};
use crate::code::functions::update_file::{UpdateFileInput, UpdateFileOutput};
use crate::code::functions::{create_file as created, update_file as updated};
use crate::code::path::PathResolver;
use crate::fs::FsScope;

const COMPOSE_FILE: &str = "worker-compose.yaml";

/// The answers of `compose::validate` about the text of the file: YAML that
/// does not parse, a key or a value the format does not have, a `worker:`
/// that is neither `path://<dir>` nor `package://<name>`, and an `environment`
/// name the daemon reserves. An agent writes `worker: ./workers/x` there, the
/// form `compose::add` takes, or sets `III_NAMESPACE` by hand, and the file
/// then starts nothing. The last two name the container and, for a reserved
/// name, that name: one of the daemon's own constants. A reserved name is
/// passed on only for a text that names no `env_file`. No other answer is
/// passed on: some of them reach a correct file too (an `engine:` section the
/// daemon does not own, no such function, a call the engine's access rules
/// refuse).
// shortcut: the validator's other content errors (no containers, an unknown
// dependency) are not reported; add a code when a hand-written file fails on it.
const REFUSED_FORMAT: [&str; 3] = [
    "INVALID_COMPOSE_FILE",
    "UNSUPPORTED_WORKER_SOURCE",
    "RESERVED_ENV_OVERRIDE",
];

/// The validator answers in well under a second. The compose files of a
/// write call share this deadline: it ends the check's wait for the validator
/// or for a read. It cannot cut short a call that blocks the thread, such as
/// resolving the path or removing the copy.
const CHECK_WAIT: Duration = Duration::from_secs(5);

/// File systems stamp a change with a clock that moves in steps. Linux at
/// its coarsest steps every 10 ms.
// shortcut: a change undone inside one step goes unseen where the steps are
// longer (file systems that stamp to the second); MOT-6280 ends the need.
const CLOCK_STEP: Duration = Duration::from_millis(20);

/// `coder::create-file` as registered: the write, then the check of each
/// compose file it wrote.
pub async fn create_file(
    fwd: &dyn CallFwd,
    resolver: Arc<PathResolver>,
    cfg: Arc<CoderConfig>,
    journal: ChangeJournal,
    req: CreateFileInput,
) -> Result<CreateFileOutput, String> {
    let (scope, limit) = (req.fs_scope.clone(), cfg.max_read_bytes);
    let mut out = created::handle_with_journal(resolver.clone(), cfg, journal, req).await?;
    let check = Check::new(fwd, &resolver, scope.as_ref(), limit);
    for result in out.results.iter_mut().filter(|result| result.success) {
        result.notice = check.notice(&result.path).await;
    }
    Ok(out)
}

/// `coder::update-file` as registered: the edit, then the check of each
/// compose file it edited. A notice the edit already has (ops sent without
/// `op`) stays in front of the validator's.
pub async fn update_file(
    fwd: &dyn CallFwd,
    resolver: Arc<PathResolver>,
    cfg: Arc<CoderConfig>,
    journal: ChangeJournal,
    req: UpdateFileInput,
) -> Result<UpdateFileOutput, String> {
    let (scope, limit) = (req.fs_scope.clone(), cfg.max_read_bytes);
    let mut out = updated::handle_with_journal(resolver.clone(), cfg, journal, req).await?;
    let check = Check::new(fwd, &resolver, scope.as_ref(), limit);
    for result in out.results.iter_mut().filter(|result| result.success) {
        let refusal = check.notice(&result.path).await;
        result.notice = [result.notice.take(), refusal]
            .into_iter()
            .flatten()
            .reduce(|a, b| format!("{a} {b}"));
    }
    Ok(out)
}

/// The check of one write call: who validates, what the caller may read, and
/// until when the call waits for the check.
struct Check<'a> {
    fwd: &'a dyn CallFwd,
    resolver: &'a PathResolver,
    scope: Option<&'a FsScope>,
    /// `max_read_bytes`: a longer file is not read, as in `coder::read-file`.
    limit: u64,
    until: Instant,
}

impl<'a> Check<'a> {
    fn new(
        fwd: &'a dyn CallFwd,
        resolver: &'a PathResolver,
        scope: Option<&'a FsScope>,
        limit: u64,
    ) -> Self {
        Self {
            fwd,
            resolver,
            scope,
            limit,
            until: Instant::now() + CHECK_WAIT,
        }
    }

    /// What `compose::validate` refuses in the format of the file at `path`.
    /// `None` whenever the file is not checked, the validator says anything
    /// else, or what it read cannot be told to be the file's text.
    async fn notice(&self, path: &str) -> Option<String> {
        // shortcut: no check off Unix, where a folder moved away and put back
        // keeps every time `std` reads; MOT-6280 ends the need.
        if cfg!(not(unix)) || Path::new(path).file_name()? != COMPOSE_FILE {
            return None;
        }
        let refusal = self.refusal(path);
        tokio::time::timeout_at(self.until, refusal).await.ok()?
    }

    /// The validator's words go to whoever wrote the file, and they quote what
    /// it read. So it is given a compose file the jail lets the writer reach,
    /// and no text that can name a variable.
    async fn refusal(&self, path: &str) -> Option<String> {
        // Through the jail again, as `coder::read-file` would: the path may
        // lead somewhere else since the write.
        // shortcut: resolved, then opened by name, so a folder above the file
        // swapped for a link in between is followed; goes when the resolver
        // opens by handle.
        let readable = self.resolver.require_writable_scope(self.scope, path);
        let readable = readable.ok()?;
        // The name rule is about the file opened: a link may stand at `path` by now.
        if readable.file_name()? != COMPOSE_FILE {
            return None;
        }
        let text = regular_text(&readable, self.limit).await?;
        // The validator fills `${VAR}` in from the Compose daemon's
        // environment. A text with no `$`, and no `\` (which YAML reads as an
        // escape that may stand for one), names no variable.
        if text.contains(['$', '\\']) {
            return None;
        }
        // A copy, so that another write to the file cannot put a variable in
        // while the validator reads.
        let copy = PrivateCopy::of(&text).await?;
        // The temp folder may be one the caller can write in too. A copy
        // that was changed and put back while the validator had it shows in
        // its stamp, once the clock has left the step the copy was made in.
        let made = copy.stamp().await?;
        tokio::time::sleep(CLOCK_STEP).await;
        let file = copy.file.to_str()?;
        let call = self.fwd.call("compose::validate", json!({ "file": file }));
        let answer = call.await;
        if !copy.unchanged(&made, &text, self.limit).await {
            return None;
        }
        // An `env_file` is read on the daemon's disk, and a reserved name in it
        // gets the words a reserved `environment` name gets: with one named,
        // that answer is no longer about this text alone.
        let about_text = |code: &str| code != "RESERVED_ENV_OVERRIDE" || !text.contains("env_file");
        match answer {
            Err(Error::Remote { code, message, .. })
                if REFUSED_FORMAT.contains(&code.as_str()) && about_text(&code) =>
            {
                // The validator names the copy it read; the writer is told about its own file.
                let read = format!("{}{MAIN_SEPARATOR}{COMPOSE_FILE}", copy.name);
                let words = match message.split_once(&read) {
                    Some((_, rest)) => format!("{path}{rest}"),
                    None => message,
                };
                Some(format!("compose::validate refuses this file: {words}"))
            }
            _ => None,
        }
    }
}

/// The text of the regular file at `path`, when it is no longer than `limit`
/// bytes. On Unix it is opened without waiting for the other end of a pipe
/// and without following a link, and judged by what was opened: the path may
/// name something else since it was resolved.
async fn regular_text(path: &Path, limit: u64) -> Option<String> {
    let mut open = tokio::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    open.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    let file = open.open(path).await.ok()?;
    if !file.metadata().await.ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let mut bounded = file.take(limit.saturating_add(1));
    bounded.read_to_string(&mut text).await.ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

/// What a write to a file or a folder, its replacement or its rename
/// changes. On Unix that includes the change time, which no writer sets
/// back, and the file's number, which another file does not have.
#[derive(PartialEq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    changed: (u64, i64, i64),
}

impl Stamp {
    async fn of(path: &Path) -> Option<Self> {
        let meta = tokio::fs::symlink_metadata(path).await.ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (meta.ino(), meta.ctime(), meta.ctime_nsec())
            },
        })
    }
}

/// A compose file's text in a folder of its own under the temp folder, closed
/// to other users. Removed when dropped.
struct PrivateCopy {
    name: String,
    dir: PathBuf,
    file: PathBuf,
}

impl PrivateCopy {
    /// Made in one step that a deadline does not cut in two: a copy nobody
    /// waits for any more is still dropped, and so removed.
    async fn of(text: &str) -> Option<Self> {
        let text = text.to_owned();
        let made = move || Self::under(&std::env::temp_dir(), &text);
        tokio::task::spawn_blocking(made).await.ok()?
    }

    fn under(temp: &Path, text: &str) -> Option<Self> {
        let name = format!("ide-compose-check-{}", uuid::Uuid::new_v4());
        // The temp folder by its real path: no link leads to the copy.
        let dir = temp.canonicalize().ok()?.join(&name);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut private = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&dir).ok()?;
        let copy = Self {
            name,
            file: dir.join(COMPOSE_FILE),
            dir,
        };
        std::fs::write(&copy.file, text).ok()?;
        Some(copy)
    }

    /// The stamps of the copy, of its folder and of every folder above the
    /// temp folder. A file swapped for another moves the stamp of the folder
    /// it is in, and so does a folder swapped for another; the copy's folder
    /// moved away and put back moves its own. The temp folder is left out:
    /// it changes with every file anyone makes in it.
    async fn stamp(&self) -> Option<Vec<Stamp>> {
        let above = self.dir.ancestors().skip(2);
        let mut stamps = Vec::new();
        for path in [self.file.as_path(), &self.dir].into_iter().chain(above) {
            stamps.push(Stamp::of(path).await?);
        }
        Some(stamps)
    }

    /// Whether a validator asked after `made` was taken read `text`. A copy
    /// replaced before that shows in its text, not in its stamp.
    async fn unchanged(&self, made: &[Stamp], text: &str, limit: u64) -> bool {
        self.stamp().await.as_deref() == Some(made)
            && regular_text(&self.file, limit).await.as_deref() == Some(text)
    }
}

impl Drop for PrivateCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::Value;

    use super::*;

    /// What the validator answers about the file at the path it is given.
    type Answer = fn(&str) -> Result<Value, Error>;

    /// What the validator found when it was asked.
    #[derive(Clone, Debug)]
    struct Asked {
        file: String,
        text: String,
        /// The file's folder is closed to other users.
        private: bool,
        at: Instant,
    }

    /// What another writer does to the copy while the validator has it.
    type Meanwhile = fn(&Path);

    const VARIABLE: &str = "containers: ${ANTHROPIC_API_KEY}\n";

    /// Stands in for `compose::validate`: keeps what it was asked about, then
    /// answers with `answer`.
    struct Validator {
        answer: Answer,
        asked: Mutex<Vec<Asked>>,
        wait: Duration,
        meanwhile: Meanwhile,
    }

    impl Validator {
        fn answering(answer: Answer) -> Self {
            Self {
                answer,
                asked: Mutex::new(Vec::new()),
                wait: Duration::ZERO,
                meanwhile: |_| {},
            }
        }

        /// Refuses the way the daemon does, naming the file it read.
        fn refusing() -> Self {
            Self::answering(|file| {
                Err(remote(
                    "INVALID_COMPOSE_FILE",
                    &format!("{file} is not valid compose YAML: unknown field `workers`"),
                ))
            })
        }

        fn asked(&self) -> Vec<Asked> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl CallFwd for Validator {
        async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
            assert_eq!(function_id, "compose::validate");
            let file = payload["file"].as_str().expect("file").to_string();
            let text = std::fs::read_to_string(&file).expect("the validator can read the file");
            let private = {
                use std::os::unix::fs::PermissionsExt;
                let folder = Path::new(&file).parent().unwrap();
                std::fs::metadata(folder).unwrap().permissions().mode() & 0o077 == 0
            };
            self.asked.lock().unwrap().push(Asked {
                file: file.clone(),
                text,
                private,
                at: Instant::now(),
            });
            (self.meanwhile)(Path::new(&file));
            tokio::time::sleep(self.wait).await;
            (self.answer)(&file)
        }
    }

    fn remote(code: &str, message: &str) -> Error {
        Error::Remote {
            code: code.to_string(),
            message: message.to_string(),
            stacktrace: None,
            details: None,
        }
    }

    /// A project folder the `coder::*` handlers may write in.
    struct Project {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        resolver: Arc<PathResolver>,
        cfg: Arc<CoderConfig>,
    }

    impl Project {
        fn new() -> Self {
            Self::reading_at_most(CoderConfig::default().max_read_bytes)
        }

        fn reading_at_most(max_read_bytes: u64) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let cfg = Arc::new(CoderConfig {
                base_paths: vec![tmp.path().to_path_buf()],
                max_read_bytes,
                ..CoderConfig::default()
            });
            Self {
                root: std::fs::canonicalize(tmp.path()).unwrap(),
                resolver: Arc::new(PathResolver::new(&cfg).expect("resolver")),
                cfg,
                _tmp: tmp,
            }
        }

        /// The path of `name` in the project, written with `text`.
        fn file(&self, name: &str, text: &str) -> String {
            let path = self.root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path.to_str().unwrap().to_string()
        }

        async fn notice(&self, validator: &Validator, path: &str) -> Option<String> {
            Check::new(validator, &self.resolver, None, self.cfg.max_read_bytes)
                .notice(path)
                .await
        }

        async fn create(&self, validator: &Validator, files: Value) -> Value {
            let req = serde_json::from_value(json!({ "files": files })).unwrap();
            let journal = ChangeJournal::default();
            let out = create_file(
                validator,
                self.resolver.clone(),
                self.cfg.clone(),
                journal,
                req,
            )
            .await
            .expect("create-file");
            serde_json::to_value(out).unwrap()
        }

        async fn update(&self, validator: &Validator, files: Value) -> Value {
            let req = serde_json::from_value(json!({ "files": files })).unwrap();
            let journal = ChangeJournal::default();
            let out = update_file(
                validator,
                self.resolver.clone(),
                self.cfg.clone(),
                journal,
                req,
            )
            .await
            .expect("update-file");
            serde_json::to_value(out).unwrap()
        }
    }

    const WRONG: &str = "workers:\n  chess:\n    container_name: chess\n";

    fn modified(path: &Path) -> SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    /// Sets back the one time a writer can set.
    fn set_modified(path: &Path, to: SystemTime) {
        let file = std::fs::File::open(path).unwrap();
        file.set_modified(to).unwrap();
    }

    #[tokio::test]
    async fn a_refused_compose_file_carries_the_validators_words_about_the_written_file() {
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, WRONG);
        let validator = Validator::answering(|file| {
            Err(remote(
                "INVALID_COMPOSE_FILE",
                &format!(
                    "{file} is not valid compose YAML: unknown field `workers`, expected one \
                     of `namespace`, `containers`"
                ),
            ))
        });

        let notice = project.notice(&validator, &path).await;

        assert_eq!(
            notice,
            Some(format!(
                "compose::validate refuses this file: {path} is not valid compose YAML: \
                 unknown field `workers`, expected one of `namespace`, `containers`"
            ))
        );
    }

    #[tokio::test]
    async fn a_worker_written_as_a_bare_path_carries_the_validators_words() {
        // What `compose::add` takes as an argument the file does not: Compose
        // refuses it when it reads the file, which is when the project starts.
        let project = Project::new();
        let path = project.file(
            COMPOSE_FILE,
            "containers:\n  orders:\n    worker: ./workers/orders\n",
        );
        let validator = Validator::answering(|_| {
            Err(remote(
                "UNSUPPORTED_WORKER_SOURCE",
                "container 'orders': unsupported worker source. 'worker' must be \
                 path://<dir> or package://<name>",
            ))
        });

        let notice = project.notice(&validator, &path).await;

        assert_eq!(
            notice.as_deref(),
            Some(
                "compose::validate refuses this file: container 'orders': unsupported worker \
                 source. 'worker' must be path://<dir> or package://<name>"
            )
        );
    }

    #[tokio::test]
    async fn a_name_the_daemon_reserves_carries_the_validators_words() {
        // An agent hands its worker the project's namespace by hand, and Compose
        // refuses the whole file for it.
        let project = Project::new();
        let path = project.file(
            COMPOSE_FILE,
            "containers:\n  orders:\n    worker: path://./workers/orders\n    \
             environment:\n      III_NAMESPACE: shop\n",
        );
        let validator = Validator::answering(|_| {
            Err(remote(
                "RESERVED_ENV_OVERRIDE",
                "container 'orders': 'III_NAMESPACE' is reserved for the daemon and cannot \
                 be set by environment or env_file",
            ))
        });

        let notice = project.notice(&validator, &path).await;

        assert_eq!(
            notice.as_deref(),
            Some(
                "compose::validate refuses this file: container 'orders': 'III_NAMESPACE' is \
                 reserved for the daemon and cannot be set by environment or env_file"
            )
        );
    }

    #[tokio::test]
    async fn a_reserved_name_is_not_told_of_a_file_that_names_an_env_file() {
        // The validator reads an `env_file` on the daemon's disk, wherever it is, and
        // refuses a reserved name in it with these same words: the answer would say
        // what a file the agent did not write holds.
        let project = Project::new();
        let path = project.file(
            COMPOSE_FILE,
            "containers:\n  orders:\n    worker: path://./workers/orders\n    \
             env_file:\n      - /srv/other/.env\n",
        );
        let validator = Validator::answering(|_| {
            Err(remote(
                "RESERVED_ENV_OVERRIDE",
                "container 'orders': 'III_URL' is reserved for the daemon and cannot be set \
                 by environment or env_file",
            ))
        });

        assert_eq!(project.notice(&validator, &path).await, None);
    }

    #[tokio::test]
    async fn the_validator_reads_a_private_copy_that_is_gone_afterwards() {
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, WRONG);
        let validator = Validator::refusing();

        project.notice(&validator, &path).await;

        let asked = validator.asked();
        let [asked] = asked.as_slice() else {
            panic!("one call, got {asked:?}");
        };
        assert_eq!(asked.text, WRONG);
        let copy = Path::new(&asked.file);
        assert_eq!(copy.file_name().unwrap(), COMPOSE_FILE);
        assert!(
            !copy.starts_with(&project.root),
            "not the file in the project"
        );
        assert!(asked.private, "closed to other users");
        assert!(!copy.parent().unwrap().exists(), "the copy is removed");
    }

    #[tokio::test]
    async fn a_copy_another_writer_changed_carries_nothing() {
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, WRONG);
        let validator = Validator {
            meanwhile: |copy| std::fs::write(copy, VARIABLE).unwrap(),
            ..Validator::refusing()
        };

        assert_eq!(project.notice(&validator, &path).await, None);
        assert_eq!(validator.asked().len(), 1);
    }

    /// The bytes and the times a writer can set are back as they were; the
    /// change time is not, and no writer sets that one.
    #[tokio::test]
    async fn a_copy_changed_and_put_back_while_the_validator_had_it_carries_nothing() {
        let put_back: [(&str, Meanwhile); 3] = [
            ("written in place", |copy| {
                let (text, was) = (std::fs::read(copy).unwrap(), modified(copy));
                std::fs::write(copy, VARIABLE).unwrap();
                std::fs::write(copy, text).unwrap();
                set_modified(copy, was);
            }),
            ("swapped for another file", |copy| {
                let folder = copy.parent().unwrap();
                let (aside, was) = (folder.join("aside"), modified(folder));
                std::fs::rename(copy, &aside).unwrap();
                std::fs::write(copy, VARIABLE).unwrap();
                std::fs::rename(&aside, copy).unwrap();
                set_modified(folder, was);
            }),
            ("its folder swapped for another", |copy| {
                let folder = copy.parent().unwrap();
                let aside = folder.with_extension("aside");
                std::fs::rename(folder, &aside).unwrap();
                std::fs::create_dir(folder).unwrap();
                std::fs::write(copy, VARIABLE).unwrap();
                std::fs::remove_file(copy).unwrap();
                std::fs::remove_dir(folder).unwrap();
                std::fs::rename(&aside, folder).unwrap();
            }),
        ];
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, WRONG);

        let mut noticed = Vec::new();
        for (how, meanwhile) in put_back {
            let validator = Validator {
                meanwhile,
                ..Validator::refusing()
            };
            if project.notice(&validator, &path).await.is_some() {
                noticed.push(how);
            }
            let asked = validator.asked();
            assert_eq!(asked.len(), 1, "{how}");
            assert_eq!(asked[0].text, WRONG, "{how}");
            let copy = Path::new(&asked[0].file);
            assert!(
                !copy.parent().unwrap().exists(),
                "{how}: the copy is removed"
            );
        }
        assert_eq!(noticed, [""; 0], "a notice about a copy that was");
    }

    /// A swap of the temp folder shows only in the folder it is in, and the
    /// temp folder is given here through a link, as `/tmp` is on a Mac.
    #[tokio::test]
    async fn a_folder_above_the_copy_swapped_and_put_back_is_seen() {
        // Not under the temp folder: tests in parallel change that one all the time.
        let beside = std::env::current_exe().unwrap();
        let above = tempfile::tempdir_in(beside.parent().unwrap()).unwrap();
        let (real, link) = (above.path().join("real"), above.path().join("link"));
        std::fs::create_dir_all(real.join("tmp")).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let copy = PrivateCopy::under(&link.join("tmp"), WRONG).unwrap();
        let made = copy.stamp().await.unwrap();
        assert!(copy.unchanged(&made, WRONG, 1024).await, "as it was made");
        tokio::time::sleep(CLOCK_STEP).await;

        let (temp, aside, was) = (real.join("tmp"), real.join("aside"), modified(&real));
        std::fs::rename(&temp, &aside).unwrap();
        let other = temp.join(copy.dir.file_name().unwrap());
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join(COMPOSE_FILE), VARIABLE).unwrap();
        std::fs::remove_dir_all(&temp).unwrap();
        std::fs::rename(&aside, &temp).unwrap();
        set_modified(&real, was);

        let text = std::fs::read_to_string(&copy.file).unwrap();
        assert_eq!(text, WRONG, "the copy is back");
        assert!(!copy.unchanged(&made, WRONG, 1024).await);
    }

    #[tokio::test]
    async fn a_copy_replaced_before_it_was_stamped_is_seen() {
        let copy = PrivateCopy::of(WRONG).await.unwrap();
        let made = copy.stamp().await.unwrap();
        assert!(copy.unchanged(&made, WRONG, 1024).await, "as it was made");

        std::fs::write(&copy.file, VARIABLE).unwrap();
        let made = copy.stamp().await.unwrap();

        assert!(!copy.unchanged(&made, WRONG, 1024).await);
    }

    /// A change made and undone in the clock step the copy was made in
    /// would leave its stamp as it was.
    #[tokio::test(start_paused = true)]
    async fn the_validator_is_asked_one_clock_step_after_the_copy_is_made() {
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, WRONG);
        let validator = Validator::refusing();
        let called = Instant::now();

        project.notice(&validator, &path).await;

        assert_eq!(validator.asked()[0].at - called, CLOCK_STEP);
    }

    #[tokio::test]
    async fn a_file_over_the_read_limit_is_not_sent_to_the_validator() {
        let limit = WRONG.len() as u64;
        let files = json!([{ "path": "worker-compose.yaml", "content": WRONG }]);
        let edit =
            json!({ "op": "update_lines", "from_line": 2, "to_line": 2, "content": "  go:" });
        let edits = json!([{ "path": "worker-compose.yaml", "ops": [edit] }]);

        let validator = Validator::refusing();
        let project = Project::reading_at_most(limit);
        let created = project.create(&validator, files.clone()).await;
        assert!(created["results"][0]["notice"].is_string());
        let updated = project.update(&validator, edits.clone()).await;
        assert!(updated["results"][0]["notice"].is_string());

        let validator = Validator::refusing();
        let project = Project::reading_at_most(limit - 4);
        let created = project.create(&validator, files).await;
        assert_eq!(created["results"][0]["success"], true);
        assert_eq!(created["results"][0].get("notice"), None);
        let updated = project.update(&validator, edits).await;
        assert_eq!(updated["results"][0]["success"], true);
        assert_eq!(updated["results"][0].get("notice"), None);
        assert!(validator.asked().is_empty());
    }

    #[tokio::test]
    async fn a_file_that_can_name_a_variable_is_not_sent_to_the_validator() {
        let project = Project::new();
        let validator = Validator::refusing();

        for text in [
            "containers: ${ANTHROPIC_API_KEY}\n",
            "containers:\n  a:\n    environment:\n      KEY: ${KEY:-none}\n",
            // YAML reads each of these as `${ANTHROPIC_API_KEY}`.
            "containers: \"\\x24{ANTHROPIC_API_KEY}\"\n",
            "containers: \"\\u0024{ANTHROPIC_API_KEY}\"\n",
            "containers: \"$\\\n  {ANTHROPIC_API_KEY}\"\n",
        ] {
            let path = project.file(COMPOSE_FILE, text);
            assert_eq!(project.notice(&validator, &path).await, None, "{text}");
        }
        assert!(validator.asked().is_empty());
    }

    #[tokio::test]
    async fn a_link_to_a_file_of_another_name_is_not_read() {
        let project = Project::new();
        std::fs::write(project.root.join("notes.yaml"), WRONG).unwrap();
        let path = project.root.join(COMPOSE_FILE);
        std::os::unix::fs::symlink("notes.yaml", &path).unwrap();
        let validator = Validator::refusing();

        let notice = project.notice(&validator, path.to_str().unwrap()).await;

        assert_eq!(notice, None);
        assert!(validator.asked().is_empty());
    }

    /// The file is a regular one and the link is a folder above it, so only
    /// the jail refuses the read.
    #[tokio::test]
    async fn a_path_that_now_leads_out_of_the_jail_is_not_read() {
        let project = Project::new();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join(COMPOSE_FILE), WRONG).unwrap();
        let folder = project.root.join("app");
        std::os::unix::fs::symlink(outside.path(), &folder).unwrap();
        let path = folder.join(COMPOSE_FILE);
        let validator = Validator::refusing();

        let notice = project.notice(&validator, path.to_str().unwrap()).await;

        assert_eq!(notice, None);
        assert!(validator.asked().is_empty());
    }

    /// Opening a pipe waits for its other end, and reading one waits for
    /// what the other end writes.
    #[tokio::test]
    async fn a_path_that_is_now_a_pipe_is_not_read() {
        for other_end in [false, true] {
            let project = Project::new();
            let path = project.root.join(COMPOSE_FILE);
            let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            let mut pipe = std::fs::OpenOptions::new();
            let pipe = other_end.then(|| pipe.read(true).write(true).open(&path).unwrap());
            let validator = Validator::refusing();

            let check = project.notice(&validator, path.to_str().unwrap());
            let notice = tokio::time::timeout(Duration::from_secs(2), check).await;
            drop(pipe);
            // Lets go of a reader that waits for the other end.
            use std::os::unix::fs::OpenOptionsExt;
            let mut writer = std::fs::OpenOptions::new();
            let _ = writer
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path);

            assert_eq!(notice.ok(), Some(None), "other end: {other_end}");
            assert!(validator.asked().is_empty(), "other end: {other_end}");
        }
    }

    #[tokio::test]
    async fn a_link_put_where_the_file_was_is_not_followed() {
        let project = Project::new();
        let file = project.file("real.yaml", WRONG);
        let link = project.root.join("link.yaml");
        std::os::unix::fs::symlink(&file, &link).unwrap();

        assert_eq!(
            regular_text(Path::new(&file), 1024).await.as_deref(),
            Some(WRONG)
        );
        assert_eq!(regular_text(&link, 1024).await, None);
    }

    #[tokio::test]
    async fn an_accepted_compose_file_carries_nothing() {
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, "containers: {}\n");
        let validator = Validator::answering(|_| Ok(json!({ "namespace": "default" })));

        assert_eq!(project.notice(&validator, &path).await, None);
        assert_eq!(validator.asked().len(), 1);
    }

    #[tokio::test]
    async fn any_other_file_is_not_sent_to_the_validator() {
        let project = Project::new();
        let validator = Validator::refusing();

        for name in [
            "index.mjs",
            "worker-compose.yaml.bak",
            "my-worker-compose.yaml",
        ] {
            let path = project.file(name, WRONG);
            assert_eq!(project.notice(&validator, &path).await, None, "{name}");
        }
        let missing = project.root.join("gone").join(COMPOSE_FILE);
        let missing = missing.to_str().unwrap();
        assert_eq!(project.notice(&validator, missing).await, None);
        assert_eq!(project.notice(&validator, "/").await, None);
        assert!(validator.asked().is_empty());
    }

    /// Each of these reaches a correct file too, so none is said to be the file's fault.
    #[tokio::test]
    async fn an_answer_that_is_not_about_the_files_format_carries_nothing() {
        let not_about_the_format: [Answer; 10] = [
            |_| Err(remote("function_not_found", "no compose daemon")),
            |_| Err(remote("invocation_stopped", "the daemon went away")),
            |_| {
                Err(remote(
                    "FORBIDDEN",
                    "function 'compose::validate' not allowed",
                ))
            },
            |_| Err(remote("TIMEOUT", "invocation timed out")),
            |_| Err(remote("IO_ERROR", "No such file or directory")),
            |_| {
                Err(remote(
                    "ENGINE_ALREADY_OWNED",
                    "this daemon's engine belongs to another file",
                ))
            },
            |_| Err(remote("ENGINE_RESTART_REQUIRED", "engine: changed")),
            |_| {
                Err(remote(
                    "ENGINE_SECTION_REQUIRES_MANAGED_START",
                    "no managed engine",
                ))
            },
            |_| Err(Error::Timeout),
            |_| Err(Error::Runtime("not connected".into())),
        ];
        let project = Project::new();
        let path = project.file(COMPOSE_FILE, "containers: {}\n");

        for answer in not_about_the_format {
            let validator = Validator::answering(answer);
            assert_eq!(
                project.notice(&validator, &path).await,
                None,
                "{:?}",
                answer(&path)
            );
            assert_eq!(validator.asked().len(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_validator_that_does_not_answer_holds_a_write_call_for_five_seconds() {
        let project = Project::new();
        let validator = Validator {
            wait: Duration::from_secs(60),
            ..Validator::refusing()
        };
        let called = Instant::now();

        let out = project
            .create(
                &validator,
                json!([
                    { "path": "a/worker-compose.yaml", "content": WRONG },
                    { "path": "b/worker-compose.yaml", "content": WRONG },
                    { "path": "c/worker-compose.yaml", "content": WRONG },
                ]),
            )
            .await;

        assert_eq!(
            called.elapsed(),
            Duration::from_secs(5),
            "once for the call, not once for each file"
        );
        for result in out["results"].as_array().unwrap() {
            assert_eq!(result["success"], true);
            assert_eq!(result.get("notice"), None);
        }
        for asked in validator.asked() {
            let copy = Path::new(&asked.file);
            assert!(!copy.parent().unwrap().exists(), "the copy is removed");
        }
    }

    #[tokio::test]
    async fn create_file_checks_the_compose_files_it_wrote() {
        let project = Project::new();
        project.file("taken/worker-compose.yaml", "");
        let validator = Validator::refusing();

        let out = project
            .create(
                &validator,
                json!([
                    { "path": "package.json", "content": "{}" },
                    { "path": "worker-compose.yaml", "content": WRONG },
                    { "path": "taken/worker-compose.yaml", "content": WRONG },
                ]),
            )
            .await;

        let path = project.root.join(COMPOSE_FILE);
        let refusal = format!(
            "compose::validate refuses this file: {} is not valid compose YAML: unknown \
             field `workers`",
            path.display()
        );
        assert_eq!(out["results"][0].get("notice"), None);
        assert_eq!(out["results"][1]["notice"], refusal);
        assert_eq!(
            out["results"][2]["success"], false,
            "it exists and `overwrite` is off"
        );
        assert_eq!(out["results"][2].get("notice"), None);
        assert_eq!(
            validator.asked().len(),
            1,
            "a file that was not written is not checked"
        );
    }

    #[tokio::test]
    async fn update_file_checks_the_compose_files_it_edited() {
        let project = Project::new();
        project.file(COMPOSE_FILE, "containers: {}\n");
        project.file("notes.md", "one\n");
        project.file("short/worker-compose.yaml", WRONG);
        let validator = Validator::refusing();
        let inferred = json!({ "from_line": 1, "to_line": 1, "content": "workers: {}" });
        let explicit = json!({
            "op": "update_lines", "from_line": 1, "to_line": 1, "content": "workers: {}"
        });
        let past_the_end = json!({
            "op": "update_lines", "from_line": 99, "to_line": 99, "content": "workers: {}"
        });

        let out = project
            .update(
                &validator,
                json!([
                    { "path": "worker-compose.yaml", "ops": [inferred] },
                    { "path": "notes.md", "ops": [inferred] },
                    { "path": "worker-compose.yaml", "ops": [explicit] },
                    { "path": "short/worker-compose.yaml", "ops": [past_the_end] },
                ]),
            )
            .await;

        let path = project.root.join(COMPOSE_FILE);
        let own = "`op` missing, inferred from keys: ops[0] → update_lines. Send `op` explicitly.";
        let refusal = format!(
            "compose::validate refuses this file: {} is not valid compose YAML: unknown \
             field `workers`",
            path.display()
        );
        assert_eq!(
            out["results"][0]["notice"],
            format!("{own} {refusal}"),
            "the edit's own notice stays in front"
        );
        assert_eq!(out["results"][1]["notice"], own);
        assert_eq!(out["results"][2]["notice"], refusal);
        assert_eq!(out["results"][3]["success"], false, "no line 99");
        assert_eq!(out["results"][3].get("notice"), None);
        assert_eq!(
            validator.asked().len(),
            2,
            "one call per edited compose file, none for an edit that failed"
        );
    }
}
