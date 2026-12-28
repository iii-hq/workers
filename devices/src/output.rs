//! What a command on the pool's computer wrote: messages of one event and one
//! line of JSON each, the pieces in base64.

use base64::Engine as _;
use serde::Deserialize;

/// More than any picture of a screen.
const MOST: usize = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The command's own exit code.
    Exit(i64),
    /// The pool stopped it: its code for why.
    Stopped(String),
}

#[derive(Debug, Default)]
pub struct Output {
    held: Vec<u8>,
    event: String,
    pub stdout: Vec<u8>,
    pub end: Option<End>,
}

#[derive(Deserialize)]
struct Piece {
    stream: String,
    chunk: String,
    encoding: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exit {
    exit_code: i64,
}

#[derive(Deserialize)]
struct Stopped {
    error: Code,
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

impl Output {
    pub fn push(&mut self, piece: &[u8]) -> Result<(), String> {
        self.held.extend_from_slice(piece);
        while let Some(at) = self.held.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.held.drain(..=at).collect();
            let line = String::from_utf8_lossy(&line);
            self.line(line.trim_end())?;
        }
        if self.held.len() + self.stdout.len() > MOST {
            return Err("the pool sent more than a picture".into());
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> Result<(), String> {
        if let Some(event) = line.strip_prefix("event:") {
            self.event = event.trim().to_string();
            return Ok(());
        }
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(());
        };
        let unreadable = |_| "the pool sent something this worker can't read".to_string();
        match self.event.as_str() {
            "output" => {
                let piece: Piece = serde_json::from_str(data).map_err(unreadable)?;
                if piece.stream != "stdout" {
                    return Ok(());
                }
                if piece.encoding.as_deref() == Some("base64") {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(piece.chunk)
                        .map_err(|_| "the pool sent something this worker can't read")?;
                    self.stdout.extend(bytes);
                } else {
                    self.stdout.extend(piece.chunk.into_bytes());
                }
            }
            "exit" => {
                let exit: Exit = serde_json::from_str(data).map_err(unreadable)?;
                self.end = Some(End::Exit(exit.exit_code));
            }
            "error" => {
                let stopped: Stopped = serde_json::from_str(data).map_err(unreadable)?;
                self.end = Some(End::Stopped(stopped.error.code));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pieces_of_a_picture_come_together() {
        let stream = "event: output\ndata: {\"chunk\":\"iVBORw==\",\"stream\":\"stdout\",\"encoding\":\"base64\"}\n\n\
            event: output\ndata: {\"chunk\":\"TG9n\",\"stream\":\"stderr\",\"encoding\":\"base64\"}\n\n\
            : still here\n\n\
            event: output\ndata: {\"chunk\":\"DQo=\",\"stream\":\"stdout\",\"encoding\":\"base64\"}\n\n\
            event: exit\ndata: {\"exitCode\":0}\n\n";
        for size in [1, 7, stream.len()] {
            let mut output = Output::default();
            for piece in stream.as_bytes().chunks(size) {
                output.push(piece).unwrap();
            }
            assert_eq!(output.stdout, b"\x89PNG\r\n");
            assert_eq!(output.end, Some(End::Exit(0)));
        }
    }

    #[test]
    fn a_command_that_was_stopped_says_so() {
        let mut output = Output::default();
        output
            .push(b"event: error\ndata: {\"error\":{\"code\":\"EXEC_LEASE_ENDED\",\"message\":\"lse_1\"}}\n\n")
            .unwrap();
        assert_eq!(output.end, Some(End::Stopped("EXEC_LEASE_ENDED".into())));
        assert!(
            Output::default()
                .push(b"event: exit\ndata: soon\n")
                .is_err()
        );
    }
}
