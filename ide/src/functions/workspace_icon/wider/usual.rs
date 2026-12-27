//! `logo.*` and `icon.*` where they usually lie, and the favicon of a site that
//! isn't at the top of the repository.

use super::super::{Icon, Project};
use super::{pair, split, words};

const FOLDERS: [&str; 16] = [
    "",
    ".github",
    ".github/assets",
    ".github/branding",
    ".github/images",
    ".github/logo",
    "docs",
    "docs/assets",
    "docs/images",
    "docs/img",
    "docs/logo",
    "docs/public",
    "docs/static",
    "assets",
    "images",
    "img",
];
const ENDINGS: [&str; 6] = ["ico", "jpeg", "jpg", "png", "svg", "webp"];
const FAVICONS: [&str; 3] = ["favicon.ico", "favicon.png", "favicon.svg"];

/// Also with the project's name in front: `acme-logo.svg`.
pub(super) fn icon(project: &Project, files: &[String]) -> Option<Icon> {
    let pictures: Vec<(&str, String, &String)> = files
        .iter()
        .filter_map(|path| {
            let (folder, file) = split(path);
            let (stem, ending) = file.rsplit_once('.')?;
            let ending = ending.to_ascii_lowercase();
            (FOLDERS.contains(&folder) && ENDINGS.contains(&ending.as_str()))
                .then(|| (folder, words(stem).join("-"), path))
        })
        .collect();
    let name = project.root.file_name().unwrap_or_default();
    let name = words(&name.to_string_lossy()).join("-");
    let wanted = [
        "logo".to_string(),
        "icon".to_string(),
        format!("{name}-logo"),
        format!("{name}-icon"),
    ];
    let called = |folder: &str, wanted: &str| -> Vec<String> {
        pictures
            .iter()
            .filter(|(place, stem, _)| *place == folder && stem == wanted)
            .map(|(_, _, path)| (*path).clone())
            .collect()
    };
    FOLDERS.iter().find_map(|folder| {
        wanted.iter().find_map(|stem| {
            let mut light = called(folder, stem);
            if light.is_empty() {
                light = called(folder, &format!("{stem}-light"));
            }
            pair(project, &light, &called(folder, &format!("{stem}-dark")))
        })
    })
}

/// The nearest `public/favicon.svg` and its like. A folder's files follow each
/// other in the list.
pub(super) fn site_icon(project: &Project, files: &[String]) -> Option<Icon> {
    let mut folders = files.chunk_by(|one, next| split(one).0 == split(next).0);
    folders.find_map(|files| {
        let folder = split(files.first()?).0;
        if !["app", "public", "static"].contains(&split(folder).1) {
            return None;
        }
        let icons = files
            .iter()
            .filter(|file| FAVICONS.contains(&split(file).1));
        pair(project, &icons.cloned().collect::<Vec<_>>(), &[])
    })
}
