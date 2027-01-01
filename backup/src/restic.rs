//! Never include subprocess output in an engine reply. Restic receives its
//! repository password on a private pipe, separate from every command line.
use crate::{
    Host, Settings, Status, ensure_running,
    fault::{Explain, fault},
    keys::Credentials,
    now, save, snapshot,
};
use anyhow::{Error, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

mod profile;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Online,
    Prepare,
    Finish,
}

pub fn repository_id(location: &str) -> String {
    format!("{:x}", Sha256::digest(location.as_bytes()))
}

/// Runs the program `$0` in a process group of its own. Standard input is a
/// pipe that only this worker holds: once the worker is gone, however it ended,
/// the group ends too. So does what the program leaves behind. No export goes on
/// while it is copied, or beside the next one.
const SUPERVISED: &str = "
exec 3<&0 </dev/null
{ read -r _ <&3; trap '' TERM; kill -s TERM 0; sleep 1; kill -s KILL 0; } &
exec 3<&-
\"$0\"
code=$?
trap '' TERM
kill -s TERM 0
exit $code
";

/// Whether `child` has ended. It is not reaped, so its number stays taken, as
/// that of its process group does.
fn ended(child: &Child) -> bool {
    // SAFETY: all zeros is a valid value, which waitid leaves if it finds nothing.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: info is writable, and the child is not reaped yet.
    let asked = unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, options) };
    asked != 0 || info.si_signo != 0
}

/// Ask first, so restic can remove its repository lock, then insist. A child
/// that leads a process group ends with everything in it, which gets a second.
fn end(child: &mut Child) {
    let pid = child.id() as i32;
    // SAFETY: the child is not reaped before the end of this function, so its
    // number, and that of a group it leads, cannot be somebody else's.
    let leads = unsafe { libc::getpgid(pid) } == pid;
    let target = if leads { -pid } else { pid };
    // SAFETY: as above.
    unsafe { libc::kill(target, libc::SIGTERM) };
    for tenths in 0..30 {
        if ended(child) && (!leads || tenths >= 10) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // SAFETY: as above.
    unsafe { libc::kill(target, libc::SIGKILL) };
    let _ = child.wait();
}

/// The tag of a snapshot whose restore has not been checked, or failed.
const UNVERIFIED: &str = "iii-unverified";

/// Fails with exit code 10 if there is no repository. Without `--no-lock` it
/// would also fail on the lock of a killed restic, before `unlock` can run.
const EXISTS: [&str; 3] = ["cat", "config", "--no-lock"];

/// The longest one restic command or source preparation may take. It only
/// ends a job that hangs, so a first upload over a slow line must fit.
const LIMIT: Duration = Duration::from_secs(12 * 3600);

/// Wait for `child`, and end it once `check` fails.
fn wait(child: &mut Child, check: impl Fn() -> Result<()>) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let checked = check().and_then(|()| {
            ensure!(
                start.elapsed() < LIMIT,
                fault(
                    "TIMED_OUT",
                    "one step took longer than 12 hours and was ended"
                )
            );
            Ok(())
        });
        if let Err(error) = checked {
            end(child);
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What a restic command that failed means for the operator.
fn failed(command: &str, code: Option<i32>) -> Error {
    let (name, text) = match (code, command) {
        (Some(11), _) => (
            "REPOSITORY_LOCKED",
            "another restic is using the repository; try again when it has ended",
        ),
        (Some(12), _) => (
            "REPOSITORY_PASSWORD",
            "BACKUP_REPOSITORY_PASSWORD does not open this repository; use one repository per project",
        ),
        (_, "init") => (
            "REPOSITORY_FAILED",
            "cannot create the repository; check the destination, its sign-in and its free space, and delete a repository that an earlier attempt left unfinished",
        ),
        (_, "backup") => (
            "REPOSITORY_FAILED",
            "cannot save the snapshot; check the connection to the repository and its free space",
        ),
        (_, "restore") => (
            "RESTORE_FAILED",
            "the snapshot could not be restored, so it cannot be relied on; check the free space of BACKUP_HOME, then the repository with `restic check`",
        ),
        (_, "tag" | "forget") => (
            "REPOSITORY_FAILED",
            "the snapshot was restored, but the list of snapshots could not be updated; check that this worker may change and delete files in the repository",
        ),
        _ => (
            "REPOSITORY_FAILED",
            "cannot open the repository; check the destination, the connection and its sign-in",
        ),
    };
    let end = match code {
        Some(code) => format!("exit code {code}"),
        None => "killed".into(),
    };
    fault(name, format!("{text} (restic {command}: {end})"))
}

fn unreadable() -> String {
    "restic gave an answer that this worker does not understand; use restic 0.18.1 or newer".into()
}

pub struct Repository<'a> {
    pub host: &'a Host,
    pub location: String,
    pub auth: &'a Credentials,
}

impl Repository<'_> {
    fn call(&self, args: &[&str]) -> Result<Option<Vec<u8>>> {
        self.restic(args).explain("HOST_SETUP", || {
            let command = args[0];
            format!("cannot run `restic {command}` in BACKUP_HOME; check its free space and owner")
        })
    }

    fn restic(&self, args: &[&str]) -> Result<Option<Vec<u8>>> {
        let mut cmd = Command::new(&self.host.restic);
        cmd.env_clear();
        for key in [
            "PATH",
            "HOME",
            "SSH_AUTH_SOCK",
            "TMPDIR",
            "SSL_CERT_FILE",
            "AWS_DEFAULT_REGION",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        // The output goes to a file. Sixty progress lines a second would fill it.
        cmd.env("RESTIC_PROGRESS_FPS", "0.1");
        // A repository whose creation was cut short has a key and no config, and
        // restic then refuses to create or open it. So a stop, which Compose
        // sends to the whole process group, must not reach this one command, and
        // it must get by without this worker.
        let creates = args == ["init"];
        let credentials = match &self.auth.aws {
            // It asks for them again after seconds, when this worker may be gone
            // and its pipe would block. Like the pipe, its environment is open
            // only to this user.
            Some((id, secret)) if creates => {
                cmd.env("AWS_ACCESS_KEY_ID", id)
                    .env("AWS_SECRET_ACCESS_KEY", secret)
                    .env("AWS_EC2_METADATA_DISABLED", "true");
                None
            }
            Some((id, secret)) => Some(profile::Profile::attach(
                &mut cmd,
                &self.host.home,
                id,
                secret,
            )?),
            None => None,
        };
        if self.location.starts_with("sftp:") {
            cmd.args([
                "-o",
                "sftp.args=-oBatchMode=yes -oStrictHostKeyChecking=yes",
            ]);
        }
        cmd.args([
            "--json",
            "--repo",
            &self.location,
            "--password-file",
            "/dev/stdin",
        ])
        .args(args)
        .current_dir(if args.first() == Some(&"backup") {
            self.host.home.join("staged")
        } else {
            self.host.home.clone()
        })
        .stdin(Stdio::piped())
        .stderr(Stdio::null());
        let output = tempfile::tempfile_in(&self.host.home)?;
        cmd.stdout(output.try_clone()?);
        if creates {
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().explain("RESTIC_MISSING", || {
            "cannot start restic; install 0.18.1 or newer, or set BACKUP_RESTIC to its path".into()
        })?;
        let sent = writeln!(child.stdin.take().unwrap(), "{}", self.auth.password);
        let status = wait(&mut child, || {
            if !creates {
                ensure_running()?;
            }
            credentials.as_ref().map_or(Ok(()), |p| p.serve())
        })?;
        if status.code() == Some(10) && args == EXISTS {
            return Ok(None);
        }
        ensure!(status.success(), failed(args[0], status.code()));
        sent?;
        use std::io::{Read, Seek, SeekFrom};
        let mut file = output;
        let mut data = Vec::new();
        file.seek(SeekFrom::End(-(file.metadata()?.len().min(65536) as i64)))?;
        file.read_to_end(&mut data)?;
        Ok(Some(data))
    }

    /// Remove the lock of a restic that was killed, which would block others.
    /// Restic keeps those whose process may still run.
    fn unlock(&self) -> Result<()> {
        self.call(&["unlock"])?;
        Ok(())
    }

    /// Save the staged copy. The snapshot is `UNVERIFIED` until `verified`.
    fn backup(&self) -> Result<(String, u64)> {
        if self.call(&EXISTS)?.is_none() {
            self.call(&["init"])?;
        }
        self.unlock()?;
        let bytes = self
            .call(&["backup", "--force", "--tag", UNVERIFIED, "."])?
            .unwrap();
        let last = bytes
            .split(|b| *b == b'\n')
            .rfind(|s| !s.is_empty())
            .ok_or_else(|| fault("RESTIC_ANSWER", unreadable()))?;
        let summary: Value = serde_json::from_slice(last).explain("RESTIC_ANSWER", unreadable)?;
        let id = summary["snapshot_id"]
            .as_str()
            .ok_or_else(|| fault("RESTIC_ANSWER", unreadable()))?;
        let size = summary["total_bytes_processed"]
            .as_u64()
            .ok_or_else(|| fault("RESTIC_ANSWER", unreadable()))?;
        Ok((id.to_owned(), size))
    }

    /// Give a snapshot its lasting tag. Restic saves it under a new ID.
    fn verified(&self, id: &str, tag: &str) -> Result<String> {
        let bytes = self.call(&["tag", "--set", tag, id])?.unwrap();
        bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .find(|line| line["old_snapshot_id"] == id)
            .and_then(|line| line["new_snapshot_id"].as_str().map(str::to_owned))
            .ok_or_else(|| fault("RESTIC_ANSWER", unreadable()))
    }

    pub fn rehearse(&self, id: &str) -> Result<()> {
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            fault(
                "NO_BACKUP",
                "there is no backup to check yet; call backup::run first"
            )
        );
        let scratch = tempfile::tempdir_in(&self.host.home).explain("HOST_SETUP", || {
            "cannot make a folder for the restore check in BACKUP_HOME; check its free space and owner".into()
        })?;
        self.call(&[
            "restore",
            id,
            // Restic keeps directory listings in a cache on this machine. Reading
            // them there would hide damage to those in the repository.
            "--no-cache",
            "--verify",
            "--target",
            scratch
                .path()
                .to_str()
                .ok_or_else(|| fault("HOST_SETUP", "BACKUP_HOME must be valid UTF-8"))?,
        ])?;
        snapshot::validate(scratch.path()).explain("RESTORE_FAILED", || {
            "cannot read the restored snapshot to check it".into()
        })
    }

    pub fn recheck(&self, mut status: Status) -> Result<Status> {
        // Another worker that starts now would sweep the scratch copy.
        let _lock = self.host.lock()?;
        ensure!(
            status.snapshot.is_empty() || status.repository_id == repository_id(&self.location),
            fault(
                "DESTINATION_CHANGED",
                "the last backup went to another destination; call backup::run to make one there first"
            )
        );
        ensure!(
            !status.snapshot.is_empty(),
            fault(
                "NO_BACKUP",
                "there is no backup to check yet; call backup::run first"
            )
        );
        self.unlock()?;
        self.rehearse(&status.snapshot)?;
        // A restore of an older copy cannot repair a newer failed backup, only
        // an earlier check that failed.
        if status.check_failed() {
            status.failure = None;
        }
        status.last_verified = now();
        status.running = false;
        Ok(status)
    }

    pub fn run(&self, settings: &Settings, mode: Mode, status: Status) -> Result<Status> {
        let _lock = self.host.lock()?;
        snapshot::sweep(self.host)?;
        let result = self.attempt(settings, mode, status);
        if result.is_err() {
            let _ = snapshot::discard(self.host);
        }
        result
    }

    fn attempt(&self, settings: &Settings, mode: Mode, mut status: Status) -> Result<Status> {
        let stopped = mode == Mode::Finish;
        let tag = if stopped {
            "iii-coordinated"
        } else {
            "iii-online"
        };
        let fingerprint = repository_id(&self.location);
        if fingerprint != status.repository_id {
            ensure!(
                !stopped,
                fault(
                    "DESTINATION_CHANGED",
                    "this backup was prepared for another destination; set that one again, or discard it with `backup --disarm`"
                )
            );
            status.checkpoint = 0;
            status.checkpoint_ms = 0;
            status.coordinated_snapshot.clear();
            status.coordinated_stores.clear();
            status.repository_id = fingerprint;
        }
        let staged = self.host.home.join("staged");
        let attempt = now();
        if mode == Mode::Prepare {
            // Before the project is stopped for it.
            snapshot::stores(self.host)?;
        }
        if !stopped {
            if let Some(program) = &self.host.prepare {
                ensure!(
                    program.is_absolute(),
                    fault("PREPARE_FAILED", "BACKUP_PREPARE must be an absolute path")
                );
                let mut child = Command::new("/bin/sh")
                    .args(["-c", SUPERVISED])
                    .arg(program)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .explain("PREPARE_FAILED", || {
                        "cannot start the BACKUP_PREPARE program".into()
                    })?;
                let end = wait(&mut child, ensure_running)?;
                ensure!(
                    end.success(),
                    fault(
                        "PREPARE_FAILED",
                        format!(
                            "the BACKUP_PREPARE program failed ({end}); run it by hand to see why"
                        )
                    )
                );
            }
            status.left_out = snapshot::stage(self.host).explain("HOST_SETUP", || {
                "cannot make the copy to back up in BACKUP_HOME; check its free space and owner"
                    .into()
            })?;
        } else {
            let none = || {
                "there is no checkpoint to finish; call backup::prepare, stop the project and run `backup --checkpoint` first".to_owned()
            };
            let bytes = fs::read(staged.join("checkpoint.json")).explain("NO_CHECKPOINT", none)?;
            let (prepared_id, stamp, ms, stores): (String, u64, u64, Vec<String>) =
                serde_json::from_slice(&bytes).explain("NO_CHECKPOINT", none)?;
            ensure!(
                prepared_id == status.snapshot && stamp >= status.last_backup && stamp <= attempt,
                fault(
                    "STALE_CHECKPOINT",
                    "the checkpoint does not belong to the last backup; discard it with `backup --disarm` and prepare again"
                )
            );
            status.checkpoint = stamp;
            status.checkpoint_ms = ms;
            status.coordinated_stores = stores;
        }
        let (id, bytes) = self.backup()?;
        self.rehearse(&id)?;
        // Only now, so that retention never keeps a snapshot that does not
        // restore in place of one that does.
        let id = self.verified(&id, tag)?;
        if stopped {
            // The files date from the preparation, so `last_backup` stays.
            status.coordinated_snapshot = id.clone();
        } else {
            status.last_backup = attempt;
        }
        status.bytes = bytes;
        status.snapshot = id;
        status.last_verified = now();
        status.local_only = settings.destination == "local";
        status.running = false;
        status.failure = None;
        // Do not delete any previous recovery point until this restore passes.
        self.call(&["forget", "--tag", UNVERIFIED, "--unsafe-allow-remove-all"])?;
        let days = settings.keep_days.to_string();
        self.call(&[
            "forget",
            "--tag",
            tag,
            // One series per tag, also after the host or the folder is renamed.
            "--group-by",
            "",
            "--keep-last",
            "3",
            "--keep-daily",
            &days,
            "--prune",
        ])?;
        save(&self.host.home.join("status.json"), &status)?;
        if mode == Mode::Prepare {
            save(&self.host.home.join("armed"), &(&status.snapshot, now()))?;
        } else {
            snapshot::clear(self.host)?;
        }
        Ok(status)
    }
}
