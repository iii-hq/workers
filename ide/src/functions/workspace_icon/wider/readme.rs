//! The logo at the top of a README.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{ADDRESS, ATTRIBUTE, COMMENT, Icon, PAGE_BYTES, Project, pattern};
use super::{beside, pair, split, words};

/// Words that say nothing about whose logo it is.
const PLAIN_WORDS: [&str; 26] = [
    "a", "app", "black", "dark", "for", "icon", "icons", "image", "img", "large", "light", "logo",
    "logos", "mode", "of", "our", "picture", "png", "project", "readme", "round", "rounded",
    "small", "svg", "the", "white",
];
/// Words of pictures that are something else, whatever more they say.
const OTHER_PICTURES: [&str; 11] = [
    "badge",
    "banner",
    "build",
    "coverage",
    "demo",
    "hero",
    "preview",
    "screen",
    "screenshot",
    "screenshots",
    "status",
];

/// `<picture>`, `<img>` and `![alt](file)`.
static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?is)<picture\b[^>]*>(.*?)</picture>",
        r#"|<img\b((?:[^"'<>]|"[^"]*"|'[^']*')*)>"#,
        r"|!\[([^\]]*)\]\(\s*<?([^\s)>]+)",
    ))
});
/// `<img>` and `<source>` in a `<picture>`.
static INSIDE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)<(img|source)\b((?:[^"'<>]|"[^"]*"|'[^']*')*)>"#));
static SECTION: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?im)^ {0,3}##|<h2\b"));
static TITLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?im)^#[ \t]+(.+)$|<h1\b[^>]*>((?s:.*?))</h1>"));
static MARKUP: LazyLock<Regex> = LazyLock::new(|| pattern(r"<[^>]*>|!\[[^\]]*\]\([^)]*\)"));
/// A README on GitHub often names its own files by their address there. One of
/// another repository names a file that isn't here.
static OWN_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?i)^https://(?:raw\.githubusercontent\.com/[^/]+/[^/]+",
        r"|github\.com/[^/]+/[^/]+/(?:blob|raw))/(?:refs/heads/)?[^/]+/",
    ))
});

#[derive(Default)]
struct Image {
    alt: String,
    /// Each with whether it is for a dark theme.
    links: Vec<(bool, String)>,
}

pub(super) fn icon(project: &Project, files: &[String]) -> Option<Icon> {
    let mut readmes = files.iter().filter(|file| {
        let (folder, name) = split(file);
        ["", ".github"].contains(&folder) && name.eq_ignore_ascii_case("readme.md")
    });
    readmes.find_map(|file| icon_in(project, file))
}

fn icon_in(project: &Project, file: &str) -> Option<Icon> {
    let (_, bytes) = project.read(file, PAGE_BYTES)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = COMMENT.replace_all(&text, "");
    let head = SECTION.find(&text).map_or(text.len(), |end| end.start());
    let head = &text[..head];

    let mut names = Vec::new();
    if let Some(folder) = project.root.file_name() {
        names.push(words(&folder.to_string_lossy()));
    }
    if let Some(title) = TITLE.captures(head) {
        let title = title.get(1).or_else(|| title.get(2));
        let title = title.map_or("", |title| title.as_str());
        names.push(words(&MARKUP.replace_all(title, " ")));
    }

    let (mut light, mut dark) = (Vec::new(), Vec::new());
    for image in images(head) {
        if !image
            .links
            .iter()
            .any(|(_, link)| is_logo(&image.alt, link, &names))
        {
            continue;
        }
        for (is_dark, link) in &image.links {
            if let Some(path) = file_of(file, link) {
                let is_dark = *is_dark || link.ends_with("#gh-dark-mode-only");
                let list = if is_dark { &mut dark } else { &mut light };
                list.push(path);
            }
        }
    }
    dark.truncate(1);
    if light.is_empty() {
        return pair(project, &[], &dark);
    }
    light
        .chunks(1)
        .find_map(|light| pair(project, light, &dark))
}

/// The path of a file a README shows; from the top is from the project's.
fn file_of(readme: &str, link: &str) -> Option<String> {
    let own = OWN_ADDRESS.replace(link, "/");
    let from = if own.starts_with('/') && !ADDRESS.is_match(&own) {
        ""
    } else {
        readme
    };
    beside(from, &own)
}

fn images(head: &str) -> Vec<Image> {
    let images = IMAGE.captures_iter(head).map(|found| {
        let part = |group: usize| found.get(group).map(|part| part.as_str());
        if let Some(inside) = part(1) {
            return picture(inside);
        }
        let (alt, link) = match part(2) {
            Some(tag) => (attribute(tag, "alt"), attribute(tag, "src")),
            None => (part(3).unwrap_or_default(), part(4).unwrap_or_default()),
        };
        Image {
            alt: alt.to_string(),
            links: vec![(false, link.to_string())],
        }
    });
    images.collect()
}

fn picture(inside: &str) -> Image {
    let mut image = Image::default();
    let mut shown = "";
    for found in INSIDE.captures_iter(inside) {
        let tag = found.get(2).map_or("", |tag| tag.as_str());
        if found[1].eq_ignore_ascii_case("img") {
            image.alt = attribute(tag, "alt").to_string();
            shown = attribute(tag, "src");
            continue;
        }
        let media = attribute(tag, "media");
        // The first of several sizes.
        let link = attribute(tag, "srcset").split([' ', ',']).next();
        if let Some(link) = link.filter(|_| media.contains("prefers-color-scheme")) {
            let is_dark = media.contains("dark");
            image.links.push((is_dark, link.to_string()));
        }
    }
    // Often the dark one, for a page that knows no theme.
    if image.links.iter().all(|(is_dark, _)| *is_dark) {
        image.links.push((false, shown.to_string()));
    }
    image
}

/// Of two with one name the first counts.
fn attribute<'a>(tag: &'a str, name: &str) -> &'a str {
    let found = ATTRIBUTE
        .captures_iter(tag)
        .find(|attribute| attribute[1].eq_ignore_ascii_case(name));
    let value = found.and_then(|attribute| (2..=4).find_map(|group| attribute.get(group)));
    value.map_or("", |value| value.as_str().trim())
}

/// Its text or its file is the project's name, or says that it is a logo and
/// not somebody else's.
fn is_logo(alt: &str, link: &str, names: &[Vec<String>]) -> bool {
    let file = link.split(['?', '#']).next().unwrap_or_default();
    let file = split(file).1;
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let texts = [words(alt), words(stem)];
    let is_one_of = |word: &String, list: &[&str]| list.contains(&word.as_str());
    if texts
        .iter()
        .flatten()
        .any(|word| is_one_of(word, &OTHER_PICTURES))
    {
        return false;
    }
    texts.iter().filter(|text| !text.is_empty()).any(|text| {
        if names.iter().any(|name| name.concat() == text.concat()) {
            return true;
        }
        let whose: Vec<&String> = text
            .iter()
            .filter(|word| !is_one_of(word, &PLAIN_WORDS))
            .filter(|word| !word.chars().all(|letter| letter.is_ascii_digit()))
            .collect();
        let ours = |word: &String| {
            let mut names = names.iter();
            names.any(|name| name.contains(word) || name.concat() == *word)
        };
        text.iter().any(|word| is_one_of(word, &["icon", "logo"]))
            && (whose.is_empty() || whose.into_iter().any(ours))
    })
}
