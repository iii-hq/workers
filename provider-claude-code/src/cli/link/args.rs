//! What `claude` is started with, so that it speaks over its input and output.

/// The Claude Code session of a conversation, by its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    /// A new one under this id, which no session has yet.
    New(String),
    /// One that exists, whichever way it was started before: a background
    /// session goes on here, and back, under the same id. Claude Code refuses
    /// while a background session still holds it.
    Resume(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub session: Session,
    /// What a background session of the conversation would get too: its
    /// settings, model, effort, the person's own arguments. The permission mode
    /// is always among them (`start.rs`): without one Claude Code asks for
    /// everything here, while its background sessions start in `auto`, so the
    /// same conversation would change how often it asks.
    pub flags: Vec<String>,
}

pub fn args(options: &Options) -> Vec<String> {
    let session = match &options.session {
        Session::New(id) => format!("--session-id={id}"),
        Session::Resume(id) => format!("--resume={id}"),
    };
    [
        "--output-format=stream-json",
        "--input-format=stream-json",
        "--verbose",
        // A long answer is heard while it is written (`watch.rs`).
        "--include-partial-messages",
        // Permission questions come over the same lines.
        "--permission-prompt-tool=stdio",
    ]
    .map(String::from)
    .into_iter()
    .chain([session])
    .chain(options.flags.iter().cloned())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_new_or_resumed_and_the_flags_follow() {
        let flags = vec!["--permission-mode".to_string(), "auto".to_string()];
        let with = |session| {
            args(&Options {
                session,
                flags: flags.clone(),
            })
        };
        let new = with(Session::New("1".into()));
        assert!(new.contains(&"--session-id=1".to_string()), "{new:?}");
        let old = with(Session::Resume("1".into()));
        assert!(old.contains(&"--resume=1".to_string()), "{old:?}");
        for args in [new, old] {
            assert!(args.ends_with(&flags), "{args:?}");
        }
    }
}
