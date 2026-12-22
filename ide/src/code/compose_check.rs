//! A `worker-compose.yaml` written through `coder::create-file` or
//! `coder::update-file` is checked with `compose::validate` in the same call,
//! and the file's result says what the validator refused. An agent told to
//! validate the file itself reads the instruction and skips the call
//! (MOT-6272); the answer to its own write it does read.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::json;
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

/// The answer of `compose::validate` for YAML that does not parse and for a
/// key or a value the format does not have. No other answer is passed on:
/// some of them reach a correct file too (an `engine:` section the daemon
/// does not own, no such function, a call the engine's access rules refuse).
// shortcut: the validator's other content errors (no containers, an unknown
// dependency) are not reported; add a code when a hand-written file fails on it.
const REFUSED_FORMAT: &str = "INVALID_COMPOSE_FILE";

/// The validator answers in well under a second. A write call that is done
/// is not held longer than this, however many compose files it wrote, for a
/// validator that does not answer.
const VALIDATOR_WAIT: Duration = Duration::from_secs(5);

/// `coder::create-file` as registered: the write, then the check of each
/// compose file it wrote.
pub async fn create_file(
    fwd: &dyn CallFwd,
    resolver: Arc<PathResolver>,
    cfg: Arc<CoderConfig>,
    journal: ChangeJournal,
    req: CreateFileInput,
) -> Result<CreateFileOutput, String> {
    let scope = req.fs_scope.clone();
    let mut out = created::handle_with_journal(resolver.clone(), cfg, journal, req).await?;
    let check = Check::new(fwd, &resolver, scope.as_ref());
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
    let scope = req.fs_scope.clone();
    let mut out = updated::handle_with_journal(resolver.clone(), cfg, journal, req).await?;
    let check = Check::new(fwd, &resolver, scope.as_ref());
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
/// until when the call waits for the validator.
struct Check<'a> {
    fwd: &'a dyn CallFwd,
    resolver: &'a PathResolver,
    scope: Option<&'a FsScope>,
    until: Instant,
}

impl<'a> Check<'a> {
    fn new(fwd: &'a dyn CallFwd, resolver: &'a PathResolver, scope: Option<&'a FsScope>) -> Self {
        Self {
            fwd,
            resolver,
            scope,
            until: Instant::now() + VALIDATOR_WAIT,
        }
    }

    /// What `compose::validate` refuses in the format of the file at `path`,
    /// when it is a `worker-compose.yaml`. `None` for any other file, a file
    /// whose format it accepts, a file with a `$` or a `\` in it, and a
    /// validator that is not there or does not answer in time.
    ///
    /// The validator's words go to whoever wrote the file, and they quote what
    /// it read. So it reads only what the writer can read anyway.
    async fn notice(&self, path: &str) -> Option<String> {
        if Path::new(path).file_name()? != COMPOSE_FILE {
            return None;
        }
        // Through the jail again, and a regular file only, as
        // `coder::read-file` would: the path may lead somewhere else since
        // the write.
        let readable = self.resolver.require_writable_scope(self.scope, path);
        let readable = readable.ok()?;
        if !tokio::fs::metadata(&readable).await.ok()?.is_file() {
            return None;
        }
        let text = tokio::fs::read_to_string(readable).await.ok()?;
        // The validator fills `${VAR}` in from the Compose daemon's
        // environment. A text with no `$`, and no `\` (which YAML reads as an
        // escape that may stand for one), names no variable.
        if text.contains(['$', '\\']) {
            return None;
        }
        // A copy, so that another write to the file cannot put a variable in
        // while the validator reads.
        let copy = PrivateCopy::of(&text).await?;
        let file = copy.file.to_str()?;
        let call = self.fwd.call("compose::validate", json!({ "file": file }));
        let answer = tokio::time::timeout_at(self.until, call).await.ok()?;
        // The temp folder may be one the caller can write in too.
        if tokio::fs::read_to_string(&copy.file).await.ok()? != text {
            return None;
        }
        match answer {
            Err(Error::Remote { code, message, .. }) if code == REFUSED_FORMAT => {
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

/// A compose file's text in a folder of its own under the temp folder, closed
/// to other users. Removed when dropped.
struct PrivateCopy {
    name: String,
    dir: PathBuf,
    file: PathBuf,
}

impl PrivateCopy {
    async fn of(text: &str) -> Option<Self> {
        let name = format!("ide-compose-check-{}", uuid::Uuid::new_v4());
        let dir = std::env::temp_dir().join(&name);
        let mut private = tokio::fs::DirBuilder::new();
        #[cfg(unix)]
        private.mode(0o700);
        private.create(&dir).await.ok()?;
        let copy = Self {
            name,
            file: dir.join(COMPOSE_FILE),
            dir,
        };
        tokio::fs::write(&copy.file, text).await.ok()?;
        Some(copy)
    }
}

impl Drop for PrivateCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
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
    }

    /// Stands in for `compose::validate`: keeps what it was asked about, then
    /// answers with `answer`.
    struct Validator {
        answer: Answer,
        asked: Mutex<Vec<Asked>>,
        wait: Duration,
        /// A text another writer puts in the file while the validator has it.
        swap: Option<&'static str>,
    }

    impl Validator {
        fn answering(answer: Answer) -> Self {
            Self {
                answer,
                asked: Mutex::new(Vec::new()),
                wait: Duration::ZERO,
                swap: None,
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
            #[cfg(unix)]
            let private = {
                use std::os::unix::fs::PermissionsExt;
                let folder = Path::new(&file).parent().unwrap();
                std::fs::metadata(folder).unwrap().permissions().mode() & 0o077 == 0
            };
            #[cfg(not(unix))]
            let private = true;
            self.asked.lock().unwrap().push(Asked {
                file: file.clone(),
                text,
                private,
            });
            if let Some(text) = self.swap {
                std::fs::write(&file, text).unwrap();
            }
            tokio::time::sleep(self.wait).await;
            (self.answer)(&file)
        }
    }

    fn remote(code: &str, message: &str) -> Error {
        Error::Remote {
            code: code.to_string(),
            message: message.to_string(),
            stacktrace: None,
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
            let tmp = tempfile::tempdir().unwrap();
            let cfg = Arc::new(CoderConfig {
                base_paths: vec![tmp.path().to_path_buf()],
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
            Check::new(validator, &self.resolver, None)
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
            swap: Some("containers: ${ANTHROPIC_API_KEY}\n"),
            ..Validator::refusing()
        };

        assert_eq!(project.notice(&validator, &path).await, None);
        assert_eq!(validator.asked().len(), 1);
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

    #[cfg(unix)]
    #[tokio::test]
    async fn a_path_that_now_leads_out_of_the_jail_is_not_read() {
        let project = Project::new();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "token").unwrap();
        let path = project.root.join(COMPOSE_FILE);
        std::os::unix::fs::symlink(outside.path().join("secret"), &path).unwrap();
        let validator = Validator::refusing();

        let notice = project.notice(&validator, path.to_str().unwrap()).await;

        assert_eq!(notice, None);
        assert!(validator.asked().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_path_that_is_now_a_pipe_is_not_read() {
        let project = Project::new();
        let path = project.root.join(COMPOSE_FILE);
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // Held open, so a read of the pipe waits until this is dropped.
        let pipe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let validator = Validator::refusing();

        let check = project.notice(&validator, path.to_str().unwrap());
        let notice = tokio::time::timeout(Duration::from_secs(2), check).await;
        drop(pipe);

        assert_eq!(notice.ok(), Some(None), "the pipe is not read");
        assert!(validator.asked().is_empty());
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
