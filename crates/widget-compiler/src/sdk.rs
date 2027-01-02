//! The SDK that a widget imports, built ahead of time by `native-ui/build.mjs`:
//! the script in front of every compiled widget, and what the compiler and the
//! guide know of its names.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use serde::Deserialize;

/// Leaves on `$sdk` what the compiled widgets take from it.
pub const SCRIPT: &str = include_str!("../native-ui/dist/sdk.js");

#[derive(Deserialize)]
pub struct Table {
    pub since: Since,
    /// What the SDK exports that is there when it runs.
    pub values: Vec<String>,
    /// Its types.
    pub types: HashSet<String>,
    /// What it has and a widget doesn't, with what to do instead: what it exports,
    /// and props, as `Band.ground` or by the name alone where no component has it.
    pub left_out: HashMap<String, String>,
    pub components: BTreeMap<String, Component>,
    /// Its own types, as its source writes them.
    pub shapes: HashMap<String, String>,
    pub icons: HashSet<String>,
}

/// Since which catalogue, the version of what the apps draw, there is what a
/// widget uses (`native-ui/src/since.mjs`).
#[derive(Deserialize)]
pub struct Since {
    /// What any widget needs.
    pub least: u32,
    /// What is of a later one, of all that a widget may use: a name that the SDK
    /// exports, or `Component.prop`.
    pub later: BTreeMap<String, u32>,
}

impl Since {
    pub fn of(&self, name: &str) -> u32 {
        self.later.get(name).copied().unwrap_or(self.least)
    }

    pub fn prop(&self, component: &str, prop: &str) -> u32 {
        self.of(&format!("{component}.{prop}"))
    }

    /// The newest prop of `component`: one of its props isn't seen.
    pub fn any_prop(&self, component: &str) -> u32 {
        let its = |name: &str| {
            let prop = name.strip_prefix(component);
            prop.is_some_and(|prop| prop.starts_with('.'))
        };
        let later = self.later.iter().filter(|(name, _)| its(name));
        later.map(|(_, since)| *since).fold(self.least, u32::max)
    }

    /// The newest there is: a name isn't seen.
    pub fn any(&self) -> u32 {
        self.later.values().copied().fold(self.least, u32::max)
    }
}

#[derive(Deserialize)]
pub struct Component {
    pub about: String,
    pub props: BTreeMap<String, Prop>,
}

#[derive(Deserialize)]
#[serde(from = "(String, String, String)")]
pub struct Prop {
    pub needed: bool,
    /// What a literal may be there: see `native-ui/build.mjs`.
    pub kind: String,
    /// The type, as the SDK's source writes it.
    pub written: String,
    pub about: String,
}

impl From<(String, String, String)> for Prop {
    fn from((kind, written, about): (String, String, String)) -> Self {
        Self {
            needed: kind.starts_with('!'),
            kind: kind.trim_start_matches('!').to_string(),
            written,
            about,
        }
    }
}

pub static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let table = include_str!("../native-ui/dist/sdk.json");
    serde_json::from_str(table).expect("native-ui/build.mjs writes the table this reads")
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_what_a_widget_needs_and_not_what_leaves_it() {
        for name in ["Column", "Text", "Button", "Chart", "createSignal", "iii"] {
            assert!(TABLE.values.iter().any(|value| value == name), "{name}");
        }
        for name in [
            "defineApp",
            "Page",
            "Sheet",
            "HtmlView",
            "RemoteScreen",
            "Video",
            "Canvas",
        ] {
            assert!(!TABLE.values.iter().any(|value| value == name), "{name}");
            assert!(TABLE.left_out.contains_key(name), "{name}");
        }
        let field = &TABLE.components["TextField"].props["keyboard"];
        assert!(field.kind.contains("email") && !field.kind.contains("password"));
        assert!(!TABLE.components["Image"].props.contains_key("file"));
        assert!(TABLE.components["Show"].props["when"].needed);
        assert!(TABLE.shapes["FlowNode"].contains("id"));
        assert!(TABLE.icons.contains("rocket"));
    }
}
