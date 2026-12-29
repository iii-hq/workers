//! Key handling. Vim bindings by default: the message field has INSERT and
//! NORMAL modes, panes are switched with `Ctrl-w h/j/k/l`, lists move with
//! `j`/`k`/`gg`/`G`, and `:` opens a command line. With `--no-vim` the
//! message field stays a plain editor and Esc stops the turn.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind};
use serde_json::json;

use super::paste::{is_image_paste, waits_here};
use super::{
    App, ComposerOwner, ConfirmAction, Decision, EFFORTS, Focus, Mode, PERMISSION_MODES, Popup,
    Purpose, View, alt, approval_key, card_choices, ctrl,
};
use crate::composer::Composer;
use crate::images;
use crate::model::{Item, Tone};
use crate::traces;

/// What `pending` holds after `Ctrl-w`, until the window key arrives.
const WINDOW_PREFIX: &str = "^W";

/// A normal-mode key as the character vim would read for it.
fn normal_char(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c) if !ctrl(key) && !alt(key) => Some(c),
        KeyCode::Left | KeyCode::Backspace => Some('h'),
        KeyCode::Right => Some('l'),
        KeyCode::Up => Some('k'),
        KeyCode::Down => Some('j'),
        KeyCode::Home => Some('0'),
        KeyCode::End => Some('$'),
        KeyCode::Delete => Some('x'),
        KeyCode::Enter => Some('\n'),
        _ => None,
    }
}

/// Split `pending` + the new key into a count and a command sequence. None
/// while the key only extends the count.
fn parse_pending(pending: &mut String, c: char) -> Option<(usize, String)> {
    let digits = pending.chars().take_while(char::is_ascii_digit).count();
    let command = &pending[digits..];
    if command.is_empty() && c.is_ascii_digit() && (c != '0' || digits > 0) {
        pending.push(c);
        return None;
    }
    let count = pending[..digits]
        .parse::<usize>()
        .unwrap_or(1)
        .clamp(1, 999);
    let sequence = format!("{command}{c}");
    Some((count, sequence))
}

/// `dd` with a count: the `count` source lines from the cursor's on (fewer
/// when the text ends first), removed in one operation and returned joined
/// for the linewise register. A range that ends on the last line takes the
/// newline before it too, when there is one, so no empty line is left.
fn delete_source_lines(composer: &mut Composer, count: usize) -> String {
    let at = composer.cursor();
    let start = composer.line_start(at);
    let mut end = composer.line_end(at);
    for _ in 1..count {
        if end >= composer.len() {
            break;
        }
        end = composer.line_end(end + 1);
    }
    let removed = composer.slice(start, end);
    let (from, to) = if end < composer.len() {
        (start, end + 1)
    } else if start > 0 {
        (start - 1, end)
    } else {
        (start, end)
    };
    composer.delete_range(from, to);
    removed
}

impl App {
    pub(crate) fn on_paste(&mut self, text: &str) {
        if let Some(input) = self.command_line.as_mut() {
            input.insert_str(text.lines().next().unwrap_or(""));
            return;
        }
        match self.popup.as_mut() {
            Some(Popup::Connect(super::connect::Dialog::Key { input, .. })) => {
                input.push_str(text.trim())
            }
            Some(Popup::Picker(picker)) => {
                picker.query.push_str(text.trim());
                // The filter changed: the old index may point past the end.
                picker.sel = 0;
                self.search_changed();
            }
            Some(Popup::Rename { input, .. }) => input.insert_str(text),
            Some(_) => {}
            None if self.view == View::Chat => {
                self.focus_to(Focus::Composer);
                self.enter_insert();
                // A file dropped on the terminal pastes its path: attach it.
                if self.paste_image_paths(text) {
                    return;
                }
                self.begin_edit();
                self.composer.insert_str(text);
                self.update_suggest();
            }
            None => {}
        }
    }

    /// The wheel scrolls the transcript, or moves the selection of an open
    /// list. Without this the terminal turns the wheel into arrow keys,
    /// which recall sent messages into the field.
    pub(crate) fn on_mouse(&mut self, mouse: MouseEvent) {
        const LINES: usize = 3;
        let up = match mouse.kind {
            MouseEventKind::ScrollUp => true,
            MouseEventKind::ScrollDown => false,
            _ => return,
        };
        match self.popup.as_mut() {
            Some(Popup::Picker(picker)) => {
                let last = picker.filtered().len().saturating_sub(1);
                picker.sel = if up {
                    picker.sel.saturating_sub(1)
                } else {
                    (picker.sel + 1).min(last)
                };
                return;
            }
            Some(Popup::Review { scroll, .. } | Popup::Detail { scroll, .. }) => {
                *scroll = if up {
                    scroll.saturating_sub(LINES)
                } else {
                    scroll.saturating_add(LINES)
                };
                return;
            }
            Some(Popup::Approvals { .. }) => {
                self.scroll_approval_detail(!up, LINES);
                return;
            }
            Some(_) => return,
            None => {}
        }
        if let Some(suggest) = self.suggest.as_mut() {
            let last = suggest.items.len().saturating_sub(1);
            suggest.sel = if up {
                suggest.sel.saturating_sub(1)
            } else {
                (suggest.sel + 1).min(last)
            };
            return;
        }
        match self.view {
            View::Traces => self.traces.scroll(if up {
                -(LINES as isize)
            } else {
                LINES as isize
            }),
            View::Chat if up => self.scroll += LINES,
            View::Chat => self.scroll = self.scroll.saturating_sub(LINES),
        }
    }

    pub(crate) fn can_return_to_sub_agents(&self) -> bool {
        self.sub_agent_return.is_some()
            && self.view == View::Chat
            && (self.focus != Focus::Composer
                || self.composer.is_empty()
                || self.mode == Mode::Normal)
            && !self.ask.as_ref().is_some_and(|ask| ask.typing_other)
    }

    pub(crate) fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if ctrl(&key) && key.code == KeyCode::Char('c') {
            self.interrupt();
            return;
        }
        if key.code == KeyCode::F(2) {
            let closing = matches!(&self.popup, Some(Popup::Picker(p) | Popup::Detail {back:p,..}) if p.purpose == Purpose::Artifacts);
            self.command_line = None;
            self.pending.clear();
            if closing {
                self.popup = None;
            } else {
                self.open_panel(Purpose::Artifacts);
            }
            return;
        }
        if self.command_line.is_some() {
            self.command_line_key(&key);
            return;
        }
        if let Some(popup) = self.popup.take() {
            self.popup_key(popup, &key);
            return;
        }
        if key.code == KeyCode::Left
            && key.modifiers.is_empty()
            && self.can_return_to_sub_agents()
            && let Some((parent, picker)) = self.sub_agent_return.take()
        {
            if let Some(id) = parent {
                self.open_session(id);
            } else {
                self.new_chat();
            }
            self.popup = Some(Popup::Picker(picker));
            self.refresh_session_picker();
            return;
        }
        if self.pending == WINDOW_PREFIX {
            self.pending.clear();
            self.window_key(&key);
            return;
        }
        if self.onboarding_card_visible() && self.focus == Focus::Composer && self.suggest.is_none()
        {
            match key.code {
                KeyCode::Enter if key.modifiers.is_empty() && self.composer.is_empty() => {
                    self.ensure_model_ready();
                    return;
                }
                KeyCode::Esc if key.modifiers.is_empty() => {
                    self.connection.dismissed = true;
                    self.open_sessions();
                    return;
                }
                _ => {}
            }
        }
        if self.global_key(&key) {
            return;
        }
        if self.view == View::Traces {
            self.traces_key(key);
            return;
        }
        // The approval card is modal, as in Claude Code: the run is held
        // until the person answers it.
        if !self.current_approvals().is_empty() {
            self.approval_key(&key);
            return;
        }
        match (self.focus, self.mode) {
            (Focus::Composer, Mode::Insert) => self.insert_key(&key),
            (Focus::Composer, Mode::Normal) => self.normal_key(&key),
            (Focus::Transcript, _) => self.transcript_key(&key),
            (Focus::Sidebar, _) => self.sidebar_key(&key),
        }
    }

    /// Ctrl-C: close what is open, clear the field, stop the turn, and only
    /// then quit, on a second press.
    fn interrupt(&mut self) {
        self.pending.clear();
        if self.command_line.take().is_some() || self.popup.take().is_some() {
            return;
        }
        // Only a send waiting in the field as it is now; a stale wait is
        // dropped and Ctrl-C acts on the field as usual.
        if waits_here(self.submit_waiting.take(), self.field.generation()) {
            self.notify(
                "Send cancelled; the pasted image still goes into the field",
                Tone::Info,
            );
            return;
        }
        // Ctrl-C acts on the top owner of the field only.
        match self.field_owner() {
            ComposerOwner::QueuedEdit { .. } => {
                // Cancels the queued edit: the message keeps its text and
                // the draft set aside when the edit began comes back.
                self.cancel_queued_edit();
                self.suggest = None;
                self.field.insert_snap = false;
                self.quit_armed = None;
                return;
            }
            _ if self.composer.is_empty() => {}
            owner => {
                if *owner == ComposerOwner::Answer {
                    // Clears the answer being typed; it stays an answer.
                    self.composer.snapshot();
                    self.composer.clear();
                } else {
                    // A discarded draft takes its retry key along: the same
                    // text typed later is a new message.
                    self.field.discard_draft(&mut self.composer);
                }
                self.suggest = None;
                // The next edit opens its own undo point, and quitting needs
                // two presses on the empty field from here.
                self.field.insert_snap = false;
                self.quit_armed = None;
                return;
            }
        }
        if self.is_working() {
            self.stop();
            return;
        }
        if self
            .quit_armed
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            self.should_quit = true;
        } else {
            self.quit_armed = Some(Instant::now());
            self.notify("Press Ctrl-C again to quit", Tone::Warn);
        }
    }

    // ------------------------------------------------------------ modes

    pub(crate) fn enter_insert(&mut self) {
        self.mode = Mode::Insert;
        self.field.insert_snap = false;
        self.pending.clear();
    }

    fn enter_normal(&mut self) {
        self.mode = Mode::Normal;
        self.suggest = None;
        self.field.insert_snap = false;
        let at = self.composer.cursor();
        if at > self.composer.line_start(at) {
            self.composer.left();
        }
        self.composer.clamp_normal();
    }

    /// One undo point per insert session, taken before its first change.
    fn begin_edit(&mut self) {
        if !self.field.insert_snap {
            self.composer.snapshot();
            self.field.insert_snap = true;
        }
    }

    pub(crate) fn focus_to(&mut self, focus: Focus) {
        if focus == Focus::Sidebar && !self.show_sidebar {
            return;
        }
        self.focus = focus;
        if focus == Focus::Transcript && self.sel_item.is_none() {
            self.select_last();
        }
        self.view_version += 1;
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order = if self.show_sidebar {
            vec![Focus::Composer, Focus::Transcript, Focus::Sidebar]
        } else {
            vec![Focus::Composer, Focus::Transcript]
        };
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % order.len()
        } else {
            (at + order.len() - 1) % order.len()
        };
        self.focus_to(order[next]);
    }

    fn open_command_line(&mut self) {
        self.pending.clear();
        self.command_line = Some(Composer::default());
    }

    // ---------------------------------------------------------- global

    /// Keys that work from any pane and mode. True when consumed.
    fn global_key(&mut self, key: &KeyEvent) -> bool {
        let typing =
            self.focus == Focus::Composer && self.mode == Mode::Insert && self.view == View::Chat;
        let suggesting = typing && self.suggest.is_some();
        if ctrl(key) {
            match key.code {
                KeyCode::Char('k') => self.open_palette(),
                KeyCode::Char('n') if !suggesting => self.new_chat(),
                KeyCode::Char('p') if !suggesting => self.open_models(),
                KeyCode::Char('g') => self.open_tree(),
                KeyCode::Char('t') => {
                    if self.view == View::Traces {
                        self.view = View::Chat;
                    } else {
                        self.open_traces(None);
                    }
                }
                // In INSERT, Ctrl-w deletes a word, as in vim.
                KeyCode::Char('w') if !typing => self.pending = WINDOW_PREFIX.to_string(),
                KeyCode::Char('s') => self.open_sessions(),
                KeyCode::Char('o') => {
                    self.verbose = !self.verbose;
                    self.view_version += 1;
                }
                _ => return false,
            }
            return true;
        }
        let chat = self.view == View::Chat;
        match key.code {
            KeyCode::F(1) => self.popup = Some(Popup::Help),
            KeyCode::Tab if chat && !suggesting => self.cycle_focus(true),
            KeyCode::BackTab => self.cycle_permission(),
            KeyCode::PageUp if chat => self.scroll += self.cache.page.max(1),
            KeyCode::PageDown if chat => {
                self.scroll = self.scroll.saturating_sub(self.cache.page.max(1));
            }
            _ => return false,
        }
        true
    }

    /// `Ctrl-w` then a direction: sidebar left, transcript up, message
    /// field down; `o` shows or hides the sidebar.
    fn window_key(&mut self, key: &KeyEvent) {
        if self.view == View::Traces {
            match key.code {
                KeyCode::Char('h') | KeyCode::Left => self.traces.focus_tree = false,
                KeyCode::Char('l') | KeyCode::Right if !self.traces.rows.is_empty() => {
                    self.traces.focus_tree = true;
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('h') | KeyCode::Left => self.focus_to(Focus::Sidebar),
            KeyCode::Char('l') | KeyCode::Right if self.focus == Focus::Sidebar => {
                self.focus_to(Focus::Transcript);
            }
            KeyCode::Char('k') | KeyCode::Up => self.focus_to(Focus::Transcript),
            KeyCode::Char('j') | KeyCode::Down => self.focus_to(Focus::Composer),
            KeyCode::Char('w') | KeyCode::Char('W') => {
                self.cycle_focus(!key.modifiers.contains(KeyModifiers::SHIFT))
            }
            KeyCode::Char('o') => {
                self.show_sidebar = !self.show_sidebar;
                if !self.show_sidebar && self.focus == Focus::Sidebar {
                    self.focus_to(Focus::Composer);
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------- insert

    fn insert_key(&mut self, key: &KeyEvent) {
        if self.ask_key(key) {
            return;
        }
        if is_image_paste(key) {
            self.paste_clipboard_image();
            return;
        }
        let newline = (key.code == KeyCode::Enter
            && (alt(key) || key.modifiers.contains(KeyModifiers::SHIFT)))
            || (ctrl(key) && key.code == KeyCode::Char('j'));
        if let Some(suggest) = self.suggest.as_mut() {
            let last = suggest.items.len().saturating_sub(1);
            match key.code {
                KeyCode::Up => {
                    suggest.sel = suggest.sel.saturating_sub(1);
                    return;
                }
                KeyCode::Char('p') if ctrl(key) => {
                    suggest.sel = suggest.sel.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    suggest.sel = (suggest.sel + 1).min(last);
                    return;
                }
                KeyCode::Char('n') if ctrl(key) => {
                    suggest.sel = (suggest.sel + 1).min(last);
                    return;
                }
                // Alt/Shift-Enter is a new line even with suggestions open.
                KeyCode::Tab | KeyCode::Enter if !suggest.items.is_empty() && !newline => {
                    self.begin_edit();
                    self.accept_suggest();
                    return;
                }
                KeyCode::Esc => {
                    self.suggest = None;
                    if !self.vim {
                        return;
                    }
                }
                _ => {}
            }
        }
        if key.code == KeyCode::Esc {
            if self.vim {
                self.enter_normal();
            } else if self.is_working() {
                self.stop();
            }
            return;
        }
        if newline {
            self.begin_edit();
            self.composer.insert('\n');
            // A new line ends the word a suggestion completes.
            self.suggest = None;
            return;
        }
        match key.code {
            KeyCode::Enter => {
                self.submit();
                self.field.insert_snap = false;
                return;
            }
            // History and queued edits belong to the draft; in an edit or an
            // answer, Up and Down only move the cursor.
            KeyCode::Up if !self.field.on_draft() => self.composer.up(),
            KeyCode::Down if !self.field.on_draft() => self.composer.down(),
            KeyCode::Up => {
                if self.composer.is_empty()
                    && self.field.history_pos.is_none()
                    && self.edit_last_queued()
                {
                    return;
                }
                if self.composer.on_first_line()
                    && (self.composer.is_empty() || self.field.history_pos.is_some())
                {
                    self.history_back();
                } else {
                    self.composer.up();
                }
            }
            KeyCode::Down => {
                if self.field.history_pos.is_some() && self.composer.on_last_line() {
                    self.history_forward();
                } else {
                    self.composer.down();
                }
            }
            KeyCode::Left if ctrl(key) || alt(key) => {
                let to = self.composer.prev_word_start(self.composer.cursor(), false);
                self.composer.set_cursor(to);
            }
            KeyCode::Right if ctrl(key) || alt(key) => {
                let to = self.composer.next_word_start(self.composer.cursor(), false);
                self.composer.set_cursor(to);
            }
            KeyCode::Left => self.composer.left(),
            KeyCode::Right => self.composer.right(),
            KeyCode::Home => self.composer.home(),
            KeyCode::End => self.composer.end(),
            KeyCode::Char('a') if ctrl(key) => self.composer.home(),
            KeyCode::Char('e') if ctrl(key) => self.composer.end(),
            KeyCode::Char('w') if ctrl(key) => {
                self.begin_edit();
                self.composer.delete_word_back();
            }
            KeyCode::Char('u') if ctrl(key) => {
                self.begin_edit();
                self.composer.delete_to_line_start();
            }
            KeyCode::Char('h') if ctrl(key) => {
                self.begin_edit();
                self.composer.erase_back();
            }
            KeyCode::Backspace if alt(key) => {
                self.begin_edit();
                self.composer.delete_word_back();
            }
            KeyCode::Backspace => {
                self.begin_edit();
                self.composer.erase_back();
            }
            KeyCode::Delete => {
                self.begin_edit();
                self.composer.erase_forward();
            }
            KeyCode::Char(c) if !ctrl(key) && !alt(key) => {
                self.begin_edit();
                self.composer.insert(c);
            }
            _ => return,
        }
        self.update_suggest();
    }

    /// The approval card: 1/y allow once, 2/a allow for the session, 3/n
    /// deny and tell the agent what to do instead; j/k and Enter too. A call
    /// held for a folder has no choice for the session, so 2 denies it.
    fn approval_key(&mut self, key: &KeyEvent) {
        let choices = self
            .current_approvals()
            .first()
            .map_or(&[][..], |approval| card_choices(approval));
        let letter = |decision| choices.iter().position(|choice| *choice == decision);
        let choice = match key.code {
            KeyCode::Char('1') => Some(0),
            KeyCode::Char('2') => Some(1),
            KeyCode::Char('3') => Some(2),
            KeyCode::Char('y') => letter(Decision::Allow),
            KeyCode::Char('a') => letter(Decision::AllowForSession),
            KeyCode::Char('n') => letter(Decision::Deny),
            _ => None,
        };
        if let Some(choice) = choice {
            return self.resolve_approval(choice);
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.approval_sel = self.approval_sel.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.approval_sel = (self.approval_sel + 1).min(choices.len().saturating_sub(1))
            }
            KeyCode::Enter => self.resolve_approval(self.approval_sel),
            _ => {}
        }
    }

    /// Scroll the selected request's arguments in the approvals popup. The
    /// drawing clamps it, and resets it for a request that fits whole.
    pub(crate) fn scroll_approval_detail(&mut self, down: bool, lines: usize) {
        self.approval_detail_scroll = if down {
            self.approval_detail_scroll.saturating_add(lines)
        } else {
            self.approval_detail_scroll.saturating_sub(lines)
        };
    }

    /// ↑ on an empty field rewrites the last message waiting: the last one
    /// held back for the chosen mode, else the last in the engine's queue.
    fn edit_last_queued(&mut self) -> bool {
        // Only over the draft: in an edit or an answer, ↑ is not an edit.
        if !self.field.on_draft() {
            return false;
        }
        let last = match self.held_messages().last() {
            Some(held) => Some((held.id.clone(), held.text.clone())),
            None => {
                let queued = self.queued.iter().rev().find(|q| q.is_direct()).cloned();
                // A queued message went out with its images: they come back
                // into the store under fresh numbers, which its text now
                // names, so saving the edit sends them again.
                queued.map(|q| {
                    let text =
                        images::import_message(&mut self.images, &q.text(), &q.image_blocks());
                    (q.entry_id, text)
                })
            }
        };
        let Some((entry_id, text)) = last else {
            return false;
        };
        self.begin_queued_edit(entry_id, &text);
        self.notify(
            "Editing the queued message · Enter saves · Ctrl-C cancels",
            Tone::Info,
        );
        true
    }

    fn history_back(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let pos = match self.field.history_pos {
            Some(0) => 0,
            Some(p) => p - 1,
            None => self.history.len() - 1,
        };
        self.field
            .recall(&mut self.composer, Some(pos), &self.history[pos]);
    }

    fn history_forward(&mut self) {
        match self.field.history_pos {
            Some(p) if p + 1 < self.history.len() => {
                self.field
                    .recall(&mut self.composer, Some(p + 1), &self.history[p + 1]);
            }
            _ => self.field.recall(&mut self.composer, None, ""),
        }
    }

    // ---------------------------------------------------------- normal

    fn normal_key(&mut self, key: &KeyEvent) {
        if self.ask_key(key) {
            return;
        }
        if is_image_paste(key) {
            self.pending.clear();
            self.paste_clipboard_image();
            return;
        }
        if ctrl(key) {
            match key.code {
                KeyCode::Char('r') => {
                    self.composer.redo();
                    self.composer.clamp_normal();
                }
                KeyCode::Char('d') => self.scroll = self.scroll.saturating_sub(self.cache.page / 2),
                KeyCode::Char('u') => self.scroll += self.cache.page / 2,
                _ => {}
            }
            self.pending.clear();
            return;
        }
        if key.code == KeyCode::Esc {
            self.pending.clear();
            return;
        }
        let Some(c) = normal_char(key) else {
            return;
        };
        let Some((count, sequence)) = parse_pending(&mut self.pending, c) else {
            return;
        };
        if self.normal_command(&sequence, count) {
            self.pending = sequence;
            if count > 1 {
                self.pending.insert_str(0, &count.to_string());
            }
        } else {
            self.pending.clear();
        }
    }

    /// Run one normal-mode command. True when it waits for more keys.
    fn normal_command(&mut self, sequence: &str, count: usize) -> bool {
        let mut chars = sequence.chars();
        let first = chars.next().unwrap_or(' ');
        let second = chars.next();
        match (first, second) {
            ('d' | 'c' | 'y' | 'g' | 'r', None) => return true,
            ('i', None) => self.enter_insert(),
            ('a', None) => {
                let at = self.composer.cursor();
                if at < self.composer.line_end(at) {
                    self.composer.right();
                }
                self.enter_insert();
            }
            ('I', None) => {
                let to = self.composer.first_non_blank(self.composer.cursor());
                self.composer.set_cursor(to);
                self.enter_insert();
            }
            ('A', None) => {
                self.composer.end();
                self.enter_insert();
            }
            ('o' | 'O', None) => {
                self.composer.snapshot();
                let at = self.composer.cursor();
                if first == 'o' {
                    let end = self.composer.line_end(at);
                    self.composer.insert_at(end, "\n");
                } else {
                    let start = self.composer.line_start(at);
                    self.composer.insert_at(start, "\n");
                    self.composer.set_cursor(start);
                }
                self.enter_insert();
                self.field.insert_snap = true;
            }
            ('h', None) => {
                let at = self.composer.cursor();
                let start = self.composer.line_start(at);
                self.composer
                    .set_cursor(at.saturating_sub(count).max(start));
            }
            ('l', None) => {
                let at = self.composer.cursor();
                self.composer.set_cursor(at + count);
                if self.composer.line_start(self.composer.cursor()) != self.composer.line_start(at)
                {
                    self.composer.set_cursor(self.composer.line_end(at));
                }
                self.composer.clamp_normal();
            }
            ('j', None) => {
                for _ in 0..count {
                    if self.composer.on_last_line() {
                        if self.field.on_draft() && self.field.history_pos.is_some() {
                            self.history_forward();
                        }
                        break;
                    }
                    self.composer.down();
                }
                self.composer.clamp_normal();
            }
            ('k', None) => {
                for _ in 0..count {
                    if self.composer.on_first_line() {
                        // As with INSERT's Up: history replaces only an empty
                        // draft or one already showing history; never an edit
                        // or an answer.
                        if self.field.on_draft()
                            && (self.composer.is_empty() || self.field.history_pos.is_some())
                        {
                            self.history_back();
                        }
                        break;
                    }
                    self.composer.up();
                }
                self.composer.clamp_normal();
            }
            ('w' | 'W' | 'b' | 'B' | 'e' | 'E', None) => {
                let big = first.is_ascii_uppercase();
                for _ in 0..count {
                    let at = self.composer.cursor();
                    let to = match first.to_ascii_lowercase() {
                        'w' => self.composer.next_word_start(at, big),
                        'b' => self.composer.prev_word_start(at, big),
                        _ => self.composer.word_end(at, big),
                    };
                    self.composer
                        .set_cursor(to.min(self.composer.len().saturating_sub(1)));
                }
            }
            ('0', None) => self.composer.home(),
            ('^', None) => {
                let to = self.composer.first_non_blank(self.composer.cursor());
                self.composer.set_cursor(to);
            }
            ('$', None) => {
                self.composer.end();
                self.composer.clamp_normal();
            }
            ('G', None) => {
                self.composer.set_cursor(self.composer.len());
                self.composer.clamp_normal();
            }
            ('g', Some('g')) => self.composer.set_cursor(0),
            ('x' | 'X' | 's', None) => {
                let at = self.composer.cursor();
                let (start, end) = if first == 'X' {
                    (
                        at.saturating_sub(count).max(self.composer.line_start(at)),
                        at,
                    )
                } else {
                    (at, (at + count).min(self.composer.line_end(at)))
                };
                let removed = start < end;
                if removed {
                    self.composer.snapshot();
                    self.register = self.composer.delete_range(start, end);
                    self.register_linewise = false;
                }
                if first == 's' {
                    self.enter_insert();
                    // Only a deletion took the undo point this insert shares.
                    self.field.insert_snap = removed;
                } else {
                    self.composer.clamp_normal();
                }
            }
            ('D' | 'C', None) => {
                self.composer.snapshot();
                let at = self.composer.cursor();
                let end = self.composer.line_end(at);
                self.register = self.composer.delete_range(at, end);
                self.register_linewise = false;
                if first == 'C' {
                    self.enter_insert();
                    self.field.insert_snap = true;
                } else {
                    self.composer.clamp_normal();
                }
            }
            ('S', None) | ('c', Some('c')) => {
                self.composer.snapshot();
                let at = self.composer.cursor();
                let start = self.composer.line_start(at);
                let end = self.composer.line_end(at);
                self.register = self.composer.delete_range(start, end);
                self.register_linewise = true;
                self.enter_insert();
                self.field.insert_snap = true;
            }
            ('d', Some('d')) => self.delete_lines(count),
            ('y', Some('y')) | ('Y', None) => self.yank_lines(count),
            ('d' | 'c' | 'y', Some(motion)) => {
                self.operate(first, motion, count);
            }
            ('p' | 'P', None) => self.paste(first == 'p', count),
            ('u', None) => {
                for _ in 0..count {
                    if !self.composer.undo() {
                        break;
                    }
                }
                self.composer.clamp_normal();
            }
            ('r', Some(with)) if with != '\n' => {
                if self
                    .composer
                    .char_at(self.composer.cursor())
                    .is_some_and(|c| c != '\n')
                {
                    self.composer.snapshot();
                    self.composer.replace_char(with);
                }
            }
            ('~', None) => {
                let at = self.composer.cursor();
                if let Some(c) = self.composer.char_at(at).filter(|c| *c != '\n') {
                    self.composer.snapshot();
                    let flipped: String = if c.is_uppercase() {
                        c.to_lowercase().collect()
                    } else {
                        c.to_uppercase().collect()
                    };
                    self.composer.delete_range(at, at + 1);
                    self.composer.insert_at(at, &flipped);
                    self.composer.clamp_normal();
                }
            }
            ('J', None) => {
                let end = self.composer.line_end(self.composer.cursor());
                if end < self.composer.len() {
                    self.composer.snapshot();
                    self.composer.delete_range(end, end + 1);
                    self.composer.insert_at(end, " ");
                    self.composer.set_cursor(end);
                }
            }
            ('\n', None) => {
                self.submit();
                self.enter_insert();
            }
            (':', None) => self.open_command_line(),
            ('?', None) => self.popup = Some(Popup::Help),
            _ => {}
        }
        false
    }

    /// `d`, `c` or `y` over a motion.
    fn operate(&mut self, op: char, motion: char, count: usize) {
        let at = self.composer.cursor();
        let big = motion.is_ascii_uppercase();
        let line_start = self.composer.line_start(at);
        let line_end = self.composer.line_end(at);
        let on_blank = self.composer.char_at(at).is_none_or(char::is_whitespace);
        let (start, end) = match motion {
            // `cw` changes to the end of the word, like `ce`.
            'w' | 'W' if op == 'c' && !on_blank => {
                let mut end = if self.composer.at_word_end(at, big) {
                    at
                } else {
                    self.composer.word_end(at, big)
                };
                for _ in 1..count {
                    end = self.composer.word_end(end, big);
                }
                (at, end + 1)
            }
            'w' | 'W' => {
                let mut to = at;
                for _ in 0..count {
                    to = self.composer.next_word_start(to, big);
                }
                (at, to.min(line_end.max(at + 1)))
            }
            'b' | 'B' => {
                let mut to = at;
                for _ in 0..count {
                    to = self.composer.prev_word_start(to, big);
                }
                (to, at)
            }
            'e' | 'E' => {
                let mut to = at;
                for _ in 0..count {
                    to = self.composer.word_end(to, big);
                }
                (at, to + 1)
            }
            '$' => (at, line_end),
            '0' => (line_start, at),
            '^' => {
                let first = self.composer.first_non_blank(at);
                (first.min(at), first.max(at))
            }
            'h' => (at.saturating_sub(count).max(line_start), at),
            'l' => (at, (at + count).min(line_end)),
            _ => return,
        };
        match op {
            'y' => {
                self.register = self.composer.slice(start, end);
                self.register_linewise = false;
                self.composer.set_cursor(start);
            }
            _ => {
                self.composer.snapshot();
                self.register = self.composer.delete_range(start, end);
                self.register_linewise = false;
                if op == 'c' {
                    self.enter_insert();
                    self.field.insert_snap = true;
                } else {
                    self.composer.clamp_normal();
                }
            }
        }
    }

    fn delete_lines(&mut self, count: usize) {
        if self.composer.is_empty() {
            return;
        }
        self.composer.snapshot();
        self.register = delete_source_lines(&mut self.composer, count);
        self.register_linewise = true;
        let to = self.composer.first_non_blank(self.composer.cursor());
        self.composer.set_cursor(to);
        self.composer.clamp_normal();
    }

    fn yank_lines(&mut self, count: usize) {
        let mut at = self.composer.cursor();
        let mut lines = Vec::new();
        for _ in 0..count {
            let start = self.composer.line_start(at);
            let end = self.composer.line_end(at);
            lines.push(self.composer.slice(start, end));
            if end >= self.composer.len() {
                break;
            }
            at = end + 1;
        }
        self.register = lines.join("\n");
        self.register_linewise = true;
    }

    fn paste(&mut self, after: bool, count: usize) {
        // A yanked blank line is an empty linewise register, and pastes a
        // blank line; only an empty characterwise one has nothing to add.
        if self.register.is_empty() && !self.register_linewise {
            return;
        }
        self.composer.snapshot();
        let at = self.composer.cursor();
        if self.register_linewise {
            let block = vec![self.register.clone(); count].join("\n");
            if self.composer.is_empty() && !self.register.is_empty() {
                self.composer.insert_at(0, &block);
                self.composer.set_cursor(0);
            } else if after {
                let end = self.composer.line_end(at);
                self.composer.insert_at(end, &format!("\n{block}"));
                self.composer.set_cursor(end + 1);
            } else {
                let start = self.composer.line_start(at);
                self.composer.insert_at(start, &format!("{block}\n"));
                self.composer.set_cursor(start);
            }
        } else {
            let block = self.register.repeat(count);
            let position = if after && at < self.composer.line_end(at) {
                at + 1
            } else {
                at
            };
            self.composer.insert_at(position, &block);
            let last = position + block.chars().count();
            self.composer.set_cursor(last.saturating_sub(1));
        }
        self.composer.clamp_normal();
    }

    // ------------------------------------------------------ command line

    fn command_line_key(&mut self, key: &KeyEvent) {
        let Some(input) = self.command_line.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.command_line = None,
            KeyCode::Enter => {
                let line = input.text();
                self.command_line = None;
                self.run_ex(&line);
            }
            KeyCode::Backspace if input.is_empty() => self.command_line = None,
            KeyCode::Backspace => input.backspace(),
            KeyCode::Tab if input.is_empty() => {
                self.command_line = None;
                self.open_palette();
            }
            KeyCode::Tab => {
                let text = input.text();
                if !text.contains(' ')
                    && let Some(name) = super::COMMANDS
                        .iter()
                        .map(|row| row.0)
                        .chain(["palette"])
                        .filter(|name| !name.contains(' '))
                        .filter(|name| name.starts_with(text.as_str()))
                        .min()
                {
                    input.set(&format!("{name} "));
                }
            }
            KeyCode::Left => input.left(),
            KeyCode::Right => input.right(),
            KeyCode::Home => input.home(),
            KeyCode::End => input.end(),
            KeyCode::Char('u') if ctrl(key) => input.delete_to_line_start(),
            KeyCode::Char('w') if ctrl(key) => input.delete_word_back(),
            KeyCode::Char(c) if !ctrl(key) => input.insert(c),
            _ => {}
        }
    }

    fn run_ex(&mut self, line: &str) {
        let line = line.trim().trim_start_matches(':').trim();
        if line.is_empty() {
            self.open_palette();
            return;
        }
        let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        if !self.ex_command(name, rest.trim()) {
            self.notify(format!("Not a command: :{name}"), Tone::Error);
        }
    }

    /// `:commands` and the `/commands` typed in the message field. False
    /// when the name is not one.
    pub(crate) fn ex_command(&mut self, name: &str, rest: &str) -> bool {
        match name {
            "q" | "q!" | "qa" | "qa!" | "quit" | "exit" | "wq" | "x" => self.should_quit = true,
            "new" | "enew" => self.new_chat(),
            "sessions" | "ls" => self.open_sessions(),
            "permissions" | "perm" if rest == "off" => self.clear_permission_choice(),
            "permissions" | "perm" => match PERMISSION_MODES.iter().find(|m| **m == rest) {
                Some(&"full") => {
                    self.popup = Some(Popup::Confirm {
                        message: "Full mode runs every call without asking. Turn it on?"
                            .to_string(),
                        action: ConfirmAction::FullMode,
                    });
                }
                Some(mode) => self.set_permission(mode),
                None => self.cycle_permission(),
            },
            "e" | "edit" | "open" => {
                if rest.is_empty() {
                    self.open_sessions();
                } else {
                    self.open_session(rest.to_string());
                }
            }
            "connect" => self.open_connect(),
            "model" | "m" => {
                self.open_models();
                self.prefill_picker(rest);
            }
            "effort" => match EFFORTS.iter().find(|e| **e == rest) {
                Some(effort) => self.choose(Purpose::Effort, (*effort).to_string()),
                None => self.open_efforts(),
            },
            "agent" => {
                if self.agents.iter().any(|a| a.id == rest) {
                    self.choose(Purpose::Agent, rest.to_string());
                } else {
                    self.open_agents();
                    self.prefill_picker(rest);
                }
            }
            "compact" => self.compact(rest),
            "rename" => {
                if rest.is_empty() {
                    self.open_rename();
                } else {
                    self.rename_current(rest);
                }
            }
            "tree" => self.open_tree(),
            "traces" if rest == "session" || rest == "this" => self.run_command("traces this"),
            "traces" => self.open_traces(None),
            "commands" | "palette" => self.open_palette(),
            "h" | "help" => self.popup = Some(Popup::Help),
            "artifacts" | "changes" | "side" | "side-close" | "side-keep" | "summarize"
            | "bring-back" | "fork" | "approvals" | "queue" | "parent" | "reload" | "sidebar"
            | "stop" | "delete" => {
                self.run_command(name);
            }
            _ => return false,
        }
        true
    }

    fn prefill_picker(&mut self, query: &str) {
        if let Some(Popup::Picker(picker)) = self.popup.as_mut() {
            picker.query = query.to_string();
        }
    }

    fn rename_current(&mut self, title: &str) {
        let Some(session_id) = self.current.clone() else {
            self.notify("No conversation to rename", Tone::Warn);
            return;
        };
        if let Some(meta) = self
            .sessions
            .rows_mut()
            .iter_mut()
            .find(|s| s.session_id == session_id)
        {
            meta.title = title.to_string();
        }
        self.act(
            "session::set-meta",
            json!({ "session_id": session_id, "title": title }),
            "Conversation renamed",
            None,
        );
    }

    // ------------------------------------------------------ transcript

    pub(crate) fn select_last(&mut self) {
        self.sel_item = self.items.len().checked_sub(1);
        self.reveal_selection = true;
    }

    pub(super) fn selected_item(&self) -> Option<&Item> {
        self.sel_item.and_then(|i| self.items.get(i))
    }

    pub(super) fn toggle_selected(&mut self, open: Option<bool>) {
        let Some(item) = self.selected_item() else {
            return;
        };
        if !item.expandable() {
            return;
        }
        let key = item.key().to_string();
        let elided = item.elided_entries();
        let expand = open.unwrap_or(!self.expanded.contains(&key));
        if expand {
            self.expanded.insert(key);
            if !elided.is_empty() {
                self.fetch_entries(elided);
            }
        } else {
            self.expanded.remove(&key);
        }
        self.reveal_selection = true;
    }

    fn expand_all(&mut self, open: bool) {
        if !open {
            self.expanded.clear();
            return;
        }
        let mut elided = Vec::new();
        for item in &self.items {
            if item.expandable() {
                self.expanded.insert(item.key().to_string());
            }
            elided.extend(item.elided_entries());
        }
        self.fetch_entries(elided);
    }

    /// Move the selection to the previous (`-1`) or next user message.
    fn jump_turn(&mut self, direction: isize) {
        let len = self.items.len() as isize;
        let mut i = self.sel_item.map_or(len, |s| s as isize) + direction;
        while (0..len).contains(&i) {
            if matches!(self.items[i as usize], Item::User { .. }) {
                self.sel_item = Some(i as usize);
                self.reveal_selection = true;
                return;
            }
            i += direction;
        }
    }

    fn transcript_key(&mut self, key: &KeyEvent) {
        let page = self.cache.page.max(2);
        if ctrl(key) {
            match key.code {
                KeyCode::Char('d') => self.scroll = self.scroll.saturating_sub(page / 2),
                KeyCode::Char('u') => self.scroll += page / 2,
                KeyCode::Char('f') => self.scroll = self.scroll.saturating_sub(page),
                KeyCode::Char('b') => self.scroll += page,
                KeyCode::Char('e') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Char('y') => self.scroll += 1,
                _ => {}
            }
            self.pending.clear();
            return;
        }
        if matches!(key.code, KeyCode::Esc) {
            self.pending.clear();
            self.focus_to(Focus::Composer);
            return;
        }
        let c = match key.code {
            KeyCode::Char(' ') => '\n',
            _ => match normal_char(key) {
                Some(c) => c,
                None => return,
            },
        };
        let Some((count, sequence)) = parse_pending(&mut self.pending, c) else {
            return;
        };
        let len = self.items.len();
        let last = len.saturating_sub(1);
        let mut chars = sequence.chars();
        let first = chars.next().unwrap_or(' ');
        match (first, chars.next()) {
            ('g' | 'z', None) => {
                self.pending = sequence;
                return;
            }
            ('j', None) => {
                self.sel_item = Some(self.sel_item.map_or(last, |i| (i + count).min(last)));
                self.reveal_selection = true;
            }
            ('k', None) => {
                self.sel_item = Some(self.sel_item.map_or(last, |i| i.saturating_sub(count)));
                self.reveal_selection = true;
            }
            ('g', Some('g')) | ('0', None) => {
                self.sel_item = (len > 0).then_some(0);
                self.reveal_selection = true;
                if self.transcript.has_more && !self.transcript.loading_older {
                    self.load_tail(true);
                }
            }
            ('G', None) | ('$', None) => {
                self.select_last();
                self.scroll = 0;
            }
            ('{', None) => self.jump_turn(-1),
            ('}', None) => self.jump_turn(1),
            ('\n', None) | ('z', Some('a')) => self.toggle_selected(None),
            ('l', None) | ('z', Some('o')) => self.toggle_selected(Some(true)),
            ('h', None) | ('z', Some('c')) => self.toggle_selected(Some(false)),
            ('z', Some('R')) => self.expand_all(true),
            ('z', Some('M')) => self.expand_all(false),
            ('o', None) | ('g', Some('d')) => {
                let child = self.selected_item().and_then(|item| match item {
                    Item::Call(call) => call.child_session(),
                    _ => None,
                });
                match child {
                    Some(id) => self.open_session(id),
                    None => self.notify(
                        "Select a harness::spawn call to open its sub-agent",
                        Tone::Info,
                    ),
                }
            }
            ('s', None) => self.side_command("side"),
            ('t', None) => {
                if let Some(id) = self.current.clone() {
                    self.open_traces(Some(id));
                }
            }
            ('i' | 'a' | 'I' | 'A', None) => {
                self.focus_to(Focus::Composer);
                if first == 'A' {
                    self.composer.set_cursor(self.composer.len());
                }
                self.enter_insert();
            }
            ('q', None) => self.focus_to(Focus::Composer),
            (':', None) => self.open_command_line(),
            ('?', None) => self.popup = Some(Popup::Help),
            _ => {}
        }
        self.pending.clear();
        self.view_version += 1;
    }

    // --------------------------------------------------------- sidebar

    fn sidebar_id(&self) -> Option<String> {
        self.sidebar_sessions()
            .get(self.sidebar_sel)
            .map(|s| s.session_id.clone())
    }

    fn sidebar_key(&mut self, key: &KeyEvent) {
        let last = self.sidebar_sessions().len().saturating_sub(1);
        if ctrl(key) {
            let half = (self.cache.page / 2).max(1);
            match key.code {
                KeyCode::Char('d') => self.sidebar_sel = (self.sidebar_sel + half).min(last),
                KeyCode::Char('u') => self.sidebar_sel = self.sidebar_sel.saturating_sub(half),
                _ => {}
            }
            self.pending.clear();
            return;
        }
        if key.code == KeyCode::Esc {
            self.pending.clear();
            self.focus_to(Focus::Composer);
            return;
        }
        let Some(c) = normal_char(key) else {
            return;
        };
        let Some((count, sequence)) = parse_pending(&mut self.pending, c) else {
            return;
        };
        let mut chars = sequence.chars();
        let first = chars.next().unwrap_or(' ');
        match (first, chars.next()) {
            ('g' | 'd' | 'c', None) => {
                self.pending = sequence;
                return;
            }
            ('j', None) => self.sidebar_sel = (self.sidebar_sel + count).min(last),
            ('k', None) => self.sidebar_sel = self.sidebar_sel.saturating_sub(count),
            ('g', Some('g')) => self.sidebar_sel = 0,
            ('G', None) => self.sidebar_sel = last,
            ('\n' | 'l', None) => {
                if let Some(id) = self.sidebar_id() {
                    self.open_session(id);
                }
            }
            ('n' | 'o', None) => self.new_chat(),
            ('r', None) | ('c', Some('w')) => {
                if let Some(session_id) = self.sidebar_id() {
                    let mut input = Composer::default();
                    input.set(&self.session_title(&session_id));
                    self.popup = Some(Popup::Rename { input, session_id });
                }
            }
            ('d', Some('d')) | ('x', None) => {
                if let Some(id) = self.sidebar_id() {
                    self.confirm_delete(id);
                }
            }
            ('R', None) => self.run_command("reload"),
            ('i' | 'a' | 'q', None) => {
                self.focus_to(Focus::Composer);
                self.enter_insert();
            }
            (':', None) => self.open_command_line(),
            ('?', None) => self.popup = Some(Popup::Help),
            _ => {}
        }
        self.pending.clear();
    }

    // ---------------------------------------------------------- traces

    fn traces_key(&mut self, key: KeyEvent) {
        if !self.traces.editing_filter && !ctrl(&key) {
            match key.code {
                KeyCode::Char(':') => return self.open_command_line(),
                KeyCode::Char('?') => {
                    self.popup = Some(Popup::Help);
                    return;
                }
                KeyCode::Char('g') => {
                    if self.pending == "g" {
                        self.pending.clear();
                        self.traces.jump(true);
                    } else {
                        self.pending = "g".to_string();
                    }
                    return;
                }
                _ => self.pending.clear(),
            }
        }
        match self.traces.on_key(key) {
            traces::Action::None => {}
            traces::Action::Reload => self.load_traces(),
            traces::Action::LoadTree {
                trace_id,
                generation,
            } => self.load_trace_tree(trace_id, generation),
            traces::Action::Close => self.view = View::Chat,
        }
    }

    // ---------------------------------------------------------- popups

    fn popup_key(&mut self, popup: Popup, key: &KeyEvent) {
        match popup {
            Popup::Connect(dialog) => self.connect_key(dialog, key),
            Popup::Help => {}
            Popup::Review {
                file,
                hunks,
                layout,
                mut at,
                mut scroll,
                back,
            } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.popup = Some(Popup::Picker(back));
                        return;
                    }
                    KeyCode::Left | KeyCode::Char('[') => {
                        at = at.saturating_sub(1);
                        scroll = 0;
                    }
                    KeyCode::Right | KeyCode::Char(']') => {
                        at = (at + 1).min(hunks.len().saturating_sub(1));
                        scroll = 0;
                    }
                    KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                    KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                    KeyCode::PageUp => scroll = scroll.saturating_sub(10),
                    KeyCode::PageDown => scroll = scroll.saturating_add(10),
                    KeyCode::Char('s') => {
                        if let Some(h) = hunks.get(at) {
                            self.ask_about_hunk(&file, h, at, back.ticket);
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(h) = hunks.get(at) {
                            self.jump_here(h.entry.clone());
                            return;
                        }
                    }
                    _ => {}
                }
                self.popup = Some(Popup::Review {
                    file,
                    hunks,
                    layout,
                    at,
                    scroll,
                    back,
                });
            }
            Popup::Picker(mut picker) => {
                let old_query = picker.query.clone();
                let up = matches!(key.code, KeyCode::Up)
                    || (ctrl(key) && matches!(key.code, KeyCode::Char('k' | 'p')));
                let down = matches!(key.code, KeyCode::Down)
                    || (ctrl(key) && matches!(key.code, KeyCode::Char('j' | 'n')));
                if up {
                    picker.sel = picker.sel.saturating_sub(1);
                } else if down {
                    let len = picker.filtered().len();
                    picker.sel = (picker.sel + 1).min(len.saturating_sub(1));
                } else {
                    match key.code {
                        KeyCode::Left | KeyCode::Esc if picker.back.is_some() => {
                            self.popup = picker.back.map(|back| Popup::Picker(*back));
                            self.refresh_session_picker();
                            return;
                        }
                        KeyCode::Esc => return,
                        KeyCode::Char('L') | KeyCode::Right
                            if picker.purpose == Purpose::Session =>
                        {
                            if let Some(root) = picker.chosen().map(|row| row.value.clone()) {
                                picker = self.sub_agents_picker(picker, &root);
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(item) = picker.chosen() {
                                let value = item.value.clone();
                                if matches!(picker.purpose, Purpose::Artifacts | Purpose::Changes) {
                                    self.open_row(picker, &value);
                                } else if matches!(
                                    picker.purpose,
                                    Purpose::SubAgents | Purpose::Tree
                                ) {
                                    let origin =
                                        self.aside_parent.clone().or_else(|| self.current.clone());
                                    self.open_session(value);
                                    self.sub_agent_return = Some((origin, picker));
                                } else {
                                    self.choose(picker.purpose, value);
                                }
                            } else {
                                self.popup = Some(Popup::Picker(picker));
                            }
                            return;
                        }
                        KeyCode::Backspace => {
                            picker.query.pop();
                            picker.sel = 0;
                        }
                        KeyCode::Char('u') if ctrl(key) => {
                            picker.query.clear();
                            picker.sel = 0;
                        }
                        KeyCode::Char(c) if !ctrl(key) => {
                            picker.query.push(c);
                            picker.sel = 0;
                        }
                        _ => {}
                    }
                }
                let changed = picker.query != old_query;
                self.popup = Some(Popup::Picker(picker));
                if changed {
                    self.search_changed();
                }
            }
            Popup::Detail {
                title,
                body,
                mut scroll,
                layout,
                preview,
                back,
                entry,
            } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.popup = Some(Popup::Picker(back));
                        return;
                    }
                    KeyCode::Enter if entry.is_some() => {
                        self.jump_here(entry.unwrap_or_default());
                        return;
                    }
                    KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                    KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                    KeyCode::PageDown => scroll = scroll.saturating_add(10),
                    KeyCode::PageUp => scroll = scroll.saturating_sub(10),
                    _ => {}
                }
                self.popup = Some(Popup::Detail {
                    title,
                    body,
                    scroll,
                    layout,
                    preview,
                    back,
                    entry,
                });
            }
            Popup::Approvals { key: mut selected } => {
                let before = selected.clone();
                let index = selected.as_ref().and_then(|k| self.approval_index(k));
                let last = self.approvals.len().saturating_sub(1);
                let mut decision = None;
                match key.code {
                    // Ctrl-D/Ctrl-U scroll, so they come before `d` (deny).
                    KeyCode::Char('d') if ctrl(key) => self.scroll_approval_detail(true, 10),
                    KeyCode::Char('u') if ctrl(key) => self.scroll_approval_detail(false, 10),
                    KeyCode::PageDown => self.scroll_approval_detail(true, 10),
                    KeyCode::PageUp => self.scroll_approval_detail(false, 10),
                    KeyCode::Char('y' | 'a') if !ctrl(key) => decision = Some(Decision::Allow),
                    KeyCode::Enter => decision = Some(Decision::Allow),
                    KeyCode::Char('n' | 'd') if !ctrl(key) => decision = Some(Decision::Deny),
                    KeyCode::Up | KeyCode::Char('k') => {
                        let to = index.map_or(0, |i| i.saturating_sub(1));
                        selected = self.approvals.get(to).map(approval_key);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let to = index.map_or(0, |i| (i + 1).min(last));
                        selected = self.approvals.get(to).map(approval_key);
                    }
                    KeyCode::Esc | KeyCode::Char('q') => return,
                    _ => {}
                }
                if let Some(decision) = decision {
                    match index.and_then(|i| self.approvals.get(i).cloned()) {
                        // It stays selected, with why it can't be allowed yet.
                        Some(approval) if !self.may_decide(&approval, decision) => {}
                        Some(approval) => {
                            self.decide(approval, decision);
                            // The next request takes the decided one's row.
                            let to = index
                                .unwrap_or(0)
                                .min(self.approvals.len().saturating_sub(1));
                            selected = self.approvals.get(to).map(approval_key);
                        }
                        None => {
                            // The request on screen was answered elsewhere:
                            // this press must not decide another one.
                            selected = self.approvals.first().map(approval_key);
                            if selected.is_some() {
                                self.notify(
                                    "That request is no longer pending; the first one is selected, press again to decide",
                                    Tone::Warn,
                                );
                            }
                        }
                    }
                }
                if selected != before {
                    self.approval_detail_scroll = 0;
                }
                if !self.approvals.is_empty() {
                    self.popup = Some(Popup::Approvals { key: selected });
                }
            }
            Popup::Confirm { message, action } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => match action {
                    ConfirmAction::FullMode => self.set_permission("full"),
                    ConfirmAction::Delete(session_id) => {
                        self.act(
                            "harness::delete-session-tree",
                            json!({ "session_id": session_id }),
                            "Conversation deleted",
                            None,
                        );
                    }
                },
                KeyCode::Char('n') | KeyCode::Char('q') | KeyCode::Esc => {}
                _ => self.popup = Some(Popup::Confirm { message, action }),
            },
            Popup::Rename {
                mut input,
                session_id,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    let title = input.text().trim().to_string();
                    if !title.is_empty() {
                        if let Some(meta) = self
                            .sessions
                            .rows_mut()
                            .iter_mut()
                            .find(|s| s.session_id == session_id)
                        {
                            meta.title = title.clone();
                        }
                        self.act(
                            "session::set-meta",
                            json!({ "session_id": session_id, "title": title }),
                            "Conversation renamed",
                            None,
                        );
                    }
                }
                code => {
                    match code {
                        KeyCode::Char('u') if ctrl(key) => input.delete_to_line_start(),
                        KeyCode::Char('w') if ctrl(key) => input.delete_word_back(),
                        KeyCode::Char(c) if !ctrl(key) => input.insert(c),
                        KeyCode::Backspace => input.backspace(),
                        KeyCode::Delete => input.delete(),
                        KeyCode::Left => input.left(),
                        KeyCode::Right => input.right(),
                        KeyCode::Home => input.home(),
                        KeyCode::End => input.end(),
                        _ => {}
                    }
                    self.popup = Some(Popup::Rename { input, session_id });
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{delete_source_lines, parse_pending};
    use crate::composer::Composer;

    #[test]
    fn dd_with_a_count_on_the_last_line_keeps_the_lines_above() {
        let mut composer = Composer::default();
        composer.set("a\nb\nc");
        composer.set_cursor(4);
        let removed = delete_source_lines(&mut composer, 2);
        assert_eq!(
            (composer.text(), removed),
            ("a\nb".to_string(), "c".to_string())
        );
    }

    #[test]
    fn dd_with_a_count_registers_a_trailing_empty_line() {
        let mut composer = Composer::default();
        composer.set("a\n");
        composer.set_cursor(0);
        let removed = delete_source_lines(&mut composer, 2);
        assert_eq!(
            (composer.text(), removed),
            (String::new(), "a\n".to_string())
        );
    }

    #[test]
    fn dd_with_a_count_removes_the_lines_in_the_middle() {
        let mut composer = Composer::default();
        composer.set("a\nb\nc\nd");
        composer.set_cursor(2);
        let removed = delete_source_lines(&mut composer, 2);
        assert_eq!(
            (composer.text(), removed),
            ("a\nd".to_string(), "b\nc".to_string())
        );
    }

    #[test]
    fn a_count_prefixes_the_command() {
        let mut pending = String::new();
        assert_eq!(parse_pending(&mut pending, '3'), None);
        assert_eq!(parse_pending(&mut pending, 'j'), Some((3, "j".to_string())));
    }

    #[test]
    fn zero_is_a_motion_without_a_count() {
        let mut pending = String::new();
        assert_eq!(parse_pending(&mut pending, '0'), Some((1, "0".to_string())));
    }

    #[test]
    fn an_operator_waits_for_its_motion() {
        let mut pending = "2d".to_string();
        assert_eq!(
            parse_pending(&mut pending, 'w'),
            Some((2, "dw".to_string()))
        );
    }
}
