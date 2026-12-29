// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The profiles of one browser. What the browsers note about them lies in
//! files other programs can write, so a path from there is checked before use.

use std::path::{Component, Path, PathBuf};

use crate::database;
use crate::host::{Host, Os};
use crate::sources::{Browser, Engine, Profile};

/// The profiles that have cookies, without duplicates.
pub(crate) fn list(host: &Host, browser: &Browser, roots: &[PathBuf]) -> Vec<Profile> {
    let mut profiles: Vec<Profile> = Vec::new();
    for root in roots {
        let found = match browser.engine {
            Engine::Chromium => chromium(browser, root),
            Engine::Firefox => firefox(host, browser, root),
            Engine::Safari => safari(browser, root),
        };
        for profile in found {
            if !profiles.iter().any(|p| p.directory == profile.directory) {
                profiles.push(profile);
            }
        }
    }
    profiles
}

fn has_cookies(browser: &Browser, profile: &Profile) -> bool {
    browser.cookie_file(&profile.directory).is_some()
}

fn named(name: Option<&str>, otherwise: &str) -> String {
    match name.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => otherwise.to_string(),
    }
}

/// The names of the folders in `directory`, sorted.
fn folders(directory: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// One plain folder name: nothing that leads elsewhere.
fn is_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// `Local State` lists the profiles; without it, the folders with cookies.
fn chromium(browser: &Browser, root: &Path) -> Vec<Profile> {
    let declared = std::fs::read(root.join("Local State"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|state| {
            state
                .pointer("/profile/info_cache")
                .and_then(|cache| cache.as_object())
                .map(|cache| {
                    cache
                        .iter()
                        .filter(|(folder, _)| is_folder_name(folder))
                        .map(|(folder, info)| Profile {
                            name: named(info.get("name").and_then(|name| name.as_str()), folder),
                            directory: root.join(folder),
                        })
                        .collect::<Vec<_>>()
                })
        })
        .unwrap_or_default();
    let found = if declared.is_empty() {
        folders(root)
            .into_iter()
            .map(|folder| Profile {
                directory: root.join(&folder),
                name: folder,
            })
            .collect()
    } else {
        declared
    };
    found
        .into_iter()
        .filter(|profile| has_cookies(browser, profile))
        .collect()
}

/// `profiles.ini` lists the profiles. It may name old ones, so when none of
/// them has cookies the folders are looked through too.
fn firefox(host: &Host, browser: &Browser, root: &Path) -> Vec<Profile> {
    let declared: Vec<Profile> = std::fs::read_to_string(root.join("profiles.ini"))
        .map(|ini| parse_profiles_ini(&ini, root))
        .unwrap_or_default()
        .into_iter()
        .filter(|profile| has_cookies(browser, profile))
        .collect();
    if !declared.is_empty() {
        return declared;
    }
    let parent = match host.os {
        Os::Linux => root.to_path_buf(),
        Os::MacOs | Os::Windows => root.join("Profiles"),
    };
    folders(&parent)
        .into_iter()
        .map(|folder| Profile {
            directory: parent.join(&folder),
            name: folder,
        })
        .filter(|profile| has_cookies(browser, profile))
        .collect()
}

/// `[ProfileN]` blocks are profiles; `[Install…]` ones only choose a default.
fn parse_profiles_ini(ini: &str, root: &Path) -> Vec<Profile> {
    #[derive(Default)]
    struct Block<'a> {
        name: Option<&'a str>,
        path: Option<&'a str>,
        is_relative: Option<&'a str>,
    }

    fn profile(block: &Block<'_>, root: &Path) -> Option<Profile> {
        let text = block.path.filter(|path| !path.is_empty())?;
        if text.contains('\0') {
            return None;
        }
        let path = Path::new(text);
        let directory = match block.is_relative {
            // Only below the root: a relative path that climbs out is refused.
            None | Some("1") => path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
                .then(|| root.join(path))?,
            // Firefox lets a person put a profile anywhere.
            Some("0") => path.is_absolute().then(|| path.to_path_buf())?,
            Some(_) => return None,
        };
        Some(Profile {
            name: named(block.name, text),
            directory,
        })
    }

    let mut profiles = Vec::new();
    let mut block: Option<Block<'_>> = None;
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            profiles.extend(block.take().and_then(|block| profile(&block, root)));
            block = is_profile_heading(line).then(Block::default);
            continue;
        }
        let (Some(block), Some((key, value))) = (block.as_mut(), line.split_once('=')) else {
            continue;
        };
        let value = Some(value.trim());
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => block.name = value,
            "path" => block.path = value,
            "isrelative" => block.is_relative = value,
            _ => {}
        }
    }
    profiles.extend(block.and_then(|block| profile(&block, root)));
    profiles
}

fn is_profile_heading(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    line.strip_prefix("[profile")
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|group| group.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The default profile has its cookies in `root`, a named one in a folder of
/// its own; `SafariTabs.db` knows the names.
fn safari(browser: &Browser, root: &Path) -> Vec<Profile> {
    let Some(library) = root.parent() else {
        return Vec::new();
    };
    let declared: Vec<(Option<String>, String)> =
        database::with_copy(&library.join("Safari").join("SafariTabs.db"), |tabs| {
            tabs.prepare(
                "select title, external_uuid from bookmarks \
                 where parent = 0 and type = 1 and subtype = 2 and deleted = 0 \
                 order by order_index",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
        })
        .unwrap_or_default();

    let default_name = declared
        .iter()
        .find(|(_, uuid)| uuid == "DefaultProfile")
        .map_or_else(
            || "Safari".to_string(),
            |(title, _)| named(title.as_deref(), "Personal"),
        );
    let mut profiles = vec![Profile {
        name: default_name,
        directory: root.to_path_buf(),
    }];

    let stores = library.join("WebKit").join("WebsiteDataStore");
    if declared.is_empty() {
        for folder in folders(&stores).into_iter().filter(|name| is_uuid(name)) {
            profiles.push(Profile {
                directory: stores.join(&folder).join("Cookies"),
                name: folder,
            });
        }
    } else {
        // With the list at hand, a removed profile's folder isn't brought back.
        for (title, uuid) in declared.iter().filter(|(_, uuid)| is_uuid(uuid)) {
            profiles.push(Profile {
                name: named(title.as_deref(), uuid),
                directory: stores.join(uuid.to_ascii_lowercase()).join("Cookies"),
            });
        }
    }
    profiles.retain(|profile| has_cookies(browser, profile));
    profiles
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/made-up/firefox";

    fn parse(ini: &str) -> Vec<(String, PathBuf)> {
        parse_profiles_ini(ini, Path::new(ROOT))
            .into_iter()
            .map(|profile| (profile.name, profile.directory))
            .collect()
    }

    #[test]
    fn install_blocks_are_not_profiles() {
        let ini = "[Install4F96D1932A9F858E]\nDefault=Profiles/a.default\nLocked=1\n\n\
                   [Profile1]\nName=Work\nIsRelative=1\nPath=Profiles/b.work\n\n\
                   [Profile0]\nName=\nPath=Profiles/a.default\n\n[General]\nVersion=2\n";
        assert_eq!(
            parse(ini),
            [
                ("Work".to_string(), Path::new(ROOT).join("Profiles/b.work")),
                (
                    "Profiles/a.default".to_string(),
                    Path::new(ROOT).join("Profiles/a.default")
                ),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_path_leaves_the_root_only_when_it_says_it_is_absolute() {
        let block = |path: &str, relative: &str| {
            parse(&format!(
                "[Profile0]\nName=P\nIsRelative={relative}\nPath={path}\n"
            ))
            .len()
        };
        assert_eq!(block("../elsewhere", "1"), 0);
        assert_eq!(block("Profiles/../../elsewhere", "1"), 0);
        assert_eq!(block("/elsewhere", "1"), 0);
        assert_eq!(block("elsewhere", "0"), 0);
        assert_eq!(block("/elsewhere", "2"), 0);
        assert_eq!(block("/elsewhere", "0"), 1);
    }

    #[test]
    fn only_plain_folder_names_pass() {
        for name in ["", ".", "..", "../x", "a/b", "a\\b", "a\0b"] {
            assert!(!is_folder_name(name), "{name:?}");
        }
        assert!(is_folder_name("Profile 1"));
    }

    #[test]
    fn a_uuid_has_five_groups_of_hex() {
        assert!(is_uuid("0F0E0D0C-1111-2222-3333-444455556666"));
        assert!(!is_uuid("0F0E0D0C-1111-2222-3333-44445555666/"));
        assert!(!is_uuid("DefaultProfile"));
    }
}
