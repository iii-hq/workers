use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};

use super::output_buffer::OutputFrame;
use super::session::SessionStatus;

/// `T`, or an error that names the field and not its value: serde's own says
/// what it found, which here is what somebody types or hands to a program.
fn quietly<'de, D, T>(deserializer: D, expected: &str) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    serde_json::from_value(value).map_err(|_| D::Error::custom(expected))
}

fn args<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
    quietly(deserializer, "`args` must be an array of strings")
}

fn env<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    quietly(deserializer, "`env` must be an object of strings")
}

fn data<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    quietly(deserializer, "`data` must be a base64 string")
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenRequest {
    #[serde(default)]
    pub request_id: Option<String>,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub output_function_id: String,
    /// Program to run instead of the user's login shell (an agent CLI, REPL,
    /// TUI), resolved on the worker's PATH.
    // A caller that can open a login shell can already run any program by
    // typing it, so this adds reach, not privilege; it is what lets a session
    // BE one program with no shell around it.
    #[serde(default)]
    pub program: Option<String>,
    /// argv for `program`. Ignored without `program` (a login shell takes no
    /// arguments here).
    #[serde(default, deserialize_with = "args")]
    pub args: Option<Vec<String>>,
    /// Extra environment on top of what the worker forwards; exec-hijacking
    /// keys (PATH, LD_*, DYLD_*, BASH_ENV, …) fail the call.
    #[serde(default, deserialize_with = "env")]
    pub env: Option<BTreeMap<String, String>>,
    /// The chat the terminal is opened from, by its iii session id. A console
    /// page passes its own chat; an agent that calls from a shell (`iii call`)
    /// passes `$III_SESSION_ID`. A call the harness makes for a chat (its turn,
    /// an agent's observer) carries that chat by itself, and it wins. It says
    /// where the terminal is shown, never what is allowed. (`session_id` here
    /// is a terminal, not a chat.)
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct OpenResponse {
    pub session_id: String,
    pub access_key: String,
    pub reconnect_token: String,
    pub pid: Option<u32>,
    pub cwd: String,
    /// The program the session runs; absent for a login shell.
    pub program: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteRequest {
    pub session_id: String,
    pub access_key: String,
    #[serde(deserialize_with = "data")]
    pub data: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    pub written: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResizeRequest {
    pub session_id: String,
    pub access_key: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizeResponse {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseRequest {
    pub session_id: String,
    pub access_key: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CloseResponse {
    pub closed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttachRequest {
    #[serde(default)]
    pub request_id: Option<String>,
    pub session_id: String,
    pub reconnect_token: String,
    pub output_function_id: String,
    pub cols: u16,
    pub rows: u16,
    pub after_sequence: u64,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct AttachResponse {
    pub access_key: String,
    pub reconnect_token: String,
    pub frames: Vec<OutputFrame>,
    pub truncated: bool,
    pub next_sequence: u64,
    pub cwd: String,
    pub status: SessionStatus,
}

/// Take back a session whose reconnect token is gone.
// The token is what proves a caller opened a session, and a browser that loses
// its storage loses the token while the program keeps running: an agent still
// working in a workspace nobody can reach. Adoption is the way back, and it is
// deliberately narrow — see `PtyManager::adopt`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AdoptRequest {
    /// The same id again answers a call whose answer was lost.
    #[serde(default)]
    pub request_id: Option<String>,
    pub session_id: String,
    /// Where output goes next; must belong to the same console page family as
    /// the target it replaces.
    pub output_function_id: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub after_sequence: u64,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DetachRequest {
    pub session_id: String,
    pub access_key: String,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DetachResponse {
    pub status: SessionStatus,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SessionsRequest {
    /// Only the terminals opened from this chat, by its iii session id (in an
    /// agent's shell: `$III_SESSION_ID`). Absent lists every terminal.
    #[serde(default)]
    pub conversation_id: Option<String>,
}

/// One live session, without credentials: enough to tell a terminal that
/// shows nothing apart from one that was never fed. A page that counts the
/// frames it applied compares its own count against `sequence` — equal
/// means the frames arrived and the browser is at fault, far behind means
/// delivery is.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SessionSummary {
    pub session_id: String,
    pub cwd: String,
    pub program: Option<String>,
    pub pid: Option<u32>,
    pub status: SessionStatus,
    /// Sequence number of the last frame the session produced.
    pub sequence: u64,
    /// Frames still replayable from the ring buffer.
    pub frames: usize,
    pub frame_bytes: usize,
    /// Whether the buffer has dropped frames a full replay would need.
    pub truncated: bool,
    /// Where output is being delivered; absent while detached.
    pub output_function_id: Option<String>,
    /// The console page family this session belongs to — the `<name>` in
    /// `iii::<name>-ui::pty-output::console-<browser>`. Present whether or not
    /// anyone is attached, because it is what a page uses to recognise its own
    /// orphaned session; it names a page, never a browser.
    pub ui: Option<String>,
    /// The chat the terminal was opened from; absent when it was opened from
    /// none. It says where to show the terminal, never who may use it:
    /// attach, adopt, write and close do not look at it. A call that comes
    /// from a chat gets no other chat's.
    pub conversation_id: Option<String>,
    /// Whether the program has ended. The session keeps its output, and its
    /// `status`, until someone closes it.
    pub exited: bool,
    /// When the session was opened, in Unix milliseconds.
    pub opened_at_ms: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionsResponse {
    pub sessions: Vec<SessionSummary>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_malformed_request_is_not_quoted() {
        let write = json!({ "session_id": "s", "access_key": "k", "data": 74317431 });
        let error = serde_json::from_value::<WriteRequest>(write).unwrap_err();
        assert_eq!(error.to_string(), "`data` must be a base64 string");
        for (field, value, expected) in [
            ("args", json!("7431"), "`args` must be an array of strings"),
            ("args", json!([7431]), "`args` must be an array of strings"),
            ("env", json!("7431"), "`env` must be an object of strings"),
            (
                "env",
                json!({ "TOKEN": 7431 }),
                "`env` must be an object of strings",
            ),
        ] {
            let mut open = json!({
                "cwd": "/", "cols": 80, "rows": 24, "output_function_id": "f",
            });
            open[field] = value;
            let error = serde_json::from_value::<OpenRequest>(open).unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn what_a_request_leaves_out_stays_out() {
        let open = json!({ "cwd": "/", "cols": 80, "rows": 24, "output_function_id": "f",
            "env": null });
        let open: OpenRequest = serde_json::from_value(open).unwrap();
        assert!(open.args.is_none() && open.env.is_none());
    }
}
