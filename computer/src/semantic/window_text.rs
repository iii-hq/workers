//! What one window of an app says, for a person who wants its text beside its
//! picture (`crate::snapshots`).

use std::time::{Duration, Instant};

use xa11y_core::{App, ElementData, Rect, Role};

use super::walk::{Budget, Walk, is_secret};
use super::{ProviderFactory, SemanticError, map_read_error};

/// Longest text; T3 Code's limit for the same thing.
const MAX_CHARS: usize = 32_000;
/// A web page or a long document has far more than an agent reads at once.
const MAX_ELEMENTS: usize = 4_000;
const MAX_LEVELS: u32 = 60;
const CUT: &str = "[The window says more than this.]";

/// The names and values in the window at `bounds` of the app `pid`, one on a
/// line and in reading order. `title` tells windows apart that lie on each
/// other; alone it can't, some apps give the reader a longer one. Nothing of a password field, nor of anything inside
/// it. `None` when that window can't be told from the app's others, or says
/// nothing.
pub fn window_text(
    factory: &ProviderFactory,
    pid: u32,
    title: &str,
    bounds: Rect,
    deadline: Instant,
) -> Result<Option<String>, SemanticError> {
    let failed = |e: xa11y_core::Error| map_read_error(&e, false);
    let provider = factory().map_err(failed)?;
    let app = App::by_pid_with(provider.clone(), pid, Duration::ZERO)
        .map_err(failed)?
        .data;
    let walk = Walk::new(
        provider.as_ref(),
        &app,
        Budget {
            max_nodes: MAX_ELEMENTS,
            max_depth: MAX_LEVELS,
            deadline,
        },
    );
    let windows = walk.children(Some(&app)).map_err(failed)?;
    let mut found = meant(&windows, title, bounds).cloned();
    if found.is_none() {
        // A sheet is a window on the screen, but inside its own one here.
        let sheets: Vec<ElementData> = windows
            .iter()
            .flat_map(|window| walk.children(Some(window)).unwrap_or_default())
            .filter(|el| el.role == Role::Dialog)
            .collect();
        found = meant(&sheets, title, bounds).cloned();
    }
    let Some(window) = found else {
        return Ok(None);
    };
    walk.fill(&window).map_err(failed)?;

    let mut lines: Vec<String> = Vec::new();
    let mut length = 0;
    let mut cut = walk.truncated();
    let mut secret_at = None;
    'elements: for (level, el) in walk.preorder(&window) {
        if secret_at.is_some_and(|at| level > at) {
            continue;
        }
        secret_at = is_secret(&el).then_some(level);
        if secret_at.is_some() {
            continue;
        }
        for said in [el.name.as_deref(), el.value.as_deref()] {
            let said = said.unwrap_or_default().trim();
            // A label's value is its name again, and so is its only child's.
            if said.is_empty() || lines.last().is_some_and(|last| last == said) {
                continue;
            }
            let room = MAX_CHARS.saturating_sub(length + 1);
            let size = said.chars().count();
            if size > room {
                // A whole document can be one value.
                let start: String = said.chars().take(room).collect();
                lines.extend(Some(start).filter(|start| !start.is_empty()));
                cut = true;
                break 'elements;
            }
            length += size + 1;
            lines.push(said.to_string());
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    if cut {
        lines.push(CUT.to_string());
    }
    Ok(Some(lines.join("\n")))
}

/// The one window there, or the one of them with that title.
fn meant<'a>(windows: &'a [ElementData], title: &str, at: Rect) -> Option<&'a ElementData> {
    // The two lists round for themselves.
    let near = |a: i64, b: i64| (a - b).abs() <= 2;
    let there: Vec<&ElementData> = windows
        .iter()
        .filter(|el| matches!(el.role, Role::Window | Role::Dialog))
        .filter(|el| {
            el.bounds.as_ref().is_some_and(|b| {
                near(b.x.into(), at.x.into())
                    && near(b.y.into(), at.y.into())
                    && near(b.width.into(), at.width.into())
                    && near(b.height.into(), at.height.into())
            })
        })
        .collect();
    if let [only] = there[..] {
        return Some(only);
    }
    let mut titled = there
        .into_iter()
        .filter(|el| el.name.as_deref().unwrap_or_default() == title);
    titled.next().filter(|_| titled.next().is_none())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::semantic::fake::FakeTree;

    fn place(x: i32) -> Rect {
        Rect {
            x,
            y: 30,
            width: 800,
            height: 600,
        }
    }

    /// A window at `x`, to add to.
    fn window(tree: &FakeTree, title: &str, x: i32) -> usize {
        let window = tree.add(0, Role::Window, title);
        tree.edit(window, |el| el.bounds = Some(place(x)));
        window
    }

    /// The text of the window at 0.
    fn read(tree: FakeTree, title: &str) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        window_text(&Arc::new(tree).factory(), 7, title, place(0), deadline).unwrap()
    }

    #[test]
    fn it_reads_that_window_only() {
        let tree = FakeTree::new("Notes", 7);
        let window = window(&tree, "Shopping", 0);
        let row = tree.add(window, Role::Group, "");
        let label = tree.add(row, Role::StaticText, "Bread");
        tree.edit(label, |el| el.value = Some("Bread".to_string()));
        let field = tree.add(row, Role::TextField, "How many");
        tree.edit(field, |el| el.value = Some("two".to_string()));
        let other = self::window(&tree, "Diary", 40);
        tree.add(other, Role::StaticText, "Dear diary");
        assert_eq!(
            read(tree, "Shopping").as_deref(),
            Some("Bread\nHow many\ntwo")
        );
    }

    #[test]
    fn a_password_field_is_left_out_with_all_that_is_in_it() {
        let tree = FakeTree::new("Bank", 7);
        let window = window(&tree, "Sign in", 0);
        let field = tree.add(window, Role::TextField, "Password");
        tree.edit(field, |el| el.value = Some("hunter2".to_string()));
        tree.add(field, Role::StaticText, "hunter2");
        // A field without a telling name: the platform marks it.
        let marked = tree.add(window, Role::TextField, "Zugang");
        tree.edit(marked, |el| {
            el.value = Some("hunter3".to_string());
            el.raw
                .insert("ax_subrole".into(), "AXSecureTextField".into());
        });
        tree.add(window, Role::Button, "Go on");
        assert_eq!(read(tree, "Sign in").as_deref(), Some("Go on"));
    }

    #[test]
    fn two_windows_of_one_name_are_not_guessed_between() {
        let tree = FakeTree::new("Notes", 7);
        for _ in 0..2 {
            let window = window(&tree, "Untitled", 0);
            tree.add(window, Role::StaticText, "Text");
        }
        assert_eq!(read(tree, "Untitled"), None);
        let tree = FakeTree::new("Notes", 7);
        window(&tree, "Empty", 0);
        assert_eq!(read(tree, "Empty"), None);
    }

    #[test]
    fn a_longer_title_or_a_dialog_is_found_by_its_place() {
        let tree = FakeTree::new("Browser", 7);
        let page = window(&tree, "News - Browser - Work", 0);
        tree.edit(page, |el| el.role = Role::Dialog);
        tree.add(page, Role::StaticText, "Headline");
        let behind = window(&tree, "News", 40);
        tree.add(behind, Role::StaticText, "Older");
        assert_eq!(read(tree, "News").as_deref(), Some("Headline"));
        let tree = FakeTree::new("Notes", 7);
        for title in ["Diary", "Shopping"] {
            let on_each_other = window(&tree, title, 0);
            tree.add(on_each_other, Role::StaticText, &format!("In {title}"));
        }
        assert_eq!(read(tree, "Shopping").as_deref(), Some("In Shopping"));
    }

    #[test]
    fn a_sheet_is_found_in_its_window() {
        let tree = FakeTree::new("Notes", 7);
        let document = window(&tree, "Shopping", 40);
        tree.add(document, Role::StaticText, "Bread");
        let sheet = tree.add(document, Role::Dialog, "");
        tree.edit(sheet, |el| el.bounds = Some(place(0)));
        tree.add(sheet, Role::StaticText, "Save as");
        assert_eq!(read(tree, "").as_deref(), Some("Save as"));
    }

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        let tree = FakeTree::new("Notes", 7);
        let window = window(&tree, "Long", 0);
        for i in 0..40 {
            tree.add(
                window,
                Role::StaticText,
                &format!("{i} {}", "a".repeat(999)),
            );
        }
        let text = read(tree, "Long").unwrap();
        assert!(text.chars().count() <= MAX_CHARS + CUT.len());
        assert!(text.ends_with(CUT));
    }

    #[test]
    fn a_document_in_one_piece_is_cut_too() {
        let tree = FakeTree::new("Notes", 7);
        let window = window(&tree, "Long", 0);
        let page = tree.add(window, Role::TextArea, "");
        tree.edit(page, |el| el.value = Some("ä".repeat(MAX_CHARS + 8_000)));
        let text = read(tree, "Long").unwrap();
        let start = text.strip_suffix(&format!("\n{CUT}")).unwrap();
        assert_eq!(start, "ä".repeat(MAX_CHARS - 1));
    }
}
