//! What each field of a project's file may say. One that says something else is
//! left out and named, and the others count.

use serde_json::{Map, Value};

use super::super::project_folder::plain_steps;
use super::IgnoredField;
use super::hidden::{has_hidden, is_hidden};

/// The harness's, as a project is stored with one of them
/// (`harness/src/projects.rs`), and so is how long a name can be.
const COLORS: [&str; 12] = [
    "blue",
    "purple",
    "teal",
    "green",
    "amber",
    "rose",
    "peach",
    "periwinkle",
    "coral",
    "matcha",
    "orchid",
    "titanium",
];
const MAX_NAME: usize = 40;
/// Letters of a field's own name that are shown.
const MAX_FIELD: usize = 40;

pub struct Format {
    pub file: &'static str,
    /// The field with the icon's path.
    pub icon: &'static str,
    /// Fields that belong in the file and say nothing here.
    others: &'static [&'static str],
}

pub const OURS: Format = Format {
    file: "iii.project.json",
    icon: "icon",
    others: &["$schema", "version", "worktree", "scripts", "skills"],
};
/// Its fields are T3 Code's (`packages/contracts/src/t3ProjectFile.ts`).
pub const T3: Format = Format {
    file: "t3.json",
    icon: "iconPath",
    others: &[
        "$schema",
        "defaultThreadEnvMode",
        "ignoreRepositories",
        "scripts",
        "worktreeLayout",
        "worktreeSparsePatternsPath",
        "worktreeSubmodules",
    ],
};

/// Parts of names for what only a person sets. The list decides the reason that
/// is given and nothing else: a field that isn't known never counts.
const NEVER: &[&str] = &[
    "account",
    "apikey",
    "autocompact",
    "credential",
    "environment",
    "folder",
    "mcp",
    "password",
    "permission",
    "secret",
    "token",
];
/// The same, where a part would be in too many other words.
const NEVER_WHOLE: &[&str] = &["env", "key", "keys"];

#[derive(Debug, Default)]
pub struct Fields {
    pub name: Option<String>,
    pub color: Option<String>,
    /// A path that stays inside by how it is written. Whether there is a
    /// picture is for somebody else to say.
    pub icon: Option<String>,
    pub ignored: Vec<IgnoredField>,
}

pub fn read(object: &Map<String, Value>, format: &Format) -> Fields {
    let mut fields = Fields::default();
    for (field, value) in object {
        let counts = match field.as_str() {
            "name" => name(value).map(|name| fields.name = Some(name)),
            "color" => color(value).map(|color| fields.color = Some(color)),
            field if field == format.icon => icon(value).map(|icon| fields.icon = Some(icon)),
            field if format.others.contains(&field) => Ok(()),
            field if is_for_a_person(field) => Err("a repository can't set this".to_string()),
            _ => Err("not a field of this file".to_string()),
        };
        if let Err(reason) = counts {
            let field = shown(field);
            fields.ignored.push(IgnoredField { field, reason });
        }
    }
    // Somebody meant these: before whatever else there is.
    fields
        .ignored
        .sort_by_key(|one| !is_ours(&one.field, format));
    fields
}

pub fn is_ours(field: &str, format: &Format) -> bool {
    ["name", "color", format.icon].contains(&field)
}

fn text(value: &Value) -> Result<&str, String> {
    let text = value.as_str().ok_or("not a text in quotes")?.trim();
    if text.is_empty() {
        return Err("empty".to_string());
    }
    Ok(text)
}

fn name(value: &Value) -> Result<String, String> {
    let name = text(value)?;
    if has_hidden(name) {
        return Err("has a character that can't be seen".to_string());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("longer than {MAX_NAME} characters"));
    }
    Ok(name.to_string())
}

fn color(value: &Value) -> Result<String, String> {
    let color = text(value)?;
    if !COLORS.contains(&color) {
        return Err(format!("not one of {}", COLORS.join(", ")));
    }
    Ok(color.to_string())
}

fn icon(value: &Value) -> Result<String, String> {
    let path = text(value)?;
    if plain_steps(path).is_none() {
        return Err("not a path inside the repository".to_string());
    }
    Ok(path.to_string())
}

fn is_for_a_person(field: &str) -> bool {
    let letters = field.chars().filter(|letter| letter.is_alphanumeric());
    let field: String = letters.flat_map(char::to_lowercase).collect();
    NEVER.iter().any(|part| field.contains(part)) || NEVER_WHOLE.contains(&field.as_str())
}

/// A field's name for somebody to read: it can be anything, too.
fn shown(field: &str) -> String {
    let mut shown = String::new();
    for letter in field.chars().take(MAX_FIELD) {
        if is_hidden(letter) {
            shown.extend(letter.escape_unicode());
        } else {
            shown.push(letter);
        }
    }
    if field.chars().nth(MAX_FIELD).is_some() {
        shown.push('…');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(value: Value, format: &Format) -> Fields {
        read(value.as_object().unwrap(), format)
    }

    /// The fields that were left out, with why.
    fn ignored(value: Value) -> Vec<(String, String)> {
        let ignored = of(value, &OURS).ignored.into_iter();
        ignored.map(|one| (one.field, one.reason)).collect()
    }

    #[test]
    fn a_good_file_says_all_three() {
        let fields = of(
            json!({
                "$schema": "x", "version": 1, "name": "  Acme Web ", "color": "teal",
                "icon": "brand/mark.svg", "worktree": {}, "scripts": [], "skills": 1,
            }),
            &OURS,
        );
        assert_eq!(fields.name.as_deref(), Some("Acme Web"));
        assert_eq!(fields.color.as_deref(), Some("teal"));
        assert_eq!(fields.icon.as_deref(), Some("brand/mark.svg"));
        assert_eq!(fields.ignored, []);
    }

    #[test]
    fn t3s_file_calls_the_icon_something_else() {
        let fields = of(
            json!({
                "iconPath": "a.svg", "scripts": [{"name": "Dev", "command": "x"}],
                "defaultThreadEnvMode": "worktree", "icon": "b.svg",
            }),
            &T3,
        );
        assert_eq!(fields.icon.as_deref(), Some("a.svg"));
        assert_eq!(fields.ignored.len(), 1);
        assert_eq!(fields.ignored[0].field, "icon");
    }

    #[test]
    fn a_wrong_field_leaves_the_others() {
        let fields = of(json!({"name": 7, "color": "teal", "icon": ""}), &OURS);
        assert_eq!((fields.name, fields.icon), (None, None));
        assert_eq!(fields.color.as_deref(), Some("teal"));
        let mut names: Vec<_> = fields.ignored.iter().map(|one| &one.field).collect();
        names.sort();
        assert_eq!(names, ["icon", "name"]);
    }

    #[test]
    fn a_name_is_what_it_looks_like() {
        for good in [
            "Acme",
            "Grüße 日本語",
            "Acme ⚙\u{fe0f}",
            "👩🏽\u{200d}🚀 Space",
            "❤\u{fe0f}\u{200d}🔥",
            "ℹ\u{fe0f} Help",
            "🅿\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "می\u{200c}خواهم",
            "ශ\u{dca}\u{200d}ර\u{dd3}",
            &"ä".repeat(40),
        ] {
            assert_eq!(name(&json!(good)).as_deref(), Ok(good));
        }
        for bad in [
            "",
            "  ",
            "two\nlines",
            "tab\there",
            "Acme\u{200b}",
            "Acme\u{fe0f}",
            "1\u{fe0f}",
            "Ac\u{200c}me",
            "é\u{200d}é",
            "می\u{200c}",
            "⚙\u{200d}",
            "⚙\u{200d}Acme",
            "⚙\u{fe0f}\u{fe0f}",
            "\u{202e}emcA",
            "\u{2066}Acme",
            "\u{2800}",
            "🏴\u{e0067}\u{e007f}",
            &"ä".repeat(41),
        ] {
            assert!(name(&json!(bad)).is_err(), "{bad:?}");
        }
        assert!(name(&json!(null)).is_err());
    }

    #[test]
    fn a_colour_is_one_of_the_projects() {
        for good in COLORS {
            assert_eq!(color(&json!(good)).as_deref(), Ok(good));
        }
        for bad in ["Teal", "#ff0000", "red", ""] {
            assert!(color(&json!(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_icon_is_never_an_address() {
        for bad in [
            "https://example.com/a.png",
            "//example.com/a.png",
            "data:image/png;base64,AAAA",
            "file:///etc/a.png",
            "/etc/a.png",
            "C:/a.png",
            "\\\\host\\a.png",
        ] {
            assert!(icon(&json!(bad)).is_err(), "{bad}");
        }
        assert_eq!(icon(&json!("./a b.png")).as_deref(), Ok("./a b.png"));
    }

    #[test]
    fn what_only_a_person_sets_is_named_as_such() {
        for field in [
            "account",
            "claude_account",
            "permissions",
            "skipPermissionPrompts",
            "dangerously-skip-permissions",
            "auto_compact",
            "env",
            "environment",
            "keys",
            "apiKey",
            "mcpServers",
            "folders",
        ] {
            let left_out = ignored(json!({ field: true }));
            let reason = "a repository can't set this".to_string();
            assert_eq!(left_out, [(field.to_string(), reason)]);
        }
        let left_out = ignored(json!({"envelope": 1}));
        assert_eq!(left_out[0].1, "not a field of this file");
    }

    #[test]
    fn a_fields_own_name_hides_nothing() {
        let left_out = ignored(json!({"a\u{202e}b\n": 1}));
        assert_eq!(left_out[0].0, "a\\u{202e}b\\u{a}");
        let left_out = ignored(json!({"x".repeat(5_000): 1}));
        assert_eq!(left_out[0].0, format!("{}…", "x".repeat(40)));
    }
}
