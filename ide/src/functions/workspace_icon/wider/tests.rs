use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::{TempDir, tempdir};

use super::super::{Icon, IconCache, MAX_ICON_BYTES, WorkspaceIconRequest, find_icon, handle_icon};
use super::{is_banner, svg_shape, words};
use crate::config::ShellConfig;

/// A PNG as far as anybody looks here.
fn png(width: u32, height: u32) -> Vec<u8> {
    let sides = [width.to_be_bytes(), height.to_be_bytes()].concat();
    let start = &b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..];
    [start, &sides, b"IEND"].concat()
}

fn svg(width: u32, height: u32) -> Vec<u8> {
    format!(r#"<svg viewBox="0 0 {width} {height}"><path/></svg>"#).into_bytes()
}

fn put(folder: &TempDir, name: &str, bytes: &[u8]) {
    let path = folder.path().join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A project with these files; a name that ends like a picture is one, of
/// `sides` pixels, and anything else is the text given.
fn project(files: &[(&str, &str)]) -> TempDir {
    let folder = tempdir().unwrap();
    for (name, text) in files {
        let sides = text.split_once('x');
        let sides = sides.map(|(w, h)| (w.parse::<u32>(), h.parse::<u32>()));
        match sides {
            Some((Ok(width), Ok(height))) if name.ends_with(".svg") => {
                put(&folder, name, &svg(width, height));
            }
            Some((Ok(width), Ok(height))) => put(&folder, name, &png(width, height)),
            _ => put(&folder, name, text.as_bytes()),
        }
    }
    folder
}

fn find(folder: &Path) -> Option<Icon> {
    let end = Instant::now() + Duration::from_secs(60);
    find_icon(&folder.to_string_lossy(), &ShellConfig::default(), end).unwrap()
}

/// The icon's path as it is called inside the project.
fn found_in(folder: &Path) -> Option<String> {
    let root = std::fs::canonicalize(folder).unwrap();
    let icon = find(folder)?;
    let path = Path::new(&icon.path).strip_prefix(root).unwrap();
    Some(path.to_string_lossy().replace('\\', "/"))
}

fn found(files: &[(&str, &str)]) -> Option<String> {
    found_in(project(files).path())
}

fn expect(files: &[(&str, &str)], icon: &str) {
    assert_eq!(found(files).as_deref(), Some(icon), "{files:?}");
}

fn expect_none(files: &[(&str, &str)]) {
    assert_eq!(found(files), None, "{files:?}");
}

mod apps;

const LOGO_README: &str = "# Acme\n![Acme logo](art/a.png)\n";

#[test]
fn each_place_comes_before_the_next() {
    let folder = project(&[("site/public/favicon.png", "64x64")]);
    let mut places = vec!["site/public/favicon.png"];
    for (name, text, icon) in [
        ("docs/logo.png", "64x64", "docs/logo.png"),
        ("README.md", LOGO_README, "art/a.png"),
        (
            "app/src/main/res/mipmap-hdpi/ic_launcher.png",
            "72x72",
            "app/src/main/res/mipmap-hdpi/ic_launcher.png",
        ),
        ("package.json", r#"{"icon":"art/b.png"}"#, "art/b.png"),
        ("static/favicon.png", "32x32", "static/favicon.png"),
    ] {
        put(&folder, "art/a.png", &png(64, 64));
        put(&folder, "art/b.png", &png(64, 64));
        assert_eq!(found_in(folder.path()).as_deref(), places.last().copied());
        let bytes = if name.ends_with(".png") {
            png(64, 64)
        } else {
            text.as_bytes().to_vec()
        };
        put(&folder, name, &bytes);
        places.push(icon);
    }
    assert_eq!(found_in(folder.path()).as_deref(), places.last().copied());
}

#[test]
fn a_manifest_names_the_icon() {
    let icon = ("art/a.png", "128x128");
    for (file, text) in [
        ("package.json", r#"{"icon":"./art/a.png"}"#),
        (
            "Cargo.toml",
            "[package]\nicon = \"no.png\"\n[package.metadata.bundle]\nicon = [\n  'art/a.png',\n]\n",
        ),
        (
            "pyproject.toml",
            "[tool.briefcase.app.acme]\nicon = \"art/a.png\"\n",
        ),
        // A browser extension's.
        ("manifest.json", r#"{"icons":{"128":"art/a.png"}}"#),
        (
            "site.webmanifest",
            r#"{"icons":[{"src":"/art/a.png?v=2"}]}"#,
        ),
        (
            "web/manifest.webmanifest",
            r#"{"icons":[{"src":"../art/a.png","sizes":"128x128"}]}"#,
        ),
    ] {
        expect(&[icon, (file, text)], "art/a.png");
    }
    // Not where a manifest is about something else, nor another table.
    expect_none(&[
        icon,
        ("lib/manifest.json", r#"{"icons":{"1":"../art/a.png"}}"#),
    ]);
    expect_none(&[icon, ("Cargo.toml", "[package]\nicon = \"art/a.png\"\n")]);
}

#[test]
fn a_broken_manifest_counts_as_not_there() {
    for (file, text) in [
        ("package.json", r#"{"icon":"art/a.png""#),
        ("package.json", r#"["icon"]"#),
        ("manifest.json", r#"{"icons":7}"#),
        ("app.json", r#"{"expo":{"icon":{"a":1}}}"#),
        (
            "Cargo.toml",
            "[package.metadata.bundle\nicon = [\"art/a.png\"",
        ),
        ("electron-builder.yml", "icon: [art/a.png"),
    ] {
        expect_none(&[("art/a.png", "128x128"), (file, text)]);
    }
}

#[test]
fn a_manifest_leads_to_files_of_the_project_only() {
    let parent = project(&[("secret.png", "128x128"), ("app/keep", "")]);
    let secret = parent.path().join("secret.png");
    let secret = secret.to_string_lossy();
    for icon in ["../secret.png", "art/../../secret.png", &secret] {
        let icon = icon.replace('\\', "/");
        let manifest = format!(r#"{{"icon":"{icon}","icons":[{{"src":"{icon}"}}]}}"#);
        for (file, text) in [
            ("package.json", manifest.clone()),
            ("manifest.json", manifest),
            ("app.json", format!(r#"{{"expo":{{"icon":"{icon}"}}}}"#)),
            ("README.md", format!("![logo]({icon})")),
        ] {
            put(&parent, &format!("app/{file}"), text.as_bytes());
        }
        assert_eq!(found_in(&parent.path().join("app")), None, "{icon}");
    }
}

#[test]
fn of_several_sizes_the_smallest_that_is_large_enough() {
    let manifest = r#"{"icons":[{"src":"a.png"},{"src":"b.png"},{"src":"c.png"},
        {"src":"d.png","purpose":"maskable"},{"src":"e.svg","purpose":"monochrome"}]}"#;
    let sizes = |a, b, c| {
        found(&[
            ("site.webmanifest", manifest),
            ("a.png", a),
            ("b.png", b),
            ("c.png", c),
            ("d.png", "128x128"),
            ("e.svg", "128x128"),
        ])
        .unwrap()
    };
    assert_eq!(sizes("512x512", "192x192", "48x48"), "b.png");
    assert_eq!(sizes("512x512", "192x192", "128x128"), "c.png");
    assert_eq!(sizes("16x16", "96x96", "48x48"), "b.png");
    // One to be masked only when there is no other.
    assert_eq!(sizes("", "", ""), "d.png");
}

#[test]
fn a_smaller_one_stands_in_for_one_that_is_too_large() {
    let folder = project(&[
        (
            "site.webmanifest",
            r#"{"icons":[{"src":"a.png"},{"src":"b.png"}]}"#,
        ),
        ("b.png", "64x64"),
    ]);
    let mut large = png(1024, 1024);
    large.resize(MAX_ICON_BYTES as usize + 1, 0);
    put(&folder, "a.png", &large);
    assert_eq!(found_in(folder.path()).unwrap(), "b.png");
}

#[test]
fn a_readme_shows_the_logo_at_its_top() {
    let logo = ("art/a.png", "128x128");
    for text in [
        "# Acme\n![Acme logo](art/a.png)",
        "# Acme\n![](./art/a.png \"Acme\") ![Logo](/art/a.png)",
        "<h1><img src='art/a.png' alt=\"Acme\" width=80> Acme</h1>",
        "# The Acme Kit\n<img alt=\"Acme icon\" src=\"art/a.png?raw=true\">",
        "![logo](https://raw.githubusercontent.com/acme/kit/main/art/a.png)",
        "![logo](https://github.com/acme/kit/blob/main/art/a.png?raw=true)",
    ] {
        expect(&[("README.md", text), logo], "art/a.png");
    }
    expect(
        &[(".github/readme.md", "![logo](../art/a.png)"), logo],
        "art/a.png",
    );
    for text in [
        // Below the first section, and in a comment.
        "# Acme\n## Built with\n![Acme logo](art/a.png)",
        "<h2>Built with</h2><img alt=logo src=art/a.png>",
        "<!-- ![Acme logo](art/a.png) -->",
        // Not here, not a logo, and not this project's.
        "![logo](https://example.com/art/a.png)",
        "# Acme\n![A diagram](art/a.png)",
        "# Acme\n![Discord logo](art/a.png)",
        "# Acme\n![Acme logo, build status](art/a.png)",
        "# Acme\n![Acme logo screenshot](art/a.png)",
    ] {
        expect_none(&[("README.md", text), logo]);
    }
}

#[test]
fn a_badge_a_screenshot_and_a_banner_are_no_icon() {
    for name in [
        "logo-badge",
        "build-icon",
        "coverage-icon",
        "status-icon",
        "icon-screenshot",
    ] {
        let file = format!("art/{name}.svg");
        let text = format!("![]({file})");
        expect_none(&[("README.md", &text), (&file, "20x20")]);
    }
    for (sides, is_icon) in [("200x100", true), ("201x100", false), ("100x201", false)] {
        for name in ["docs/logo.png", "docs/logo.svg"] {
            assert_eq!(found(&[(name, sides)]).is_some(), is_icon, "{name} {sides}");
        }
    }
    assert_eq!(
        svg_shape(br#"<svg width="300px" height="100"/>"#),
        Some((300.0, 100.0))
    );
    assert_eq!(svg_shape(br#"<svg width="100%" height="10"/>"#), None);
    assert!(!is_banner((1.0, 2.0)));
}

#[test]
fn a_templates_logo_is_no_icon() {
    let page = "<link rel=icon href=/vite.svg>";
    let vite = ("public/vite.svg", "32x32");
    expect_none(&[("index.html", page), vite]);
    expect(
        &[("index.html", page), vite, ("docs/icon.svg", "32x32")],
        "docs/icon.svg",
    );
}

#[test]
fn a_logo_lies_in_the_usual_folders() {
    for name in [
        "logo.svg",
        ".github/logo.png",
        "docs/images/Logo.webp",
        "docs/icon.png",
    ] {
        expect(&[(name, "64x64")], name);
    }
    expect_none(&[("src/logo.png", "64x64")]);
    expect_none(&[(".hidden/public/favicon.svg", "64x64")]);

    // With the project's name in front, and nobody else's.
    let parent = project(&[("my_app/assets/myapp-x.png", "64x64")]);
    put(&parent, "my_app/assets/other-logo.png", &png(64, 64));
    let folder = parent.path().join("my_app");
    assert_eq!(found_in(&folder), None);
    put(&parent, "my_app/assets/MyApp-icon.png", &png(64, 64));
    assert_eq!(found_in(&folder).unwrap(), "assets/MyApp-icon.png");
}

#[test]
fn a_dark_and_a_light_one_are_both_there() {
    let two = [("art/a.png", "128x128"), ("art/b.png", "129x129")];
    let set = "A.xcassets/AppIcon.appiconset";
    let looks = r#"{"images":[{"filename":"../../art/a.png"},{"filename":"../../art/b.png",
        "appearances":[{"appearance":"luminosity","value":"dark"}]},{"filename":"c.png",
        "appearances":[{"appearance":"luminosity","value":"tinted"}]}]}"#;
    for (file, text) in [
        (format!("{set}/Contents.json"), looks),
        (
            "README.md".into(),
            "<picture><source media='(prefers-color-scheme: dark)' srcset='art/b.png 1x'>
             <img alt=logo src=art/a.png></picture>",
        ),
        (
            "README.md".into(),
            "<picture><source media='(prefers-color-scheme: dark)' srcset=art/b.png>
             <source media='(prefers-color-scheme: light)' srcset=art/a.png>
             <img alt=logo src=art/b.png></picture>",
        ),
        (
            "README.md".into(),
            "![logo](art/b.png#gh-dark-mode-only)\n![logo](art/a.png#gh-light-mode-only)",
        ),
    ] {
        let folder = project(&[two[0], two[1], (&file, text)]);
        let icon = find(folder.path()).unwrap();
        assert!(icon.path.ends_with("a.png"), "{text}: {}", icon.path);
        assert!(icon.dark.is_some_and(|dark| dark != icon.data), "{text}");
    }
}

#[test]
fn a_dark_one_is_told_by_its_name() {
    for (light, dark) in [
        ("docs/logo.svg", "docs/logo-dark.svg"),
        ("docs/logo-light.svg", "docs/logo-dark.svg"),
        ("docs/icon.png", "docs/icon_dark.png"),
        // Also beside one of the names that come first.
        ("public/favicon.svg", "public/favicon-dark.svg"),
    ] {
        let alone = find(project(&[(light, "64x64")]).path()).unwrap();
        assert_eq!(alone.dark, None);

        let folder = project(&[(light, "64x64"), (dark, "65x65")]);
        assert_eq!(found_in(folder.path()).as_deref(), Some(light));
        let both = find(folder.path()).unwrap();
        assert_eq!(both.data, alone.data);
        assert!(both.dark.is_some());
        // Another dark one is another icon.
        assert_ne!(both.version, alone.version);

        // The same picture twice is one, and a dark one alone stands for both.
        let same = project(&[(light, "64x64"), (dark, "64x64")]);
        let same = find(same.path()).unwrap();
        assert_eq!((same.dark, same.version), (None, alone.version));
    }
    let only = project(&[("docs/logo-dark.svg", "64x64")]);
    assert_eq!(found_in(only.path()).unwrap(), "docs/logo-dark.svg");
    assert_eq!(find(only.path()).unwrap().dark, None);
}

#[test]
fn other_peoples_folders_are_not_searched() {
    for folder in [
        "node_modules/a",
        "vendor",
        "target",
        "dist",
        "build",
        "ios/Pods",
        "examples/a",
        "Tests",
        ".cache",
    ] {
        expect_none(&[(&format!("{folder}/public/favicon.svg"), "64x64")]);
    }
    for git in ["lib/other/.git/HEAD", "lib/other/.git"] {
        expect_none(&[(git, "ref"), ("lib/other/public/favicon.svg", "64x64")]);
    }
    // The project's own `.git` says nothing.
    let own = [(".git/HEAD", "ref"), ("lib/a/public/favicon.svg", "64x64")];
    expect(&own, "lib/a/public/favicon.svg");
}

#[test]
fn a_search_goes_so_deep_and_no_deeper() {
    let deep = |folders: usize| format!("{}public/favicon.svg", "a/".repeat(folders));
    expect(&[(&deep(7), "64x64")], &deep(7));
    expect_none(&[(&deep(8), "64x64")]);
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_not_searched() {
    let (folder, outside) = (
        tempdir().unwrap(),
        project(&[("public/favicon.svg", "64x64")]),
    );
    std::os::unix::fs::symlink(outside.path(), folder.path().join("site")).unwrap();
    std::os::unix::fs::symlink(".", folder.path().join("again")).unwrap();
    assert_eq!(found_in(folder.path()), None);
}

#[test]
fn a_denied_folder_is_not_searched() {
    let folder = project(&[("site/public/favicon.svg", "64x64")]);
    let mut cfg = ShellConfig::default();
    cfg.fs.denylist_paths = vec![folder.path().join("site")];
    let end = Instant::now() + Duration::from_secs(60);
    let icon = find_icon(&folder.path().to_string_lossy(), &cfg, end);
    assert!(icon.unwrap().is_none());
}

#[test]
fn a_name_is_read_as_words() {
    assert_eq!(words("MyApp-icon_2"), ["my", "app", "icon", "2"]);
    assert_eq!(words("  "), Vec::<String>::new());
}

#[tokio::test]
async fn a_dark_one_that_is_denied_later_is_not_sent_any_more() {
    let folder = project(&[("logo.svg", "128x128"), ("logo-dark.svg", "130x130")]);
    let cache = Arc::new(IconCache::default());
    let ask = |cfg: ShellConfig| {
        let folders = vec![folder.path().to_string_lossy().into_owned()];
        let request = WorkspaceIconRequest {
            folders,
            version: None,
        };
        handle_icon(request, Arc::new(cfg), cache.clone())
    };
    let both = ask(ShellConfig::default()).await.unwrap();
    assert!(both.data.is_some() && both.dark.is_some());

    let mut cfg = ShellConfig::default();
    let root = std::fs::canonicalize(folder.path()).unwrap();
    cfg.fs.denylist_paths = vec![root.join("logo-dark.svg")];
    let light = ask(cfg).await.unwrap();
    assert_eq!((light.data, light.dark), (both.data, None));
}
