//! Pasting images into the message field. Ctrl-V / Alt-V read the
//! clipboard's image, and a paste that is only paths to image files (a file
//! dropped on the terminal) reads those; the reply attaches each as an
//! `[Image #N]` placeholder at the cursor. Reads run off the UI thread: a
//! clipboard bridge over SSH can take seconds.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};

use super::{App, Mode, alt, ctrl};
use crate::event::Reply;
use crate::images::{self, Clipboard, PastedImage};
use crate::model::Tone;

/// The whole clipboard read, every tool tried included.
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(10);

/// Ctrl-V and Alt-V paste an image, as in Claude Code and Codex. Text keeps
/// coming through the terminal's own paste.
pub(super) fn is_image_paste(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('v') && (ctrl(key) || alt(key))
}

/// The notice once pasted images arrived: each one attached, then what could
/// not be.
fn attached_notice(named: &[String], problem: Option<String>) -> Option<(String, Tone)> {
    let attached = format!("Attached {}", named.join(", "));
    match (named.is_empty(), problem) {
        (true, problem) => problem.map(|problem| (problem, Tone::Warn)),
        (false, None) => Some((attached, Tone::Info)),
        (false, Some(problem)) => Some((format!("{attached} · {problem}"), Tone::Warn)),
    }
}

fn nothing_attached(problem: impl Into<String>) -> Reply {
    Reply::Images {
        images: Vec::new(),
        problem: Some(problem.into()),
    }
}

/// Run `job` where blocking is allowed (decoding and resizing are
/// CPU-bound) and turn what it prepared into the reply that attaches it.
/// Each error is already a notice.
async fn prepare_off_thread<F>(job: F) -> Reply
where
    F: FnOnce() -> Vec<Result<PastedImage, String>> + Send + 'static,
{
    let results = match tokio::task::spawn_blocking(job).await {
        Ok(results) => results,
        Err(e) => return nothing_attached(format!("The image could not be prepared: {e}")),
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
    /// A bracketed paste that is nothing but paths to image files attaches
    /// them instead of inserting the text. True when it did.
    pub(super) fn paste_image_paths(&mut self, text: &str) -> bool {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let Some(paths) =
            images::pasted_image_paths(text, Path::new(&self.cwd), home.as_deref(), Path::is_file)
        else {
            return false;
        };
        self.images_in_flight += 1;
        let notice = match paths.len() {
            1 => "Reading the image…".to_string(),
            count => format!("Reading {count} images…"),
        };
        self.notify(notice, Tone::Info);
        self.spawn(prepare_off_thread(move || {
            paths.iter().map(|path| read_image_file(path)).collect()
        }));
        true
    }

    /// Ctrl-V / Alt-V in the message field: attach the clipboard's image.
    pub(super) fn paste_clipboard_image(&mut self) {
        // One read at a time: a key repeat must not attach it twice.
        if self.images_in_flight > 0 {
            self.notify("Still reading an image…", Tone::Info);
            return;
        }
        self.images_in_flight += 1;
        self.notify("Reading the clipboard…", Tone::Info);
        self.spawn(async move {
            let Ok(found) = tokio::time::timeout(CLIPBOARD_TIMEOUT, images::read_clipboard()).await
            else {
                return nothing_attached(
                    "Reading the clipboard took over 10 s; nothing was attached",
                );
            };
            match found {
                Clipboard::Image(bytes) => {
                    prepare_off_thread(move || {
                        vec![
                            images::prepare(&bytes)
                                .map_err(|e| format!("The clipboard image was not attached: {e}")),
                        ]
                    })
                    .await
                }
                Clipboard::NoImage => nothing_attached("No image in the clipboard"),
                Clipboard::Failed(e) => {
                    nothing_attached(format!("Could not read the clipboard: {e}"))
                }
                Clipboard::NoTool => nothing_attached(
                    "No clipboard tool found: install xclip or wl-clipboard to paste images",
                ),
            }
        });
    }

    /// Pasted images arrived. Each takes the next number of the process's
    /// counter and is kept for the process's life (a held message, a
    /// restored draft or history may name it later), and its placeholder
    /// goes in at the cursor of whatever the field holds now.
    pub(super) fn attach_images(&mut self, pasted: Vec<PastedImage>, problem: Option<String>) {
        self.images_in_flight = self.images_in_flight.saturating_sub(1);
        let mut named = Vec::new();
        if !pasted.is_empty() {
            self.composer.snapshot();
        }
        for image in pasted {
            let n = self.next_image;
            self.next_image = self.next_image.saturating_add(1);
            self.composer.insert_placeholder(&images::placeholder(n));
            named.push(images::describe(n, &image));
            self.images.insert(n, image);
        }
        if !named.is_empty() {
            if self.mode == Mode::Normal {
                self.composer.clamp_normal();
            } else {
                self.update_suggest();
            }
        }
        if let Some((text, tone)) = attached_notice(&named, problem) {
            self.notify(text, tone);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn ctrl_v_and_alt_v_paste_an_image() {
        let keys = [KeyModifiers::CONTROL, KeyModifiers::ALT, KeyModifiers::NONE]
            .map(|modifiers| is_image_paste(&KeyEvent::new(KeyCode::Char('v'), modifiers)));
        assert_eq!(keys, [true, true, false]);
    }

    #[test]
    fn the_notice_names_each_attached_image() {
        let named = vec![
            "[Image #1] · PNG".to_string(),
            "[Image #2] · GIF".to_string(),
        ];
        assert_eq!(
            attached_notice(&named, None),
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
            attached_notice(&named, Some("b.png: too large".to_string())),
            Some((
                "Attached [Image #1] · PNG · b.png: too large".to_string(),
                Tone::Warn
            ))
        );
    }
}
