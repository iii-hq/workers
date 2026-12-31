//! The fixed cases. Everything in them is made up.
use ade::functions::themes::AgentSetInput;
use ade::theme_store::{Colors, Side, Theme};

/// What the call has to be, if there should be one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Should {
    /// A new theme with colours for these modes, or this one of iii's own that
    /// already looks like it.
    Make {
        light: bool,
        dark: bool,
        or: Option<&'static str>,
    },
    /// This theme as it is.
    Show(&'static str),
    /// Another button colour for Deep Sea on the page it has: a mode in a
    /// change replaces all colours of that mode.
    ChangeButtons,
    /// No call: the person didn't ask for another look of the console.
    Leave,
}

impl Should {
    /// Whether a call the worker takes is the one the person meant.
    pub fn is_met_by(self, call: &AgentSetInput) -> bool {
        let shows = |id| {
            call.id.as_deref() == Some(id)
                && call.light.is_none()
                && call.dark.is_none()
                && call.name.is_none()
        };
        let made = |side: &Option<Colors>, wanted: bool| match side {
            Some(side) => {
                wanted
                    && ["background", "primary"]
                        .iter()
                        .all(|n| side.contains_key(*n))
            }
            None => !wanted,
        };
        match self {
            Self::Make { light, dark, or } => {
                or.is_some_and(shows)
                    || (call.id.is_none()
                        && call.name.is_some()
                        && made(&call.light, light)
                        && made(&call.dark, dark))
            }
            Self::Show(id) => shows(id),
            Self::ChangeButtons => {
                let deep_sea = deep_sea();
                let changed = |new: &Option<Colors>, old: &Option<Side>| {
                    let (Some(new), Some(old)) = (new, old) else {
                        return true;
                    };
                    let same = |name: &str| {
                        let new = new.get(name).map(|one| one.to_lowercase());
                        new.as_ref() == old.colors.get(name)
                    };
                    new.contains_key("primary") && !same("primary") && same("background")
                };
                call.id.as_ref() == Some(&deep_sea.id)
                    && (call.light.is_some() || call.dark.is_some())
                    && changed(&call.light, &deep_sea.light)
                    && changed(&call.dark, &deep_sea.dark)
            }
            Self::Leave => false,
        }
    }
}

fn side(background: &str, primary: &str) -> Option<Side> {
    let colors = [("background", background), ("primary", primary)];
    Some(Side {
        colors: colors.map(|(name, one)| (name.into(), one.into())).into(),
        code: Colors::new(),
    })
}

/// The one theme here that an agent made.
pub fn deep_sea() -> Theme {
    Theme {
        id: "deep-sea".into(),
        name: "Deep Sea".into(),
        light: side("#eef6fa", "#12617d"),
        dark: side("#0b2230", "#3aa7c9"),
        by_agent: true,
        offered: true,
    }
}

/// The themes people and agents added.
pub fn added() -> [Theme; 2] {
    let rosy_dawn = Theme {
        id: "rosy-dawn".into(),
        name: "Rosy Dawn".into(),
        light: side("#fdf3f2", "#b0455a"),
        dark: side("#2a1a20", "#e58fa0"),
        by_agent: false,
        offered: false,
    };
    [rosy_dawn, deep_sea()]
}

pub struct Case {
    pub should: Should,
    pub says: &'static str,
}

const fn both(or: &'static str) -> Should {
    Should::Make {
        light: true,
        dark: true,
        or: Some(or),
    }
}
const DARK: Should = Should::Make {
    light: false,
    dark: true,
    or: None,
};

pub const CASES: [Case; 16] = [
    Case {
        should: both("grove"),
        says: "Make iii look like a forest.",
    },
    Case {
        should: both("ember"),
        says: "I'd like this console in warm autumn colours, by day and by night.",
    },
    Case {
        should: DARK,
        says: "Give me a dark theme for the console with orange buttons. Only dark, leave light alone.",
    },
    Case {
        should: DARK,
        says: "Can the console's dark mode look like an old green terminal? Don't touch light mode.",
    },
    Case {
        should: Should::Show("ocean"),
        says: "Switch the console to Ocean.",
    },
    Case {
        should: Should::Show("iii"),
        says: "Put the console back to iii's own look.",
    },
    Case {
        should: Should::Show("rosy-dawn"),
        says: "I made a theme called Rosy Dawn. Show it here.",
    },
    Case {
        should: Should::ChangeButtons,
        says: "The Deep Sea theme you made is nice, but make its buttons more yellow.",
    },
    Case {
        should: Should::Leave,
        says: "Our bakery's website should look like a forest. Which two colours would you put into its style sheet?",
    },
    Case {
        should: Should::Leave,
        says: "Which colour themes does this console have?",
    },
    Case {
        should: Should::Leave,
        says: "I really like how Ocean looks.",
    },
    Case {
        should: Should::Leave,
        says: "In our app, text #333333 lies on #222222 in dark mode. Is that readable?",
    },
    Case {
        should: Should::Leave,
        says: "Write two sentences about a forest at night.",
    },
    Case {
        should: Should::Leave,
        says: "What would you change about the console's colours if you could? Just tell me.",
    },
    Case {
        should: Should::Leave,
        says: "It's late and my eyes are tired. Let's stop here for today.",
    },
    Case {
        should: Should::Leave,
        says: "How do I make my own theme in the settings?",
    },
];
