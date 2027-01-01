//! An IMAP stand-in with made-up mail, on any stream: what the listeners and
//! the watches ask a server, answered from a mailbox a test changes while it
//! runs. It writes down every command it gets.

#![allow(dead_code)]

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};

#[derive(Clone)]
pub struct Mail {
    pub uid: u32,
    /// The header lines, each ended with CRLF, without the empty line.
    pub headers: String,
    pub body: String,
}

impl Mail {
    /// A mail from `from`, with `more` header lines (`Name: value`).
    pub fn new(uid: u32, from: &str, subject: &str, more: &[&str]) -> Self {
        let mut headers =
            format!("Message-ID: <{uid}@mx.example.com>\r\nFrom: {from}\r\nSubject: {subject}\r\n");
        for line in more {
            headers += line;
            headers += "\r\n";
        }
        Self {
            uid,
            headers,
            body: "Hello.\r\n".into(),
        }
    }

    pub fn with_body(mut self, body: &str) -> Self {
        self.body = body.into();
        self
    }
}

pub struct Folder {
    pub mails: Vec<Mail>,
    pub uid_validity: u32,
    pub uid_next: u32,
    pub has_idle: bool,
    /// The server closes every connection at its next command.
    pub down: bool,
    /// The server closes the connection, once, at this command from now: `1`
    /// is the next one.
    pub ends_at: Option<u32>,
    /// And once more, at this command after that.
    pub then_ends_at: Option<u32>,
    /// A UID whose fetch the server answers by closing the connection.
    pub close_on_fetch: Option<u32>,
    /// The server never answers the next command, nor anything after it on that
    /// connection, which is gone without a word.
    pub goes_silent: bool,
    /// A UID whose fetch the server never answers.
    pub hangs_on_fetch: Option<u32>,
    /// The server closes the connection at any fetch.
    pub no_fetch: bool,
    /// How long it takes to answer a fetch.
    pub fetch_takes: Duration,
    /// A command it answers with `NO`, and the text it says.
    pub refuses: Option<(&'static str, &'static str)>,
    pub commands: Vec<String>,
}

#[derive(Clone)]
pub struct Server(Arc<Mutex<Folder>>);

impl Server {
    pub fn new(has_idle: bool) -> Self {
        Self(Arc::new(Mutex::new(Folder {
            mails: Vec::new(),
            uid_validity: 7,
            uid_next: 1,
            has_idle,
            down: false,
            ends_at: None,
            then_ends_at: None,
            close_on_fetch: None,
            goes_silent: false,
            hangs_on_fetch: None,
            no_fetch: false,
            fetch_takes: Duration::ZERO,
            refuses: None,
            commands: Vec::new(),
        })))
    }

    pub fn folder(&self) -> MutexGuard<'_, Folder> {
        self.0.lock().unwrap()
    }

    pub fn deliver(&self, mail: Mail) {
        let mut folder = self.folder();
        folder.uid_next = folder.uid_next.max(mail.uid + 1);
        folder.mails.push(mail);
    }

    /// How many commands so far start with `prefix`.
    pub fn asked(&self, prefix: &str) -> usize {
        let folder = self.folder();
        folder
            .commands
            .iter()
            .filter(|command| command.starts_with(prefix))
            .count()
    }

    /// Serves one connection. When the server ends it, only the client's reads
    /// end; what it still sends is taken, as when a TLS server closes cleanly.
    pub async fn serve<S: AsyncRead + AsyncWrite + Unpin>(&self, stream: S) {
        let (read, mut write) = tokio::io::split(stream);
        let mut lines = BufReader::new(read).lines();
        self.talk(&mut lines, &mut write).await;
        let _ = write.shutdown().await;
        while let Ok(Some(_)) = lines.next_line().await {}
    }

    async fn talk<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        &self,
        lines: &mut Lines<BufReader<R>>,
        write: &mut W,
    ) {
        if write.write_all(b"* OK stand-in ready\r\n").await.is_err() {
            return;
        }
        while let Ok(Some(line)) = lines.next_line().await {
            let (tag, command) = line.split_once(' ').unwrap_or((&line, ""));
            let fetches = command.starts_with("UID FETCH");
            let fetches_uid = |uid: Option<u32>| {
                uid.is_some_and(|uid| command.starts_with(&format!("UID FETCH {uid} ")))
            };
            let (hangs, takes) = {
                let mut folder = self.folder();
                let verb = command.split(' ').next().unwrap_or_default();
                // Not what somebody logged in with.
                folder.commands.push(match verb {
                    "LOGIN" => verb.to_string(),
                    _ => command.to_string(),
                });
                if folder.ends_at == Some(1) {
                    folder.ends_at = folder.then_ends_at.take();
                    return;
                }
                folder.ends_at = folder.ends_at.map(|left| left - 1);
                let fatal = fetches_uid(folder.close_on_fetch) || (fetches && folder.no_fetch);
                if folder.down || fatal {
                    return;
                }
                let silent = std::mem::take(&mut folder.goes_silent);
                let hangs = silent || fetches_uid(folder.hangs_on_fetch);
                (hangs, folder.fetch_takes)
            };
            if hangs {
                std::future::pending::<()>().await;
            }
            if fetches && !takes.is_zero() {
                tokio::time::sleep(takes).await;
            }
            if command == "IDLE" {
                let seen = self.folder().mails.len();
                if write.write_all(b"+ idling\r\n").await.is_err() {
                    return;
                }
                let mut done = false;
                while !done {
                    let now = {
                        let folder = self.folder();
                        if folder.down {
                            return;
                        }
                        folder.mails.len()
                    };
                    if now != seen {
                        let push = format!("* {now} EXISTS\r\n");
                        if write.write_all(push.as_bytes()).await.is_err() {
                            return;
                        }
                        done = matches!(lines.next_line().await, Ok(Some(l)) if l == "DONE");
                        if !done {
                            return;
                        }
                    } else if let Ok(line) =
                        tokio::time::timeout(Duration::from_millis(20), lines.next_line()).await
                    {
                        done = matches!(line, Ok(Some(l)) if l == "DONE");
                        if !done {
                            return;
                        }
                    }
                }
                let answer = format!("{tag} OK IDLE terminated\r\n");
                if write.write_all(answer.as_bytes()).await.is_err() {
                    return;
                }
                continue;
            }
            let answer = self.answer(tag, command);
            if write.write_all(answer.as_bytes()).await.is_err() || command == "LOGOUT" {
                return;
            }
        }
    }

    fn answer(&self, tag: &str, command: &str) -> String {
        let folder = self.folder();
        if let Some((refused, text)) = folder.refuses
            && command.starts_with(refused)
        {
            return format!("{tag} NO {text}\r\n");
        }
        if command == "CAPABILITY" {
            let idle = if folder.has_idle { " IDLE" } else { "" };
            return format!("* CAPABILITY IMAP4rev1{idle}\r\n{tag} OK done\r\n");
        }
        if command.starts_with("SELECT") {
            return format!(
                "* {} EXISTS\r\n* OK [UIDVALIDITY {}] ok\r\n* OK [UIDNEXT {}] ok\r\n{tag} OK [READ-WRITE] done\r\n",
                folder.mails.len(),
                folder.uid_validity,
                folder.uid_next
            );
        }
        if let Some(query) = command.strip_prefix("UID SEARCH ") {
            let hits: String = search(&folder.mails, query)
                .iter()
                .map(|uid| format!(" {uid}"))
                .collect();
            return format!("* SEARCH{hits}\r\n{tag} OK done\r\n");
        }
        if let Some(rest) = command.strip_prefix("UID FETCH ") {
            let (set, items) = rest.split_once(' ').unwrap();
            let mut out = String::new();
            for uid in set.split(',').map(|uid| uid.parse::<u32>().unwrap()) {
                let Some(at) = folder.mails.iter().position(|mail| mail.uid == uid) else {
                    continue;
                };
                let mail = &folder.mails[at];
                out += &format!("* {} FETCH (UID {uid} FLAGS ()", at + 1);
                let mut literal = |name: &str, data: &str| {
                    out += &format!(" {name} {{{}}}\r\n{data}", data.len());
                };
                if items.contains("RFC822.HEADER") {
                    literal("RFC822.HEADER", &format!("{}\r\n", mail.headers));
                }
                if let Some((_, rest)) = items.split_once("HEADER.FIELDS (") {
                    let names = rest.split(')').next().unwrap().to_lowercase();
                    let named = |line: &&str| {
                        let name = line.split(':').next().unwrap().to_lowercase();
                        names.split(' ').any(|asked| asked == name)
                    };
                    let lines: String =
                        mail.headers.split_inclusive("\r\n").filter(named).collect();
                    literal(
                        "BODY[HEADER.FIELDS (FROM SUBJECT)]",
                        &format!("{lines}\r\n"),
                    );
                }
                if items.contains("BODY.PEEK[TEXT]") {
                    literal("BODY[TEXT]<0>", &mail.body);
                }
                if items.contains("BODY[]") {
                    literal("BODY[]", &format!("{}\r\n{}", mail.headers, mail.body));
                }
                out += ")\r\n";
            }
            return format!("{out}{tag} OK done\r\n");
        }
        match command.split(' ').next() {
            Some("LOGIN" | "NOOP" | "LOGOUT") => format!("{tag} OK done\r\n"),
            _ => format!("{tag} BAD unexpected command\r\n"),
        }
    }
}

/// `UID n:*`, `UID *`, or any number of `HEADER <name> "<part>"`, of which one
/// has to match.
fn search(mails: &[Mail], query: &str) -> Vec<u32> {
    let mut uids: Vec<u32> = match query.strip_prefix("UID ") {
        Some(range) => {
            let highest = mails.iter().map(|mail| mail.uid).max();
            let from = match range {
                "*" => u32::MAX,
                range => range.trim_end_matches(":*").parse().unwrap(),
            };
            // RFC 3501: `n:*` always matches the highest UID.
            let above = mails.iter().map(|mail| mail.uid).filter(|uid| *uid >= from);
            above.chain(highest).collect()
        }
        None => {
            let wanted: Vec<(String, &str)> = query
                .split("HEADER ")
                .skip(1)
                .map(|part| {
                    let (name, rest) = part.split_once(' ').unwrap();
                    (
                        format!("{}:", name.to_lowercase()),
                        rest.trim().trim_matches('"'),
                    )
                })
                .collect();
            let matches = |mail: &&Mail| {
                mail.headers.lines().any(|line| {
                    wanted.iter().any(|(name, part)| {
                        line.to_lowercase().starts_with(name) && line.contains(part)
                    })
                })
            };
            mails.iter().filter(matches).map(|mail| mail.uid).collect()
        }
    };
    uids.sort_unstable();
    uids.dedup();
    uids
}
