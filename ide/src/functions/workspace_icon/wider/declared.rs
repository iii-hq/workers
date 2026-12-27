//! The icon a manifest names: `package.json` (an editor's extension),
//! `Cargo.toml`, `pyproject.toml`, a web app's manifest, a browser extension's.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::super::{Icon, Project, pattern};
use super::{MANIFEST_BYTES, json, pair, served, split, strings};

pub(super) fn icon(project: &Project, files: &[String]) -> Option<Icon> {
    let package = json(project, "package.json").unwrap_or_default();
    let named: Vec<String> = strings(&package["icon"])
        .into_iter()
        .map(str::to_string)
        .collect();
    let from_toml =
        |file: &str, tables: &[&str]| pair(project, &toml_icons(project, file, tables), &[]);
    pair(project, &named, &[])
        .or_else(|| from_toml("Cargo.toml", &["package.metadata", "workspace.metadata"]))
        .or_else(|| from_toml("pyproject.toml", &["tool."]))
        .or_else(|| {
            let manifests = files.iter().filter(|file| is_web_manifest(file));
            let mut manifests = manifests.filter(|file| is_at_the_top(file));
            manifests.find_map(|file| web_icon(project, file))
        })
}

/// A site or an extension further down, of which there can be several.
pub(super) fn icon_of_a_part(project: &Project, files: &[String]) -> Option<Icon> {
    let manifests = files.iter().filter(|file| is_web_manifest(file));
    let mut manifests = manifests.filter(|file| !is_at_the_top(file));
    manifests.find_map(|file| web_icon(project, file))
}

fn is_at_the_top(file: &str) -> bool {
    !split(file).0.contains('/')
}

/// What `icon` and `icons` say in tables whose names start like one of these.
/// This worker has no TOML parser, and paths in quotes need none: a wrong one
/// is no picture.
fn toml_icons(project: &Project, file: &str, tables: &[&str]) -> Vec<String> {
    static TABLE_OR_ICON: LazyLock<Regex> = LazyLock::new(|| {
        pattern(concat!(
            r"(?m)^[ \t]*(?:\[\[?[ \t]*([^\[\]\n]+)\]",
            r#"|icons?[ \t]*=[ \t]*(\[[^\]]*\]|"[^"\n]*"|'[^'\n]*'))"#,
        ))
    });
    static TEXT: LazyLock<Regex> = LazyLock::new(|| pattern(r#""([^"\n]+)"|'([^'\n]+)'"#));
    let Some((_, bytes)) = project.read(file, MANIFEST_BYTES) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut icons = Vec::new();
    let mut counts = false;
    for found in TABLE_OR_ICON.captures_iter(&text) {
        if let Some(table) = found.get(1) {
            counts = tables.iter().any(|name| table.as_str().starts_with(name));
        } else if let Some(value) = found.get(2).filter(|_| counts) {
            let texts = TEXT.captures_iter(value.as_str());
            icons.extend(texts.filter_map(|text| {
                let path = text.get(1).or_else(|| text.get(2))?;
                Some(path.as_str())
            }));
        }
    }
    icons.into_iter().flat_map(with_endings).collect()
}

/// Briefcase names its icons without an ending, as each system has its own.
fn with_endings(path: &str) -> Vec<String> {
    if split(path).1.contains('.') {
        return vec![path.to_string()];
    }
    let endings = ["png", "svg", "ico"].into_iter();
    endings.map(|ending| format!("{path}.{ending}")).collect()
}

/// `manifest.json` can be anything, so only where a site or an extension has it.
fn is_web_manifest(file: &str) -> bool {
    let (folder, name) = split(file);
    match name {
        "manifest.webmanifest" | "site.webmanifest" => true,
        "manifest.json" => ["", "app", "public", "src", "static", "web"].contains(&split(folder).1),
        _ => false,
    }
}

fn web_icon(project: &Project, file: &str) -> Option<Icon> {
    let manifest = json(project, file)?;
    let (mut plain, mut masked) = (Vec::new(), Vec::new());
    match &manifest["icons"] {
        // A browser extension's, by size.
        Value::Object(sizes) => {
            let links = sizes.values().filter_map(Value::as_str);
            plain.extend(links.flat_map(|link| served(file, link)));
        }
        Value::Array(icons) => {
            for icon in icons {
                let paths = served(file, icon["src"].as_str().unwrap_or_default());
                let purpose = icon["purpose"].as_str().unwrap_or("any");
                if purpose.contains("any") {
                    plain.extend(paths);
                } else if purpose.contains("maskable") {
                    masked.extend(paths);
                }
            }
        }
        _ => {}
    }
    // One to be masked has a wide edge around it.
    pair(project, &plain, &[]).or_else(|| pair(project, &masked, &[]))
}
