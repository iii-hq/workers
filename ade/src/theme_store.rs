//! The themes people and agents added, in `<data_dir>/themes.json` beside the
//! workspace layout. Which theme is chosen is not here: that is in
//! `configuration` (`configuration/parts.rs`).
//!
//! A theme is names and plain colours. What is stored is checked for that form
//! only; whether a colour can be read is worked out where it is painted
//! (`web/src/lib/theme/guard.ts`), for every theme alike.
//!
//! An agent's theme is `offered` until a person keeps it. An agent can change
//! an offered theme and no other.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

use crate::workspace_store::{WorkspaceStore, replace_file};

pub const THEMES_FILE: &str = "themes.json";
/// iii's own look, which is no theme, and the themes the console brings
/// (`web/src/lib/theme/themes.ts`; a test holds the two together).
pub const BUILT_IN: [&str; 5] = ["iii", "grove", "ocean", "ember", "iris"];
/// Far more than the 100 a browser adds to, so that what other browsers kept
/// by themselves finds room when it moves here.
pub const MOST_THEMES: usize = 1000;
/// Offered and not yet kept or deleted by a person, of all agents together.
pub const MOST_OFFERED: usize = 10;
pub const LONGEST_NAME: usize = 48;
const MOST_COLORS: usize = 64;

/// The colours a theme can set (`ROLES` in `web/src/lib/theme/palette.ts`; a
/// test holds the two together).
pub const ROLES: [&str; 38] = [
    "background",
    "foreground",
    "card",
    "card-foreground",
    "popover",
    "popover-foreground",
    "primary",
    "primary-foreground",
    "secondary",
    "secondary-foreground",
    "muted",
    "muted-foreground",
    "accent",
    "accent-foreground",
    "destructive",
    "destructive-foreground",
    "destructive-ink",
    "border",
    "input",
    "ring",
    "sidebar",
    "sidebar-foreground",
    "sidebar-primary",
    "sidebar-primary-foreground",
    "sidebar-accent",
    "sidebar-accent-foreground",
    "sidebar-border",
    "sidebar-ring",
    "success",
    "warning",
    "skill",
    "chart-1",
    "chart-2",
    "chart-3",
    "chart-4",
    "chart-5",
    "accent-ink",
    "ink-ghost",
];

pub type Colors = BTreeMap<String, String>;

/// One mode of a theme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Side {
    pub colors: Colors,
    /// The code colours a theme file brought.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub code: Colors,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Theme {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<Side>,
    /// An agent made it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    /// An agent made it and no person has kept it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offered: bool,
}

/// Why nothing was changed.
#[derive(Debug, PartialEq)]
pub enum Refused {
    Invalid(String),
    TooMany(String),
    /// The theme is a person's, or iii's.
    NotYours(String),
    Unavailable(String),
}

pub fn is_theme_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `#rgb`, `#rrggbb`, or `oklch(L C H)` with an optional ` / alpha`, in plain
/// decimals: nothing that names an address, a variable or a function.
pub fn is_plain_color(color: &str) -> bool {
    if let Some(digits) = color.strip_prefix('#') {
        return matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let Some(inner) = color
        .strip_prefix("oklch(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let number = |part: &str| {
        (1..=12).contains(&part.len())
            && part.starts_with(|c: char| c.is_ascii_digit())
            && part.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && part.parse::<f64>().is_ok()
    };
    match inner.split(' ').collect::<Vec<_>>()[..] {
        [l, c, h] => [l, c, h].into_iter().all(number),
        [l, c, h, "/", alpha] => [l, c, h, alpha].into_iter().all(number),
        _ => false,
    }
}

/// Names and plain colours, whichever names this version of the console knows.
fn check_colors(colors: &Colors) -> Result<(), Refused> {
    if colors.len() > MOST_COLORS {
        return Err(Refused::Invalid(format!(
            "a theme has at most {MOST_COLORS} colours for each mode"
        )));
    }
    for (name, color) in colors {
        if !is_theme_id(name) {
            return Err(Refused::Invalid("a colour's name is not one".into()));
        }
        if !is_plain_color(color) {
            return Err(Refused::Invalid(format!(
                "`{name}` is not a plain colour: use #rrggbb or oklch(L C H)"
            )));
        }
    }
    Ok(())
}

fn check_side(side: &Side) -> Result<(), Refused> {
    if side.colors.is_empty() {
        return Err(Refused::Invalid(
            "a mode needs at least one colour, or leave it out".into(),
        ));
    }
    check_colors(&side.colors)?;
    check_colors(&side.code)
}

/// What an agent sent for one mode: only names from [`ROLES`].
pub fn agent_side(colors: Colors) -> Result<Side, Refused> {
    let unknown: Vec<_> = colors
        .keys()
        .filter(|name| !ROLES.contains(&name.as_str()))
        .take(5)
        .map(|name| name.chars().take(40).collect::<String>())
        .collect();
    if !unknown.is_empty() {
        return Err(Refused::Invalid(format!(
            "unknown colour names: {}; ade::themes::list has the known ones",
            unknown.join(", ")
        )));
    }
    let side = Side {
        colors,
        code: Colors::new(),
    };
    check_side(&side)?;
    Ok(side)
}

/// An agent's name for a theme: one short line of letters, digits and the
/// signs a name has. Anything else is refused, not repaired.
pub fn agent_name(name: &str) -> Result<String, Refused> {
    let name = name.trim();
    let plain = |c: char| c.is_alphanumeric() || " -_+&.,'()".contains(c);
    if name.is_empty() || name.chars().count() > LONGEST_NAME || !name.chars().all(plain) {
        return Err(Refused::Invalid(format!(
            "`name` is 1 to {LONGEST_NAME} letters, digits and spaces"
        )));
    }
    Ok(name.to_string())
}

/// What an agent wants to change in its theme, or make a new one from.
#[derive(Debug, Default)]
pub struct Offer {
    pub id: Option<String>,
    pub name: Option<String>,
    pub light: Option<Side>,
    pub dark: Option<Side>,
}

/// Where the file is stands in the log; an agent has no use for it.
fn unreadable(path: &Path, error: &dyn std::fmt::Display) -> Refused {
    tracing::warn!(path = %path.display(), %error, "themes file can't be read");
    Refused::Unavailable("the themes file can't be read; the ADE worker's log says why".into())
}

async fn read_themes(dir: &Path) -> Result<Vec<Theme>, Refused> {
    let path = dir.join(THEMES_FILE);
    let bytes = match tokio::fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unreadable(&path, &error)),
    };
    serde_json::from_slice::<Document>(&bytes)
        .map(|document| document.themes)
        .map_err(|error| unreadable(&path, &error))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Document {
    themes: Vec<Theme>,
}

#[derive(Debug)]
pub struct ThemeStore {
    /// Knows the data directory, which can move.
    place: Arc<WorkspaceStore>,
    /// Held across each load, change and save.
    write_lock: Mutex<()>,
    /// Bumped whenever what a browser would read has changed.
    changed: watch::Sender<()>,
}

impl ThemeStore {
    pub fn new(place: Arc<WorkspaceStore>) -> Self {
        Self {
            place,
            write_lock: Mutex::new(()),
            changed: watch::Sender::new(()),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// Tell every browser to read again.
    pub fn ring(&self) {
        self.changed.send_replace(());
    }

    /// The stored themes. A file that can't be read is an error and is left as
    /// it is: unlike the layout beside it, it is somebody's work.
    pub async fn load(&self) -> Result<Vec<Theme>, Refused> {
        read_themes(&self.place.dir().await).await
    }

    /// `dir` is the one the themes were read from: it can move in between.
    async fn store(&self, dir: &Path, themes: Vec<Theme>) -> Result<(), Refused> {
        let body = serde_json::to_vec_pretty(&Document { themes })
            .map_err(|error| Refused::Unavailable(error.to_string()))?;
        replace_file(dir, THEMES_FILE, &body)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "themes not saved");
                Refused::Unavailable("the themes file can't be written".into())
            })?;
        self.ring();
        Ok(())
    }

    /// A person's save: a new theme, or one in the place of the theme with its
    /// id. It is theirs from then on.
    pub async fn save(&self, mut theme: Theme) -> Result<(), Refused> {
        if !is_theme_id(&theme.id) || BUILT_IN.contains(&theme.id.as_str()) {
            return Err(Refused::Invalid("this id can't be used".into()));
        }
        let length = theme.name.chars().count();
        if theme.name.trim().is_empty() || length > LONGEST_NAME {
            return Err(Refused::Invalid("a theme needs a short name".into()));
        }
        if theme.light.is_none() && theme.dark.is_none() {
            return Err(Refused::Invalid("a theme needs colours".into()));
        }
        for side in [&theme.light, &theme.dark].into_iter().flatten() {
            check_side(side)?;
        }
        theme.offered = false;
        let _guard = self.write_lock.lock().await;
        let dir = self.place.dir().await;
        let mut themes = read_themes(&dir).await?;
        let kept = themes
            .iter()
            .filter(|one| !one.offered && one.id != theme.id)
            .count();
        if kept >= MOST_THEMES {
            return Err(Refused::TooMany(format!(
                "{MOST_THEMES} themes is the most"
            )));
        }
        match themes.iter_mut().find(|one| one.id == theme.id) {
            Some(there) => *there = theme,
            None => themes.push(theme),
        }
        self.store(&dir, themes).await
    }

    pub async fn delete(&self, id: &str) -> Result<bool, Refused> {
        let _guard = self.write_lock.lock().await;
        let dir = self.place.dir().await;
        let mut themes = read_themes(&dir).await?;
        let before = themes.len();
        themes.retain(|one| one.id != id);
        if themes.len() == before {
            return Ok(false);
        }
        self.store(&dir, themes).await?;
        Ok(true)
    }

    /// An agent's save: a new theme, or a change to one that is still
    /// offered. Never a person's, never iii's.
    pub async fn offer(&self, offer: Offer) -> Result<Theme, Refused> {
        let _guard = self.write_lock.lock().await;
        let dir = self.place.dir().await;
        let mut themes = read_themes(&dir).await?;
        let theme = match offer.id {
            Some(id) => {
                let theme = themes
                    .iter_mut()
                    .find(|one| one.id == id && one.offered)
                    .ok_or_else(|| {
                        Refused::NotYours(
                            "only a theme an agent made and nobody kept yet can be changed; \
                             leave out `id` to make a new one"
                                .into(),
                        )
                    })?;
                if let Some(name) = offer.name {
                    theme.name = name;
                }
                if offer.light.is_some() {
                    theme.light = offer.light;
                }
                if offer.dark.is_some() {
                    theme.dark = offer.dark;
                }
                theme.clone()
            }
            None => {
                if themes.iter().filter(|one| one.offered).count() >= MOST_OFFERED {
                    return Err(Refused::TooMany(format!(
                        "agents have {MOST_OFFERED} themes here that nobody kept yet, which is \
                         the most; change one of them with `id`, or ask the person to delete some \
                         in Settings, Appearance"
                    )));
                }
                let number = uuid::Uuid::new_v4().simple().to_string();
                let theme = Theme {
                    id: format!("agent-{}", &number[..12]),
                    name: offer
                        .name
                        .ok_or_else(|| Refused::Invalid("a new theme needs a `name`".into()))?,
                    light: offer.light,
                    dark: offer.dark,
                    by_agent: true,
                    offered: true,
                };
                if theme.light.is_none() && theme.dark.is_none() {
                    return Err(Refused::Invalid(
                        "a new theme needs colours: `light`, `dark` or both".into(),
                    ));
                }
                themes.push(theme.clone());
                theme
            }
        };
        self.store(&dir, themes).await?;
        Ok(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(pairs: &[(&str, &str)]) -> Colors {
        pairs
            .iter()
            .map(|(name, color)| (name.to_string(), color.to_string()))
            .collect()
    }

    fn side(background: &str) -> Side {
        Side {
            colors: colors(&[("background", background)]),
            code: Colors::new(),
        }
    }

    fn theme(id: &str) -> Theme {
        Theme {
            id: id.into(),
            name: id.to_uppercase(),
            dark: Some(side("oklch(0.2 0.01 160)")),
            ..Theme::default()
        }
    }

    fn offer(name: &str) -> Offer {
        Offer {
            name: Some(name.into()),
            dark: Some(side("#102018")),
            ..Offer::default()
        }
    }

    fn store(dir: &tempfile::TempDir) -> ThemeStore {
        ThemeStore::new(Arc::new(WorkspaceStore::new(dir.path().into())))
    }

    async fn ids(store: &ThemeStore) -> Vec<String> {
        let themes = store.load().await.unwrap();
        themes.into_iter().map(|theme| theme.id).collect()
    }

    /// The names between `start` and the next `]`, quoted with `'`.
    fn quoted_after<'a>(source: &'a str, start: &str) -> Vec<&'a str> {
        let list = source.split_once(start).expect(start).1;
        let list = list.split_once("\n]").expect("the list's end").0;
        list.lines()
            .filter_map(|line| line.trim().strip_prefix('\'')?.strip_suffix("',"))
            .collect()
    }

    #[test]
    fn the_colour_names_and_built_in_themes_are_the_consoles() {
        let palette = include_str!("../web/src/lib/theme/palette.ts");
        assert_eq!(quoted_after(palette, "export const ROLES = ["), ROLES);
        let themes = include_str!("../web/src/lib/theme/themes.ts");
        let ids: Vec<_> = themes
            .lines()
            .filter_map(|line| line.trim().strip_prefix("id: '")?.strip_suffix("',"))
            .collect();
        assert_eq!(ids, BUILT_IN[1..]);
        assert!(themes.contains("OWN_LOOK = 'iii'"));
    }

    #[test]
    fn a_colour_is_plain_or_none() {
        for ok in [
            "#fff",
            "#10aB9f",
            "oklch(0.9724 0.0055 157.15)",
            "oklch(1 0 0 / 0.1)",
        ] {
            assert!(is_plain_color(ok), "{ok}");
        }
        for bad in [
            "",
            "red",
            "#ff",
            "#ffff",
            "#ggg",
            "#ééé",
            "url(https://example.com)",
            "var(--card)",
            "oklch(0.5 0.1)",
            "oklch(0.5 0.1 20) ",
            "oklch(0.5 0.1 20 0.5)",
            "oklch(0.5 0.1 20 / 0.5 / 1)",
            "oklch(0.5 0.1 20; color: red)",
            "oklch(0..5 0.1 20)",
            "oklch(. 0.1 20)",
            "oklch(calc(1) 0 0)",
        ] {
            assert!(!is_plain_color(bad), "{bad}");
        }
    }

    #[test]
    fn an_agents_name_is_one_short_plain_line() {
        assert_eq!(agent_name("  Deep Forest 2 ").unwrap(), "Deep Forest 2");
        assert_eq!(agent_name("森").unwrap(), "森");
        for bad in [
            "",
            "   ",
            "two\nlines",
            "<b>bold</b>",
            "[link](x)",
            "a\u{202e}b",
            "a\u{200b}b",
            &"x".repeat(LONGEST_NAME + 1),
        ] {
            assert!(agent_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_agent_sets_known_colours_only() {
        assert!(agent_side(colors(&[("background", "#102018")])).is_ok());
        assert!(agent_side(Colors::new()).is_err());
        let Err(Refused::Invalid(why)) = agent_side(colors(&[("--card", "#102018")])) else {
            panic!("an unknown name was taken");
        };
        assert!(why.contains("--card"), "{why}");
        assert!(agent_side(colors(&[("card", "url(x)")])).is_err());
    }

    #[tokio::test]
    async fn a_person_saves_renames_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        assert_eq!(store.load().await.unwrap(), vec![]);
        for id in ["a", "b", "c"] {
            store.save(theme(id)).await.unwrap();
        }
        let renamed = Theme {
            name: "Another".into(),
            ..theme("b")
        };
        store.save(renamed.clone()).await.unwrap();
        assert_eq!(ids(&store).await, ["a", "b", "c"]);
        assert_eq!(store.load().await.unwrap()[1], renamed);
        assert!(store.delete("b").await.unwrap());
        assert!(!store.delete("b").await.unwrap());
        assert_eq!(ids(&store).await, ["a", "c"]);
    }

    #[tokio::test]
    async fn a_save_takes_names_and_colours_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let no_colours = Theme {
            dark: None,
            ..theme("a")
        };
        let bad_code = Theme {
            dark: Some(Side {
                code: colors(&[("keyword", "var(--x)")]),
                ..side("#102018")
            }),
            ..theme("a")
        };
        let no_name = Theme {
            name: " ".into(),
            ..theme("a")
        };
        for bad in [theme("grove"), theme("../a"), no_colours, bad_code, no_name] {
            assert!(
                matches!(store.save(bad.clone()).await, Err(Refused::Invalid(_))),
                "{bad:?}"
            );
        }
        assert_eq!(store.load().await.unwrap(), vec![]);
    }

    #[tokio::test]
    async fn an_agent_changes_its_own_offer_and_nobody_elses_theme() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        store.save(theme("mine")).await.unwrap();
        let made = store.offer(offer("Forest")).await.unwrap();
        assert!(made.by_agent && made.offered);
        assert!(is_theme_id(&made.id));

        let change = |id: &str| Offer {
            id: Some(id.into()),
            light: Some(side("#f0fff4")),
            ..Offer::default()
        };
        let changed = store.offer(change(&made.id)).await.unwrap();
        assert_eq!(changed.name, "Forest");
        assert_eq!(changed.dark, made.dark);
        assert_eq!(changed.light, Some(side("#f0fff4")));
        for id in ["mine", "grove", "gone"] {
            assert!(
                matches!(store.offer(change(id)).await, Err(Refused::NotYours(_))),
                "{id}"
            );
        }

        // Once a person keeps it, it is theirs, and still says who made it.
        store.save(changed.clone()).await.unwrap();
        assert!(matches!(
            store.offer(change(&made.id)).await,
            Err(Refused::NotYours(_))
        ));
        let kept = store.load().await.unwrap().pop().unwrap();
        assert!(kept.by_agent && !kept.offered);
    }

    #[tokio::test]
    async fn agents_offer_a_few_themes_and_people_keep_many() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        for _ in 0..MOST_OFFERED {
            store.offer(offer("Forest")).await.unwrap();
        }
        assert!(matches!(
            store.offer(offer("Forest")).await,
            Err(Refused::TooMany(_))
        ));
        // Offers take nothing from a person's number.
        let mut themes = store.load().await.unwrap();
        themes.extend((1..MOST_THEMES).map(|number| theme(&format!("t{number}"))));
        store.store(dir.path(), themes).await.unwrap();
        store.save(theme("t0")).await.unwrap();
        assert!(matches!(
            store.save(theme("more")).await,
            Err(Refused::TooMany(_))
        ));
        store.save(theme("t0")).await.unwrap();
    }

    #[tokio::test]
    async fn a_broken_file_is_said_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let path = dir.path().join(THEMES_FILE);
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(matches!(store.load().await, Err(Refused::Unavailable(_))));
        assert!(store.save(theme("a")).await.is_err());
        assert!(store.offer(offer("Forest")).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
    }

    #[tokio::test]
    async fn another_folder_has_other_themes() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let place = Arc::new(WorkspaceStore::new(first.path().into()));
        let store = ThemeStore::new(place.clone());
        store.save(theme("a")).await.unwrap();
        place.set_dir(second.path().into()).await;
        assert_eq!(store.load().await.unwrap(), vec![]);
        store.save(theme("b")).await.unwrap();
        assert_eq!(ids(&store).await, ["b"]);
        place.set_dir(first.path().into()).await;
        assert_eq!(ids(&store).await, ["a"]);
    }

    #[tokio::test]
    async fn every_change_rings_and_a_refusal_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let mut rung = store.subscribe();
        store.save(theme("a")).await.unwrap();
        assert!(rung.has_changed().unwrap());
        rung.mark_unchanged();
        assert!(store.save(theme("grove")).await.is_err());
        assert!(!store.delete("gone").await.unwrap());
        assert!(!rung.has_changed().unwrap());
    }
}
