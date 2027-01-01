//! The compiler in a process of its own: a source that nests without end, or
//! that keeps it busy, takes that process with it and not the worker.
//!
//! It is this same binary, started as `cockpit __compile`, with nothing in its
//! environment: a source on its stdin, what came of it on its stdout.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;

use super::{Built, Diag, Options, compile};

/// The hidden argument that makes this binary the compiler.
pub const ARGUMENT: &str = "__compile";

/// A widget of the largest source takes some 10 ms.
const LONGEST: Duration = Duration::from_secs(5);
/// The parser and the visitors call themselves for every level of nesting. It
/// is only an address range until it is used.
const STACK: usize = 256 << 20;
#[cfg(unix)]
const MOST_MEMORY: u64 = 1 << 30;
const LONGEST_ANSWER: u64 = 8 << 20;
/// At a time: they use the CPU and nothing else.
const TOGETHER: usize = 2;

#[derive(Serialize, Deserialize)]
struct Asked {
    source: String,
    options: Options,
}

#[derive(Debug)]
pub enum Broken {
    /// The source is wrong, and its author can put it right.
    Source(Vec<Diag>),
    /// The compiler didn't run.
    Compiler(String),
}

/// Starts the processes.
pub struct Compiler {
    program: PathBuf,
    turns: Semaphore,
}

impl Compiler {
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            turns: Semaphore::new(TOGETHER),
        }
    }

    /// The binary that is running, also after an update put another in its
    /// place.
    pub fn own() -> std::io::Result<Self> {
        let itself = PathBuf::from("/proc/self/exe");
        let program = match itself.exists() {
            true => itself,
            false => std::env::current_exe()?,
        };
        Ok(Self::new(program))
    }

    pub async fn compile(&self, source: &str, options: &Options) -> Result<Built, Broken> {
        let _turn = self.turns.acquire().await.expect("never closed");
        let asked = serde_json::to_vec(&Asked {
            source: source.to_string(),
            options: options.clone(),
        })
        .expect("strings and lists of them serialize");
        let ran = tokio::time::timeout(LONGEST, self.run(&asked)).await;
        let (well, answer) = match ran {
            Ok(ran) => ran.map_err(|e| Broken::Compiler(format!("the compiler: {e}")))?,
            Err(_) => (Ended::Badly, Vec::new()),
        };
        match well {
            Ended::Well => {
                let read: Result<Built, Vec<Diag>> = serde_json::from_slice(&answer)
                    .map_err(|e| Broken::Compiler(format!("the compiler's answer: {e}")))?;
                read.map_err(Broken::Source)
            }
            Ended::NotStarted => Err(Broken::Compiler(
                "the compiler had no memory to start with".to_string(),
            )),
            Ended::Badly => Err(Broken::Source(vec![
                Diag::about("the file is too deep or too complex to compile.").help(
                    "Split it into smaller components, and take long lists of values out of it.",
                ),
            ])),
        }
    }

    async fn run(&self, asked: &[u8]) -> std::io::Result<(Ended, Vec<u8>)> {
        let mut child = Command::new(&self.program)
            .arg(ARGUMENT)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped above");
        let stdout = child.stdout.take().expect("piped above");
        let mut answer = Vec::new();
        let mut stdout = stdout.take(LONGEST_ANSWER);
        let write = async move {
            // One that died early took its stdin with it: its end says so.
            let _ = stdin.write_all(asked).await;
        };
        let (_, read) = tokio::join!(write, stdout.read_to_end(&mut answer));
        read?;
        // An answer past the limit leaves it writing to nobody.
        drop(stdout);
        let ended = match child.wait().await? {
            status if status.success() => Ended::Well,
            status if status.code() == Some(NOT_STARTED) => Ended::NotStarted,
            _ => Ended::Badly,
        };
        Ok((ended, answer))
    }
}

enum Ended {
    Well,
    NotStarted,
    Badly,
}

const NOT_STARTED: i32 = 3;

/// The child's side: reads one source, answers, and ends the process.
pub fn serve() -> ! {
    let ended = match answer() {
        Ok(()) => 0,
        Err(_) => NOT_STARTED,
    };
    std::process::exit(ended)
}

fn answer() -> std::io::Result<()> {
    hold_back()?;
    let mut asked = Vec::new();
    std::io::stdin().read_to_end(&mut asked)?;
    let asked: Asked = serde_json::from_slice(&asked)?;
    let compiler = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || compile(&asked.source, &asked.options))?;
    // A panic of the compiler on a strange source: the parent reads it as one
    // that is too complex.
    let Ok(built) = compiler.join() else {
        std::process::exit(1)
    };
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&serde_json::to_vec(&built)?)?;
    stdout.flush()
}

/// What this process may take, whatever it is given to read.
#[cfg(unix)]
fn hold_back() -> std::io::Result<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let at_most = |resource, most| {
        let limit = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        setrlimit(resource, limit).map_err(std::io::Error::from)
    };
    at_most(Resource::Cpu, LONGEST.as_secs() + 1)?;
    // A crash is expected of some sources, and leaves no file.
    at_most(Resource::Core, 0)?;
    // macOS doesn't take this one for every process.
    let _ = at_most(Resource::As, MOST_MEMORY);
    Ok(())
}

#[cfg(not(unix))]
fn hold_back() -> std::io::Result<()> {
    Ok(())
}
