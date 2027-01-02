//! A background session's terminal, as the worker sees and types into it: a
//! `claude attach <id>` client in a pseudo-terminal, whose output feeds an
//! in-memory screen (vt100). Several clients can watch one session at once,
//! so the person can attach from their own terminal at the same time.
//!
//! When the session stops (by `claude stop`, or by itself after a long idle
//! stretch), the client prints "Session <id> has exited." and leaves.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use iii_attachment_names::unseen;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::Value;

use crate::cli::config::{Config, clean_env, home_dir};
use crate::cli::put_back::{Draft, backspaces, prompt_rows};
use crate::cli::util::now_ms;

/// The size the daemon gives a background session's terminal.
pub const ROWS: u16 = 50;
pub const COLS: u16 = 200;
/// How long Claude Code may take to draw its prompt again once a dialog went.
/// A busy computer needs more than a second. Nobody types into one that stays
/// away: what stands there can't be read.
const UNDRAWN: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 15 });

/// Nobody knows what stands in the prompt ([`Pane::unseen`]).
const UNREAD: u8 = 1;
/// The same, and a message of the Chat's was typed there without its Enter.
const TYPED: u8 = 2;

/// What became of the Enter of a text typed into the prompt.
#[derive(Debug, PartialEq)]
pub enum Entered {
    Pressed,
    /// Not pressed: somebody at the terminal sent the text, or cleared it, and
    /// their own words stand there. Or the prompt is not drawn again after a
    /// dialog, and nobody can say what stands there.
    Theirs,
    /// Not even pasted: the person's words stand in the prompt, which the Enter
    /// would send with it ([`Pane::keeps_words`]).
    Untyped,
    /// Not pressed: the turn was stopped before it.
    Stopped,
}

pub struct Pane {
    pub id: String,
    writer: Mutex<Box<dyn Write + Send>>,
    parser: Arc<Mutex<vt100::Parser>>,
    alive: Arc<AtomicBool>,
    last_output: Arc<AtomicU64>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    _master: Mutex<Box<dyn MasterPty + Send>>,
    /// What stands in the prompt, to erase before anything is typed
    /// ([`Self::leave`]).
    left: Mutex<Option<String>>,
    /// One paste at a time, from its first key to its Enter: what erases it
    /// when it was stopped would go to the next one.
    typing: tokio::sync::Mutex<()>,
    /// The number Claude Code gave the last paste ([`Self::note_paste`]).
    pasted: Mutex<Option<u32>>,
    /// The person's words in the prompt kept a message from being sent
    /// ([`Self::keeps_words`]): the conversation's (`Sess::kept`).
    kept: Arc<AtomicBool>,
    /// The prompt was not drawn again after a dialog: what stands there is for
    /// the next look that can read it ([`Self::keeps_words`]). 0 once it was
    /// read, [`UNREAD`] or [`TYPED`].
    unseen: AtomicU8,
}

impl Pane {
    /// Attaches a client to the background session `id`.
    pub fn attach(config: &Config, id: &str, kept: Arc<AtomicBool>) -> Result<Arc<Pane>> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening a pseudo-terminal")?;
        let mut command = CommandBuilder::new(&config.claude_bin);
        command.args(["attach", id]);
        command.env_clear();
        for (key, value) in clean_env(config) {
            command.env(key, value);
        }
        if let Some(home) = home_dir() {
            command.cwd(home);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .context("starting claude attach")?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let parser = Arc::new(Mutex::new(vt100::Parser::new(ROWS, COLS, 0)));
        let alive = Arc::new(AtomicBool::new(true));
        let last_output = Arc::new(AtomicU64::new(now_ms()));
        {
            let (parser, alive, last_output) = (parser.clone(), alive.clone(), last_output.clone());
            let id = id.to_string();
            std::thread::Builder::new()
                .name(format!("attach-{id}"))
                .spawn(move || {
                    let exited = format!("Session {id} has exited.");
                    let mut tail = String::new();
                    let mut buf = [0u8; 16 * 1024];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                last_output.store(now_ms(), Ordering::SeqCst);
                                if let Ok(mut p) = parser.lock() {
                                    p.process(&buf[..n]);
                                }
                                tail.push_str(&String::from_utf8_lossy(&buf[..n]));
                                if tail.len() > 512 {
                                    let cut = tail.len() - 256;
                                    let cut = (cut..tail.len())
                                        .find(|i| tail.is_char_boundary(*i))
                                        .unwrap_or(tail.len());
                                    tail.drain(..cut);
                                }
                                if tail.contains(&exited) {
                                    alive.store(false, Ordering::SeqCst);
                                }
                            }
                        }
                    }
                    alive.store(false, Ordering::SeqCst);
                    let _ = child.wait();
                })?;
        }
        Ok(Arc::new(Pane {
            id: id.to_string(),
            writer: Mutex::new(writer),
            parser,
            alive,
            last_output,
            killer: Mutex::new(killer),
            _master: Mutex::new(pair.master),
            left: Mutex::new(None),
            typing: tokio::sync::Mutex::new(()),
            pasted: Mutex::new(None),
            kept,
            unseen: AtomicU8::new(0),
        }))
    }

    /// Whether the client still shows the session.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// When the terminal last drew something.
    pub fn last_output_ms(&self) -> u64 {
        self.last_output.load(Ordering::SeqCst)
    }

    /// The screen as text, one line per row, without trailing blanks.
    pub fn screen(&self) -> String {
        self.with_screen(screen_text).unwrap_or_default()
    }

    /// `read` of the screen as it is drawn.
    pub(crate) fn with_screen<T>(&self, read: impl FnOnce(&vt100::Screen) -> T) -> Option<T> {
        Some(read(self.parser.lock().ok()?.screen()))
    }

    /// Whether Claude Code reads its input now: it turns bracketed paste on
    /// as it takes the terminal over. Before that, what is typed only echoes
    /// and its Enter sends nothing, whatever the screen shows: a session that
    /// is continued draws its last screen, prompt included, first.
    pub fn reads_input(&self) -> bool {
        self.parser
            .lock()
            .is_ok_and(|parser| parser.screen().bracketed_paste())
    }

    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("terminal writer poisoned"))?;
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    /// Pastes `text` as one bracketed paste, as [`typed_text`] has it, then
    /// presses Enter, unless `stopped` says the turn was stopped while the
    /// paste settled: the draft is erased instead. Not while a dialog has the
    /// keys ([`Self::dialog_gone`]). Answers whether the text went.
    pub async fn paste_and_enter(&self, text: &str, stopped: impl Fn() -> bool) -> Result<bool> {
        let text = typed_text(text);
        let entered = self.enter([&text], stopped).await?;
        Ok(matches!(entered, Entered::Pressed | Entered::Theirs))
    }

    /// [`Self::paste_and_enter`] of a `/name` with its arguments in a paste of
    /// their own, or it may not run: Claude Code takes one paste of four lines
    /// or more, or of some 800 characters, for words, a `/name` in it too
    /// (2.1.339 to 2.1.358). Answers what became of its Enter.
    pub async fn paste_command_and_enter(
        &self,
        text: &str,
        stopped: impl Fn() -> bool,
    ) -> Result<Entered> {
        let text = typed_text(text);
        let (name, arguments) = text.split_at(arguments_at(&text).unwrap_or(0));
        self.enter([name, arguments], stopped).await
    }

    async fn enter<const N: usize>(
        &self,
        pastes: [&str; N],
        stopped: impl Fn() -> bool,
    ) -> Result<Entered> {
        let text = pastes.concat();
        let _typing = self.typing.lock().await;
        let Some(waited) = self.dialog_gone(false, &stopped, |_| true).await? else {
            return Ok(Entered::Stopped);
        };
        if self.keeps_words(waited)? {
            return Ok(Entered::Untyped);
        }
        let before = self.draft();
        let pastes = pastes.iter().filter(|paste| !paste.is_empty());
        let pastes: String = pastes
            .map(|paste| format!("\x1b[200~{paste}\x1b[201~"))
            .collect();
        self.write(pastes.as_bytes())?;
        let settle = Duration::from_millis(200 + (text.len() as u64 / 20).min(1500));
        // The prompt as the text is first seen in it: once it went, words of the
        // person's may end like it, or a paste of theirs have as many lines.
        let mut shown = None;
        // Not a held message's: the text stands under that one, whatever it is
        // drawn as.
        let counts = |screen: &str| !crate::cli::held::shows(screen);
        // One that is gone again before the text has settled had the keys too.
        let mut asked = false;
        let ours = |draft: &Draft| Some(draft) != before.as_ref() && draft.ends_in(&text);
        let reads = async {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                asked |= self
                    .dialog_with_keys()
                    .is_some_and(|screen| counts(&screen));
                shown = shown.take().or_else(|| self.draft().filter(ours));
            }
        };
        // No longer for what they take: what is typed by then goes with it.
        let _: Result<(), _> = tokio::time::timeout(settle, reads).await;
        let Some(waited) = self.dialog_gone(asked, &stopped, counts).await? else {
            // The keys that erase it would go to the dialog over it.
            self.leave(text);
            return Ok(Entered::Stopped);
        };
        let draft = self.draft();
        self.set_pasted(draft.as_ref().and_then(|draft| draft.number_of(&text)));
        // The dialog had the keys because somebody at the terminal sent the
        // text, or cleared it: what they write there since is not sent.
        let others = |draft: &Draft| draft.is_others(&text, shown.as_ref());
        if waited && draft.as_ref().is_some_and(others) {
            self.kept.store(true, Ordering::SeqCst);
            return Ok(Entered::Theirs);
        }
        if waited && draft.is_none() {
            // Nobody can say whether it stands there alone, or went already: no
            // Enter, and no key that erases. The next one is not typed behind it;
            // the one after that is, should the prompt never be read again.
            if stopped() {
                self.leave(text);
                return Ok(Entered::Stopped);
            }
            self.unseen.store(TYPED, Ordering::SeqCst);
            return Ok(Entered::Theirs);
        }
        if stopped() {
            // The Stop's single Escape leaves a draft in place, and the next
            // prompt would be typed after it.
            // One Backspace takes a long paste, and what the person wrote before
            // it stays.
            let keys = draft.map(|draft| draft.keys_behind(&text));
            self.write(&vec![0x7f; keys.unwrap_or_else(|| backspaces(&text))])?;
            return Ok(Entered::Stopped);
        }
        self.write(b"\r")?;
        Ok(Entered::Pressed)
    }

    fn set_pasted(&self, number: Option<u32>) {
        if let Ok(mut pasted) = self.pasted.lock() {
            *pasted = number;
        }
    }

    /// Keeps in `pasted` the number of `text`, which was just typed, when it is
    /// one that has a number: None when the terminal had not drawn it.
    pub(crate) fn note_paste(&self, text: &str, pasted: &mut Option<u32>) {
        if crate::cli::put_back::long(text) {
            *pasted = self.pasted.lock().ok().and_then(|number| *number);
        }
    }

    /// The screen, while a dialog there has the keys ([`dialog_has_keys`]).
    fn dialog_with_keys(&self) -> Option<String> {
        self.with_screen(|screen| dialog_has_keys(screen).then(|| screen_text(screen)))
            .flatten()
    }

    /// Waits while a dialog has the keys ([`dialog_has_keys`]): Claude Code
    /// draws one at any time, and an Enter there chooses in it, which only the
    /// person does. The draft may stay under it. Answers whether it `waited`,
    /// before this or for one that `counts`: then also for the prompt to be
    /// drawn, which shows what they wrote there. None once `stopped` meanwhile.
    pub(crate) async fn dialog_gone(
        &self,
        mut waited: bool,
        stopped: impl Fn() -> bool,
        counts: impl Fn(&str) -> bool,
    ) -> Result<Option<bool>> {
        // By the clock: a look at the screen takes its time too.
        let mut undrawn: Option<Instant> = None;
        loop {
            match self.dialog_with_keys() {
                Some(screen) => {
                    waited |= counts(&screen);
                    undrawn = None;
                }
                None if waited
                    && self.draft().is_none()
                    && undrawn.get_or_insert_with(Instant::now).elapsed() < UNDRAWN => {}
                None => return Ok(Some(waited)),
            }
            if !self.alive() {
                anyhow::bail!("the terminal closed");
            }
            if stopped() {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// `text` stands in the prompt under a dialog, and goes before anything
    /// else is typed.
    fn leave(&self, text: String) {
        if let Ok(mut left) = self.left.lock() {
            *left = Some(text);
        }
    }

    /// Erases the draft a stopped [`Self::paste_and_enter`] left under a
    /// dialog, now that the prompt takes keys again. With the person's words
    /// beside it, it stays. True when it was erased.
    pub fn erase_left(&self) -> Result<bool> {
        self.erase_with(|left| {
            let text = left.take_if(|_| self.draft().is_some())?;
            self.find(&[text], None).map(|found| found.keys)
        })
    }

    /// Whether the person's words stand in the prompt and the next message is
    /// not typed behind them: it `waited` for a dialog, or they kept one before
    /// it, whose failure may be what starts it. A prompt that is still not drawn
    /// after that wait may hold them: this message is kept as well, one more
    /// where one of ours stands there already, and the next ones once words
    /// show. No others, or a prompt that can't be read at all would lock the
    /// chat. What a stopped message left there is erased, which may still be
    /// drawn.
    pub(crate) fn keeps_words(&self, waited: bool) -> Result<bool> {
        if let Some(keeps) = self.sees_words(waited)? {
            return Ok(keeps);
        }
        if waited {
            self.unseen.fetch_max(UNREAD, Ordering::SeqCst);
            return Ok(true);
        }
        let order = Ordering::SeqCst;
        let typed = self.unseen.compare_exchange(TYPED, UNREAD, order, order);
        Ok(typed.is_ok() || self.kept.load(order))
    }

    /// [`Self::keeps_words`], as far as the prompt can be read now: None where it
    /// is not drawn. No message asks here, so none is counted.
    pub(crate) fn sees_words(&self, waited: bool) -> Result<Option<bool>> {
        if self.erase_left()? {
            return Ok(Some(false));
        }
        let Some(draft) = self.draft() else {
            return Ok(None);
        };
        let unseen = self.unseen.swap(0, Ordering::SeqCst) > 0;
        if draft.is_empty() {
            self.kept.store(false, Ordering::SeqCst);
        } else if waited || unseen {
            self.kept.store(true, Ordering::SeqCst);
        }
        Ok(Some(self.kept.load(Ordering::SeqCst)))
    }

    /// Presses Backspace as often as `keys` says, if it does. What is pasted
    /// next comes after them. True when they were pressed: not into a paste
    /// on its way to its Enter, which goes or erases itself.
    pub(crate) fn erase(&self, keys: impl FnOnce() -> Option<usize>) -> Result<bool> {
        let Ok(_typing) = self.typing.try_lock() else {
            return Ok(false);
        };
        self.erase_with(|_| keys())
    }

    fn erase_with(&self, keys: impl FnOnce(&mut Option<String>) -> Option<usize>) -> Result<bool> {
        let Ok(mut left) = self.left.lock() else {
            return Ok(false);
        };
        // Written with the lock held: `enter` takes it before it pastes.
        match keys(&mut left) {
            Some(keys) => {
                // They erase all that stands there.
                self.kept.store(false, Ordering::SeqCst);
                self.unseen.store(0, Ordering::SeqCst);
                self.write(&vec![0x7f; keys]).map(|()| true)
            }
            None => Ok(false),
        }
    }

    /// Presses Escape, unless Claude Code asks about a held message, which
    /// Escape would decline: only the person's answer does. True when it
    /// was pressed.
    pub fn escape(&self) -> Result<bool> {
        if crate::cli::held::shows(&self.screen()) {
            return Ok(false);
        }
        self.write(b"\x1b")?;
        Ok(true)
    }

    /// Nothing written reaches the terminal any more.
    #[cfg(test)]
    pub(crate) fn break_writer(&self) {
        *self.writer.lock().unwrap() = Box::new(std::io::Cursor::new([0u8; 0]));
    }

    /// Leaves the session running and closes this client.
    pub fn close(&self) {
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.close();
    }
}

/// `screen` as [`Pane::screen`] reads it.
fn screen_text(screen: &vt100::Screen) -> String {
    let rows: Vec<String> = screen
        .rows(0, COLS)
        .map(|row| row.trim_end().to_string())
        .collect();
    rows.join("\n")
}

/// What Claude Code closes on, when it is the whole message.
const CLOSING_WORDS: [&str; 6] = ["exit", "quit", ":q", ":q!", ":wq", ":wq!"];

/// `text` as it is typed into Claude Code: without what the terminal reads as
/// keys, without the characters nobody sees that Claude Code takes out itself,
/// and with an end where the Enter sends. The same text again gives the same.
///
/// - What [`seen`] says of its characters.
/// - A `!` that only comes first once the unseen before it is gone stays text,
///   behind a space: Claude Code runs what follows a first `!` in the shell,
///   with no permission question. So does one with nothing after it: the
///   Enter sends nothing, and the next message would run in the shell. And a
///   `/` with no letter after it: Claude Code would answer how a command is
///   written, and send nothing.
/// - One of the [`CLOSING_WORDS`] alone gets a full stop: the model reads the
///   word, and Claude Code doesn't close.
/// - An end the Enter would pick from a list, or go on after, gets a space,
///   and a `/name` alone a new line ([`ends_open`]). Claude Code trims both.
pub fn typed_text(text: &str) -> String {
    let mut typed = seen(text);
    let shell = typed.starts_with('!') && (!text.starts_with('!') || typed.trim() == "!");
    let nameless = typed
        .strip_prefix('/')
        .is_some_and(|name| !name.starts_with(|c: char| c.is_ascii_alphabetic()));
    if shell || nameless {
        typed.insert(0, ' ');
    }
    if CLOSING_WORDS.contains(&typed.trim()) {
        typed.truncate(typed.trim_end().len());
        typed.push('.');
    }
    if let Some(end) = ends_open(&typed) {
        typed.truncate(typed.trim_end_matches([' ', '\t']).len());
        typed.push(end);
    }
    typed
}

/// Where the arguments of `text`, a `/name …`, begin: after the name and the
/// one space or new line behind it. None for a text that is no command, such
/// as one that begins with a path (`/var/log/x.log is full`).
pub(crate) fn arguments_at(text: &str) -> Option<usize> {
    let command = text.trim_start().strip_prefix('/')?;
    let name = command.split(char::is_whitespace).next()?;
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || name.contains('/') {
        return None;
    }
    let mut arguments = command[name.len()..].chars();
    arguments.next();
    Some(text.len() - arguments.as_str().len())
}

/// What has to follow `typed` for the Enter to send it as it is, if anything:
///
/// - after a last `\`, the Enter makes a new line;
/// - after an unfinished `:name` or `@./path`, it picks an emoji or a file;
/// - after a `/name` alone, it runs the command that is most like it:
///   `/ex` closes Claude Code, and `/cl` clears the conversation.
fn ends_open(typed: &str) -> Option<char> {
    let command = typed.trim_end_matches([' ', '\t']);
    if command.starts_with('/') && !command.contains(char::is_whitespace) {
        return Some('\n');
    }
    let last = typed.rsplit(char::is_whitespace).next()?;
    (last.ends_with('\\') || last.contains([':', '@'])).then_some(' ')
}

/// `text` without what doesn't show:
///
/// - Every control character but the ends of lines and a tab: an Escape
///   begins the marker that ends the paste, and what follows it is typed as
///   keys. All go at once, so what is left never makes up another marker.
/// - What draws nothing, such as the marks around a phone number copied on a
///   phone. Claude Code drops it at the Enter and then may wait for a second
///   one ("review your prompt"), which never comes: 2.1.355 for a mark that
///   sets a direction and in a command, 2.1.277 to 2.1.315 for any of them.
///   In front of a `/` or a `!` it would also hide a command from whoever
///   looks for one here.
/// - It stays where it shapes what is beside it ([`shapes`]): 👩‍🚀 is whole.
///
/// Each of Unicode's ends of a line becomes a new line, as Claude Code makes
/// them: U+000B is the one Word puts inside a paragraph.
pub fn seen(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut unseen = String::new();
    let mut before = None;
    let lines = text.replace(['\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], "\n");
    for after in lines.chars().map(Some).chain([None]) {
        if let Some(c) = after.filter(|c| !draws(*c)) {
            unseen.push(c);
            continue;
        }
        // A flag's letters, which mean nothing one by one.
        if before == Some('\u{1f3f4}') && FLAG.is_match(&unseen) {
            shown.push_str(&unseen);
        } else {
            // One, or an emoji's selector and its joiner: the rest repeats it.
            let mut last = None;
            for c in unseen.chars().filter(|c| shapes(*c, before, after)) {
                if last.is_none()
                    || c == '\u{200d}' && matches!(last, Some('\u{fe0e}' | '\u{fe0f}'))
                {
                    shown.push(c);
                    last = Some(c);
                }
            }
        }
        unseen.clear();
        shown.extend(after);
        before = after;
    }
    shown
}

/// `text`, which another wrote, with a mark in the place of each run of
/// characters that draw nothing or turn the text around, and how many they
/// are: whoever reads it is told of what they cannot see (held-messages
/// §1.1). What a person's own writing needs stays, and no more than that
/// ([`needed`], a flag's letters): any other can carry a text of its own.
pub fn marked(text: &str) -> (String, usize) {
    let mut shown = String::with_capacity(text.len());
    let mut hidden = 0;
    let mut unseen: Vec<char> = Vec::new();
    let mut before = None;
    let lines = text
        .replace("\r\n", "\n")
        .replace(['\u{2028}', '\u{2029}'], "\n");
    for after in lines.chars().map(Some).chain([None]) {
        if let Some(c) = after.filter(|c| *c == '\r' || !draws(*c)) {
            unseen.push(c);
            continue;
        }
        let whole = match unseen[..] {
            [one] => needed(one, before, after),
            // An emoji's selector, then its joiner.
            [selector @ ('\u{fe0e}' | '\u{fe0f}'), '\u{200d}'] => {
                needed(selector, before, after) && needed('\u{200d}', before, after)
            }
            _ => before == Some('\u{1f3f4}') && FLAG.is_match(&unseen.iter().collect::<String>()),
        };
        // Of a run with more in it, only the selector of what is before it.
        let kept = match unseen.first() {
            _ if whole => unseen.len(),
            Some(first) if needed(*first, before, None) => 1,
            _ => 0,
        };
        shown.extend(&unseen[..kept]);
        match unseen.len() - kept {
            0 => {}
            1 => shown.push_str("⟦1 hidden character⟧"),
            many => shown.push_str(&format!("⟦{many} hidden characters⟧")),
        }
        hidden += unseen.len() - kept;
        unseen.clear();
        shown.extend(after.map(|c| if c == '\t' { ' ' } else { c }));
        before = after;
    }
    (shown, hidden)
}

/// Whether what a person writes needs `c`, which draws nothing, between
/// `before` and `after`: a joiner between two emoji, or two letters of a
/// script that joins them; the selector of an emoji, or of a keycap.
fn needed(c: char, before: Option<char>, after: Option<char>) -> bool {
    let is = |side: Option<char>, class: &regex::Regex| {
        side.is_some_and(|c| class.is_match(c.encode_utf8(&mut [0; 4])))
    };
    let between = |class| is(before, class) && is(after, class);
    match c {
        '\u{200d}' => between(&EMOJI) || between(&JOINED),
        '\u{200c}' => between(&JOINED),
        '\u{fe0e}' | '\u{fe0f}' => {
            is(before, &EMOJI)
                || matches!(before, Some('0'..='9' | '#' | '*')) && after == Some('\u{20e3}')
        }
        _ => false,
    }
}

/// Whether `c` shows: any but what [`unseen`] says, and the ends of lines and
/// a tab.
pub(crate) fn draws(c: char) -> bool {
    matches!(c, '\n' | '\t' | '\r') || !unseen(c)
}

/// The letters of England's, Scotland's or Wales's flag, after its 🏴.
static FLAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"^\x{E0067}\x{E0062}(\x{E0065}\x{E006E}\x{E0067}|\x{E0073}\x{E0063}\x{E0074}|\x{E0077}\x{E006C}\x{E0073})\x{E007F}$",
    )
    .unwrap()
});

/// The letters and marks that U+200C and U+200D join, or keep apart: Arabic
/// and Persian (but for the stretch U+0640), Syriac, the scripts of India,
/// Burmese, Khmer.
static JOINED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"[\p{L}\p{M}&&[\x{600}-\x{63F}\x{641}-\x{77F}\x{8A0}-\x{DFF}\x{1000}-\x{109F}\x{1780}-\x{17FF}]]",
    )
    .unwrap()
});

/// An emoji, but for the digits and a flag's two letters.
static EMOJI: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"[\p{Emoji}&&[^0-9#*\x{1F1E6}-\x{1F1FF}]]").unwrap()
});

/// Whether `c`, which draws nothing, shapes what is `before` or `after` it.
/// Never more than what Claude Code leaves there: it waits for the rest.
fn shapes(c: char, before: Option<char>, after: Option<char>) -> bool {
    let is = |side: Option<char>, class: &regex::Regex| {
        side.is_some_and(|c| class.is_match(c.encode_utf8(&mut [0; 4])))
    };
    let within = |side: Option<char>, script: fn(char) -> bool| side.is_some_and(script);
    match c {
        // Between the emoji of one, or after a letter that joins.
        '\u{200d}' => is(before, &JOINED) || is(before, &EMOJI) && is(after, &EMOJI),
        // Also before one, for a Persian ending on a Latin word.
        '\u{200c}' => {
            is(before, &JOINED) || is(after, &JOINED) && before.is_some_and(|c| !c.is_whitespace())
        }
        // An emoji drawn as one, or as text; a keycap.
        '\u{fe0e}' | '\u{fe0f}' => {
            is(before, &EMOJI)
                || matches!(before, Some('0'..='9' | '#' | '*')) && after == Some('\u{20e3}')
        }
        // Where a text written from right to left begins or ends.
        '\u{61c}' | '\u{200e}' | '\u{200f}' => {
            let rtl = |c| {
                matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
                    | '\u{1e800}'..='\u{1efff}')
            };
            within(before, rtl) != within(after, rtl)
        }
        // Where a word ends: Thai, Lao, Burmese and Khmer have no space there.
        '\u{200b}' => {
            let spaceless = |c| matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}');
            within(before, spaceless) && within(after, spaceless)
        }
        '\u{17b4}' | '\u{17b5}' => within(before, |c| matches!(c, '\u{1780}'..='\u{17ff}')),
        '\u{180b}'..='\u{180f}' => within(before, |c| matches!(c, '\u{1800}'..='\u{18af}')),
        _ => false,
    }
}

/// Claude Code draws its prompt: ready for a message.
pub fn shows_prompt(screen: &str) -> bool {
    screen.contains('❯') || screen.contains("? for shortcuts")
}

/// What Claude Code points at last on the screen is a numbered option, not
/// its prompt: a dialog waits, whatever stands in its footer's place.
pub fn points_at_option(screen: &str) -> bool {
    static OPTION: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"❯ \d+\.").unwrap());
    screen
        .lines()
        .rfind(|l| l.contains('❯'))
        .is_some_and(|l| OPTION.is_match(l))
}

/// Claude Code's prompt takes a message: no dialog, menu or command's screen
/// over it, whatever the conversation above it says.
pub fn free_prompt(screen: &str) -> bool {
    shows_prompt(screen)
        && open_dialog(screen).is_none()
        && !points_at_option(screen)
        && screen_of(screen).is_none()
}

/// Claude Code shows a dialog or a menu (a permission question without the
/// hooks, a picker), or a command's screen: Enter would choose in it, so
/// nothing is typed while it shows.
pub fn shows_dialog(screen: &str) -> bool {
    static DIALOG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)Do you want|Enter to (confirm|select)|❯ \d+\.").unwrap()
    });
    DIALOG.is_match(screen) || screen_of(screen).is_some() || crate::cli::held::shows(screen)
}

/// Whether an Enter would choose in a dialog: a held message's (`held.rs`),
/// or another, unless words stand in the prompt. Those have the keys, with the
/// dialog drawn over the prompt, and it gets them two thirds of a second after
/// the last word went, which it says (2.1.358).
fn dialog_has_keys(screen: &vt100::Screen) -> bool {
    let text = screen_text(screen);
    crate::cli::held::shows(&text)
        || match Draft::read(screen) {
            Some(draft) => draft.is_empty() && answers_soon(&text),
            None => open_dialog(&text).is_some() || points_at_option(&text),
        }
}

/// Whether a dialog over the prompt says that it gets the keys in a moment:
/// the dialog, as its frame is above it, with only its own rows between, and
/// not an answer of Claude's that has those words.
fn answers_soon(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .skip_while(|row| row.trim() != "You can answer in a moment")
        .find(|row| !row.is_empty() && !row.starts_with([' ', '╌']))
        .is_some_and(|row| DIALOG_FRAME.is_match(row))
}

/// The footer Claude Code ends a select dialog with: "enter to confirm ·
/// esc to exit", a permission dialog's "… · esc to cancel".
static DIALOG_FOOTER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)enter to (confirm|select)|\besc to (exit|cancel)\b").unwrap()
});
/// The rule Claude Code draws over a question or a command's screen.
static DIALOG_RULE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*▔{8,}\s*$").unwrap());
/// The top of a dialog's frame (a permission dialog's): a rule from the
/// terminal's first column. What a dialog shows inside it (a command, a
/// file's lines) is drawn indented, so a line of `─` there is no frame.
static DIALOG_FRAME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^─{20,}").unwrap());

/// Whether `row` is a dialog's footer.
pub(crate) fn ends_dialog(row: &str) -> bool {
    DIALOG_FOOTER.is_match(row)
}

/// The dialog drawn at the bottom of the terminal, as text, when one waits
/// for a choice: Claude Code ends its select dialogs with a footer such as
/// "enter to confirm · esc to exit" (a permission dialog: "… · esc to
/// cancel"). Only the bottom counts, so a message above that quotes such
/// words is no dialog. The body is what follows the nearest rule above the
/// footer, a `▔` one or its frame's (else the last lines): nothing above
/// counts, as the "● Calling …" there blinks while the dialog waits, and
/// the same dialog must read the same from one look to the next.
pub fn open_dialog(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen
        .split('\n')
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let footer = (lines.len().saturating_sub(3)..lines.len())
        .rev()
        .find(|i| DIALOG_FOOTER.is_match(lines[*i]))?;
    let top = lines[..footer]
        .iter()
        .rposition(|l| DIALOG_RULE.is_match(l) || DIALOG_FRAME.is_match(l))
        .map(|i| i + 1)
        .unwrap_or_else(|| lines.len().saturating_sub(16));
    Some(
        lines[top..]
            .iter()
            .map(|l| l.trim())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// A dialog that is one plain list: what it says, and its options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select {
    pub text: String,
    pub options: Vec<Choice>,
}

/// An option of a [`Select`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Its words, as a card's option takes them.
    pub label: String,
    /// All of its words, when the label does not hold them.
    pub description: Option<String>,
    /// As [`selected_option`] reads it while `❯` points at it.
    pub drawn: String,
}

/// The most a card's option label takes (the harness's `MAX_LABEL_CHARS`).
const LABEL_MAX: usize = 80;
/// The options `owner::choose` can walk through.
const OPTIONS_MAX: usize = 6;

/// The dialog `screen` shows ([`open_dialog`]) as its text and options, when
/// the person can answer it by choosing one: a list with `❯` at one of its
/// options, all drawn from the same column with no blank row between, each
/// told from the others, numbered from 1 or not at all. A row drawn further
/// in belongs to the option above it. None for a list that takes more than a
/// choice (boxes to check, words to type) or does not show whole.
pub fn select(screen: &str) -> Option<Select> {
    static NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d+)\.\s+(\S.*)$").unwrap());
    static MORE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(\[.?\]|[☐☑☒◯◉○●✔✓↑↓])|^(type something|other\b|chat about)")
            .unwrap()
    });
    let rows: Vec<&str> = screen.split('\n').map(str::trim_end).collect();
    let footer = rows.iter().rposition(|l| !l.is_empty()).and_then(|last| {
        (last.saturating_sub(5)..=last)
            .rev()
            .find(|i| DIALOG_FOOTER.is_match(rows[*i]))
    })?;
    // Its body, as `open_dialog` takes it.
    let top = rows[..footer]
        .iter()
        .rposition(|l| DIALOG_RULE.is_match(l) || DIALOG_FRAME.is_match(l))
        .map(|i| i + 1)
        .or_else(|| {
            let drawn = (0..rows.len()).rev().filter(|i| !rows[*i].is_empty());
            drawn.take(16).last()
        })?;
    // Where the words of a row start, the marker aside.
    let column =
        |row: &str| -> Option<usize> { row.chars().position(|c| !c.is_whitespace() && c != '❯') };
    let pointed = (top..footer)
        .rev()
        .find(|i| rows[*i].trim_start().starts_with('❯'))?;
    let at = column(rows[pointed])?;
    let listed = |i: &usize| {
        column(rows[*i]).is_some_and(|c| c >= at)
            && (*i == pointed || !rows[*i].trim_start().starts_with('❯'))
    };
    let first = (top..pointed)
        .rev()
        .take_while(listed)
        .last()
        .unwrap_or(pointed);
    let end = (pointed..footer).take_while(listed).last()? + 1;
    // All of its options, not the first of a list drawn in parts.
    if rows[end..footer].iter().any(|l| !l.is_empty()) {
        return None;
    }
    let words = |i: usize| rows[i].trim_start_matches(|c: char| c.is_whitespace() || c == '❯');
    let number = |i: usize| -> Option<usize> { NUMBER.captures(words(i))?[1].parse().ok() };
    // Numbered: from its "1.", whatever is drawn right above it.
    let numbered = number(pointed).is_some();
    let first = if numbered {
        (first..=pointed)
            .rev()
            .find(|i| number(*i) == Some(1) && column(rows[*i]) == Some(at))?
    } else {
        first
    };
    let mut read: Vec<(String, String)> = Vec::new();
    for (i, row) in rows.iter().enumerate().take(end).skip(first) {
        // A row further in is about the option above it, whatever it says.
        let option = column(row) == Some(at)
            && match number(i).filter(|_| numbered) {
                Some(n) if n == read.len() + 1 => true,
                Some(_) => return None,
                None => !numbered,
            };
        if option {
            let all = NUMBER
                .captures(words(i))
                .map_or(words(i), |c| c.get(2).unwrap().as_str());
            let drawn = all.split("  ").next().unwrap_or(all).trim();
            read.push((drawn.to_string(), all.to_string()));
        } else {
            // Its words went on to another row, or a row about it.
            let (_, all) = read.last_mut()?;
            all.push(' ');
            all.push_str(words(i));
        }
    }
    let text = rows[top..first]
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let options: Vec<Choice> = read
        .into_iter()
        .map(|(drawn, all)| {
            let all = all.split_whitespace().collect::<Vec<_>>().join(" ");
            let label = crate::cli::labels::sanitize(&drawn, false);
            let label = crate::cli::js::clip(&label, LABEL_MAX);
            Choice {
                description: (all != label).then_some(all),
                label,
                drawn,
            }
        })
        .collect();
    let told = |of: fn(&Choice) -> &str| {
        let mut all: Vec<&str> = options.iter().map(of).collect();
        all.sort_unstable();
        all.windows(2).all(|w| w[0] != w[1])
    };
    ((2..=OPTIONS_MAX).contains(&options.len())
        && !text.is_empty()
        && !options.iter().any(|o| MORE.is_match(&o.drawn))
        && told(|o| &o.label)
        && told(|o| &o.drawn))
    .then_some(Select { text, options })
}

/// Whether `screen` still shows `dialog` (as [`open_dialog`] or
/// [`permission_dialog`] read it): the same dialog, or, while its footer's
/// row is cleared or holds a line that is no dialog's footer (a hint such
/// as "ctrl+d again to cancel", for as long as Claude Code shows it), every
/// other line of it, last on the screen (Claude Code draws nothing under
/// a dialog). A dialog that went, or another one (another footer under the
/// same lines too), is not.
pub fn still_shows(screen: &str, dialog: &str) -> bool {
    if open_dialog(screen).is_some_and(|d| dialog_identity(&d) == dialog_identity(dialog)) {
        return true;
    }
    let wanted = identity_lines(dialog);
    let Some(footer) = (wanted.len().saturating_sub(3)..wanted.len())
        .rev()
        .find(|i| DIALOG_FOOTER.is_match(&wanted[*i]))
    else {
        return false;
    };
    let (body, below) = (&wanted[..footer], &wanted[footer + 1..]);
    let shown = identity_lines(screen);
    if body.is_empty() || !shown.ends_with(below) {
        return false;
    }
    let above = &shown[..shown.len() - below.len()];
    above.ends_with(body)
        || above.split_last().is_some_and(|(row, rest)| {
            rest.ends_with(body) && (*row == wanted[footer] || !DIALOG_FOOTER.is_match(row))
        })
}

/// The questions Claude Code asks before it continues a session another
/// account started (2.1.346), as a folder of another account resumes it
/// (`folder.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountQuestion {
    /// "This session belongs to another account": Exit Claude Code, Change
    /// login, or Copy to `<account>` and continue (Exit chosen at first).
    Belongs { account: Option<String> },
    /// "Copy this session to `<account>`?": Continue, or Go Back (chosen at
    /// first).
    Copy { account: Option<String> },
}

impl AccountQuestion {
    /// The account the copy goes to, as Claude Code names it (an email).
    pub fn account(&self) -> Option<&str> {
        match self {
            Self::Belongs { account } | Self::Copy { account } => account.as_deref(),
        }
    }
}

/// [`AccountQuestion`] at the bottom of the terminal, if one shows.
pub fn account_question(screen: &str) -> Option<AccountQuestion> {
    if crate::cli::held::shows(screen) {
        return None;
    }
    static BELONGS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)this\s+session\s+belongs\s+to\s+another\s+account").unwrap()
    });
    static COPY_TO: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)copy\s+to\s+(\S+)\s+and\s+continue").unwrap()
    });
    static COPY_THIS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)copy\s+this\s+session\s+to\s+(\S+?)\s*\?").unwrap()
    });
    let dialog = open_dialog(screen)?;
    if let Some(c) = COPY_THIS.captures(&dialog) {
        return Some(AccountQuestion::Copy {
            account: Some(c[1].to_string()),
        });
    }
    if BELONGS.is_match(&dialog) {
        return Some(AccountQuestion::Belongs {
            account: COPY_TO.captures(&dialog).map(|c| c[1].to_string()),
        });
    }
    None
}

/// Whether the terminal shows Claude Code waiting only on its sign-in: its
/// choice of how to sign in at the bottom (a dialog titled "Login" or
/// "Select login method", with its "Select login method:" line, as its
/// `/login` draws it), the account question ([`account_question`]), or, with
/// no dialog open, its prompt right under one of its own sign-in error lines
/// (as Claude Code 2.1.348 leaves a turn its sign-in refused: "⎿  Not logged
/// in · Please run /login", "∷ Please run /login · API Error: 401 …", the
/// prompt reading "Once fixed, resend your message"). A permission dialog
/// never is, nor any other choice that waits on the person, nor an error
/// line work came after.
pub fn sign_in_wait(screen: &str) -> bool {
    static LOGIN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?im)^\s*select\s+login\s+method\b").unwrap()
    });
    // The dialog's own title: what its body says counts for nothing.
    static LOGIN_TITLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(login|select\s+login\s+method\b.*)$").unwrap()
    });
    if permission_dialog(screen).is_some() {
        return false;
    }
    match open_dialog(screen) {
        Some(dialog) => {
            account_question(screen).is_some()
                || (dialog
                    .lines()
                    .next()
                    .is_some_and(|title| LOGIN_TITLE.is_match(title.trim()))
                    && LOGIN.is_match(&dialog))
        }
        None => last_output(screen).is_some_and(crate::cli::accounts::is_claude_codes_sign_in_line),
    }
}

/// Whether the terminal shows a choice that waits on the person other than
/// its sign-in's ([`sign_in_wait`]): a permission dialog, or any other
/// dialog open at the bottom.
pub fn other_choice(screen: &str) -> bool {
    permission_dialog(screen).is_some() || (open_dialog(screen).is_some() && !sign_in_wait(screen))
}

/// Whether the terminal shows Claude Code quiet enough to restart on its
/// sign-in while its daemon lists it idle: waiting only on its sign-in
/// ([`sign_in_wait`]), or at its prompt with no choice of the person's
/// ([`other_choice`]), which a dialog whose footer a hint such as "ctrl+d
/// again to cancel" took still is: the last `❯` on the screen is its
/// prompt's, not a dialog's option (`❯ 1. Yes`, one of two or more
/// numbered lines: one alone is text typed at the prompt), its box closes
/// under it (its frame right under it, or under more lines of a draft when
/// the box's frame is right over it; with no frame, only Claude Code's mode
/// and shortcuts lines follow), and nothing under it reads as a dialog's
/// body (its question, its options whatever mark points at them, a frame
/// besides the prompt box's, or any other line: the account question's
/// "❯ Go Back" over a hint is a dialog). What follows the box's frame is
/// its footer (mode, status line, a hint). Never while it works (work began
/// after its daemon listed it idle): its running spinner over the prompt's
/// box ("✶ Lollygagging…", "✻ Harmonizing… (16m 46s · ↓ 110.0k tokens)",
/// tips under it), or "esc to interrupt" in its footer, which a narrow
/// pane may cut. A transcript line or a draft that quotes those words is
/// neither. None while nothing is drawn (a client attached anew): it
/// cannot say.
pub fn quiet_for_restart(screen: &str) -> Option<bool> {
    // Claude Code's spinner while it works: its glyph first, at the line's
    // start (what Claude Code wrote is indented under its `●`, a code
    // block's "* item…" included), what it does ending in "…", then its
    // clock and counters, if any. A finished turn's line has no "…"
    // ("✻ Sautéed for 0s · done 6:41 PM").
    static SPINNER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[·✢✳✶✻✽*]\s*[^\s(…][^(…]*…(?:\s*\(.*)?$").unwrap()
    });
    // The same spinner indented (another version, a narrow pane), only in
    // its working shape: one of its own glyphs (never "*", a list's or a
    // code block's), and its clock, or "esc to interrupt", right after the
    // "…". A reply's "* step… (5s)" is none.
    static SPINNER_INDENTED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^\s+[·✢✳✶✻✽]\s*[^\s(…][^(…]*…\s*\((?:\d+[smh]\b|esc to interrupt\b)",
        )
        .unwrap()
    });
    static INTERRUPT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\besc to interrupt\b").unwrap());
    // What Claude Code draws right under its prompt with no frame between:
    // its mode and shortcuts lines.
    static IDLE_FOOTER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\bfor shortcuts\b|\bshift\+tab\b|^[⏵⏸]").unwrap()
    });
    static NUMBERED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:[❯›>▸▶]\s*)?\d+\.\s+\S").unwrap());
    static ASK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^do you want\b").unwrap());
    if screen.trim().is_empty() {
        return None;
    }
    // As drawn (its indent kept), and trimmed.
    let drawn: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let lines: Vec<&str> = drawn.iter().map(|l| l.trim()).collect();
    let last_prompt = lines.iter().rposition(|l| l.starts_with('❯'));
    // Its running spinner over the prompt's box, up to the person's message
    // (tips under it, wrapped in a narrow pane), or "esc to interrupt" in
    // the footer under the box.
    let working = last_prompt.is_some_and(|p| {
        let spinner = drawn[..p]
            .iter()
            .rev()
            .filter(|l| !DIALOG_FRAME.is_match(l.trim()))
            .take_while(|l| !l.trim().starts_with('❯'))
            .take(12)
            .any(|l| SPINNER.is_match(l) || SPINNER_INDENTED.is_match(l));
        let below = &lines[p + 1..];
        let footer = match below.iter().position(|l| DIALOG_FRAME.is_match(l)) {
            Some(end) => &below[end + 1..],
            None => below,
        };
        spinner || footer.iter().any(|l| INTERRUPT.is_match(l))
    });
    if working {
        return Some(false);
    }
    if sign_in_wait(screen) {
        return Some(true);
    }
    if other_choice(screen) {
        return Some(false);
    }
    let Some(prompt) = last_prompt else {
        return Some(false);
    };
    let below = &lines[prompt + 1..];
    let numbered = |l: &str| NUMBERED.is_match(l);
    // The prompt's box closes right under its `❯`, or under more lines of
    // a draft (several lines, or one a narrow pane wraps) when its frame is
    // right over the `❯`; with no frame, only its mode and shortcuts lines
    // follow it. A draft's lines are no dialog's: what follows is read from
    // the box's bottom frame on. Unless the `❯` is on a numbered line and
    // another numbered line is in the box: a dialog framed the same way
    // ("❯ 1. Yes", "2. No") cannot be told from such a draft, and holds.
    let framed = prompt > 0 && DIALOG_FRAME.is_match(lines[prompt - 1]);
    let bottom = below.iter().position(|l| DIALOG_FRAME.is_match(l));
    let none: &[&str] = &[];
    let (boxed, inside, after) = match bottom {
        Some(0) => (true, none, below),
        Some(end) if framed => (true, &below[..end], &below[end..]),
        Some(_) => (false, none, below),
        None => (below.iter().all(|l| IDLE_FOOTER.is_match(l)), none, below),
    };
    let on_an_option = numbered(lines[prompt]);
    // The options around it, up to the dialog's frame or rule, and in its
    // box when the `❯` is on one.
    let options = usize::from(on_an_option)
        + if on_an_option {
            inside.iter().filter(|l| numbered(l)).count()
        } else {
            0
        }
        + lines[..prompt]
            .iter()
            .rev()
            .take_while(|l| !DIALOG_FRAME.is_match(l) && !DIALOG_RULE.is_match(l))
            .filter(|l| numbered(l))
            .count()
        + after.iter().filter(|l| numbered(l)).count();
    if on_an_option && options > 1 {
        return Some(false);
    }
    let body = !boxed
        || after.iter().any(|l| ASK.is_match(l) || numbered(l))
        || after.iter().filter(|l| DIALOG_FRAME.is_match(l)).count() > 1;
    Some(!body)
}

/// The last line of output above the prompt's box at the bottom of the
/// terminal (its frame, then its `❯` line, the last `❯` on the screen: a
/// dialog's options under it mean no prompt shows), without the mark
/// Claude Code draws before it (`⎿`, `∷`, `●`, `⏺`, `✻`).
fn last_output(screen: &str) -> Option<&str> {
    let lines: Vec<&str> = screen
        .split('\n')
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let prompt = (0..lines.len())
        .rev()
        .find(|i| lines[*i].trim_start().starts_with('❯'))
        .filter(|i| *i > 0 && DIALOG_FRAME.is_match(lines[*i - 1]))?;
    let line = lines[..prompt - 1].last()?;
    Some(line.trim_start_matches(|c: char| c.is_whitespace() || "⎿∷●⏺✻".contains(c)))
}

/// The option the dialog's `❯` points at, as drawn after it, without its
/// number ("1. Yes" is "Yes"; options laid out on one line end at a wide
/// gap).
pub fn selected_option(dialog: &str) -> Option<String> {
    static NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\d+\.\s+").unwrap());
    let line = dialog.lines().rev().find(|l| l.contains('❯'))?;
    let after = line.split_once('❯')?.1.trim_start();
    let option = after.split("  ").next().unwrap_or(after).trim();
    let option = NUMBER.replace(option, "");
    (!option.is_empty()).then(|| option.to_string())
}

/// The permission dialog Claude Code draws at the bottom of the terminal
/// ("Do you want to proceed?", then "1. Yes" … "No"), as text from its
/// header down: the one it shows when no hook answered, or when it does not
/// take the hook's answer (a tool that asks the person each time, such as
/// claude-artifacts' `read_all_comments`, 2.1.346).
pub fn permission_dialog(screen: &str) -> Option<String> {
    static ASK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^do you want to (proceed|make this edit|create|overwrite|allow|run)\b",
        )
        .unwrap()
    });
    static YES: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(❯\s*)?1\.\s+Yes\b").unwrap());
    static NO: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(❯\s*)?\d\.\s+No\b").unwrap());
    static RULE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*─{20,}").unwrap());
    open_dialog(screen)?;
    let lines: Vec<&str> = screen
        .split('\n')
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let ask = lines.iter().rposition(|l| ASK.is_match(l.trim()))?;
    let options = &lines[ask..];
    if !options.iter().any(|l| YES.is_match(l.trim()))
        || !options.iter().any(|l| NO.is_match(l.trim()))
    {
        return None;
    }
    // Its frame; an indented rule only when none shows.
    let top = lines[..ask]
        .iter()
        .rposition(|l| DIALOG_FRAME.is_match(l))
        .or_else(|| lines[..ask].iter().rposition(|l| RULE.is_match(l)))
        .map(|i| i + 1)
        .unwrap_or_else(|| ask.saturating_sub(20));
    Some(
        lines[top..]
            .iter()
            .map(|l| l.trim())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Whether the permission dialog `dialog` asks about the tool `tool`:
/// Claude Code names an MCP tool by its words ("Read All Comments" for
/// `mcp__claude-artifacts__read_all_comments`), a built-in one by its kind.
pub fn dialog_names_tool(dialog: &str, tool: &str) -> bool {
    let short = tool.rsplit("__").next().unwrap_or(tool);
    // A Write asks "Create file" for a new file, "Overwrite file" for one
    // that is there.
    let words: &[&str] = match short {
        "Write" => &["create", "overwrite", "write"],
        "WebFetch" => &["fetch"],
        "MultiEdit" => &["edit"],
        "NotebookEdit" => &["notebook"],
        other => &[other],
    };
    // An MCP tool's words are in the title: an argument may say another's.
    let title = dialog
        .find("(MCP)")
        .filter(|_| tool.starts_with("mcp__"))
        .map_or(dialog, |end| &dialog[..end]);
    let shown = letters(title);
    words
        .iter()
        .map(|w| letters(w))
        .any(|w| !w.is_empty() && shown.contains(&w))
}

/// Whether the permission dialog `dialog` may ask about the call of `tool`
/// with `input`: it names the tool ([`dialog_names_tool`]), or it shows this
/// very call ([`dialog_shows_call`]), and it is not surely another's
/// ([`dialog_is_anothers`]).
pub fn dialog_asks(dialog: &str, tool: &str, input: &Value) -> bool {
    (dialog_names_tool(dialog, tool) || dialog_shows_call(dialog, tool, input))
        && !dialog_is_anothers(dialog, tool, input)
}

/// Whether `dialog` shows the call of `tool` with `input`, all of it: a Bash
/// command, or an MCP call ([`shows_mcp_call`]). Another tool's dialog does
/// not show enough to tell it.
pub fn dialog_shows_call(dialog: &str, tool: &str, input: &Value) -> bool {
    if tool != "Bash" {
        return shows_mcp_call(dialog, tool, input);
    }
    let (Some(shown), Some(command)) = (shown_command(dialog), input["command"].as_str()) else {
        return false;
    };
    !command.trim().is_empty() && solid(&shown) == solid(command)
}

/// How the line begins that Claude Code (2.1.358) draws under the path of a file
/// behind a link: inside its working folder, outside of it, or not known where.
const LINK_NOTES: [&str; 3] = [
    "Symlink target:",
    "This will modify",
    "Could not check where this path leads",
];

/// Whether the permission dialog `dialog` surely asks about another call than
/// that of `tool` with `input`: one of another kind, or one that shows
/// another command, file or address. Claude Code asks for several calls at
/// once (its sub-agents') and shows one dialog at a time, so a dialog that
/// names a tool is not always about the call that waits. In doubt, false.
pub fn dialog_is_anothers(dialog: &str, tool: &str, input: &Value) -> bool {
    let Some(asked) = Kind::of_tool(tool) else {
        return false;
    };
    let mut lines = dialog.lines();
    let Some(shown) = Kind::of_header(lines.next().unwrap_or_default()) else {
        return false;
    };
    // What the terminal may draw otherwise (a space, a character with no
    // width) tells no two calls apart.
    let told = |key: &str| input[key].as_str().map(ascii).unwrap_or_default();
    // Something the terminal left out ("[+40 chars] …/src/a.ts").
    let cut = |text: &str, key: &str| {
        let dots = |s: &str| s.matches('…').count();
        dots(text) > dots(input[key].as_str().unwrap_or_default())
    };
    if shown != asked {
        // Claude Code draws a `sed -i` as the edit it makes.
        return !(asked == Kind::Bash && shown == Kind::File && told("command").contains("sed"));
    }
    match asked {
        Kind::Bash => {
            let command = told("command");
            // An escape sequence is not drawn as it is written.
            let plain = |c: char| !c.is_control() || c.is_whitespace();
            !command.is_empty()
                && input["command"]
                    .as_str()
                    .is_some_and(|c| c.chars().all(plain))
                && shown_command(dialog)
                    .is_some_and(|shown| !cut(&shown, "command") && ascii(&shown) != command)
        }
        Kind::File => {
            let path = told("file_path").replace('\\', "/");
            // Under the path of a file behind a link stands where it is.
            let about_link = |l: &str| LINK_NOTES.iter().any(|n| l.trim_start().starts_with(n));
            let title: String = lines
                .take_while(|l| !is_dashes(l) && !about_link(l))
                .collect();
            // From the folder Claude Code works in, or from the home folder.
            let drawn = ascii(&title).replace('\\', "/");
            let from = drawn.trim_start_matches("../").trim_start_matches("~/");
            let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_string();
            let same = if ["/../", "/./", "//"].iter().any(|dots| path.contains(dots)) {
                name(&path) == name(from)
            } else {
                path == from || path.ends_with(&format!("/{from}"))
            };
            !name(&path).is_empty() && !name(from).is_empty() && !cut(&title, "file_path") && !same
        }
        Kind::Fetch => {
            let url = told("url");
            let drawn = ascii(
                dialog
                    .split('╌')
                    .find(|part| part.contains("url:"))
                    .unwrap_or(""),
            );
            let its = format!("url:{url}");
            !url.is_empty()
                && !cut(dialog, "url")
                && !drawn.is_empty()
                && !drawn.ends_with(&its)
                && !drawn.contains(&format!("{its}prompt:"))
        }
        // Its title, its server's name and its arguments are the server's to
        // word: not known by this ([`shows_mcp_call`]) is not another's.
        Kind::Mcp => false,
    }
}

/// What a permission dialog is about, as its first line says (2.1.358).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bash,
    File,
    Fetch,
    Mcp,
}

impl Kind {
    /// The kind `line`, a dialog's first, names: "Bash command", or "Bash
    /// command · from the general-purpose agent".
    fn of_header(line: &str) -> Option<Self> {
        match line.split(" · ").next().unwrap_or(line).trim() {
            "Bash command" => Some(Self::Bash),
            "Edit file" | "Create file" | "Overwrite file" => Some(Self::File),
            "Fetch" => Some(Self::Fetch),
            "Tool use" => Some(Self::Mcp),
            _ => None,
        }
    }

    fn of_tool(tool: &str) -> Option<Self> {
        match tool {
            "Bash" => Some(Self::Bash),
            "Edit" | "MultiEdit" | "Write" => Some(Self::File),
            "WebFetch" => Some(Self::Fetch),
            _ => tool.starts_with("mcp__").then_some(Self::Mcp),
        }
    }
}

/// The command a "Bash command" dialog shows, whole: between two `╌` rules,
/// as it is when it takes one row, else each row after a `│`. None when the
/// dialog is not all there (a command longer than the screen).
fn shown_command(dialog: &str) -> Option<String> {
    let lines: Vec<&str> = dialog.lines().map(str::trim).collect();
    (Kind::of_header(lines.first()?) == Some(Kind::Bash)).then_some(())?;
    let mut parts = lines.split(|l| is_dashes(l));
    let (_, body, rest) = (parts.next()?, parts.next()?, parts.next()?);
    // A rule more is one the command itself draws.
    if parts.next().is_some() || rest.is_empty() {
        return None;
    }
    let rows: Option<Vec<&str>> = body.iter().map(|l| l.strip_prefix('│')).collect();
    Some(rows.unwrap_or_else(|| body.to_vec()).join("\n"))
}

/// Whether `line` is a `╌` rule, which parts what a dialog is about from its
/// title and its question.
fn is_dashes(line: &str) -> bool {
    line.chars().count() >= 8 && line.chars().all(|c| c == '╌')
}

/// `s` without its spaces and line breaks: the terminal wraps.
fn solid(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The ASCII characters of `s` that show.
fn ascii(s: &str) -> String {
    s.chars().filter(char::is_ascii_graphic).collect()
}

/// Whether `dialog` shows the MCP call of `tool` with `input`: the same
/// server and the same arguments, all of them, whole, and no other. Which of
/// the server's tools it is does not show for certain: Claude Code writes
/// the title the server gives one ("Claude Artifacts — Read this artifact"
/// for `mcp__claude-artifacts__read_shared_artifact`, 2.1.356), so two tools
/// called with the same arguments read the same here (`permit.rs` minds
/// it). Arguments are drawn between two `╌` rules, one `key: value` each (no
/// rules without any); a text of several lines, or a long one, is drawn as
/// it is under its key, each row after a `│`. One with a list or an object
/// is never known.
fn shows_mcp_call(dialog: &str, tool: &str, input: &Value) -> bool {
    static KEY: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^([\w$][\w.$-]*):(?:\s|$)").unwrap());
    let server = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .map(|(server, _)| letters(server));
    let (Some(server), Some(args)) = (server, input.as_object()) else {
        return false;
    };
    let lines: Vec<&str> = dialog.lines().map(str::trim).collect();
    let parts: Vec<&[&str]> = lines.split(|l| is_dashes(l)).collect();
    let named = parts[0]
        .iter()
        .find(|l| l.contains("(MCP)"))
        .and_then(|l| l.split_once(" — "))
        .is_some_and(|(name, _)| !server.is_empty() && letters(name) == server);
    if !named {
        return false;
    }
    let body = match parts.len() {
        1 => return args.is_empty(),
        2 => return false,
        _ => parts[1],
    };
    // Each argument as drawn: beside its key, and the rows under it. A row
    // that starts as a key does is one of the text above it, unless it is an
    // argument of this call not seen yet.
    let mut shown: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in body {
        let key = KEY.captures(line).map(|c| c.get(1).unwrap().as_str());
        match key.filter(|k| args.contains_key(*k) && shown.iter().all(|(seen, _)| seen != k)) {
            Some(key) => shown.push((key, vec![&line[key.len() + 1..]])),
            None => match shown.last_mut() {
                Some((_, rows)) => rows.push(line),
                None => return false,
            },
        }
    }
    shown.len() == args.len()
        && shown
            .iter()
            .all(|(key, rows)| shows_value(rows, &args[*key]))
}

/// Whether `rows` (beside a key, then under it) show `value`, the spaces and
/// the line breaks aside: the terminal wraps.
fn shows_value(rows: &[&str], value: &Value) -> bool {
    match value {
        Value::String(text) if rows[0].trim().is_empty() => {
            let drawn: Option<String> = rows[1..]
                .iter()
                .map(|r| r.strip_prefix('│').map(solid))
                .collect();
            rows.len() > 1 && drawn == Some(solid(text))
        }
        Value::String(text) => {
            let drawn = solid(&rows.concat());
            // Over several rows, a quote inside may end it: another argument
            // can follow then.
            let plain = rows.len() == 1 || !text.contains('"');
            drawn == solid(&value.to_string()) || (plain && drawn == format!("\"{}\"", solid(text)))
        }
        Value::Number(_) | Value::Bool(_) | Value::Null => {
            let value = value.to_string();
            solid(&rows.concat()) == value
        }
        Value::Array(_) | Value::Object(_) => false,
    }
}

/// The letters and digits of `s`, in lower case.
fn letters(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A dialog as compared with another: every line trimmed, an option row
/// without its selection marker, so the same dialog with another option
/// selected reads the same, and another dialog (another command, another
/// file, `draft  final.txt` for `draft final.txt`) does not.
pub fn dialog_identity(dialog: &str) -> String {
    identity_lines(dialog).join("\n")
}

/// The lines of [`dialog_identity`]. A line's leading `●` (`⏺`) goes too:
/// Claude Code blinks the one of "● Calling …" while a dialog waits, and a
/// dialog with no frame is read with the lines above it.
fn identity_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .map(|l| l.strip_prefix(['●', '⏺', '❯']).map_or(l, str::trim_start))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Claude Code waits at its prompt: no work, no dialog. What stands in the
/// prompt is the person's, and says nothing of either.
pub fn idle_screen(screen: &str) -> bool {
    static BUSY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)esc to interrupt|esc to cancel|Esc to|Do you want|Enter to (confirm|select)",
        )
        .unwrap()
    });
    static MENU: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"❯ \d+\.").unwrap());
    let mut rows: Vec<&str> = screen.lines().collect();
    let prompt = prompt_rows(&rows);
    let shown = prompt.is_some() || screen.contains('❯');
    rows.drain(prompt.unwrap_or_default());
    let around = rows.join("\n");
    shown && !BUSY.is_match(&around) && !MENU.is_match(&around)
}

/// The screen a command opened, as text, or None when none shows: Claude
/// Code draws it under a `▔` rule and ends it with a footer such as
/// "↑/↓ to navigate · esc to close".
pub fn screen_of(capture: &str) -> Option<String> {
    static FOOTER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\besc to (close|cancel|go back)\b").unwrap()
    });
    static RULE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*▔{8,}\s*$").unwrap());
    // Another session's words are no screen of Claude Code's, and a permission
    // is the person's to give: one that is open, not quoted above a screen.
    if crate::cli::held::shows(capture)
        || open_dialog(capture).is_some_and(|dialog| permission_dialog(&dialog).is_some())
    {
        return None;
    }
    let lines: Vec<&str> = capture.split('\n').map(|l| l.trim_end()).collect();
    let mut end = lines.len() as isize - 1;
    while end >= 0 && lines[end as usize].trim().is_empty() {
        end -= 1;
    }
    if end < 0 {
        return None;
    }
    let mut footer: Option<usize> = None;
    let lowest = (end - 3).max(0);
    let mut i = end;
    while i >= lowest {
        if FOOTER.is_match(lines[i as usize]) {
            footer = Some(i as usize);
            break;
        }
        i -= 1;
    }
    let footer = footer?;
    let mut top: isize = (footer as isize - 31).max(-1);
    for i in (0..footer).rev() {
        if RULE.is_match(lines[i]) {
            top = i as isize;
            break;
        }
    }
    let mut body: Vec<&str> = lines[(top + 1) as usize..footer].to_vec();
    while body.first().is_some_and(|l| l.trim().is_empty()) {
        body.remove(0);
    }
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body.pop();
    }
    if body.is_empty() {
        return None;
    }
    let indent = body
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    Some(
        body.iter()
            .map(|l| {
                if l.len() >= indent {
                    &l[indent..]
                } else {
                    l.trim_start()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A permission's dialog as Claude Code 2.1.358 drew it, while words stand
    /// in the prompt and once they went.
    fn over_the_prompt() -> Vec<(&'static str, vt100::Parser)> {
        include_str!("../../tests/fixtures/permission/claude-2.1.358-over-the-prompt.txt")
            .split("=== ")
            .skip(1)
            .map(|screen| screen.split_once('\n').unwrap())
            .map(|(name, screen)| (name, drawn_as(screen.trim_end())))
            .collect()
    }

    fn drawn_as(screen: &str) -> vt100::Parser {
        let mut parser = vt100::Parser::new(ROWS, COLS, 0);
        parser.process(screen.replace('\n', "\r\n").as_bytes());
        parser
    }

    // Prevents: an Enter that chooses in a dialog; or a message never sent,
    // because it quotes one or stands under one.
    #[test]
    fn a_dialog_has_the_keys_unless_words_stand_in_the_prompt() {
        let has_keys = |screen: &str| dialog_has_keys(drawn_as(screen).screen());
        let drawn: Vec<(&str, bool)> = over_the_prompt()
            .iter()
            .map(|(name, screen)| (*name, dialog_has_keys(screen.screen())))
            .collect();
        let wanted = [
            ("a draft", false),
            ("in a moment", true),
            ("the keys", true),
            ("a hint", true),
        ];
        assert_eq!(drawn, wanted);
        let rule = "─".repeat(200);
        for (words, foot) in [
            ("", "? for shortcuts"),
            ("what does esc to cancel do", "? for shortcuts"),
            ("Do you want to proceed?\n  1. Yes", "esc to cancel"),
            ("You can answer in a moment", "? for shortcuts"),
        ] {
            let said = "● It says:\n\n  You can answer in a moment\n";
            let screen = format!("{said}\n{rule}\n❯ {words}\n{rule}\n  {foot}");
            assert!(!has_keys(&screen), "{words}");
        }
    }

    // Prevents: a path taken for a command, or a command for text.
    #[test]
    fn the_arguments_of_a_command_begin_behind_its_name() {
        for (text, arguments) in [
            ("/run", Some("")),
            ("/run one two", Some("one two")),
            ("  /plugin:run\n\none", Some("\none")),
            ("/run\u{3000}é", Some("é")),
            ("/", None),
            ("/1 a", None),
            ("//run a", None),
            ("/var/log/x.log is full", None),
            ("see /run", None),
            ("!/run", None),
        ] {
            assert_eq!(
                arguments_at(text).map(|at| &text[at..]),
                arguments,
                "{text:?}"
            );
        }
    }

    // Prevents: a text carried where nobody looks (a selector after a kanji,
    // a joiner between two Latin letters, a flag of no country) shown as
    // nothing; or an emoji, a flag or a Persian word called suspicious.
    #[test]
    fn only_what_writing_needs_goes_unmarked() {
        let whole = [
            "👩\u{200d}🚀 👩🏽\u{200d}🚀 ❤\u{fe0f}\u{200d}🔥 ☂\u{fe0e} 1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3}",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f} 🏴\u{200d}☠\u{fe0f}",
            "می\u{200c}خواهم क्\u{200d}ष ශ්\u{200d}රී",
            "a\u{a0}b\u{3000}c\u{2800}d «e» ñ e\u{301}",
        ];
        for text in whole {
            assert_eq!(marked(text), (text.to_string(), 0));
        }
        for (text, shown, count) in [
            ("a\u{200d}b", "a⟦1 hidden character⟧b", 1),
            ("a\u{200c}b", "a⟦1 hidden character⟧b", 1),
            ("👩\u{200d} x", "👩⟦1 hidden character⟧ x", 1),
            ("می\u{200c} خ", "می⟦1 hidden character⟧ خ", 1),
            ("می\u{200c}ok", "می⟦1 hidden character⟧ok", 1),
            ("❤\u{fe0f}\u{fe0f}", "❤\u{fe0f}⟦1 hidden character⟧", 1),
            (
                "❤\u{fe0f}\u{e0061}\u{e0062} x",
                "❤\u{fe0f}⟦2 hidden characters⟧ x",
                2,
            ),
            ("👩\u{200d}\u{200d}🚀", "👩⟦2 hidden characters⟧🚀", 2),
            ("1\u{fe0f}", "1⟦1 hidden character⟧", 1),
            // No flag of the three, one with more after it, and one with no
            // end.
            (
                "🏴\u{e0075}\u{e0073}\u{e007f}",
                "🏴⟦3 hidden characters⟧",
                3,
            ),
            (
                "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}\u{e0061}",
                "🏴⟦7 hidden characters⟧",
                7,
            ),
            (
                "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}",
                "🏴⟦5 hidden characters⟧",
                5,
            ),
            ("葛\u{e0100}城", "葛⟦1 hidden character⟧城", 1),
            ("ไทย\u{200b}ไทย", "ไทย⟦1 hidden character⟧ไทย", 1),
            (
                "אב\u{200f}! \u{202e}cba\u{202c}",
                "אב⟦1 hidden character⟧! ⟦1 hidden character⟧cba⟦1 hidden character⟧",
                3,
            ),
            (
                "\u{feff}a\r\nb\rc\u{85}d\u{2028}e\tf",
                "⟦1 hidden character⟧a\nb⟦1 hidden character⟧c⟦1 hidden character⟧d\ne f",
                3,
            ),
            ("\u{0}\u{7}\u{1b}", "⟦3 hidden characters⟧", 3),
        ] {
            assert_eq!(marked(text), (shown.to_string(), count), "{text:?}");
        }
        assert_eq!(marked(""), (String::new(), 0));
    }

    // Prevents: an answer for an overwrite of `draft  final.txt` given to
    // one of `draft final.txt` (spaces folded), while another selected
    // option still reads as the same dialog (PR #2225 review).
    #[test]
    fn a_dialogs_identity_keeps_its_spaces_but_not_its_selection() {
        let dialog = |name: &str, selected: usize| {
            let row = |n: usize, text: &str| {
                if n == selected {
                    format!("❯ {n}. {text}")
                } else {
                    format!("{n}. {text}")
                }
            };
            format!(
                "Overwrite file\n{name}\nDo you want to overwrite {name}?\n{}\n{}",
                row(1, "Yes"),
                row(2, "No")
            )
        };
        assert_eq!(
            dialog_identity(&dialog("draft  final.txt", 1)),
            dialog_identity(&dialog("draft  final.txt", 2))
        );
        assert_ne!(
            dialog_identity(&dialog("draft  final.txt", 1)),
            dialog_identity(&dialog("draft final.txt", 1))
        );
    }

    #[test]
    fn a_command_screen_is_cut_out_of_the_terminal() {
        let capture = "older output\n▔▔▔▔▔▔▔▔▔▔▔▔\n\n  Status   Config\n\n  Version: 2.1.346\n  Model: Opus\n\n  ↑/↓ to navigate · esc to close\n\n";
        assert_eq!(
            screen_of(capture).as_deref(),
            Some("Status   Config\n\nVersion: 2.1.346\nModel: Opus")
        );
        assert_eq!(screen_of("❯ hello\n? for shortcuts"), None);
        // Under an answer that quotes a permission dialog.
        let quoted = "● Do you want to proceed?\n  Do you want to proceed?\n  ❯ 1. Yes\n    2. No\n▔▔▔▔▔▔▔▔▔▔▔▔\n  Select model\n  Opus\n\n  Enter to confirm · Esc to cancel";
        assert_eq!(screen_of(quoted).as_deref(), Some("Select model\nOpus"));
    }

    // Prevents: a pasted text that ends its own paste, whose rest is typed as
    // keys, by a marker put together again once the one inside it is taken out.
    #[test]
    fn a_pasted_text_never_ends_its_own_paste() {
        for text in [
            "fix\u{1b}[201~\r!touch pwned\r",
            "fix\u{1b}[20\u{1b}[201~1~\r!touch pwned\r",
            "fix\u{1b}\u{1b}[201~[201~\r!touch pwned\r",
            "fix\u{9b}201~\r!touch pwned\r",
        ] {
            let typed = typed_text(text);
            assert!(!typed.contains(['\u{1b}', '\u{9b}']), "{typed:?}");
        }
        assert_eq!(typed_text("a\u{0}b\u{7}\u{7f}\u{84}\tc\r\nd"), "ab\tc\r\nd");
    }

    // Prevents: words that stick together where a line ended, as in a text
    // copied from Word, whose line ends inside a paragraph are U+000B.
    #[test]
    fn every_end_of_a_line_is_typed_as_one() {
        for end in ['\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
            assert_eq!(typed_text(&format!("one{end}two")), "one\ntwo", "{end:?}");
        }
    }

    // Prevents: a turn that never begins, because Claude Code took an unseen
    // character out of the prompt and waits for a second Enter.
    #[test]
    fn what_nobody_sees_is_not_typed() {
        for (text, typed) in [
            // A phone number as a phone's contacts copy it.
            (
                "Call \u{202a}+55 11 5555-0100\u{202c} today",
                "Call +55 11 5555-0100 today",
            ),
            ("see \u{2068}Mira\u{2069} now", "see Mira now"),
            ("\u{feff}Hello\u{200b} world", "Hello world"),
            ("Do\u{ad}nau 10\u{2060}km", "Donau 10km"),
            ("a\u{200d}b auf\u{200c}lage shop\u{fe0f}", "ab auflage shop"),
            ("Hi\u{e0061}\u{e0062} there\u{3164}\u{ffa0}", "Hi there"),
            ("a\u{61c}b\u{1bca0}c\u{1d173}d", "abcd"),
            // Beside what it doesn't shape.
            ("Shipped 🎉\u{200b} by Mira", "Shipped 🎉 by Mira"),
            ("🎉\u{200d} café\u{200d} да\u{200c}м", "🎉 café дам"),
            ("a\u{200d}👩 🇧🇷\u{200d}🎉 ـ\u{200d}م", "a👩 🇧🇷🎉 ـم"),
            (
                "🎉\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
                "🎉",
            ),
            ("ok —\u{200f} 日本\u{200b}語 é\u{fe0f}", "ok — 日本語 é"),
            ("ש\u{34f}ל\u{200f}ש \u{1100}\u{1160}", "שלש \u{1100}"),
            ("ok ✓\u{fe0f} a →\u{fe0f} b 1\u{fe0f}", "ok ✓ a → b 1"),
            ("ใช้\u{200b}GitHub ก\u{200b} ข", "ใช้GitHub ก ข"),
            ("می \u{200c}خواهم a\u{200d}م", "می خواهم aم"),
            // Twice, where once does.
            (
                "م\u{200c}\u{200c}ن ❤\u{fe0f}\u{fe0f}\u{200d}\u{200d}🔥",
                "م\u{200c}ن ❤\u{fe0f}\u{200d}🔥",
            ),
            ("م\u{200d}\u{200c}ن", "م\u{200d}ن"),
            // Flags it leaves as a black one: Texas, Northern Ireland.
            ("a\u{17b4}b x\u{180b}y 🏴\u{e0067}\u{e007f}", "ab xy 🏴"),
            (
                "🏴\u{e0075}\u{e0073}\u{e0074}\u{e0078}\u{e007f} 🏴\u{e0067}\u{e0062}\u{e006e}\u{e0069}\u{e0072}\u{e007f}",
                "🏴 🏴",
            ),
            (
                "Mira\u{fff9}shop\u{fffb} \u{13000}\u{13430}\u{13000}",
                "Mirashop \u{13000}\u{13000}",
            ),
            // A command shows as one, to Claude Code and to who looks for it.
            ("\u{200b}/cost now", "/cost now"),
            ("/co\u{ad}st now", "/cost now"),
            ("\u{200b}\u{2060}", ""),
        ] {
            assert_eq!(typed_text(text), typed, "{text:?}");
        }
    }

    // Prevents: an emoji taken apart, or a word that reads as another.
    #[test]
    fn what_shapes_an_emoji_or_a_word_is_typed() {
        for text in [
            "👩‍🚀 👨‍👩‍👧 ❤️‍🔥 ✍🏽 1️⃣ #️⃣ ©️ 🏴‍☠️ ☎\u{fe0e}",
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f} won",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f} 🏴\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
            "می\u{200c}خواهم PDF\u{200c}ها را ببینم ه\u{200d} م",
            "क\u{94d}\u{200d}ष क\u{94d}\u{200c}ष",
            "ශ්\u{200d}\u{dbb}ී",
            "abc \u{200f}שלום\u{200f} 5\u{200f}שח",
            "ᠪ\u{180b}ᠠ ᠨ\u{180e}ᠠ",
            "ก\u{200b}ข ក\u{200b}ខ",
            "ក\u{17b4} ក\u{17b5}ខ",
            "olá, ação — “ok” … \u{a0}日本",
        ] {
            assert_eq!(typed_text(text), text);
        }
    }

    // Prevents: a message that closes the person's Claude Code.
    #[test]
    fn a_word_that_closes_claude_code_is_typed_as_a_sentence() {
        for word in CLOSING_WORDS {
            let said = |text: &str| typed_text(text).trim_end().to_string();
            assert_eq!(said(word), format!("{word}."));
            assert_eq!(said(&format!(" {word}\u{200b}\n")), format!(" {word}."));
        }
        for text in ["exit now", "Exit", "please quit", "exit.", "/exit now", "q"] {
            assert_eq!(typed_text(text), text);
        }
    }

    // Prevents: a message that Claude Code obeys, or answers itself, though
    // nobody wrote a command: only a `!` that was the first character runs
    // in the shell. And a `!` alone, which is never sent: its turn doesn't
    // end, and the next message runs in the shell.
    #[test]
    fn what_only_looks_like_a_command_is_typed_as_text() {
        for (text, typed) in [
            ("!ls", "!ls"),
            ("\u{200b}!ls", " !ls"),
            ("\u{7}\u{202a}!ls", " !ls"),
            ("!", " !"),
            ("! \n\u{200b}", " ! \n"),
            ("!!", "!!"),
            ("/", " /"),
            ("/ or \\ here", " / or \\ here"),
            ("//todo", " //todo"),
            ("/cost now", "/cost now"),
        ] {
            assert_eq!(typed_text(text), typed, "{text:?}");
        }
    }

    // Prevents: a message that stays in the field, with a line more or with
    // an emoji or a file picked in it, and one that runs another command
    // than the one written (`/ex` closed Claude Code).
    #[test]
    fn the_end_of_a_message_lets_the_enter_send_it() {
        for text in [
            "see dir\\",
            "nice :tada",
            "(nice :tada",
            "one\n:tada",
            "in @./sr",
            "in @/usr/li",
            "in @\"./sr",
        ] {
            assert_eq!(typed_text(text), format!("{text} "));
            assert_eq!(typed_text(&format!("{text}\u{200b}")), format!("{text} "));
        }
        for (text, typed) in [
            ("/ex", "/ex\n"),
            ("/hel ", "/hel\n"),
            ("\u{200b}/cost", "/cost\n"),
            ("/review @./sr", "/review @./sr "),
        ] {
            assert_eq!(typed_text(text), typed);
        }
        for text in [
            "a\\ b",
            "at 10:30 we",
            "in @./src and",
            "nice :tada\n",
            "ok",
        ] {
            assert_eq!(typed_text(text), text);
        }
    }

    #[test]
    fn typing_a_text_again_changes_nothing() {
        let parts = [
            "a",
            "é",
            "日",
            "👩",
            "🏴",
            " ",
            "\n",
            "\t",
            "/",
            "!",
            "1",
            ":",
            "@",
            "\\",
            "\u{20e3}",
            "\u{200b}",
            "\u{200c}",
            "\u{200d}",
            "\u{fe0f}",
            "\u{202a}",
            "\u{2060}",
            "\u{e0067}",
            "\u{e007f}",
            "\u{1b}",
            "[201~",
            "\u{ad}",
            "\u{b}",
            "ก",
            "ک",
            "exit",
            ":q",
        ];
        let mut seed = 20_261_222u64;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..8 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                text.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            let typed = typed_text(&text);
            assert_eq!(typed_text(&typed), typed, "{text:?}");
        }
    }

    #[test]
    fn a_numbered_option_pointed_at_is_no_prompt() {
        assert!(points_at_option(
            "Run it?\n ❯ 1. Yes\n   2. No\n ctrl+d again"
        ));
        // One above, chosen before, and the prompt under it.
        assert!(!points_at_option(
            "❯ 1. fix it\n● Done\n❯ \n ? for shortcuts"
        ));
        assert!(!points_at_option("nothing"));
    }

    #[test]
    fn idle_means_the_prompt_and_no_dialog() {
        assert!(idle_screen("──\n❯ \n──\n⏵⏵ auto mode on"));
        assert!(!idle_screen("✻ Thinking… (esc to interrupt)\n❯ "));
        assert!(!idle_screen("Do you want to proceed?\n❯ 1. Yes\n  2. No"));
    }

    // Prevents: a turn that never ends, for what the person's own words in the
    // prompt read like; or one that ends while a permission waits over them.
    #[test]
    fn words_in_the_prompt_are_no_dialog() {
        let rule = "─".repeat(200);
        let prompt = |said: &str, draft: &str| {
            let screen = format!("● {said}\n\n{rule}\n{draft}\n{rule}\n  ? for shortcuts");
            screen_text(drawn_as(&screen).screen())
        };
        for draft in [
            "❯ Do you want coffee?",
            "❯ 1. tea\n\n  2. press Esc to cancel",
            "! echo Do you want coffee",
        ] {
            assert!(idle_screen(&prompt("Done.", draft)), "{draft}");
            assert!(!idle_screen(&prompt("Working… (esc to interrupt)", draft)));
        }
        for (name, screen) in over_the_prompt() {
            let screen = screen_text(screen.screen());
            assert!(!idle_screen(&screen), "{name}");
            let theirs = screen.replace("and look at the logs too", "Do you want coffee?");
            assert!(!idle_screen(&theirs), "{name}");
        }
    }

    // Prevents: a message sent while Claude Code works typed into a dialog,
    // whose Enter would choose an option for the person.
    #[test]
    fn a_dialog_or_a_screen_takes_no_typing() {
        assert!(shows_dialog("Do you want to proceed?\n❯ 1. Yes\n  2. No"));
        assert!(shows_dialog("Select model\n❯ 1. Opus\n  Enter to confirm"));
        assert!(shows_dialog(
            "▔▔▔▔▔▔▔▔▔▔▔▔\n  Status\n  Model: Opus\n  esc to close\n"
        ));
        assert!(!shows_dialog(
            "⏺ Reading 3 files…\n✻ Working… (esc to interrupt)\n❯ "
        ));
    }

    /// Claude Code 2.1.346 resuming, in sergio's folder, a session another
    /// account started, after a message was typed (as drawn on the VPS).
    const BELONGS: &str = "⏺ Done.\n\n❯ Quero que recarregue a skill\n▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔\n This session belongs to another account\n\n Started as    another account\n Logged in as  sergio@filho.org\n\n ❯ Exit Claude Code\n   Change login\n   Copy to sergio@filho.org and continue\n\n enter to confirm · esc to exit\n";
    const COPY: &str = "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔\n Copy this session to sergio@filho.org?\n Continuing this conversation in a new account shares its history, including the files that Claude read, with that account.\n\n   Continue\n ❯ Go Back\n\n enter to confirm · esc to cancel\n";

    /// A screen as Claude Code 2.1.348 drew it in a 160-column terminal:
    /// `{frame}`, `{rule}` and `{dashes}` are its full-width lines.
    pub(crate) fn drawn(screen: &str) -> String {
        screen
            .replace("{frame}", &"─".repeat(160))
            .replace("{rule}", &"▔".repeat(160))
            .replace("{dashes}", &"╌".repeat(160))
    }

    /// The bottom of a session whose turn Claude Code 2.1.348 refused for
    /// want of a sign-in (its folder's credentials emptied), as captured
    /// live (`claude attach`, 2026-12-16): its daemon listed it idle.
    pub(crate) const REFUSED_NOT_LOGGED_IN: &str = "❯ Say ok once more\n  ⎿  Not logged in · Please run /login\n\n{frame}\n❯ Once fixed, resend your message\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";

    /// The same for a turn the API refused with a 401 after a tool ran.
    pub(crate) const REFUSED_401: &str = "❯ Read the notes again\n\n  Read 1 file\n\n∷ Please run /login · API Error: 401 Invalid bearer token\n\n{frame}\n❯ Once fixed, resend your message\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";

    /// Claude Code 2.1.348's `/login`, captured live: its daemon listed it
    /// `waiting`, `waitingFor: "dialog open"`.
    pub(crate) const LOGIN: &str = "● ok\n\n{rule}\n  Login\n\n  Claude Code can be used with your Claude subscription or billed based on API usage through your Console account.\n\n  Select login method:\n\n  ❯ 1. Claude account with subscription · Individual, Team, or Enterprise\n    2. Anthropic Console account · API usage billing\n    3. 3rd-party platform · Bedrock, Microsoft Foundry, Google Vertex AI\n\n  esc to cancel";

    /// Claude Code 2.1.348 asking about a Bash command, captured live (its
    /// folder written as /home/dev/app): its daemon listed it `waiting`,
    /// `waitingFor: "permission prompt"`.
    pub(crate) const PERMISSION: &str = "❯ Write the probe file\n\n● Running 1 shell command…\n  ⎿  $ echo probe > /home/dev/app/probe.txt\n\n{frame}\n Bash command\n Write the probe file\n\n{dashes}\n echo probe > /home/dev/app/probe.txt\n{dashes}\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and always allow access to /home/dev/app from this project\n   3. Yes, and switch to auto mode · auto mode handles these prompts for you\n   4. No\n\n tab to amend · esc to cancel\n{frame} ok ─";

    /// Claude Code at work, as the tmux worker's fixture keeps it: its
    /// spinner's clock and counters, a tip under it, and "esc to interrupt"
    /// only in the footer under the prompt's box.
    const WORKING: &str = "● I'll read the configuration first.\n\n● Read(src/config.rs)\n  ⎿  Read 123 lines\n\n✻ Harmonizing… (16m 46s · ↓ 110.0k tokens · thought for 4s)\n  ⎿  Tip: Use /btw to ask a quick side question without interrupting Claude's current work\n\n{frame}\n❯ \n{frame}\n  ⏵⏵ bypass permissions on (shift+tab to cycle) · esc to interrupt · ← for agents · ↓ to manage\n  ● main\n  ◯ fork  Checking the parser";

    /// Claude Code 2.1.348 at work 8 seconds into a turn, captured live: no
    /// clock yet on its spinner.
    const WORKING_EARLY: &str = "❯ Read the notes please\n✶ Lollygagging…\n{frame}\n❯ \n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt";

    /// A draft of two lines in Claude Code 2.1.348's prompt box under its
    /// refusal of the sign-in, captured live.
    const DRAFT_TWO_LINES: &str = "  Thought for 1s, read 1 file\n∷ Please run /login · API Error: 401 Invalid bearer token\n{frame}\n❯ First line of the draft\n  second line of the draft\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";

    /// A draft a pane 40 columns wide wraps, captured live (what Claude
    /// Code drew over the box included).
    const DRAFT_WRAPPED: &str = "∷ Please run /login · API Error:\n  401 Invalid bearer token\n          ctrl+y to paste deleted text\n{frame}\n❯ First line of the draftRead the\n  notes in the docs folder and tell me\n  what they say\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";

    /// Claude Code 2.1.348's idle prompt under a reply with a list (drawn
    /// with "-") and a code block whose line starts with "* " and ends in
    /// "…", indented under the reply, captured live.
    const REPLY_WITH_CODE: &str = "❯ Plan it\n● Here is the plan:\n  - Read the notes first…\n  - Then fix the login page…\n  - A dash item…\n  * inside code…\n✻ Sautéed for 0s · done 7:25 PM\n                                                                                                    ◐ medium · /effort\n{frame}\n❯ \n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";

    /// Claude Code 2.1.348's refusal of the sign-in after a thought and a
    /// tool call (a Read), captured live: the thought is drawn with no
    /// spinner glyph.
    const REFUSED_AFTER_THINKING: &str = "❯ Read the notes\n  Thought for 1s, read 1 file\n∷ Please run /login · API Error: 401 Invalid bearer token\n{frame}\n❯ Once fixed, resend your message\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";

    /// Claude Code 2.1.348 at work in a pane 40 columns wide, captured
    /// live: the tip under its spinner takes three lines.
    const WORKING_NARROW: &str = "❯ Read the notes please\n✢ Lollygagging… (56s)\n  ⎿  Tip: Use /btw to ask a side\n     question without interrupting\n     Claude\n{frame}\n❯ \n{frame}\n  ⏵⏵ auto mode on · esc to interrupt";

    /// An older permission dialog at the bottom of a session.
    const PERMISSION_OLD: &str = "────────────────────────────────────────\n Bash command\n   npm test\n   Run the tests\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and don't ask again for npm test commands in /home/dev/app\n   3. No, and tell Claude what to do differently (esc)\n\n esc to cancel";

    // Prevents: a restart after a refused sign-in taking a Claude Code that
    // waits on a permission decision (or any other choice of the person's)
    // for one that waits on its sign-in, or missing one that does: its
    // login choice, the account question, and the prompt Claude Code
    // leaves under its sign-in error (all as captured live) are; a
    // permission dialog, a picker, an error line work came after, are not.
    #[test]
    fn only_a_sign_in_wait_reads_as_one() {
        for screen in [
            drawn(REFUSED_NOT_LOGGED_IN),
            drawn(REFUSED_401),
            drawn(LOGIN),
            BELONGS.to_string(),
            COPY.to_string(),
        ] {
            assert!(sign_in_wait(&screen), "{screen}");
        }
        // A permission dialog whose command's description reads like the
        // login choice is still a permission dialog.
        let described = PERMISSION_OLD.replace(
            "   Run the tests",
            "   Select login method on the staging site",
        );
        // Work that came after the error line, and a permission dialog
        // under it.
        let worked_on = REFUSED_401.replace(
            "\n\n{frame}\n❯ Once fixed",
            "\n● Running 1 shell command…\n\n{frame}\n❯ Once fixed",
        );
        let asked_after = format!(
            "{}\n{}",
            drawn("∷ Please run /login · API Error: 401 Invalid bearer token"),
            drawn(PERMISSION)
        );
        for screen in [
            drawn(PERMISSION),
            PERMISSION_OLD.to_string(),
            described,
            drawn(&worked_on),
            asked_after,
            "Select model\n❯ 1. Opus\n  2. Haiku\nEnter to confirm · Esc to exit".to_string(),
            "⏺ Run /login, then Select login method: Claude account.\n──\n❯ \n──\n? for shortcuts"
                .to_string(),
            "❯ \n? for shortcuts".to_string(),
            String::new(),
        ] {
            assert!(!sign_in_wait(&screen), "{screen}");
        }
        // The live permission dialog reads as one.
        assert!(permission_dialog(&drawn(PERMISSION)).is_some());
        // A dialog whose question is not one of a permission dialog's verbs,
        // and whose body names the login choice: its title is not Claude
        // Code's login choice.
        let delete = "{rule}\n Do you want to delete the staging login?\n Select login method: password\n ❯ 1. Yes\n   2. No\n\n esc to cancel";
        assert_eq!(permission_dialog(&drawn(delete)), None);
        assert!(!sign_in_wait(&drawn(delete)));
        assert!(other_choice(&drawn(delete)));
        // A choice of the person's at the bottom; none, or the sign-in's.
        for screen in [PERMISSION, PERMISSION_OLD] {
            assert!(other_choice(&drawn(screen)), "{screen}");
        }
        for screen in [LOGIN, REFUSED_401, "❯ \n? for shortcuts"] {
            assert!(!other_choice(&drawn(screen)), "{screen}");
        }
        assert!(!other_choice(BELONGS));
    }

    // Prevents: a Claude Code its daemon lists idle restarted on its
    // sign-in while its terminal shows a permission dialog whose footer a
    // hint took ("ctrl+d again to cancel": no dialog reads there then), or
    // shows nothing yet (a client attached anew), as if it sat at its
    // prompt (PR #2313 review).
    #[test]
    fn only_a_prompt_with_no_choice_is_quiet_for_a_restart() {
        let hint = PERMISSION.replace("tab to amend · esc to cancel", "ctrl+d again to cancel");
        assert_ne!(hint, PERMISSION);
        // Read as no dialog at all, yet its options show.
        assert_eq!(open_dialog(&drawn(&hint)), None);
        assert_eq!(permission_dialog(&drawn(&hint)), None);
        assert!(!other_choice(&drawn(&hint)));
        assert!(!sign_in_wait(&drawn(&hint)));
        assert_eq!(quiet_for_restart(&drawn(&hint)), Some(false));
        // Under a refused turn's prompt box, too.
        let under = format!("{REFUSED_401}\n{hint}");
        assert!(!sign_in_wait(&drawn(&under)));
        assert_eq!(quiet_for_restart(&drawn(&under)), Some(false));
        for screen in [PERMISSION, PERMISSION_OLD] {
            assert_eq!(quiet_for_restart(&drawn(screen)), Some(false), "{screen}");
        }
        // At its prompt, after a refusal or not; or on its sign-in only.
        for screen in [
            REFUSED_NOT_LOGGED_IN,
            REFUSED_401,
            LOGIN,
            "❯ \n? for shortcuts",
        ] {
            assert_eq!(quiet_for_restart(&drawn(screen)), Some(true), "{screen}");
        }
        // Nothing drawn yet: it cannot say.
        for screen in ["", "\n   \n"] {
            assert_eq!(quiet_for_restart(screen), None, "{screen:?}");
        }
        // Its options pointed at with another mark, its footer a hint: the
        // last `❯` is the person's message above it, and its body under it
        // holds the restart.
        let marked = hint.replace("❯ 1. Yes", "› 1. Yes");
        assert_ne!(marked, hint);
        let last = drawn(&marked)
            .lines()
            .rev()
            .find(|l| l.trim().starts_with('❯'))
            .map(str::trim)
            .map(str::to_string);
        assert_eq!(last.as_deref(), Some("❯ Write the probe file"));
        assert!(!other_choice(&drawn(&marked)) && !sign_in_wait(&drawn(&marked)));
        assert_eq!(quiet_for_restart(&drawn(&marked)), Some(false));
        // Text typed at the prompt that starts as an option does ("1. …"):
        // one numbered line is no dialog's options; two are.
        let typed = "● ok\n\n{frame}\n❯ 1. Add the probe file\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";
        assert_eq!(quiet_for_restart(&drawn(typed)), Some(true));
        let options = "● ok\n\n{frame}\n Pick one\n ❯ 1. Add the probe file\n   2. Leave it\n";
        assert_eq!(quiet_for_restart(&drawn(options)), Some(false));
        // The account question (unnumbered options) whose footer a hint
        // took: a dialog all the same, its "❯ Go Back" no prompt. With its
        // footer it is a wait on the sign-in.
        for question in [COPY, BELONGS] {
            assert!(sign_in_wait(&drawn(question)));
            assert_eq!(quiet_for_restart(&drawn(question)), Some(true));
            let hinted = question
                .replace("enter to confirm · esc to cancel", "ctrl+d again to cancel")
                .replace("enter to confirm · esc to exit", "ctrl+d again to cancel");
            assert_ne!(hinted, question);
            assert!(!sign_in_wait(&drawn(&hinted)) && !other_choice(&drawn(&hinted)));
            assert_eq!(quiet_for_restart(&drawn(&hinted)), Some(false), "{hinted}");
        }
        // Claude Code's live screens: its prompt box, its footer under it.
        for screen in [
            "● ok\n✻ Worked for 0s · done 2:36 PM\n{frame}\n❯ \n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
            "● ok\n{frame}\n❯ \n{frame}\n  my status line · main · 42%\n  Press Ctrl-C again to exit",
        ] {
            assert_eq!(quiet_for_restart(&drawn(screen)), Some(true), "{screen}");
        }
        // A transcript line that quotes the spinner's words over a refused
        // turn is no spinner.
        let quoted = REFUSED_401.replace(
            "  Read 1 file\n",
            "  Read 1 file\n\n● The spinner reads (esc to interrupt) while it works.\n",
        );
        assert_ne!(quoted, REFUSED_401);
        assert_eq!(quiet_for_restart(&drawn(&quoted)), Some(true));
        // Nor is a draft at the prompt that quotes them.
        let draft = REFUSED_401.replace(
            "❯ Once fixed, resend your message",
            "❯ What does \"esc to interrupt\" mean?",
        );
        assert_ne!(draft, REFUSED_401);
        assert_eq!(quiet_for_restart(&drawn(&draft)), Some(true));
        // A draft of two lines, or one a narrow pane wraps, in the prompt's
        // box (2.1.348, captured live), numbered or not: still its prompt.
        // So is its prompt under a refusal that followed a thought and a
        // tool call, and under a reply whose code block holds "* item…"
        // (captured live).
        let numbered = "● ok\n{frame}\n❯ 1. Fix the login page\n  2. Run the tests\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";
        // A wrapped draft whose row reads as an option (PR #2313 review).
        let wrapped_numbered =
            DRAFT_WRAPPED.replace("  notes in the docs folder and tell me", "  2. Add a test");
        assert_ne!(wrapped_numbered, DRAFT_WRAPPED);
        // A code block's "* item…" with words, or a clock, in parentheses
        // after it; an indented spinner glyph with no clock.
        for instead in [
            "  * inside code… (see notes)",
            "  * step… (5s)",
            "  ✢ step…",
        ] {
            let screen = REPLY_WITH_CODE.replace("  * inside code…", instead);
            assert_ne!(screen, REPLY_WITH_CODE);
            assert_eq!(quiet_for_restart(&drawn(&screen)), Some(true), "{screen}");
        }
        // A numbered line typed alone in the box.
        let one_numbered = "● ok\n{frame}\n❯ 1. Fix the login page\n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";
        for draft in [
            DRAFT_TWO_LINES,
            DRAFT_WRAPPED,
            REFUSED_AFTER_THINKING,
            one_numbered,
            &wrapped_numbered,
            REPLY_WITH_CODE,
        ] {
            assert_eq!(quiet_for_restart(&drawn(draft)), Some(true), "{draft}");
        }
        // The `❯` on a numbered line with another numbered line in the box:
        // a dialog framed so ("❯ 1. Yes", "2. No", a hint under it) cannot
        // be told from such a draft, and holds; so does the draft (PR #2313
        // review).
        let framed_dialog = "● ok\n{frame}\n❯ 1. Yes\n  2. No\n{frame}\n  ctrl+d again to cancel";
        for screen in [framed_dialog, numbered] {
            assert_eq!(quiet_for_restart(&drawn(screen)), Some(false), "{screen}");
        }
        // The same numbered lines with a title between the frame and the
        // `❯`: a dialog's options.
        let options = numbered.replace("{frame}\n❯", "{frame}\n Pick one\n❯");
        assert_eq!(quiet_for_restart(&drawn(&options)), Some(false));
        // Its spinner with more after the clock, as older versions draw it.
        assert_eq!(
            quiet_for_restart(&drawn(
                "✻ Working… (12s · ↑ 1.2k tokens) · esc to interrupt\n{frame}\n❯ \n{frame}\n  ? for shortcuts"
            )),
            Some(false)
        );
        // Claude Code at work, as it draws it (2.1.348, captured live): its
        // spinner over the box with or without its clock, tips under it
        // wrapped in a narrow pane, "esc to interrupt" in the footer only;
        // and with that tail cut by a narrow pane.
        for screen in [
            WORKING,
            WORKING_EARLY,
            WORKING_NARROW,
            &WORKING.replace(
                "  ⏵⏵ bypass permissions on (shift+tab to cycle) · esc to interrupt · ← for agents · ↓ to manage",
                "  ⏵⏵ bypass permissions on",
            ),
            &WORKING_EARLY.replace(" · esc to interrupt", ""),
            &WORKING_NARROW.replace(" · esc to interrupt", ""),
            // Its spinner out of sight (a long task list under it), its
            // footer still saying so.
            "● Working through the list\n{frame}\n❯ \n{frame}\n  ⏵⏵ bypass permissions on (shift+tab to cycle) · esc to interrupt",
            // Its spinner indented (another version, a narrow pane), with
            // its clock or "esc to interrupt", the footer saying nothing
            // (PR #2313 review).
            &WORKING_NARROW
                .replace("✢ Lollygagging… (56s)", "  ✢ Lollygagging… (56s)")
                .replace(" · esc to interrupt", ""),
            "❯ Plan it\n   ✻ Working… (esc to interrupt)\n{frame}\n❯ \n{frame}\n  ? for shortcuts",
        ] {
            assert_eq!(quiet_for_restart(&drawn(screen)), Some(false), "{screen}");
        }
        // Its spinner out of sight, the real screen's footer still says so.
        let footer_only: String = WORKING
            .lines()
            .filter(|l| !l.starts_with("✻ Harmonizing"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(footer_only, WORKING);
        assert_eq!(quiet_for_restart(&drawn(&footer_only)), Some(false));
        // At work over its prompt (work began after its daemon listed it
        // idle), after a refusal or not.
        for screen in [
            "⏺ Reading 3 files…\n✻ Working… (esc to interrupt)\n❯ ".to_string(),
            REFUSED_401.replace(
                "\n\n{frame}\n❯ Once fixed",
                "\n\n✻ Working… (esc to interrupt)\n{frame}\n❯ Once fixed",
            ),
        ] {
            assert_ne!(screen, REFUSED_401);
            assert_eq!(quiet_for_restart(&drawn(&screen)), Some(false), "{screen}");
        }
    }

    // Prevents: the prompt's `❯` in the account question taken for the
    // prompt, and the message's Enter choosing "Exit Claude Code" (the Easy
    // Ponto conversation on the VPS, 2026-12-13).
    #[test]
    fn the_account_question_is_a_dialog_not_the_prompt() {
        assert!(shows_prompt(BELONGS));
        assert!(open_dialog(BELONGS).is_some());
        assert_eq!(
            account_question(BELONGS),
            Some(AccountQuestion::Belongs {
                account: Some("sergio@filho.org".into())
            })
        );
        let dialog = open_dialog(BELONGS).unwrap();
        assert!(dialog.starts_with("This session belongs"), "{dialog}");
        assert_eq!(
            selected_option(&dialog).as_deref(),
            Some("Exit Claude Code")
        );
        assert_eq!(
            account_question(COPY),
            Some(AccountQuestion::Copy {
                account: Some("sergio@filho.org".into())
            })
        );
        assert_eq!(
            selected_option(&open_dialog(COPY).unwrap()).as_deref(),
            Some("Go Back")
        );
        assert_eq!(
            selected_option("  Continue   ❯ Go Back").as_deref(),
            Some("Go Back")
        );
    }

    #[test]
    fn only_a_dialog_at_the_bottom_is_open() {
        // The prompt, idle or working.
        assert_eq!(
            open_dialog("──\n❯ \n──\n⏵⏵ auto mode on (shift+tab to cycle) · ← for agents"),
            None
        );
        assert_eq!(open_dialog("✻ Working… (esc to interrupt)\n❯ "), None);
        // A message that quotes a dialog's footer, above the prompt.
        assert_eq!(
            open_dialog(
                "⏺ It says \"enter to confirm · esc to exit\".\n──\n❯ \n──\n? for shortcuts"
            ),
            None
        );
        assert_eq!(
            account_question("⏺ This session belongs to another account, it said.\n❯ "),
            None
        );
        // A picker.
        assert!(
            open_dialog("Select model\n❯ 1. Opus\n  2. Haiku\nEnter to confirm · Esc to exit")
                .is_some()
        );
        // A permission dialog: nothing is typed into it either.
        assert!(open_dialog(READ_ALL).is_some());
    }

    /// Claude Code 2.1.346 asking to run an MCP tool that asks the person
    /// each time, as drawn on the VPS (demo arguments).
    const READ_ALL: &str = "● Calling Claude Artifacts…
────────────────────────────────────────────────────────────────────────────────
 Tool use
 Claude Artifacts — Read All Comments Tool: (MCP)
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 slug: \"0000-demo\"
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 About the Claude Artifacts — Read All Comments Tool:
 │ Read the comment threads that read_comments held back. The user is asked before each read.
 Do you want to proceed?
 ❯ 1. Yes
   2. No
 tab to amend · ctrl+x r to report unwanted prompt · esc to cancel
─────────────────────────────────────────────────────────── demo ─";

    // Prevents: an answer Claude Code did not take from the hook left its
    // permission dialog open for good (the Easy Ponto conversation's
    // read_all_comments, 2026-12-13), and a dialog read as some other one.
    #[test]
    fn a_permission_dialog_is_read_with_its_tool_and_options() {
        let dialog = permission_dialog(READ_ALL).expect("a permission dialog");
        assert!(dialog.starts_with("Tool use\n"), "{dialog}");
        assert!(dialog_names_tool(
            &dialog,
            "mcp__claude-artifacts__read_all_comments"
        ));
        assert!(!dialog_names_tool(
            &dialog,
            "mcp__claude-artifacts__read_comments_x"
        ));
        assert!(!dialog_names_tool(&dialog, "Bash"));
        assert_eq!(
            selected_option(&open_dialog(READ_ALL).unwrap()).as_deref(),
            Some("Yes")
        );
        let bash = "────────────────────────────────────────\n Bash command\n   npm test\n   Run the tests\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and don't ask again for npm test commands in /home/dev/app\n   3. No, and tell Claude what to do differently (esc)\n\n esc to cancel";
        let dialog = permission_dialog(bash).expect("a permission dialog");
        assert!(dialog_names_tool(&dialog, "Bash"));
        assert!(!dialog_names_tool(&dialog, "WebFetch"));
        // Not a permission dialog: the prompt, a picker, the account question.
        assert_eq!(
            permission_dialog("⏺ Do you want to proceed?\n──\n❯ \n──\n? for shortcuts"),
            None
        );
        assert_eq!(
            permission_dialog(
                "Select model\n❯ 1. Opus\n  2. Haiku\nEnter to confirm · Esc to exit"
            ),
            None
        );
        assert_eq!(permission_dialog(BELONGS), None);
    }

    // Prevents: the dialog of an MCP tool whose server gives it a title
    // (Claude Code 2.1.356 on read_shared_artifact, 2026-12-22) taken for
    // another tool's, so the Chat's answer never reached it; and another
    // call's dialog taken for it.
    #[test]
    fn a_dialog_under_a_tool_s_title_is_known_by_its_call() {
        const TOOL: &str = "mcp__claude-artifacts__read_shared_artifact";
        let titled = |args: &str| {
            permission_dialog(
                &READ_ALL
                    .replace("Read All Comments", "Read this artifact")
                    .replace(" slug: \"0000-demo\"", args),
            )
            .expect("a permission dialog")
        };
        let dialog = titled(" slug: \"0000-demo\"\n limit: 60");
        let call = json!({ "slug": "0000-demo", "limit": 60 });
        assert!(!dialog_names_tool(&dialog, TOOL));
        assert!(dialog_asks(&dialog, TOOL, &call));
        // Another value, one argument more or less, another server, a tool
        // of Claude Code's own.
        for other in [
            json!({ "slug": "1111-demo", "limit": 60 }),
            json!({ "slug": "0000-demo", "limit": 50 }),
            json!({ "slug": "0000-demo", "limit": 6 }),
            json!({ "slug": "0000", "limit": 60 }),
            json!({ "slug": "0000/demo", "limit": 60 }),
            json!({ "slug": "0000-Demo", "limit": 60 }),
            json!({ "slug": "0000-demo", "limit": "60" }),
            json!({ "slug": "0000-demo" }),
            json!({ "slug": "0000-demo", "limit": 60, "offset": 1 }),
            json!({}),
        ] {
            assert!(!dialog_asks(&dialog, TOOL, &other), "{other}");
        }
        for tool in [
            "mcp__tracker__read_shared",
            "mcp__artifacts__get_shared",
            "Bash",
        ] {
            assert!(!dialog_asks(&dialog, tool, &call), "{tool}");
        }
        // As 2.1.356 draws them: a value the terminal wraps, a text of
        // several lines (one reads as a key), one that is long.
        let long = "note: a word and ".repeat(20);
        let rows = |text: &str| {
            text.as_bytes()
                .chunks(150)
                .map(|row| format!("   │ {}", std::str::from_utf8(row).unwrap()))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let drawn = |body: &str, text: &str| {
            titled(&format!(
                " slug: \"0000-\n demo\"\n body:\n{body}\n text:\n{}\n deep: true",
                rows(text)
            ))
        };
        let body = "   │ Hi team,\n   │ slug: looks \"good\" \\ ok";
        let call = json!({
            "slug": "0000-demo", "body": "Hi team,\nslug: looks \"good\" \\ ok", "text": long, "deep": true,
        });
        assert!(dialog_asks(&drawn(body, &long), TOOL, &call));
        // Another text after the same start, one cut, one with more to it.
        for (body, text) in [
            ("   │ Hi team,\n   │ please delete it", long.as_str()),
            (body, &long[..120]),
            (body, &format!("{long}and more")),
        ] {
            assert!(
                !dialog_asks(&drawn(body, text), TOOL, &call),
                "{body} {text}"
            );
        }
        // An argument whose text goes on as another one would.
        assert!(!dialog_asks(
            &titled(&format!(" body:\n{}\n edits: 5", rows(&long))),
            TOOL,
            &json!({ "body": format!("{long}\nedits: 5") })
        ));
        // One whose text closes its quotes and goes on as another would, and
        // one whose key starts with a digit.
        let two = titled(" slug: \"0000-demo\"\n 2fa: \"on\"");
        assert!(dialog_asks(
            &two,
            TOOL,
            &json!({ "slug": "0000-demo", "2fa": "on" })
        ));
        assert!(!dialog_asks(
            &two,
            TOOL,
            &json!({ "slug": "0000-demo\"2fa:\"on" })
        ));
        // An argument with the words of another tool of the server.
        assert!(!dialog_names_tool(
            &titled(" slug: \"read all comments\""),
            "mcp__claude-artifacts__read_all_comments"
        ));
        // A list or an object is not compared: never known by it.
        assert!(!dialog_asks(
            &titled(" slug: \"0000-demo\"\n edits: [{ old: \"a\" }]"),
            TOOL,
            &json!({ "slug": "0000-demo", "edits": [{ "old": "a" }] })
        ));
        // No arguments: no rules.
        let bare = dialog
            .lines()
            .filter(|l| !l.starts_with('╌') && !l.starts_with("slug") && !l.starts_with("limit"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(dialog_asks(&bare, TOOL, &json!({})));
        assert!(!dialog_asks(&bare, TOOL, &json!({ "slug": "0000-demo" })));
        // By its name still, whatever the arguments.
        let named = permission_dialog(READ_ALL).unwrap();
        assert!(dialog_asks(
            &named,
            "mcp__claude-artifacts__read_all_comments",
            &json!({})
        ));
    }

    // Prevents: one command's dialog taken for another's, by its tool alone:
    // Claude Code shows one dialog at a time while its sub-agents ask for
    // several calls (drawn as 2.1.358 does, 200 columns).
    #[test]
    fn a_dialog_of_claude_codes_own_tools_is_known_by_what_it_shows() {
        let dialog = |title: &str, body: &str| {
            let screen = format!(
                "● Working…\n{{frame}}\n {title}\n{{dashes}}\n{body}\n{{dashes}}\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n tab to amend · esc to cancel"
            );
            permission_dialog(&drawn(&screen)).expect("a permission dialog")
        };
        let bash = |command: &str| json!({ "command": command, "description": "Run it" });
        // (may ask about it, shows it, surely another's)
        let of = |dialog: &str, tool: &str, input: &Value| {
            (
                dialog_asks(dialog, tool, input),
                dialog_shows_call(dialog, tool, input),
                dialog_is_anothers(dialog, tool, input),
            )
        };
        const ITS: (bool, bool, bool) = (true, true, false);
        const MAY: (bool, bool, bool) = (true, false, false);
        const NOT: (bool, bool, bool) = (false, false, true);

        let title = "Bash command · from the general-purpose agent\n Delete the build folder";
        let one = dialog(title, " rm -rf build");
        assert_eq!(of(&one, "Bash", &bash("rm -rf build")), ITS);
        assert_eq!(of(&one, "Bash", &bash("rm -rf dist")), NOT);
        assert_eq!(of(&one, "Bash", &bash("npm test")), NOT);
        // One sign apart, as `rm -rf ~/tmp/x` and `rm -rf /tmp/x` are.
        assert_eq!(of(&one, "Bash", &bash("rm -rf ./build")), NOT);
        // What the terminal does not draw as written, or no command: not told.
        assert_eq!(of(&one, "Bash", &bash("rm -rf \u{1b}[1mbuild")), MAY);
        assert_eq!(of(&one, "Bash", &json!({})), MAY);
        // Of another kind, whatever its words are.
        let git = dialog("Bash command\n Edit it", " git commit -m 'edit, fetch'");
        for (tool, input) in [
            ("Edit", json!({ "file_path": "/w/a.ts" })),
            ("WebFetch", json!({ "url": "https://acme.dev" })),
            ("mcp__tracker__commit", json!({})),
        ] {
            assert_eq!(of(&git, tool, &input), NOT, "{tool}");
        }
        // A tool whose dialog is not known: by its name only.
        assert!(!dialog_is_anothers(&one, "Read", &json!({})));

        // Wrapped, of several lines, with letters the terminal may not draw.
        let wrapped = dialog(
            "Bash command\n List the last commits",
            " │ for f in $(git log); do git show \"$f\" | head -n 5 >>\n │  build/list.txt",
        );
        let list = "for f in $(git log); do git show \"$f\" | head -n 5 >> build/list.txt";
        assert_eq!(of(&wrapped, "Bash", &bash(list)), ITS);
        let cat = "cat > a.txt <<'EOF'\nIt’s café 👩\u{200d}🚀\n\n  done\nEOF";
        let rows = |text: &str| {
            text.lines()
                .map(|l| format!(" │ {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let title = "Bash command\n │ Write a file\n │ and stop";
        assert_eq!(of(&dialog(title, &rows(cat)), "Bash", &bash(cat)), ITS);
        let drawn_so = rows(&cat.replace("\u{200d}🚀", ""));
        assert_eq!(of(&dialog(title, &drawn_so), "Bash", &bash(cat)), MAY);

        // A command that draws such a rule itself.
        let rule = format!("echo\n{}\nls", "╌".repeat(9));
        let ruled = dialog("Bash command", &rows(&rule));
        assert_eq!(of(&ruled, "Bash", &bash(&rule)), ITS);
        // Not all of it shows: its top is off the screen, or a part is left
        // out.
        let cut = one.lines().skip(3).collect::<Vec<_>>().join("\n");
        assert!(!dialog_is_anothers(&cut, "Bash", &bash("npm test")));
        let dots = dialog("Bash command", " │ [+40 chars] …/deploy.sh");
        let deploy = bash("./scripts/deploy.sh");
        assert!(!dialog_is_anothers(&dots, "Bash", &deploy));

        // Files and addresses: another's is known, its own only may be.
        let edit = dialog(
            "Edit file\n src/billing.ts",
            " 5 -const A = 3;\n 5 +const A = 5;",
        );
        let file = |path: &str| json!({ "file_path": path });
        assert_eq!(of(&edit, "Edit", &file("/w/src/billing.ts")), MAY);
        assert_eq!(of(&edit, "Edit", &file("/w/src/retry.ts")), NOT);
        // The same name in another folder, and a name inside another's.
        assert_eq!(of(&edit, "Edit", &file("/w/test/billing.ts")), NOT);
        assert_eq!(of(&edit, "Edit", &file("/w/src/g.ts")), NOT);
        assert_eq!(of(&edit, "Edit", &file("/w/lib/../src/billing.ts")), MAY);
        let outside = dialog("Edit file\n ../acme-api/src/retry.ts", " 1 +a");
        assert_eq!(of(&outside, "Edit", &file("/acme-api/src/retry.ts")), MAY);
        assert_eq!(of(&edit, "Bash", &bash("npm test")), NOT);
        assert!(!dialog_is_anothers(
            &edit,
            "Bash",
            &bash("sed -i s/3/5/ src/billing.ts")
        ));
        // A file behind a link.
        for note in [
            "Symlink target: /w/shared/billing.ts",
            "This will modify /srv/a-shared-folder/billing.ts\n (outside working directory) via a symlink",
            "This will modify\n /srv/a-shared-folder/billing.ts (outside working directory) via a symlink",
            "Could not check where this path leads on disk",
        ] {
            let linked = dialog(
                &format!("Edit file\n src/billing.ts\n {note}"),
                " 5 -const A = 3;",
            );
            let of = |path| of(&linked, "Edit", &file(path));
            assert_eq!(of("/w/src/billing.ts"), MAY, "{note}");
            assert_eq!(of("/w/src/retry.ts"), NOT, "{note}");
        }
        // An edit of a file that is not there creates it.
        let create = dialog("Create file\n src/new.ts", "  1 export {};");
        assert_eq!(of(&create, "Write", &file("/w/src/new.ts")), MAY);
        assert!(!dialog_is_anothers(&create, "Edit", &file("/w/src/new.ts")));
        assert_eq!(of(&create, "Write", &file("/w/src/old.ts")), NOT);
        let long = dialog("Edit file\n │ [+40 chars] …/for/a/while/a-f", " 1 +a");
        assert!(!dialog_is_anothers(&long, "Edit", &file("/w/a-file.ts")));
        let fetch = dialog(
            "Fetch\n Claude wants to fetch content from docs.acme.dev",
            " url: https://docs.acme.dev/webhooks\n prompt: How?",
        );
        let url = |url: &str| json!({ "url": url, "prompt": "How?" });
        assert_eq!(
            of(&fetch, "WebFetch", &url("https://docs.acme.dev/webhooks")),
            MAY
        );
        assert_eq!(
            of(&fetch, "WebFetch", &url("https://docs.acme.dev/retries")),
            NOT
        );
        // The start of the address it shows.
        assert_eq!(
            of(&fetch, "WebFetch", &url("https://docs.acme.dev/web")),
            NOT
        );
        // An MCP tool's words are its server's: never surely another's.
        let named = permission_dialog(READ_ALL).unwrap();
        for tool in ["mcp__claude-artifacts__read_all_comments", "mcp__x__y"] {
            assert!(!dialog_is_anothers(&named, tool, &json!({})), "{tool}");
        }
        assert_eq!(of(&named, "Bash", &bash("read all comments")), NOT);
    }

    // Prevents: a question of Claude Code's that a card could ask sending
    // the person to the terminal (an old session's resume, devserver,
    // 2026-12-23), and an option read for another, or one that takes more
    // than a choice.
    #[test]
    fn a_plain_list_of_options_is_read() {
        let labels = |dialog: &str| -> Option<Vec<String>> {
            select(dialog).map(|s| s.options.into_iter().map(|o| o.label).collect())
        };
        let frame = "─".repeat(60);
        let dialog = |body: &str| {
            format!("● Working…\n{frame}\n{body}\n\n enter to confirm · esc to cancel\n")
        };
        let resume = dialog(
            " This session is 3h 1m old and 333.1k tokens.\n\n Resuming the full session uses a lot of your usage limits. Resuming from a summary uses less.\n\n ❯ 1. Resume from summary (instant, recommended)\n   2. Resume full session as-is\n   3. Don't ask again",
        );
        assert_eq!(
            labels(&resume).unwrap(),
            [
                "Resume from summary (instant, recommended)",
                "Resume full session as-is",
                "Don't ask again"
            ]
        );
        let read = select(&resume).unwrap();
        assert!(read.text.starts_with("This session is"), "{}", read.text);
        assert!(read.text.ends_with("uses less."), "{}", read.text);
        // The option the terminal points at is told by the same words.
        assert_eq!(
            open_dialog(&resume).as_deref().and_then(selected_option),
            Some(read.options[0].drawn.clone())
        );
        let permission = PERMISSION
            .replace("{frame}", &frame)
            .replace("{dashes}", &"╌".repeat(60));
        assert_eq!(labels(&permission).unwrap().len(), 4);
        // No numbers, the last one chosen at first (2.1.357, a project's MCP
        // server), and the same dialog whichever it points at.
        let server = dialog(
            " New MCP server found in this project: acme-db\n\n   Use this MCP server\n   Use this and all future MCP servers in this project\n ❯ Continue without using this MCP server",
        );
        assert_eq!(
            labels(&server).unwrap(),
            [
                "Use this MCP server",
                "Use this and all future MCP servers in this project",
                "Continue without using this MCP server"
            ]
        );
        let moved = server
            .replace(" ❯ Continue", "   Continue")
            .replace("   Use this MCP", " ❯ Use this MCP");
        assert_eq!(labels(&moved), labels(&server));
        assert_eq!(
            dialog_identity(&open_dialog(&moved).unwrap()),
            dialog_identity(&open_dialog(&server).unwrap())
        );
        // A numbered list in the command is no option; a long one is whole
        // in its description.
        let long = "Yes, and don't ask again for ".to_string() + &"npm run build ".repeat(6);
        let read = select(&dialog(&format!(
            " Bash command\n   1. Yes\n   2. No\n Do you want to proceed?\n   1. Yes\n ❯ 2. {long}\n      in /home/dev/app\n   3. No"
        )))
        .unwrap();
        assert!(
            read.text.ends_with("Do you want to proceed?"),
            "{}",
            read.text
        );
        assert_eq!(read.options.len(), 3);
        assert!(read.options[1].label.chars().count() <= LABEL_MAX);
        let whole = read.options[1].description.as_deref().unwrap();
        assert!(whole.ends_with("npm run build in /home/dev/app"), "{whole}");
        // Rows a command draws inside an option are no options.
        let read = select(&dialog(
            " Run it?\n   1. Yes\n   2. Yes, and don't ask again for run\n      1. Cancel this\n      2. Only print help\n ❯ 3. No",
        ))
        .unwrap();
        assert_eq!(read.options.len(), 3);
        assert_eq!(read.options[1].label, "Yes, and don't ask again for run");
        // With no rule over it, only the end of what is above.
        let bare = (0..40).map(|n| format!("● Line {n}\n")).collect::<String>()
            + " Pick\n ❯ 1. One\n   2. Two\n\n esc to cancel";
        assert!(!select(&bare).unwrap().text.contains("Line 9\n"));
        for not in [
            // One option, none pointed at, two alike, nothing asked.
            " Pick\n ❯ 1. One",
            " Pick\n   1. One\n   2. Two",
            " Pick\n ❯ 1. One\n   2. One",
            " ❯ 1. One\n   2. Two",
            // Boxes to check, words to type, a list that goes on.
            " Pick\n ❯ 1. [ ] One\n   2. [ ] Two",
            " Pick\n ❯ 1. One\n   2. Type something.",
            " Pick\n   3. Three\n ❯ 4. Four",
            " Pick\n ❯ 1. One\n   2. Two\n   4. Four",
            " Pick\n ❯ One\n   Two\n   ↓ 3 more",
            " Pick\n ❯ 1. One\n   2. Two\n\n   3. Three",
        ] {
            assert_eq!(select(&dialog(not)), None, "{not}");
        }
        // No footer: no dialog.
        assert_eq!(select(" Pick\n ❯ 1. One\n   2. Two"), None);
    }

    /// What `claude attach` receives while Claude Code 2.1.346 waits on an
    /// MCP tool's permission dialog, step by step, shaped as on the VPS on
    /// 2026-12-14 (placeholder words): the screen drawn whole; the `●` of
    /// "Calling …", two rows above the dialog's frame, blinking (one cell
    /// drawn, the cursor parked again); for a moment a hint in place of
    /// the footer ("ctrl+d again to cancel"), then the footer again; and
    /// the screen drawn whole again, as for a client that attaches.
    fn waiting_steps() -> Vec<Vec<u8>> {
        let draw = || {
            let rows: Vec<(u16, String)> = vec![
                (28, "● Placeholder answer about the demo.".into()),
                (30, "  Placeholder detail, Demo Notes again".into()),
                (32, "● Placeholder reply that goes on. · demo".into()),
                (33, "● Calling Demo Notes…".into()),
                (35, "─".repeat(160)),
                (36, " Tool use".into()),
                (37, " Demo Notes — Read All Notes Tool: (MCP)".into()),
                (38, "╌".repeat(160)),
                (39, " slug: \"0000-demo\"".into()),
                (40, "╌".repeat(160)),
                (41, " About the Demo Notes — Read All Notes Tool:".into()),
                (42, " │ Read the notes that read_notes held back.".into()),
                (43, " │ The user is asked before each read.".into()),
                (45, " Do you want to proceed?".into()),
                (46, " ❯ 1. Yes".into()),
                (47, "   2. No".into()),
                (49, FOOTER_49.into()),
                (50, format!("{} demo ─", "─".repeat(150))),
            ];
            let mut bytes = b"\x1b[2J\x1b[H".to_vec();
            for (row, text) in rows {
                bytes.extend(format!("\x1b[{row};1H{text}").as_bytes());
            }
            bytes.extend(b"\x1b[50;1H\x1b[46;2H");
            bytes
        };
        const FOOTER_49: &str =
            " tab to amend · ctrl+x r to report unwanted prompt · esc to cancel";
        let blink = |cell: &str| {
            format!("\x1b[H\r\x1b[32B\x1b[38;2;153;153;153m{cell}\x1b[39m\x1b[50;1H\x1b[46;2H")
                .into_bytes()
        };
        let footer = |text: &str| {
            format!(
                "\x1b[H\r\x1b[1C\x1b[48B\x1b[38;2;153;153;153m{text}\x1b[39m\x1b[K\x1b[50;1H\x1b[46;2H"
            )
            .into_bytes()
        };
        vec![
            draw(),
            blink(" "),
            blink("●"),
            blink(" "),
            footer("ctrl+d again to cancel"),
            footer(FOOTER_49.trim_start()),
            blink("●"),
            draw(),
            blink(" "),
        ]
    }

    // Prevents: a terminal card withdrawn as "replaced" a second after it
    // opened, and none opened again for minutes, while the same
    // read_all_comments dialog waited (VPS, 2026-12-14): the dialog read
    // as the screen's last 16 lines took in the blinking "● Calling …"
    // above its frame, so every blink made it another dialog.
    #[test]
    fn a_dialog_reads_the_same_through_blinks_and_redraws() {
        let mut parser = vt100::Parser::new(ROWS, COLS, 0);
        let mut seen = Vec::new();
        let mut first: Option<(String, String)> = None;
        for (step, bytes) in waiting_steps().iter().enumerate() {
            parser.process(bytes);
            let screen = screen_text(parser.screen());
            if screen.contains("ctrl+d again") {
                // No footer for that moment: no dialog reads, and the one
                // read before still shows.
                assert_eq!(open_dialog(&screen), None, "step {step}");
                let (dialog, permission) = first.as_ref().unwrap();
                assert!(still_shows(&screen, dialog), "step {step}");
                assert!(still_shows(&screen, permission), "step {step}");
                continue;
            }
            let dialog = open_dialog(&screen).unwrap_or_else(|| panic!("step {step}: {screen}"));
            // From the dialog's frame down: nothing above it.
            assert!(dialog.starts_with("Tool use\n"), "step {step}: {dialog}");
            let permission = permission_dialog(&screen).expect("a permission dialog");
            seen.push((dialog_identity(&dialog), dialog_identity(&permission)));
            first.get_or_insert((dialog, permission));
        }
        assert_eq!(seen.len(), 8);
        assert!(seen.iter().all(|s| *s == seen[0]), "{seen:#?}");
    }

    // Prevents: a card withdrawn, or a turn opened, while its dialog waits
    // under a hint in place of its footer, for as long as the hint shows;
    // and one kept for a dialog that went or that another replaced.
    #[test]
    fn a_dialog_still_shows_under_a_hint_but_not_once_gone() {
        const FOOTER: &str = " tab to amend · ctrl+x r to report unwanted prompt · esc to cancel";
        let dialog = open_dialog(READ_ALL).unwrap();
        assert!(still_shows(READ_ALL, &dialog));
        let moved = READ_ALL.replace(" ❯ 1. Yes\n   2. No", "   1. Yes\n ❯ 2. No");
        assert!(still_shows(&moved, &dialog));
        let hint = READ_ALL.replace(FOOTER, " ctrl+d again to cancel");
        assert_eq!(open_dialog(&hint), None);
        assert!(still_shows(&hint, &dialog));
        let cleared = READ_ALL.replace(&format!("{FOOTER}\n"), "");
        assert!(still_shows(&cleared, &dialog));
        // Gone, another dialog (under a hint too), a row missing.
        assert!(!still_shows(
            "⏺ Done.\n──\n❯ \n──\n? for shortcuts",
            &dialog
        ));
        let other = hint.replace("0000-demo", "1111-demo");
        assert!(!still_shows(&other, &dialog));
        let partial = hint.replace(" Do you want to proceed?\n", "");
        assert!(!still_shows(&partial, &dialog));
        // The same lines under another footer: another dialog, not a hint.
        let refooted = READ_ALL.replace(FOOTER, " enter to confirm · esc to cancel");
        assert!(!still_shows(&refooted, &dialog));
    }

    // Prevents: Escape for a card's dialog pressed on another that ends the
    // same way, or the blinking line read into a dialog again: a dialog
    // starts at its own frame, the rule from the terminal's first column
    // nearest above its footer, not at a line of `─` drawn inside it
    // (indented), nor at a `▔` rule further up (PR #2233 review).
    #[test]
    fn a_dialog_starts_at_its_own_frame() {
        let bash = |command: &str| {
            format!(
                "────────────────────────────────────────\n Bash command\n   {command}\n   ────────────────────────────\n   echo done\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n esc to cancel"
            )
        };
        let (a, b) = (bash("make build"), bash("rm -rf build"));
        let reads: [fn(&str) -> Option<String>; 2] = [open_dialog, permission_dialog];
        for read in reads {
            let (da, db) = (read(&a).unwrap(), read(&b).unwrap());
            assert!(da.starts_with("Bash command\n"), "{da}");
            assert_ne!(dialog_identity(&da), dialog_identity(&db));
        }
        let under =
            |bullet: &str| format!("▔▔▔▔▔▔▔▔▔▔▔▔\n  Status\n{bullet} Calling Demo Notes…\n{a}");
        let (lit, dark) = (
            open_dialog(&under("●")).unwrap(),
            open_dialog(&under(" ")).unwrap(),
        );
        assert!(lit.starts_with("Bash command\n"), "{lit}");
        assert_eq!(dialog_identity(&lit), dialog_identity(&dark));
        // A dialog with no frame is read with its last lines: the rule the
        // conversation draws (indented) is none, and the blinking `●` above
        // it does not make it another dialog.
        let picker = |bullet: &str| {
            format!(
                "{bullet} Calling Demo Notes…\n  ────────────────────────────\n  More text.\nSelect model\n❯ 1. Opus\n  2. Haiku\nEnter to confirm · Esc to exit"
            )
        };
        let (lit, dark) = (
            open_dialog(&picker("●")).unwrap(),
            open_dialog(&picker(" ")).unwrap(),
        );
        assert!(lit.contains("More text."), "{lit}");
        assert_eq!(dialog_identity(&lit), dialog_identity(&dark));
    }

    // Prevents: Claude Code's overwrite prompt (a Write to a file that
    // exists, 2.1.346) taken for some other dialog: its card said "dialog",
    // and an answer given in the terminal for it would not be (tier 2).
    #[test]
    fn the_overwrite_prompt_is_a_permission_dialog() {
        let screen = "────────────────────────────────────────\n Overwrite file                                    │\n src/new.ts                                        │\n Do you want to overwrite new.ts?                  │\n ❯ 1. Yes                                          │\n   2. No                                           │\n tab to amend · esc to cancel                      │";
        let dialog = permission_dialog(screen).unwrap();
        // Prevents: a Write over an existing file never matched to its card
        // (its dialog says "Overwrite", not "Create"), so an answer Claude
        // Code did not take was never given in the terminal.
        assert!(dialog_names_tool(&dialog, "Write"));
        assert!(!dialog_names_tool(&dialog, "Bash"));
        assert!(!dialog_names_tool(&dialog, "Edit"));
        let create = screen
            .replace("Overwrite file", "Create file")
            .replace("overwrite", "create");
        assert!(dialog_names_tool(
            &permission_dialog(&create).unwrap(),
            "Write"
        ));
    }
}
