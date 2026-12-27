//! Running a program of the system for what it prints.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What `command` prints to its stdout, whatever it exits with; one that a signal
/// ended has not printed all of it. It is ended when it takes longer than `limit`,
/// and what it started is waited for no longer than that, if it still has the
/// stdout. Blocking.
pub fn stdout_of(command: &mut Command, limit: Duration) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run {name}: {error}"))?;
    // Read while it runs: with more than a pipe holds it would wait for a reader.
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let read = stdout.map(|mut stdout| stdout.read_to_end(&mut output));
        read.transpose().map(|_| output)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) if reader.is_finished() => break status,
            Ok(_) if started.elapsed() > limit => {
                // Nothing is sent to one that has ended.
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} timed out"));
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("{name} failed: {error}")),
        }
    };
    if status.code().is_none() {
        return Err(format!("{name} failed: {status}"));
    }
    let output = reader
        .join()
        .map_err(|_| format!("{name} failed: its output could not be read"))?
        .map_err(|error| format!("{name} failed: {error}"))?;
    Ok(String::from_utf8_lossy(&output).into_owned())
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
