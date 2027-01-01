//! The page that a command in a chat's terminal opens, such as `gh auth login
//! --web` or a development server's `--open`, as a tab of that chat's browser.
//!
//! On a machine without a screen such a command has nothing to open it with. A
//! shell that a person opens from a chat therefore gets a `BROWSER`: a script
//! that hands the address to this worker, which asks the browser worker for the
//! tab. Not where somebody has set a `BROWSER`, nor where there is no browser
//! worker: then a command prints its address, as it always did.
//!
//! Whatever runs in the terminal can hand over an address, so it opens a page
//! and nothing else, by http or https only and not without end.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::unix::pipe;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use url::Url;
use uuid::Uuid;

const BROWSER: &str = "BROWSER";
/// Where one of these is set, the machine has a screen and a browser of its own.
const SCREENS: [&str; 2] = ["DISPLAY", "WAYLAND_DISPLAY"];
const START: &str = "browser::sessions::start";
/// What a pipe takes in one piece, so that two addresses never mix.
const MAX_BYTES: usize = 4096;
/// A terminal waits no longer for the answer whether there is a browser.
const PATIENCE: Duration = Duration::from_secs(1);
const LOADS_WITHIN: Duration = Duration::from_secs(60);
/// More than this many in `WHILE` are a program that has gone wrong.
const AT_MOST: usize = 5;
const WHILE: Duration = Duration::from_secs(60);

/// The script and the pipe it writes to, in a folder only this user can open.
pub(super) struct Pages {
    folder: Folder,
    addresses: pipe::Receiver,
}

/// Removed with everything in it.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// For as long as the terminal is there.
pub(super) struct Serving {
    task: JoinHandle<()>,
    _folder: Folder,
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `None` where the terminal gets no `BROWSER` from this worker. `env` is what
/// the call sets.
pub(super) async fn for_shell(iii: &IIIClient, env: &BTreeMap<String, String>) -> Option<Pages> {
    let set = |key: &str| std::env::var_os(key).is_some_and(|value| !value.is_empty());
    if env.contains_key(BROWSER) || set(BROWSER) || SCREENS.into_iter().any(set) {
        return None;
    }
    let there = iii.call(CallRequest {
        function_id: "engine::functions::info".into(),
        payload: json!({ "function_id": START }),
        action: None,
        timeout_ms: Some(PATIENCE.as_millis() as u64),
    });
    there.await.ok()?;
    Pages::new()
        .inspect_err(|error| tracing::warn!(%error, "a terminal opens no pages"))
        .ok()
}

impl Pages {
    fn new() -> io::Result<Self> {
        let folder = std::env::temp_dir().join(format!("iii-terminal-{}", Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let folder = Folder(folder);
        let pipe = folder.0.join("addresses");
        let name = std::ffi::CString::new(pipe.as_os_str().as_bytes())?;
        // SAFETY: `name` is a C string that outlives the call.
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // For writing too: else it is at its end whenever no script writes.
        let addresses = pipe::OpenOptions::new()
            .read_write(true)
            .open_receiver(&pipe)?;
        let mut script = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(folder.script())?;
        io::Write::write_all(&mut script, text(&pipe).as_bytes())?;
        Ok(Self { folder, addresses })
    }

    pub(super) fn browser(&self) -> (String, String) {
        let script = self.folder.script();
        (BROWSER.to_string(), script.display().to_string())
    }

    /// Opens what the terminal of `conversation_id` hands over, until the answer
    /// is dropped.
    pub(super) fn serve(self, iii: IIIClient, conversation_id: String) -> Serving {
        let task = tokio::spawn(each(BufReader::new(self.addresses), move |page| {
            let iii = iii.clone();
            let start = CallRequest {
                function_id: START.into(),
                // A person's command opened it, so the browser shows no agent at
                // work there. No permission: the chat's agent can use it too.
                payload: json!({
                    "url": page.as_str(),
                    "conversation_id": conversation_id,
                    "by": "person",
                }),
                action: None,
                timeout_ms: Some(LOADS_WITHIN.as_millis() as u64),
            };
            async move {
                // Neither the address nor the error, which can name it: it may
                // be good for a sign-in.
                if iii.call(start).await.is_err() {
                    tracing::warn!("the browser did not open a terminal's page");
                }
            }
        }));
        Serving {
            task,
            _folder: self.folder,
        }
    }
}

impl Folder {
    fn script(&self) -> PathBuf {
        self.0.join("open")
    }
}

/// It says the address too: whether the page came up is known only later, and a
/// command that is told of no failure doesn't print it itself. `1<>` waits for no
/// reader, so a command that outlives the worker goes on.
fn text(pipe: &Path) -> String {
    let pipe = shell_words::quote(&pipe.display().to_string()).into_owned();
    format!(
        "#!/bin/sh\n\
         # iii: opens a page in the browser of this terminal's chat.\n\
         case \"$1\" in\n\
         http://* | https://*) ;;\n\
         *)\n  echo 'This opens http and https addresses only.' >&2\n  exit 1\n  ;;\n\
         esac\n\
         if [ \"${{#1}}\" -ge 1000 ] && [ \"$(printf '%s' \"$1\" | wc -c)\" -ge {MAX_BYTES} ]; then\n  \
           echo 'This address is too long to open.' >&2\n  exit 1\n\
         fi\n\
         printf 'Opening in the browser of this chat: %s\\n' \"$1\" >&2\n\
         printf '%s\\n' \"$1\" 1<>{pipe}\n"
    )
}

async fn each<Opening>(mut addresses: impl AsyncBufRead + Unpin, open: impl Fn(Url) -> Opening)
where
    Opening: Future<Output = ()> + Send + 'static,
{
    let mut opened = VecDeque::new();
    // One that loads for long holds up no other. They end with the terminal.
    let mut opening = JoinSet::new();
    while let Ok(line) = next(&mut addresses).await {
        let Some(page) = line.as_deref().and_then(page) else {
            continue;
        };
        let now = Instant::now();
        opened.retain(|at| now.duration_since(*at) < WHILE);
        if opened.len() >= AT_MOST {
            tracing::warn!("a terminal wants to open too many pages");
            continue;
        }
        opened.push_back(now);
        while opening.try_join_next().is_some() {}
        opening.spawn(open(page));
    }
}

/// The next line, `None` for one that is no text or too long.
async fn next(addresses: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut whole = true;
    loop {
        line.clear();
        let mut part = (&mut *addresses).take(MAX_BYTES as u64);
        if part.read_until(b'\n', &mut line).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if line.pop_if(|last| *last == b'\n').is_some() {
            return Ok(whole.then(|| String::from_utf8(line).ok()).flatten());
        }
        whole = false;
    }
}

fn page(line: &str) -> Option<Url> {
    let page = Url::parse(line).ok()?;
    (matches!(page.scheme(), "http" | "https") && page.has_host()).then_some(page)
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::Mutex;

    use super::*;

    fn run(pages: &Pages, address: &str) -> std::process::Output {
        Command::new(pages.browser().1)
            .arg(address)
            .output()
            .unwrap()
    }

    #[tokio::test]
    async fn the_script_hands_over_the_address_as_it_is() {
        let mut pages = Pages::new().unwrap();
        let address = "https://example.com/a?b=c&d='$(id)'%20\"e\"#f";
        let handed_over = run(&pages, address);
        assert!(handed_over.status.success() && handed_over.stdout.is_empty());
        assert!(String::from_utf8_lossy(&handed_over.stderr).contains(address));
        // Nobody has to listen, and the next one waits behind it.
        assert!(run(&pages, "http://localhost:5173").status.success());
        let mut addresses = BufReader::new(&mut pages.addresses);
        assert_eq!(next(&mut addresses).await.unwrap().unwrap(), address);
        let second = next(&mut addresses).await.unwrap().unwrap();
        assert_eq!(second, "http://localhost:5173");
    }

    #[tokio::test]
    async fn the_script_refuses_what_is_no_page() {
        let pages = Pages::new().unwrap();
        let long = format!("https://example.com/{}", "a".repeat(MAX_BYTES));
        for address in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
            "--help",
            &long,
        ] {
            let refused = run(&pages, address);
            assert_eq!(refused.status.code(), Some(1), "{address}");
            assert!(!refused.stderr.is_empty(), "{address}");
        }
    }

    #[tokio::test]
    async fn only_this_user_reaches_it_and_nothing_stays() {
        use std::os::unix::fs::PermissionsExt;
        let pages = Pages::new().unwrap();
        let folder = pages.folder.0.clone();
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let serving = pages.serve(IIIClient::new("ws://127.0.0.1:1"), "chat".into());
        assert!(folder.exists());
        drop(serving);
        assert!(!folder.exists());
    }

    /// Whatever runs in the terminal can write to the pipe without the script.
    #[tokio::test(start_paused = true)]
    async fn what_is_written_past_the_script_is_looked_at_again_and_has_an_end() {
        let opened = Mutex::new(Vec::new());
        let mut written = b"file:///etc/passwd\nhttps:\n\nnot one\n\xff\xfe\n".to_vec();
        written.extend(
            b"https://example.com/"
                .iter()
                .chain([b'a'; 3 * MAX_BYTES].iter()),
        );
        written.push(b'\n');
        for at in 0..20 {
            written.extend(format!("https://example.com/{at}\n").bytes());
        }
        each(written.as_slice(), |page| {
            opened.lock().unwrap().push(page.path().to_string());
            std::future::ready(())
        })
        .await;
        assert_eq!(*opened.lock().unwrap(), ["/0", "/1", "/2", "/3", "/4"]);
    }
}
