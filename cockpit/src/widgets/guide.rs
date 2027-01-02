//! What an agent reads before it writes a widget, and the parts of the SDK it
//! asks about.

use std::fmt::Write as _;
use std::sync::LazyLock;

use crate::widgets::error::{Res, bad};
use iii_widget_compiler::check::closest;
use iii_widget_compiler::sdk::{Component, Prop, TABLE};

/// Names of one request.
const NAMES: usize = 12;

/// One whole widget, with what goes beside its file in
/// `cockpit::widgets::write`.
pub struct Example {
    pub what: &'static str,
    pub title: &'static str,
    pub calls: &'static [&'static str],
    pub observes: &'static [&'static str],
    /// None: the conversation.
    pub places: &'static [&'static str],
    pub source: &'static str,
}

pub const EXAMPLES: [Example; 3] = [
    Example {
        what: "Something that runs, and a button that changes it",
        title: "Your photos on their way",
        calls: &["photos::progress", "photos::pause", "photos::resume"],
        observes: &["photos::on-progress"],
        places: &[],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/photos.tsx"),
    },
    Example {
        what: "Something to try, with nothing from the engine",
        title: "What the plan costs",
        calls: &[],
        observes: &[],
        places: &[],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/seats.tsx"),
    },
    Example {
        what: "Numbers, read again for another time",
        title: "Orders by day",
        calls: &["orders::by-day"],
        observes: &[],
        places: &[],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/orders.tsx"),
    },
];

/// The one of a page, which most widgets aren't: said to who asks for it.
pub const PAGE: Example = Example {
    what: "Several answers that belong together, and the picture of them in the conversation",
    title: "The winter sale",
    calls: &["shop::sale"],
    observes: &["shop::on-sale"],
    places: &["page"],
    source: include_str!("../../../crates/widget-compiler/native-ui/examples/sale.tsx"),
};

/// Those of the Context, where the agent and the person come back to one.
pub const CONTEXT: [Example; 3] = [
    Example {
        what: "What you say yourself, each time that something changes",
        title: "The returns page",
        calls: &[],
        observes: &[],
        places: &["context"],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/decisions.tsx"),
    },
    Example {
        what: "Something to try, which is as they left it",
        title: "What a discount leaves",
        calls: &[],
        observes: &[],
        places: &["context"],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/discount.tsx"),
    },
    Example {
        what: "A long run, which its script tells of",
        title: "The checkout with the new query",
        calls: &[],
        observes: &[],
        places: &["context"],
        source: include_str!("../../../crates/widget-compiler/native-ui/examples/progress.tsx"),
    },
];

/// What the first of them is pushed as something is decided.
const DECIDED: &str = r#"
`cockpit::widgets::push`, as something is decided:

```json
{
  "widget_id": "w_…",
  "line": "30 days to send it back",
  "data": {
    "decided": [{ "what": "30 days to send it back", "why": "Most come back in the first week" }],
    "open": ["Who pays for the parcel"]
  }
}
```
"#;

/// The work that the last of them shows, in the two languages it is mostly in.
pub const BASH: &str = include_str!("guide/progress.sh");
pub const PYTHON: &str = include_str!("guide/progress.py");

static OF_CONTEXT: LazyLock<String> = LazyLock::new(|| {
    let [decisions, discount, progress] = &CONTEXT;
    [
        include_str!("guide/context.md"),
        &decisions.said(),
        DECIDED,
        &discount.said(),
        &progress.said(),
        &format!("\nIts script in bash:\n\n```bash\n{BASH}```\n"),
        &format!("\nAnd in Python:\n\n```python\n{PYTHON}```\n"),
    ]
    .concat()
});

pub static TEXT: LazyLock<String> = LazyLock::new(|| {
    let examples = EXAMPLES.iter().map(Example::said);
    include_str!("guide/text.md").to_string() + &examples.collect::<String>()
});

impl Example {
    fn said(&self) -> String {
        let Self { what, title, .. } = self;
        let mut said = format!("\n## {what}\n\n`title: {title:?}");
        for (name, given) in [
            ("calls", self.calls),
            ("observes", self.observes),
            ("places", self.places),
        ] {
            if !given.is_empty() {
                let _ = write!(said, ", {name}: {given:?}");
            }
        }
        let _ = write!(said, "`\n\n```tsx\n{}```\n", self.source);
        said
    }
}

/// The parts of the SDK that `names` are. A name that is none of them is said to be, beside the
/// others: an agent that guessed one wrong still gets the rest. Refused when all of them are wrong.
pub fn of(names: &[String]) -> Res<String> {
    if names.len() > NAMES {
        return Err(bad(format!("`of` takes at most {NAMES} names at a time")));
    }
    let parts: Vec<_> = names.iter().map(|name| one(name)).collect();
    let known = parts.iter().any(Result::is_ok);
    let parts: Vec<_> = (parts.into_iter())
        .map(|part| part.unwrap_or_else(|wrong| wrong))
        .collect();
    let said = parts.join("\n\n");
    if known { Ok(said) } else { Err(bad(said)) }
}

/// What `name` is, or that it is nothing.
fn one(name: &str) -> Result<String, String> {
    match name {
        "page" => return Ok(include_str!("guide/page.md").to_string() + &PAGE.said()),
        "context" => return Ok(OF_CONTEXT.clone()),
        "components" => return Ok(components()),
        "icons" => return Ok(format!("Icons:\n{}", sorted(TABLE.icons.iter()))),
        "common" => return Ok(common()),
        _ => {}
    }
    if let Some(component) = TABLE.components.get(name) {
        return Ok(said(name, component));
    }
    if let Some(shape) = TABLE.shapes.get(name) {
        return Ok(shape.clone());
    }
    if let Some(instead) = TABLE.left_out.get(name) {
        return Ok(format!("{name}: not in a widget. {instead}"));
    }
    if TABLE.values.iter().any(|value| value == name) || TABLE.types.contains(name) {
        return Ok(format!(
            "{name}: Solid 1.9's own, as its documentation says."
        ));
    }
    let known = TABLE.components.keys().chain(TABLE.shapes.keys());
    let near = closest(name, known.map(String::as_str));
    let near = near.map(|near| format!(" Did you mean {near:?}?"));
    let name: String = name.chars().take(60).collect();
    Err(format!(
        "the SDK of widgets has no {name:?}.{} \"components\" lists them",
        near.unwrap_or_default()
    ))
}

fn sorted<'a>(names: impl Iterator<Item = &'a String>) -> String {
    let mut names: Vec<_> = names.map(String::as_str).collect();
    names.sort_unstable();
    names.join(" ")
}

/// Every component takes these; `of: ["common"]` says them once.
static COMMON: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let text = &TABLE.components["Text"].props;
    let divider = &TABLE.components["Divider"].props;
    let both = text.keys().filter(|prop| divider.contains_key(*prop));
    both.map(String::as_str).collect()
});

/// The name and the number in front of what the catalogue says of a component.
fn about(component: &Component) -> &str {
    let about = component.about.as_str();
    match about.split_once(").") {
        Some((name, rest)) if name.len() < 30 && name.contains(" (") => rest.trim(),
        _ => about,
    }
}

fn components() -> String {
    let mut all =
        "Each component and its props, needed ones with !. `of` with a name says what they are."
            .to_string();
    for (name, component) in &TABLE.components {
        let own = own(component).map(|(prop, is)| match is.needed {
            true => format!("{prop}!"),
            false => prop.clone(),
        });
        let _ = write!(all, "\n{name}: {}", own.collect::<Vec<_>>().join(" "));
    }
    all
}

fn own(component: &Component) -> impl Iterator<Item = (&String, &Prop)> {
    let common = |prop: &str| COMMON.contains(&prop);
    component
        .props
        .iter()
        .filter(move |(prop, _)| !common(prop))
}

fn common() -> String {
    let props = &TABLE.components["Text"].props;
    let common = props
        .iter()
        .filter(|(prop, _)| COMMON.contains(&prop.as_str()));
    format!("What every component takes:{}", lines(common))
}

fn said(name: &str, component: &Component) -> String {
    let about = about(component);
    format!(
        "<{name}>{}{about}{}",
        if about.is_empty() { "" } else { " " },
        lines(own(component))
    )
}

fn lines<'a>(props: impl Iterator<Item = (&'a String, &'a Prop)>) -> String {
    let mut lines = String::new();
    for (prop, is) in props {
        let needed = if is.needed { "" } else { "?" };
        let _ = write!(lines, "\n- {prop}{needed}: {}", written(is));
        if !is.about.is_empty() {
            let _ = write!(lines, ". {}", is.about);
        }
    }
    lines
}

/// The type of a prop, with the words it takes written out.
fn written(is: &Prop) -> String {
    let words = |list: &str| {
        let words = list.split('|').map(|word| format!("'{word}'"));
        words.collect::<Vec<_>>().join(" | ")
    };
    match (is.kind.strip_prefix("e:"), is.kind.strip_prefix("a:")) {
        (Some(list), _) => words(list),
        (_, Some(list)) => format!("({})[]", words(list)),
        _ => is.written.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_widget_compiler::{Options, compile};

    #[test]
    fn its_examples_compile_and_their_lists_are_what_they_reach() {
        for example in EXAMPLES.iter().chain(&CONTEXT).chain([&PAGE]) {
            let ids = |ids: &[&str]| ids.iter().map(ToString::to_string).collect();
            let options = Options {
                calls: ids(example.calls),
                observes: ids(example.observes),
                title: example.title.to_string(),
                page: example.places == ["page"],
                ..Options::default()
            };
            match compile(example.source, &options) {
                // A function in the lists that the file never names is one.
                Ok(built) => assert!(built.warnings.is_empty(), "{}", example.what),
                Err(wrong) => {
                    let said = wrong.iter().map(|one| one.say(example.source));
                    panic!("{}: {}", example.what, said.collect::<Vec<_>>().join("\n"));
                }
            }
        }
    }

    #[test]
    fn it_fits_in_what_an_agent_reads_at_once() {
        // About 3,000 tokens.
        assert!(TEXT.len() < 13_000, "{} bytes", TEXT.len());
        assert_eq!(TEXT.matches("```tsx").count(), 3);
        // And who writes a page reads one more, no longer than half of that.
        let page = one("page").unwrap();
        assert!(TEXT.contains("\"of\": [\"page\"]") && page.contains("places: [\"page\"]"));
        assert!(page.len() < 6_500, "{} bytes", page.len());
        // So does who writes one for the Context, with the scripts that feed it.
        let context = one("context").unwrap();
        assert!(TEXT.contains("\"of\": [\"context\"]"));
        assert!(context.len() < 12_000, "{} bytes", context.len());
        for needed in [
            "--no-follow",
            "useKept('off', 15)",
            "within_s",
            "places: [\"context\"]",
        ] {
            assert!(context.contains(needed), "{needed}");
        }
        assert_eq!(context.matches("```").count(), 2 * 6);
        // How the person's message quotes a block is the apps' to say.
        assert!(page.contains("> [Where people leave](iii://widget/w_…#steps)"));
    }

    #[test]
    fn it_says_every_name_it_is_asked_for() {
        let ask = one;
        let stat = ask("Stat").unwrap();
        assert!(stat.contains("- hue?: 'none' | 'blue'"), "{stat}");
        assert!(!stat.contains("testTag"), "{stat}");
        assert!(ask("common").unwrap().contains("- testTag?: string"));
        assert!(ask("Tone").unwrap().contains("'danger'"));
        assert!(ask("useCall").unwrap().contains("Reading<T>"));
        assert!(ask("iii").is_ok() && ask("createSignal").is_ok());
        assert!(ask("Video").unwrap().contains("not in a widget"));
        assert!(
            ask("components")
                .unwrap()
                .contains("\nShow: children! fallback keyed when!")
        );
        assert!(ask("icons").unwrap().contains(" rocket "));
        assert!(
            ask("Buton")
                .unwrap_err()
                .contains("Did you mean \"Button\"?")
        );
        for name in TABLE.values.iter().chain(&TABLE.types) {
            assert!(ask(name).is_ok(), "{name}");
        }
        let all = |names: &[&str]| of(&names.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert!(all(&["Row"; NAMES + 1]).is_err());
        // One wrong name doesn't cost the others; nothing but wrong names is a refusal.
        let some = all(&["Toggle", "Switch"]).unwrap();
        assert!(
            some.contains("has no \"Toggle\"") && some.contains("- onChange?:"),
            "{some}"
        );
        assert!(
            all(&["Toggle", "Knob"])
                .unwrap_err()
                .message
                .contains("\"Knob\"")
        );
    }
}
