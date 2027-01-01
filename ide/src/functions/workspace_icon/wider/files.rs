//! The names of the project's own files, as far as an icon can be among them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::super::{Project, Slow};
use super::join;

const MAX_DEPTH: usize = 8;
const MAX_FOLDERS: usize = 2_000;
const MAX_ENTRIES: usize = 20_000;
/// Half of what a folder has, so there is time to read what was found.
const TIME: Duration = Duration::from_secs(1);
/// Other people's code, what a build made, and what only looks like a project.
const SKIPPED: &[&str] = &[
    "__pycache__",
    "__tests__",
    "androidTest",
    "boilerplate",
    "boilerplates",
    "bower_components",
    "build",
    "Carthage",
    "coverage",
    "demo",
    "demos",
    "DerivedData",
    "dist",
    "e2e",
    "example",
    "examples",
    "external",
    "fixture",
    "fixtures",
    "node_modules",
    "out",
    "output",
    "playground",
    "playgrounds",
    "Pods",
    "sample",
    "samples",
    "sandbox",
    "sandboxes",
    "starter",
    "starters",
    "storybook",
    "target",
    "template",
    "templates",
    "test",
    "testdata",
    "tests",
    "third-party",
    "third_party",
    "thirdparty",
    "vendor",
    "vendored",
    "venv",
];

/// The nearest folders first, each by name, so the same project always has the
/// same answer: an error, and not a part of them, when the time is over before.
/// A link is not followed.
pub(super) fn files(project: &Project) -> Result<Vec<String>, Slow> {
    let end = Instant::now() + TIME;
    let mut files = Vec::new();
    let mut folders = VecDeque::from([(String::new(), 0)]);
    let (mut visited, mut left) = (0, MAX_ENTRIES);
    while let Some((folder, depth)) = folders.pop_front() {
        if visited == MAX_FOLDERS || left == 0 {
            break;
        }
        if project.is_over() || Instant::now() >= end {
            return Err(Slow);
        }
        visited += 1;
        let entries = project.entries(&folder, left);
        // Another repository inside this one has an icon of its own.
        if !folder.is_empty() && entries.iter().any(|(name, _)| name == ".git") {
            continue;
        }
        left -= entries.len();
        for (name, is_folder) in entries {
            let path = join(&folder, &name);
            if !is_folder {
                files.push(path);
            } else if depth < MAX_DEPTH && is_ours(&name) {
                folders.push_back((path, depth + 1));
            }
        }
    }
    Ok(files)
}

fn is_ours(folder: &str) -> bool {
    let hidden = folder.starts_with('.') && folder != ".github";
    let is_template = folder.starts_with("template-") || folder.ends_with("-template");
    !hidden && !is_template && !SKIPPED.iter().any(|name| name.eq_ignore_ascii_case(folder))
}
