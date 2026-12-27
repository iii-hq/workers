//! Where an icon is looked for once the places of T3 Code have none: what the
//! project declares, its apps, its README, the usual folders, and a site
//! further down. Every file is read by [`Project::icon`], with its limits.

mod apps;
mod declared;
mod files;
mod readme;
mod usual;

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::{ADDRESS, Icon, Picture, Project, Slow, pattern, percent_decoded, picture};

/// Pixels that are enough wherever an icon is shown.
const SIDE: u32 = 128;
/// Of one icon in many sizes, so many files are looked at.
const MAX_SIZES: usize = 40;
const MANIFEST_BYTES: u64 = 256 * 1024;

/// What is said of the whole project comes before what is said of a part.
pub(super) fn find(project: &Project) -> Result<Option<Icon>, Slow> {
    let files = files::files(project)?;
    let icon = declared::icon(project, &files)
        .or_else(|| readme::icon(project, &files))
        .or_else(|| apps::icon(project, &files))
        .or_else(|| declared::icon_of_a_part(project, &files))
        .or_else(|| usual::icon(project, &files))
        .or_else(|| usual::site_icon(project, &files));
    Ok(icon)
}

/// The icon for a dark theme that lies beside this one: `logo-dark.svg` beside
/// `logo.svg` or `logo-light.svg`.
pub(super) fn dark_of(project: &Project, light: &Picture) -> Option<Picture> {
    static LIGHT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)(^|[-_.])light($|[-_.])"));
    static DARK: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)(^|[-_.])dark($|[-_.])"));
    let name = project.name_of(&light.path)?;
    let (folder, file) = split(&name);
    let (stem, ending) = file.rsplit_once('.')?;
    if DARK.is_match(stem) {
        return None;
    }
    let names: Vec<String> = [
        LIGHT.replace(stem, "${1}dark${2}").into_owned(),
        format!("{stem}-dark"),
        format!("{stem}_dark"),
    ]
    .into_iter()
    .filter(|other| other != stem)
    .map(|other| join(folder, &format!("{other}.{ending}")))
    .collect();
    pick(project, &names)
}

/// One icon from the files that show it for a light and for a dark theme. The
/// only one there is stands for both.
fn pair(project: &Project, light: &[String], dark: &[String]) -> Option<Icon> {
    let dark = pick(project, dark);
    let Some(light) = pick(project, light) else {
        return Some(dark?.into_icon(None));
    };
    let dark = dark.or_else(|| dark_of(project, &light));
    Some(light.into_icon(dark))
}

/// Of one icon in several sizes the smallest that is large enough, else the
/// largest. An SVG is as large as it has to be.
fn pick(project: &Project, names: &[String]) -> Option<Picture> {
    names
        .iter()
        .take(MAX_SIZES)
        .filter_map(|name| {
            let icon = project.icon(name)?;
            let size = picture::size(&icon.bytes);
            let side = size.map_or(SIDE, |(width, height)| width.max(height));
            let too_small = side < SIDE;
            let rank = if too_small { u32::MAX - side } else { side };
            Some(((too_small, rank), icon))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, icon)| icon)
}

/// A name written out, a screenshot in a frame: nothing for a small square.
pub(super) fn is_banner(picture: &Picture) -> bool {
    longer_than(picture, 2.0).unwrap_or(false)
}

fn is_nearly_square(picture: &Picture) -> bool {
    longer_than(picture, 1.25).is_some_and(|longer| !longer)
}

/// Whether one side is more than `times` the other, where that can be told.
fn longer_than(picture: &Picture, times: f64) -> Option<bool> {
    let size = picture::size(&picture.bytes);
    let size = size.map(|(width, height)| (f64::from(width), f64::from(height)));
    let (width, height) = size.or_else(|| svg_shape(&picture.bytes))?;
    Some(width > times * height || height > times * width)
}

/// The two sides of an SVG, in whatever unit it has.
fn svg_shape(bytes: &[u8]) -> Option<(f64, f64)> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)<svg\b[^>]*>"));
    static BOX: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r#"\sviewBox\s*=\s*["']\s*[^\s,"']+[\s,]+[^\s,"']+[\s,]+([\d.]+)[\s,]+([\d.]+)"#)
    });
    static WIDTH: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"\swidth\s*=\s*["']\s*([\d.]+)(?:px)?\s*["']"#));
    static HEIGHT: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"\sheight\s*=\s*["']\s*([\d.]+)(?:px)?\s*["']"#));
    let text = std::str::from_utf8(bytes).ok()?;
    let tag = TAG.find(text)?.as_str();
    if let Some(sides) = BOX.captures(tag) {
        return Some((sides[1].parse().ok()?, sides[2].parse().ok()?));
    }
    let width = WIDTH.captures(tag)?[1].parse().ok()?;
    Some((width, HEIGHT.captures(tag)?[1].parse().ok()?))
}

/// A path's folder, empty for the project's own, and its last part.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        return name.to_string();
    }
    format!("{folder}/{name}")
}

/// The file a link in `file` means. From the top is from the file's folder,
/// which is what a site is served from.
fn beside(file: &str, link: &str) -> Option<String> {
    if ADDRESS.is_match(link) {
        return None;
    }
    let path = link.split(['?', '#']).next()?.trim_start_matches('/');
    (!path.is_empty()).then(|| join(split(file).0, &percent_decoded(path)))
}

/// The files a link in a site's manifest can mean. One from the top starts at
/// what is served, which can be any of the folders around the manifest.
fn served(file: &str, link: &str) -> Vec<String> {
    if !link.starts_with('/') {
        return beside(file, link).into_iter().collect();
    }
    let mut files = Vec::new();
    let mut around = file;
    while let Some(found) = beside(around, link) {
        files.push(found);
        if split(around).0.is_empty() {
            break;
        }
        around = split(around).0;
    }
    files
}

/// A broken file counts as not there.
fn json(project: &Project, name: &str) -> Option<Value> {
    let (_, bytes) = project.read(name, MANIFEST_BYTES)?;
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(text).ok()
}

/// One text, or a list of them.
fn strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// `MyApp-icon_2` as `my`, `app`, `icon`, `2`.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut after_small = false;
    for letter in text.chars() {
        if !letter.is_alphanumeric() || (after_small && letter.is_uppercase()) {
            words.push(std::mem::take(&mut word));
        }
        if letter.is_alphanumeric() {
            word.extend(letter.to_lowercase());
        }
        after_small = letter.is_lowercase();
    }
    words.push(word);
    words.retain(|word| !word.is_empty());
    words
}

#[cfg(test)]
mod tests;
