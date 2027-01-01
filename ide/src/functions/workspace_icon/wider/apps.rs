//! The icons of apps: iOS and macOS, Android, Expo, Electron and Tauri.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::{Icon, Project};
use super::{MANIFEST_BYTES, MAX_SIZES, join, json, pair, split, strings};

const ELECTRON_FILES: [&str; 4] = [
    "electron-builder.json",
    "electron-builder.yaml",
    "electron-builder.yml",
    "package.json",
];
/// A large repository has a `package.json` in every corner.
const MAX_ELECTRON_FILES: usize = 200;

pub(super) fn icon(project: &Project, files: &[String]) -> Option<Icon> {
    files
        .iter()
        .find_map(|file| apple_icon(project, file))
        .or_else(|| android_icon(project, files))
        .or_else(|| files.iter().find_map(|file| expo_icon(project, file)))
        .or_else(|| {
            let files = files.iter();
            files
                .filter(|file| ELECTRON_FILES.contains(&split(file).1))
                .take(MAX_ELECTRON_FILES)
                .find_map(|file| electron_icon(project, file))
        })
        .or_else(|| files.iter().find_map(|file| tauri_icon(project, file)))
}

fn apple_icon(project: &Project, file: &str) -> Option<Icon> {
    if !file.ends_with(".xcassets/AppIcon.appiconset/Contents.json") {
        return None;
    }
    let set = json(project, file)?;
    let (mut light, mut dark) = (Vec::new(), Vec::new());
    for image in set["images"].as_array()? {
        let Some(name) = image["filename"].as_str() else {
            continue;
        };
        let looks = image["appearances"].as_array().into_iter().flatten();
        let looks: Vec<&str> = looks.filter_map(|look| look["value"].as_str()).collect();
        let path = join(split(file).0, name);
        if looks.is_empty() {
            light.push(path);
        } else if looks.contains(&"dark") {
            dark.push(path);
        }
    }
    pair(project, &light, &dark)
}

/// The app itself before its debug build and its watch, and in each the whole
/// icon before the half of one that another file puts together.
fn android_icon(project: &Project, files: &[String]) -> Option<Icon> {
    let mut launchers: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for file in files {
        if let Some(place) = launcher(file) {
            launchers.entry(place).or_default().push(file.clone());
        }
    }
    let mut launchers = launchers.values();
    launchers.find_map(|sizes| pair(project, sizes, &[]))
}

/// How late a launcher's picture comes; `None` for any other file.
fn launcher(file: &str) -> Option<(bool, usize, &str, u8)> {
    let (folder, name) = split(file);
    let stem = name.strip_suffix(".png");
    let stem = stem.or_else(|| name.strip_suffix(".webp"))?;
    let kind = match stem {
        "ic_launcher" => 0,
        // For the store, in one large size.
        "ic_launcher-playstore" | "ic_launcher-web" => 1,
        "ic_launcher_round" => 2,
        "ic_launcher_foreground" => 3,
        _ => return None,
    };
    let source = if kind == 1 {
        folder
    } else {
        let (resources, density) = split(folder);
        let (source, last) = split(resources);
        let drawn = density.starts_with("mipmap") || density.starts_with("drawable");
        if last != "res" || !drawn {
            return None;
        }
        source
    };
    let is_main = source.split('/').any(|part| part == "main");
    Some((!is_main, source.matches('/').count(), source, kind))
}

fn expo_icon(project: &Project, file: &str) -> Option<Icon> {
    if !["app.json", "app.config.json"].contains(&split(file).1) {
        return None;
    }
    let app = json(project, file)?;
    let expo = &app["expo"];
    let at = |icon: &Value| {
        let paths = strings(icon).into_iter();
        let paths = paths.map(|path| join(split(file).0, path));
        paths.collect::<Vec<_>>()
    };
    let ios = &expo["ios"]["icon"];
    // The dark one stands beside a light one, never for it while there is one.
    let with_dark = |light: &Value| {
        let light = at(light);
        (!light.is_empty()).then(|| pair(project, &light, &at(&ios["dark"])))?
    };
    with_dark(&expo["icon"])
        .or_else(|| pair(project, &at(ios), &[]))
        .or_else(|| with_dark(&ios["light"]))
        .or_else(|| pair(project, &at(&expo["web"]["favicon"]), &[]))
}

/// electron-builder's own places, and what its settings say instead.
fn electron_icon(project: &Project, file: &str) -> Option<Icon> {
    let (folder, name) = split(file);
    let settings = if name == "package.json" {
        let package = json(project, file)?;
        let uses_electron = ["dependencies", "devDependencies"]
            .into_iter()
            .any(|kind| !package[kind]["electron"].is_null());
        if !uses_electron && package["build"]["appId"].is_null() {
            return None;
        }
        package["build"].clone()
    } else if name.ends_with(".json") {
        json(project, file)?
    } else {
        let (_, bytes) = project.read(file, MANIFEST_BYTES)?;
        serde_yaml_ng::from_slice::<Value>(&bytes).ok()?
    };
    let resources = settings["directories"]["buildResources"].as_str();
    let resources = join(folder, resources.unwrap_or("build"));
    let mut names = Vec::new();
    for system in [
        &settings["icon"],
        &settings["linux"]["icon"],
        &settings["mac"]["icon"],
        &settings["win"]["icon"],
    ] {
        for icon in strings(system) {
            names.extend([join(folder, icon), join(&resources, icon)]);
        }
    }
    names.extend(["icon.png", "icon.ico", "icon.svg"].map(|icon| join(&resources, icon)));
    let sizes = join(&resources, "icons");
    let entries = project.entries(&sizes, MAX_SIZES).into_iter();
    names.extend(entries.map(|(size, _)| join(&sizes, &size)));
    pair(project, &names, &[])
}

fn tauri_icon(project: &Project, file: &str) -> Option<Icon> {
    let (folder, name) = split(file);
    if name != "tauri.conf.json" {
        return None;
    }
    let settings = json(project, file)?;
    // Tauri 2, then Tauri 1.
    let names: Vec<String> = [
        &settings["bundle"]["icon"],
        &settings["tauri"]["bundle"]["icon"],
    ]
    .into_iter()
    .flat_map(strings)
    .chain(["icons/icon.png"])
    .map(|icon| join(folder, icon))
    .collect();
    pair(project, &names, &[])
}
