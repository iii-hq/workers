//! iii's own processes, by the titles they give themselves.
//!
//! The compose daemon titles itself `iii:c:<namespace>` and the engine it
//! manages `iii:e:<namespace>` (the full namespace stays in argv[0] when the
//! kernel name is truncated). A worker has no title: it is known by
//! `III_WORKER_NAME` in its environment.

use crate::ProcInfo;

const DAEMON_PREFIX: &str = "iii:c:";
const ENGINE_PREFIX: &str = "iii:e:";

fn titled(proc: &ProcInfo, prefix: &str) -> Option<String> {
    [proc.argv0(), proc.name.as_str()]
        .into_iter()
        .find_map(|name| name.split_whitespace().next()?.strip_prefix(prefix))
        .map(str::to_string)
        .filter(|namespace| !namespace.is_empty())
}

/// Namespace of an `iii compose` daemon process.
pub fn daemon_namespace(proc: &ProcInfo) -> Option<String> {
    titled(proc, DAEMON_PREFIX)
}

/// Namespace of a compose-managed engine process.
pub fn engine_namespace(proc: &ProcInfo) -> Option<String> {
    titled(proc, ENGINE_PREFIX)
}

/// A standalone engine is the `iii` binary itself listening on a socket.
pub fn is_engine(proc: &ProcInfo) -> bool {
    engine_namespace(proc).is_some() || proc.name == "iii"
}
