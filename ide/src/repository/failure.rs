//! Why a clone did not come to its end, for a person. Git's own words are
//! not passed on: an address in them can hold a login or a secret.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoNetwork,
    /// There is no such repository, or the login has no right to it. A
    /// service does not say which.
    NotFound,
    /// The host does not take the login of the account, or lets it do too
    /// little.
    LoginRefused,
    /// The address belongs to another repository than before.
    OtherRepository,
    /// The server's ssh key is not known on this computer, or another one.
    UnknownHost,
    /// It leads to something else than https or ssh.
    AddressRefused,
    NoRoom,
    TooLarge,
    /// No sign of progress for too long, or too long altogether.
    TooSlow,
    /// Something came to be where the repository should go.
    TargetTaken,
    Stopped,
    /// The worker ended in the middle.
    Interrupted,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Failure {
    pub reason: Reason,
    /// One or two sentences for the person.
    pub message: String,
}

impl Failure {
    pub fn new(reason: Reason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    pub fn taken() -> Self {
        let message = "Something else is in the folder it was to go to by now. Nothing there was \
                       changed.";
        Self::new(Reason::TargetTaken, message)
    }

    pub fn failed(what: impl std::fmt::Display) -> Self {
        Self::new(
            Reason::Failed,
            format!("The repository could not be cloned: {what}."),
        )
    }
}

/// Git's words, in the order they are looked for: the first that is found
/// counts, and `Could not read from remote repository` follows on many.
const WORDS: [(Reason, &[&str]); 5] = [
    (
        Reason::NoRoom,
        &["No space left on device", "Disk quota exceeded"],
    ),
    (
        Reason::AddressRefused,
        &[
            "' not allowed",
            "disabled (in redirect)",
            "not supported or disabled",
        ],
    ),
    (
        Reason::UnknownHost,
        &["Host key verification failed", "host key is known for"],
    ),
    (
        Reason::NoNetwork,
        &[
            "Could not resolve host",
            "Failed to connect",
            "Could not connect to server",
            "Connection refused",
            "Connection timed out",
            "Operation timed out",
            "Connection reset",
            "Connection closed by",
            "Network is unreachable",
            "No route to host",
            "early EOF",
            "unexpected disconnect",
            "RPC failed",
        ],
    ),
    (
        Reason::NotFound,
        &[
            "not found",
            "could not read Username",
            "could not read Password",
            // With `credential.interactive=false`, as `guard` sets it.
            "unable to get password from user",
            "Authentication failed",
            "Permission denied",
            "access denied",
            "returned error: 401",
            "returned error: 403",
            "does not appear to be a git repository",
            "Could not read from remote repository",
        ],
    ),
];

/// What git printed, without its counters, as a reason.
pub fn of_git(printed: &str) -> Failure {
    let said = |(_, words): &&(Reason, &[&str])| words.iter().any(|w| printed.contains(*w));
    let found = WORDS.iter().find(said);
    let Some((reason, _)) = found else {
        return Failure::failed("git gave up without a reason that is known here");
    };
    let message = match reason {
        Reason::NoRoom => "The disk is full.",
        Reason::AddressRefused => {
            "The address leads to something else than https or ssh, and that is not followed."
        }
        Reason::UnknownHost => {
            "This computer does not know the server's key yet, or knows another one. Connect to \
             it once with ssh in a terminal and compare the key."
        }
        Reason::NoNetwork => "The server could not be reached.",
        _ => "The repository was not found, or this computer's login cannot see it.",
    };
    Failure::new(*reason, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As git 2.54 and OpenSSH print them.
    #[test]
    fn what_git_prints_becomes_a_reason() {
        for (printed, reason) in [
            (
                "fatal: unable to access 'https://x:hunter2@nothing.invalid/x/': Could not resolve host: nothing.invalid",
                Reason::NoNetwork,
            ),
            (
                "ssh: connect to host example.com port 22: Connection refused\nfatal: Could not read from remote repository.",
                Reason::NoNetwork,
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                Reason::NotFound,
            ),
            ("fatal: unable to get password from user", Reason::NotFound),
            (
                "remote: Repository not found.\nfatal: repository 'https://github.com/a/b/' not found",
                Reason::NotFound,
            ),
            (
                "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
                Reason::NotFound,
            ),
            (
                "Host key verification failed.\nfatal: Could not read from remote repository.",
                Reason::UnknownHost,
            ),
            (
                "fatal: transport 'file' not allowed",
                Reason::AddressRefused,
            ),
            (
                "fatal: unable to access 'https://e.com/x/': Protocol \"file\" disabled (in redirect)",
                Reason::AddressRefused,
            ),
            (
                "fatal: write error: No space left on device",
                Reason::NoRoom,
            ),
            ("fatal: something new with hunter2", Reason::Failed),
        ] {
            let failure = of_git(printed);
            assert_eq!(failure.reason, reason, "{printed}");
            assert!(!failure.message.contains("hunter2"), "{}", failure.message);
        }
    }
}
