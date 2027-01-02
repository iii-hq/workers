//! Wire shapes of `shell::program::*`. The requests derive no `Debug`: what
//! they carry can be a secret, and a log line must not be able to hold it.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::process::Exit;

#[derive(Deserialize, JsonSchema)]
pub struct OpenRequest {
    /// Program name (PATH-resolved) or path to an executable.
    pub program: String,
    /// Arguments, in order.
    #[serde(default)]
    pub args: Vec<String>,
    /// Working directory; jail-confined like shell::fs::* paths (S215 on
    /// escape), must be an existing directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Environment values on top of what this worker forwards; exec-hijacking
    /// keys (PATH, IFS, HOME, LD_*/DYLD_*, …) reject the whole call S210.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Function called with what the program writes, one call after the other:
    /// `{ program_id, sequence, stream: "stdout" | "stderr", data }`, `data`
    /// being base64 of at most 64 KiB, and after all output
    /// `{ program_id, sequence, exit_code, signal }`. `sequence` starts at 0.
    /// The next call waits for the answer. A failed call is repeated with the
    /// same `sequence`. The first call can come before this one answers.
    pub output_function_id: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct OpenResponse {
    pub program_id: String,
    /// Needed for every other call about this program.
    pub access_key: String,
    pub pid: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WriteRequest {
    pub program_id: String,
    pub access_key: String,
    /// Base64 of the bytes for the program's standard input; may be empty.
    pub data: String,
    /// Close the input after `data`.
    #[serde(default)]
    pub end: Option<bool>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    /// Bytes the program's input took.
    pub written: usize,
}

#[derive(Deserialize, JsonSchema)]
pub struct StatusRequest {
    pub program_id: String,
    pub access_key: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub running: bool,
    /// Null while it runs, and when a signal ended it.
    pub exit_code: Option<i32>,
    /// Name of the signal that ended it, such as `SIGTERM`.
    pub signal: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct StopRequest {
    pub program_id: String,
    pub access_key: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StopResponse {
    /// False when there was nothing left to stop.
    pub stopped: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct RunRequest {
    /// Program name (PATH-resolved) or path to an executable.
    pub program: String,
    /// Arguments, in order.
    #[serde(default)]
    pub args: Vec<String>,
    /// Working directory; jail-confined like shell::fs::* paths (S215 on
    /// escape), must be an existing directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Environment values on top of what this worker forwards; exec-hijacking
    /// keys (PATH, IFS, HOME, LD_*/DYLD_*, …) reject the whole call S210.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Text for the program's standard input, then EOF; omit to leave it at
    /// /dev/null.
    #[serde(default)]
    pub stdin: Option<String>,
    /// Timeout in milliseconds, capped at the configured max; negative or
    /// fractional values fall back to the default.
    #[serde(
        default,
        deserialize_with = "crate::functions::types::deserialize_timeout_ms"
    )]
    pub timeout_ms: Option<u64>,
}

/// One call of the output function.
#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Output<'a> {
    Piece {
        program_id: &'a str,
        sequence: u64,
        stream: Stream,
        data: String,
    },
    End {
        program_id: &'a str,
        sequence: u64,
        #[serde(flatten)]
        exit: &'a Exit,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Stream {
    Stdout,
    Stderr,
}
