use std::io::{self, BufRead, IsTerminal, Write};

/// Where the person reads and answers.
pub trait Terminal {
    fn say(&mut self, text: &str) -> io::Result<()>;

    /// One line. `None` when the person closed the input.
    fn ask(&mut self, question: &str) -> io::Result<Option<String>>;
}

/// The terminal this process was started in.
pub struct RealTerminal(());

impl RealTerminal {
    /// `None` unless both what is read and what is shown is a terminal: a pipe
    /// means that a program started this, and not a person.
    #[must_use]
    pub fn open() -> Option<Self> {
        (io::stdin().is_terminal() && io::stdout().is_terminal()).then_some(Self(()))
    }
}

impl Terminal for RealTerminal {
    fn say(&mut self, text: &str) -> io::Result<()> {
        writeln!(io::stdout(), "{text}")
    }

    fn ask(&mut self, question: &str) -> io::Result<Option<String>> {
        let mut out = io::stdout();
        write!(out, "{question}")?;
        out.flush()?;
        let mut line = String::new();
        let read = io::stdin().lock().read_line(&mut line)?;
        Ok((read > 0).then_some(line))
    }
}
