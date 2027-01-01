//! The logo at the top of a README.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{ADDRESS, ATTRIBUTE, COMMENT, Icon, PAGE_BYTES, Project, pattern};
use super::{beside, is_nearly_square, json, pair, split, words};

/// Words that say nothing about whose logo it is.
const PLAIN_WORDS: &[&str] = &[
    "app",
    "black",
    "brand",
    "color",
    "colour",
    "dark",
    "default",
    "favicon",
    "for",
    "full",
    "icon",
    "icons",
    "image",
    "img",
    "large",
    "light",
    "logo",
    "logomark",
    "logos",
    "main",
    "mark",
    "mode",
    "of",
    "our",
    "outline",
    "picture",
    "png",
    "project",
    "readme",
    "round",
    "rounded",
    "small",
    "square",
    "svg",
    "symbol",
    "the",
    "transparent",
    "white",
];
const LOGO_WORDS: [&str; 5] = ["favicon", "icon", "logo", "logomark", "logos"];
/// Words of pictures that are something else, in their text, their name or a
/// folder they lie in. Not where the project itself is called that.
const OTHER_PICTURES: &[&str] = &[
    "architecture",
    "backer",
    "backers",
    "badge",
    "badges",
    "banner",
    "build",
    "chart",
    "cover",
    "coverage",
    "demo",
    "diagram",
    "example",
    "graph",
    "hero",
    "overview",
    "partner",
    "partners",
    "preview",
    "screen",
    "screens",
    "screenshot",
    "screenshots",
    "social",
    "sponsor",
    "sponsors",
    "status",
    "usage",
];
const ONLY_DARK: &str = "#gh-dark-mode-only";
const ONLY_LIGHT: &str = "#gh-light-mode-only";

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
static TITLE_END: LazyLock<Regex> = LazyLock::new(|| pattern(r":\s|\s[-–—|]\s|[–—|]"));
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
        let title = MARKUP.replace_all(title, " ");
        // `Acme: a kit for sites` is called Acme.
        let short = TITLE_END.splitn(&title, 2).next().unwrap_or_default();
        names.extend([words(&title), words(short)]);
    }
    if let Some(package) = json(project, "package.json") {
        let name = package["name"].as_str().unwrap_or_default();
        names.push(words(split(name).1));
    }
    names.retain(|name| !name.is_empty());

    let logos = images(head)
        .into_iter()
        .filter_map(|image| Some((image.says(&names)?, image)));
    logos.into_iter().find_map(|(says, image)| {
        let files = |of_dark: bool| -> Vec<String> {
            let links = image
                .links
                .iter()
                .filter(|(is_dark, _)| *is_dark == of_dark);
            let files = links.filter_map(|(_, link)| file_of(file, link));
            // A picture that only has the project's name can be of anything.
            let files = files.filter(|name| {
                let shown = || project.icon(name);
                says == Says::Logo || shown().is_some_and(|it| is_nearly_square(&it))
            });
            files.collect()
        };
        let (light, dark) = (files(false), files(true));
        let dark = &dark[..dark.len().min(1)];
        if light.is_empty() {
            return pair(project, &[], dark);
        }
        light.chunks(1).find_map(|light| pair(project, light, dark))
    })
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

/// Two that follow each other, one for each of GitHub's themes, are one.
fn images(head: &str) -> Vec<Image> {
    let mut images: Vec<Image> = Vec::new();
    for image in single_images(head) {
        let before = images.last().and_then(Image::only_theme);
        match (before, image.only_theme(), images.last_mut()) {
            (Some(before), Some(theme), Some(last)) if before != theme => {
                last.links.extend(image.links);
            }
            _ => images.push(image),
        }
    }
    images
}

fn single_images(head: &str) -> Vec<Image> {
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
            links: vec![(link.ends_with(ONLY_DARK), link.to_string())],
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
    // What is shown where no source fits: with one for each theme nowhere.
    let has = |of_dark: bool| image.links.iter().any(|(is_dark, _)| *is_dark == of_dark);
    let (has_light, has_dark) = (has(false), has(true));
    if !has_light {
        image.links.push((false, shown.to_string()));
    } else if !has_dark {
        image.links.push((true, shown.to_string()));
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Says {
    /// That it is a logo, and nobody else's.
    Logo,
    /// The project's name, and nothing more.
    Name,
}

impl Image {
    /// The one theme it is for, by GitHub's own words: whether that is dark.
    fn only_theme(&self) -> Option<bool> {
        match self.links.as_slice() {
            [(_, link)] if link.ends_with(ONLY_DARK) => Some(true),
            [(_, link)] if link.ends_with(ONLY_LIGHT) => Some(false),
            _ => None,
        }
    }

    fn says(&self, names: &[Vec<String>]) -> Option<Says> {
        let mut said = None;
        for (_, link) in &self.links {
            let says = says(&words(&self.alt), link, names)?;
            if said != Some(Says::Logo) {
                said = Some(says);
            }
        }
        said
    }
}

/// What a picture's text and its file say together. `None` when one of them
/// speaks of somebody else, or of another kind of picture.
fn says(alt: &[String], link: &str, names: &[Vec<String>]) -> Option<Says> {
    let path = link.split(['?', '#']).next().unwrap_or_default();
    let (folders, file) = split(path);
    let stem = words(file.rsplit_once('.').map_or(file, |(stem, _)| stem));
    let is_in = |word: &String, list: &[&str]| list.contains(&word.as_str());
    let is_ours = |word: &String| names.iter().any(|name| name.contains(word));
    let folders = words(folders);
    let mut all = alt.iter().chain(&stem).chain(&folders);
    if all.any(|word| is_in(word, OTHER_PICTURES) && !is_ours(word)) {
        return None;
    }

    let is_name = |text: &[String]| {
        let bare = own_words(text);
        let same = |name: &Vec<String>| {
            name.concat() == text.concat() || (!bare.is_empty() && own_words(name) == bare)
        };
        names.iter().any(same)
    };
    let says_logo = |text: &[String]| text.iter().any(|word| is_in(word, &LOGO_WORDS));
    // Only a text is a sentence, in which the whole name can stand.
    let has_name = |text: &[String]| {
        let mut names = names.iter().filter(|name| !name.is_empty());
        names.any(|name| text.windows(name.len()).any(|part| part == name))
    };
    let fits_alt = own_words(alt).is_empty() || is_name(alt) || (says_logo(alt) && has_name(alt));
    let fits_file = own_words(&stem).is_empty() || is_name(&stem);
    if !fits_alt || !fits_file {
        return None;
    }
    if says_logo(alt) || says_logo(&stem) {
        return Some(Says::Logo);
    }
    (is_name(alt) || is_name(&stem)).then_some(Says::Name)
}

/// The words that say whose it is. Not a single letter, nor a size.
fn own_words(text: &[String]) -> String {
    let words = text.iter().filter(|word| {
        let is_size = word.starts_with(|letter: char| letter.is_ascii_digit());
        word.chars().count() > 1 && !is_size && !PLAIN_WORDS.contains(&word.as_str())
    });
    words.map(String::as_str).collect()
}
