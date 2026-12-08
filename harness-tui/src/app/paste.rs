//! Pasting images into the message field. Ctrl-V / Alt-V read the
//! clipboard's image, and a paste that is only paths to image files (a file
//! dropped on the terminal) reads those; the reply attaches each as an
//! `[Image #N]` placeholder at the cursor. Reads run off the UI thread: a
//! clipboard bridge over SSH can take seconds. A read is tied to the field
//! it started in: when the field changed meanwhile, its placeholder never
//! lands in the one that took its place. Enter pressed while a read of the
//! field is in flight sends once it lands.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};

use super::{App, Mode, alt, ctrl};
use crate::composer::Composer;
use crate::event::Reply;
use crate::images::{self, Clipboard, ImageStore, PastedImage};
use crate::model::Tone;

/// The whole clipboard read, every tool tried included.
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(10);

/// Ctrl-V and Alt-V paste an image, as in Claude Code and Codex. Text keeps
/// coming through the terminal's own paste.
pub(super) fn is_image_paste(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('v') && (ctrl(key) || alt(key))
}

/// Pasted images arrived. Each is kept in `store` under its own number in
/// any case, so it can still be named; its placeholder goes in at the
/// cursor only when `same_field` says the field is the one the paste started
/// in. Returns each image's description.
fn place_images(
    store: &mut ImageStore,
    composer: &mut Composer,
    pasted: Vec<PastedImage>,
    same_field: bool,
) -> Vec<String> {
    if same_field && !pasted.is_empty() {
        composer.snapshot();
    }
    let mut named = Vec::new();
    for image in pasted {
        let n = store.add(image);
        if same_field {
            composer.insert_placeholder(&images::placeholder(n));
        }
        if let Some(image) = store.get(n) {
            named.push(images::describe(n, image));
        }
    }
    named
}

/// Whether Enter in field `generation` waits: a paste read started in it is
/// in flight, and the message would go without its image.
fn waits_for_paste(in_flight: &[u64], generation: u64) -> bool {
    in_flight.contains(&generation)
}

/// Whether a send waiting since field generation `waiting` waits in the
/// field as it is `now`: only then does Ctrl-C cancel it instead of acting
/// on the field.
pub(super) fn waits_here(waiting: Option<u64>, now: u64) -> bool {
    waiting == Some(now)
}

/// What an Enter waiting for a paste does when a read answers.
#[derive(Debug, PartialEq, Eq)]
enum AfterPaste {
    /// No Enter waits for this read.
    Untouched,
    /// Another read of the same field is still in flight.
    KeepWaiting,
    /// The read landed in the field it started in: send now.
    Submit,
    /// The read failed or its field changed: nothing is sent, and the text
    /// stays in the field.
    Cancel,
}

/// `waiting`: the field generation an Enter waits in; `answered`: the
/// generation the read that answered started in; `current`: the field's now.
fn after_paste(
    waiting: Option<u64>,
    answered: u64,
    current: u64,
    succeeded: bool,
    more_in_flight: bool,
) -> AfterPaste {
    if waiting != Some(answered) {
        AfterPaste::Untouched
    } else if answered != current || !succeeded {
        AfterPaste::Cancel
    } else if more_in_flight {
        AfterPaste::KeepWaiting
    } else {
        AfterPaste::Submit
    }
}

/// The notice once pasted images arrived: each one attached (or kept out of
/// a field that changed meanwhile), then what could not be read.
fn attached_notice(
    named: &[String],
    inserted: bool,
    problem: Option<String>,
) -> Option<(String, Tone)> {
    let images = named.join(", ");
    let head = match (named.len(), inserted) {
        (0, _) => return problem.map(|problem| (problem, Tone::Warn)),
        (_, true) => format!("Attached {images}"),
        (1, false) => format!(
            "The pasted image arrived after the field changed and was not inserted: {images}"
        ),
        (_, false) => format!(
            "The pasted images arrived after the field changed and were not inserted: {images}"
        ),
    };
    match problem {
        Some(problem) => Some((format!("{head} · {problem}"), Tone::Warn)),
        None if inserted => Some((head, Tone::Info)),
        None => Some((head, Tone::Warn)),
    }
}

fn nothing_attached(generation: u64, problem: impl Into<String>) -> Reply {
    Reply::Images {
        generation,
        images: Vec::new(),
        problem: Some(problem.into()),
    }
}

/// Run `job` where blocking is allowed (decoding and resizing are
/// CPU-bound) and turn what it prepared into the reply that attaches it to
/// field `generation`. Each error is already a notice.
async fn prepare_off_thread<F>(generation: u64, job: F) -> Reply
where
    F: FnOnce() -> Vec<Result<PastedImage, String>> + Send + 'static,
{
    let results = match tokio::task::spawn_blocking(job).await {
        Ok(results) => results,
        Err(e) => {
            return nothing_attached(generation, format!("The image could not be prepared: {e}"));
        }
    };
    let mut images = Vec::new();
    let mut problems = Vec::new();
    for result in results {
        match result {
            Ok(image) => images.push(image),
            Err(problem) => problems.push(problem),
        }
    }
    Reply::Images {
        generation,
        images,
        problem: (!problems.is_empty()).then(|| problems.join("; ")),
    }
}

/// Read and prepare one pasted image file; the error names the file. The
/// size is checked before the bytes are read.
fn read_image_file(path: &Path) -> Result<PastedImage, String> {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let named = |e: String| format!("{name}: {e}");
    let size = std::fs::metadata(path)
        .map_err(|e| named(e.to_string()))?
        .len();
    images::check_source_size(size).map_err(named)?;
    let bytes = std::fs::read(path).map_err(|e| named(e.to_string()))?;
    images::prepare(&bytes).map_err(named)
}

impl App {
    /// A paste read started in the field as it is now is in flight.
    pub(super) fn paste_pending(&self) -> bool {
        waits_for_paste(&self.pastes_in_flight, self.field.generation())
    }

    /// A bracketed paste that is nothing but paths to image files attaches
    /// them instead of inserting the text. True when it did.
    pub(super) fn paste_image_paths(&mut self, text: &str) -> bool {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let Some(paths) =
            images::pasted_image_paths(text, Path::new(&self.cwd), home.as_deref(), Path::is_file)
        else {
            return false;
        };
        let generation = self.field.generation();
        self.pastes_in_flight.push(generation);
        let notice = match paths.len() {
            1 => "Reading the image…".to_string(),
            count => format!("Reading {count} images…"),
        };
        self.notify(notice, Tone::Info);
        self.spawn(prepare_off_thread(generation, move || {
            paths.iter().map(|path| read_image_file(path)).collect()
        }));
        true
    }

    /// Ctrl-V / Alt-V in the message field: attach the clipboard's image.
    pub(super) fn paste_clipboard_image(&mut self) {
        // One read at a time: a key repeat must not attach it twice.
        if !self.pastes_in_flight.is_empty() {
            self.notify("Still reading an image…", Tone::Info);
            return;
        }
        let generation = self.field.generation();
        self.pastes_in_flight.push(generation);
        self.notify("Reading the clipboard…", Tone::Info);
        self.spawn(async move {
            let Ok(found) = tokio::time::timeout(CLIPBOARD_TIMEOUT, images::read_clipboard()).await
            else {
                return nothing_attached(
                    generation,
                    "Reading the clipboard took over 10 s; nothing was attached",
                );
            };
            match found {
                Clipboard::Image(bytes) => {
                    prepare_off_thread(generation, move || {
                        vec![
                            images::prepare(&bytes)
                                .map_err(|e| format!("The clipboard image was not attached: {e}")),
                        ]
                    })
                    .await
                }
                Clipboard::NoImage => nothing_attached(generation, "No image in the clipboard"),
                Clipboard::Failed(e) => {
                    nothing_attached(generation, format!("Could not read the clipboard: {e}"))
                }
                Clipboard::NoTool => nothing_attached(
                    generation,
                    "No clipboard tool found: install xclip or wl-clipboard to paste images",
                ),
            }
        });
    }

    /// Images pasted in field `generation` arrived. They are kept for the
    /// process's life (a held message, a restored draft or history may name
    /// them later); their placeholders go in at the cursor only while the
    /// field is the one the paste started in. An Enter that waited for the
    /// read sends then, with the placeholders in; never after a failure or
    /// into a field that changed.
    pub(super) fn attach_images(
        &mut self,
        generation: u64,
        pasted: Vec<PastedImage>,
        problem: Option<String>,
    ) {
        if let Some(at) = self.pastes_in_flight.iter().position(|g| *g == generation) {
            self.pastes_in_flight.swap_remove(at);
        }
        let current = self.field.generation();
        let same_field = generation == current;
        let succeeded = problem.is_none() && !pasted.is_empty();
        let named = place_images(&mut self.images, &mut self.composer, pasted, same_field);
        if same_field && !named.is_empty() {
            if self.mode == Mode::Normal {
                self.composer.clamp_normal();
            } else {
                self.update_suggest();
            }
        }
        if let Some((text, tone)) = attached_notice(&named, same_field, problem) {
            self.notify(text, tone);
        }
        let more_in_flight = self.pastes_in_flight.contains(&generation);
        match after_paste(
            self.submit_waiting,
            generation,
            current,
            succeeded,
            more_in_flight,
        ) {
            AfterPaste::Submit => {
                self.submit_waiting = None;
                self.submit();
                self.field.insert_snap = false;
            }
            AfterPaste::Cancel => self.submit_waiting = None,
            AfterPaste::KeepWaiting | AfterPaste::Untouched => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::field::Field;
    use crossterm::event::KeyModifiers;

    fn image() -> PastedImage {
        PastedImage {
            mime: "image/png".to_string(),
            data: "AAA".to_string(),
            width: 2,
            height: 1,
            bytes: 3,
            resized: false,
        }
    }

    fn draft(text: &str) -> Composer {
        let mut composer = Composer::default();
        composer.set(text);
        composer
    }

    #[test]
    fn ctrl_v_and_alt_v_paste_an_image() {
        let keys = [KeyModifiers::CONTROL, KeyModifiers::ALT, KeyModifiers::NONE]
            .map(|modifiers| is_image_paste(&KeyEvent::new(KeyCode::Char('v'), modifiers)));
        assert_eq!(keys, [true, true, false]);
    }

    #[test]
    fn a_paste_in_the_same_field_lands_at_the_cursor() {
        let field = Field::default();
        let mut composer = draft("look");
        let started = field.generation();
        let mut store = ImageStore::default();
        place_images(
            &mut store,
            &mut composer,
            vec![image()],
            field.generation() == started,
        );
        assert_eq!(composer.text(), "look [Image #1]");
    }

    #[test]
    fn a_paste_that_arrives_after_the_field_changed_stays_out_of_it() {
        let mut field = Field::default();
        let mut composer = draft("my draft");
        let started = field.generation();
        // While the clipboard is read, the person opens a queued edit.
        field.begin_edit(
            &mut composer,
            "e1".to_string(),
            Some("s".to_string()),
            "queued",
        );
        let mut store = ImageStore::default();
        let named = place_images(
            &mut store,
            &mut composer,
            vec![image()],
            field.generation() == started,
        );
        assert_eq!(
            (composer.text(), named.len(), store.get(1).is_some()),
            ("queued".to_string(), 1, true)
        );
    }

    #[test]
    fn a_paste_that_arrives_after_a_round_trip_back_to_the_draft_stays_out() {
        let mut field = Field::default();
        let mut composer = draft("my draft");
        let started = field.generation();
        // An edit opens and ends: the draft owns the field again.
        field.begin_edit(
            &mut composer,
            "e1".to_string(),
            Some("s".to_string()),
            "queued",
        );
        field.end_edit(&mut composer);
        let mut store = ImageStore::default();
        place_images(
            &mut store,
            &mut composer,
            vec![image()],
            field.generation() == started,
        );
        assert_eq!(composer.text(), "my draft");
    }

    #[test]
    fn enter_during_a_paste_sends_the_text_with_its_placeholder() {
        let field = Field::default();
        let mut composer = draft("look");
        let started = field.generation();
        let mut in_flight = vec![started];
        // Enter while the clipboard is read: it waits.
        let waiting = waits_for_paste(&in_flight, field.generation()).then_some(started);
        // The read answers.
        in_flight.retain(|g| *g != started);
        let mut store = ImageStore::default();
        place_images(&mut store, &mut composer, vec![image()], true);
        let next = after_paste(
            waiting,
            started,
            field.generation(),
            true,
            in_flight.contains(&started),
        );
        assert_eq!(
            (next, composer.text()),
            (AfterPaste::Submit, "look [Image #1]".to_string())
        );
    }

    #[test]
    fn a_recalled_history_entry_never_sends_itself() {
        let mut field = Field::default();
        let mut composer = draft("look");
        let started = field.generation();
        // Enter waits for the paste; then Up recalls a sent message.
        let waiting = waits_for_paste(&[started], field.generation()).then_some(started);
        field.recall(&mut composer, Some(0), "sent before");
        let mut store = ImageStore::default();
        let same_field = field.generation() == started;
        place_images(&mut store, &mut composer, vec![image()], same_field);
        let next = after_paste(waiting, started, field.generation(), true, false);
        assert_eq!(
            (next, composer.text()),
            (AfterPaste::Cancel, "sent before".to_string())
        );
    }

    #[test]
    fn ctrl_c_cancels_a_send_waiting_in_this_field_only() {
        let mut field = Field::default();
        let mut composer = draft("my draft");
        let waiting = Some(field.generation());
        let here = waits_here(waiting, field.generation());
        // Then a queued edit takes the field: Ctrl-C is for the edit.
        field.begin_edit(
            &mut composer,
            "e1".to_string(),
            Some("s".to_string()),
            "queued",
        );
        let after_edit = waits_here(waiting, field.generation());
        assert_eq!(
            (here, after_edit, waits_here(None, field.generation())),
            (true, false, false)
        );
    }

    #[test]
    fn a_failed_paste_cancels_the_waiting_send() {
        assert_eq!(after_paste(Some(4), 4, 4, false, false), AfterPaste::Cancel);
    }

    #[test]
    fn a_changed_field_cancels_the_waiting_send() {
        assert_eq!(after_paste(Some(4), 4, 5, true, false), AfterPaste::Cancel);
    }

    #[test]
    fn another_read_of_the_field_keeps_the_send_waiting() {
        assert_eq!(
            after_paste(Some(4), 4, 4, true, true),
            AfterPaste::KeepWaiting
        );
    }

    #[test]
    fn without_a_waiting_enter_a_paste_sends_nothing() {
        assert_eq!(after_paste(None, 4, 4, true, false), AfterPaste::Untouched);
    }

    #[test]
    fn a_read_of_an_older_field_does_not_hold_enter() {
        assert_eq!(
            (waits_for_paste(&[3], 4), waits_for_paste(&[3, 4], 4)),
            (false, true)
        );
    }

    #[test]
    fn the_notice_names_each_attached_image() {
        let named = vec![
            "[Image #1] · PNG".to_string(),
            "[Image #2] · GIF".to_string(),
        ];
        assert_eq!(
            attached_notice(&named, true, None),
            Some((
                "Attached [Image #1] · PNG, [Image #2] · GIF".to_string(),
                Tone::Info
            ))
        );
    }

    #[test]
    fn the_notice_warns_about_what_was_not_attached() {
        let named = vec!["[Image #1] · PNG".to_string()];
        assert_eq!(
            attached_notice(&named, true, Some("b.png: too large".to_string())),
            Some((
                "Attached [Image #1] · PNG · b.png: too large".to_string(),
                Tone::Warn
            ))
        );
    }

    #[test]
    fn the_notice_says_a_late_image_was_not_inserted() {
        let named = vec!["[Image #3] · PNG".to_string()];
        assert_eq!(
            attached_notice(&named, false, None),
            Some((
                "The pasted image arrived after the field changed and was not inserted: [Image #3] · PNG"
                    .to_string(),
                Tone::Warn
            ))
        );
    }
}
