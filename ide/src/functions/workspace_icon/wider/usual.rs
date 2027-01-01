//! `logo.*` and `icon.*` where they usually lie, and the favicon of a site that
//! isn't at the top of the repository.

use super::super::{Icon, Project};
use super::{pair, split, words};

const FOLDERS: &[&str] = &[
    "",
    ".github",
    ".github/assets",
    ".github/branding",
    ".github/images",
    ".github/logo",
    "docs",
    "docs/_static",
    "docs/assets",
    "docs/images",
    "docs/img",
    "docs/logo",
    "docs/public",
    "docs/static",
    "assets",
    "assets/images",
    "images",
    "img",
    "public",
    "public/images",
    "src/assets",
    "static",
    "static/images",
    "static/img",
];
const ENDINGS: [&str; 6] = ["ico", "jpeg", "jpg", "png", "svg", "webp"];
const FAVICONS: [&str; 3] = ["favicon.ico", "favicon.png", "favicon.svg"];
/// As Next.js calls them, in its `app` folder only.
const APP_ICONS: [&str; 3] = ["icon.ico", "icon.png", "icon.svg"];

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
        let folder = split(folder).1;
        if !["app", "public", "static"].contains(&folder) {
            return None;
        }
        let called = |names: &[&str]| {
            let files = files.iter().filter(|file| names.contains(&split(file).1));
            pair(project, &files.cloned().collect::<Vec<_>>(), &[])
        };
        let app_icon = || called(&APP_ICONS);
        called(&FAVICONS).or_else(|| (folder == "app").then(app_icon)?)
    })
}
