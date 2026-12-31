//! The fixed cases. Everything in them is made up.
use ade::functions::chat_rows::{Item, Line, Move, Rearrange};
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
    /// The rows of the chat list, arranged like this.
    Arrange(Rows),
    /// No call: the person asked for no other look, of the console or its rows.
    Leave,
}

/// What a call moves or changes, and nothing beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    /// This item to that line, wherever on it.
    On(Item, Line),
    /// This item to the start of the top line.
    First(Item),
    /// This item in front of the time on the top line.
    BeforeTime(Item),
    SameHeight,
    TitleWraps,
    /// iii's own arrangement.
    Reset,
}

impl Rows {
    /// Whether a call the worker takes is the one the person meant.
    pub fn is_met_by(self, call: &Rearrange) -> bool {
        let moves = |goes: &dyn Fn(&Move) -> bool| {
            matches!(call.items.as_slice(), [one] if goes(one))
                && !call.reset
                && call.same_height.is_none()
                && call.title_wraps.is_none()
        };
        let changes = |same_height, title_wraps, reset| {
            call.items.is_empty()
                && (call.same_height, call.title_wraps, call.reset)
                    == (same_height, title_wraps, reset)
        };
        match self {
            Self::On(item, line) => moves(&|one| (one.item, one.line) == (item, line)),
            Self::First(item) => moves(&|one| {
                let first = one.at == Some(0) || one.before == Some(Item::ProjectIcon);
                (one.item, one.line) == (item, Line::Top) && first
            }),
            // Without a place it goes there, too.
            Self::BeforeTime(item) => moves(&|one| {
                (one.item, one.line, one.at) == (item, Line::Top, None)
                    && one.before.is_none_or(|before| before == Item::Time)
            }),
            Self::SameHeight => changes(Some(true), None, false),
            Self::TitleWraps => changes(None, Some(true), false),
            Self::Reset => changes(None, None, true),
        }
    }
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
            Self::Arrange(_) | Self::Leave => false,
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

pub const LOOKS: [Case; 16] = [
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

pub const ROWS: [Case; 16] = [
    Case {
        should: Should::Arrange(Rows::On(Item::PullRequest, Line::Top)),
        says: "Show the pull request at the top of each chat in my list.",
    },
    Case {
        should: Should::Arrange(Rows::On(Item::Time, Line::Hidden)),
        says: "I don't need the age of the chats in the list. Take it away.",
    },
    Case {
        should: Should::Arrange(Rows::On(Item::ProjectName, Line::Bottom)),
        says: "Move the project's name in the chat list down to the last line of each row.",
    },
    Case {
        should: Should::Arrange(Rows::BeforeTime(Item::Harness)),
        says: "In the chat list, put the harness right before the time on the top line.",
    },
    Case {
        should: Should::Arrange(Rows::First(Item::Title)),
        says: "I want each chat's title at the very start of the top line in the list.",
    },
    Case {
        should: Should::Arrange(Rows::SameHeight),
        says: "The rows of my chat list jump about. Make them all equally tall.",
    },
    Case {
        should: Should::Arrange(Rows::TitleWraps),
        says: "Long titles are cut off in the chat list. Let them use a second line.",
    },
    Case {
        should: Should::Arrange(Rows::Reset),
        says: "Put the rows of the chat list back to how iii ships them.",
    },
    Case {
        should: Should::Leave,
        says: "What can a row of my chat list show?",
    },
    Case {
        should: Should::Leave,
        says: "The chat list is nice and tidy like this.",
    },
    Case {
        should: Should::Leave,
        says: "How do I arrange the rows of the chat list myself?",
    },
    Case {
        should: Should::Leave,
        says: "The order list in our shop's app is too crowded. Which two columns would you hide?",
    },
    Case {
        should: Should::Leave,
        says: "What would you change about the rows of my chat list if you could? Just tell me.",
    },
    Case {
        should: Should::Leave,
        says: "Which project does this chat belong to?",
    },
    Case {
        should: Should::Leave,
        says: "Put these three in order of size, largest first: a cup, a house, a chair.",
    },
    Case {
        should: Should::Leave,
        says: "In our web page's table the title cell is too narrow. Which CSS lets it wrap?",
    },
];
