//! Running a program of the system for what it prints.

use std::io::{Error, ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// What `command` prints to its stdout, whatever it exits with; one that a signal
/// ended has not printed all of it. It is ended when it takes longer than `limit`,
/// and what it started is waited for no longer than that, if it still has the
/// stdout. Nothing is left waiting for it afterwards. Blocking.
pub fn stdout_of(command: &mut Command, limit: Duration) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run {name}: {error}"))?;
    let until = Instant::now() + limit;
    let ended = match ended(&mut child, until) {
        Ok(Some(ended)) => Ok(ended),
        Ok(None) => Err(format!("{name} timed out")),
        Err(error) => Err(format!("{name} failed: {error}")),
    };
    if ended.is_err() {
        // Nothing is sent to one that has ended.
        let _ = child.kill();
        let _ = child.wait();
    }
    let (output, status) = ended?;
    if status.code().is_none() {
        return Err(format!("{name} failed: {status}"));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

/// All of its stdout and how it ended, or `None` when that takes until `until`.
fn ended(child: &mut Child, until: Instant) -> Result<Option<(Vec<u8>, ExitStatus)>, Error> {
    // Read while it runs: with more than a pipe holds it would wait for a reader.
    let output = match child.stdout.take() {
        Some(stdout) => read_all(stdout, until)?,
        None => Some(Vec::new()),
    };
    let Some(output) = output else {
        return Ok(None);
    };
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some((output, status)));
        }
        if Instant::now() >= until {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Reads until everybody has closed the other end, or `None` at `until`. A blocking
/// read would last as long as anybody has it, so this one asks first.
fn read_all(mut stdout: ChildStdout, until: Instant) -> Result<Option<Vec<u8>>, Error> {
    let mut output = Vec::new();
    let mut part = [0; 16 * 1024];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        if !has_something(&stdout, left)? {
            continue;
        }
        match stdout.read(&mut part) {
            Ok(0) => return Ok(Some(output)),
            Ok(read) => output.extend_from_slice(&part[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Waits up to `limit` for something to read, or for its end, which counts too.
fn has_something(stdout: &ChildStdout, limit: Duration) -> Result<bool, Error> {
    let mut asked = libc::pollfd {
        fd: stdout.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // Rounded up: with 0 it wouldn't wait.
    let limit = i32::try_from(limit.as_millis() + 1).unwrap_or(i32::MAX);
    // SAFETY: `asked` is one valid pollfd for the whole call, and `stdout` is open.
    match unsafe { libc::poll(&mut asked, 1, limit) } {
        -1 => match Error::last_os_error() {
            error if error.kind() == ErrorKind::Interrupted => Ok(false),
            error => Err(error),
        },
        found => Ok(found > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_than_a_pipe_holds_is_read_and_the_exit_code_doesnt_count() {
        let mut command = Command::new("sh");
        command.args(["-c", "head -c 1000000 /dev/zero | tr '\\0' x; exit 1"]);
        let output = stdout_of(&mut command, Duration::from_secs(20)).unwrap();
        assert_eq!(output.len(), 1_000_000);
    }

    #[test]
    fn one_that_a_signal_ended_has_no_output() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo half; kill -9 $$"]);
        let output = stdout_of(&mut command, Duration::from_secs(20));
        assert!(output.unwrap_err().starts_with("sh failed: signal"));
    }

    #[test]
    fn a_stdout_that_another_one_keeps_open_is_not_waited_for() {
        let started = Instant::now();
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 10 & echo done"]);
        let output = stdout_of(&mut command, Duration::from_millis(300));
        assert_eq!(output, Err("sh timed out".to_string()));
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn nobody_reads_on_after_the_time_is_over() {
        let name = format!("iii-processes-closed-{}", std::process::id());
        let closed = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&closed);
        let mut command = Command::new("sh");
        // The one it started writes later, and finds nobody at the other end.
        let script = r#"trap '' PIPE; (sleep 1; echo late || : > "$0") & echo done"#;
        command.args(["-c", script]).arg(&closed);
        let output = stdout_of(&mut command, Duration::from_millis(300));
        assert_eq!(output, Err("sh timed out".to_string()));
        let until = Instant::now() + Duration::from_secs(10);
        while !closed.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(closed.exists(), "the pipe was still open");
        let _ = std::fs::remove_file(&closed);
    }

    #[test]
    fn one_that_takes_too_long_is_ended() {
        let started = Instant::now();
        let mut command = Command::new("sleep");
        let output = stdout_of(command.arg("30"), Duration::from_millis(100));
        assert_eq!(output, Err("sleep timed out".to_string()));
        assert!(started.elapsed() < Duration::from_secs(20));
        let nothing = stdout_of(&mut Command::new("no-such-program"), Duration::ZERO);
        assert!(
            nothing
                .unwrap_err()
                .starts_with("cannot run no-such-program: ")
        );
    }
}
