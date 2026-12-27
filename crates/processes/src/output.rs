//! Running a program of the system for what it prints.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What `command` prints to its stdout, whatever it exits with. It is ended when
/// it takes longer than `limit`. Blocking.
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
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} timed out"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("{name} failed: {error}")),
        }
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
