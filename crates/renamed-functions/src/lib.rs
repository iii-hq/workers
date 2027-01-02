//! What a person's rules say of a function that they don't name: it has two
//! names, or it goes by what they say of another function.
//!
//! Some functions of this repository got a new name, and answer under the one of
//! before too.
//!
//! A person's rule that refuses such a function, or asks before it runs, holds
//! under both names, whichever it was written for. One that lets it run holds
//! for the name that it says and no other. So whoever reads a person's rules
//! asks for the [`other_name`] only as it weighs a refusal or an ask.
//!
//! Others only carry on what one call began, many times over, and have nothing a
//! person would be asked about again: each such call [`goes_by`] the function that
//! began it. Where the rules refuse that one, it is refused. Where they let it run
//! or ask about it, it runs: what it carries on is there because they did. A rule
//! that fits it and not the other is about it alone, and then it goes by the rules
//! as any function does.

/// How the ids of a group begin, now and before. The first line that fits an id
/// is the one it goes by, so the longer beginnings are first.
const RENAMED: [(&str, &str); 3] = [
    ("cockpit::context::", "home::context::"),
    ("cockpit::state::", "home::state::"),
    ("cockpit::dashboard::", "home::"),
];

/// The other id that a person's rule may have for `function_id`.
pub fn other_name(function_id: &str) -> Option<String> {
    let swap = |from, to| Some(format!("{to}{}", function_id.strip_prefix(from)?));
    let mut lines = RENAMED.iter();
    lines.find_map(|(now, before)| swap(now, before).or_else(|| swap(before, now)))
}

/// Each with the function that it goes by. `cockpit::widgets::push` gives what
/// runs to a widget that `write` put in the conversation, and to no other.
const GOES_BY: [(&str, &str); 1] = [("cockpit::widgets::push", "cockpit::widgets::write")];

/// The function whose rules a call of `function_id` goes by, where none of them
/// is about `function_id` alone.
pub fn goes_by(function_id: &str) -> Option<&'static str> {
    let mut lines = GOES_BY.iter();
    lines.find_map(|(id, other)| (*id == function_id).then_some(*other))
}

/// Every function that [`goes_by`] another.
pub fn all_that_go_by_another() -> impl Iterator<Item = &'static str> {
    GOES_BY.iter().map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_goes_by_the_write_that_made_its_widget_and_nothing_else_goes_by_another() {
        let write = "cockpit::widgets::write";
        assert_eq!(goes_by("cockpit::widgets::push"), Some(write));
        for id in [write, "cockpit::widgets::read", "widget::call", "push", ""] {
            assert_eq!(goes_by(id), None, "{id}");
        }
    }

    /// One step is all that is looked up, by who weighs a call.
    #[test]
    fn what_another_goes_by_goes_by_itself_and_has_one_name() {
        for (id, other) in GOES_BY {
            assert_eq!(goes_by(other), None);
            assert_eq!((other_name(id), other_name(other)), (None, None));
        }
    }

    #[test]
    fn a_renamed_function_has_the_same_other_name_from_both_sides() {
        for (now, before) in [
            ("cockpit::dashboard::apply", "home::apply"),
            ("cockpit::dashboard::widgets", "home::widgets"),
            ("cockpit::dashboard::chat::set", "home::chat::set"),
            ("cockpit::context::set", "home::context::set"),
            ("cockpit::state::get", "home::state::get"),
        ] {
            assert_eq!(other_name(now).as_deref(), Some(before));
            assert_eq!(other_name(before).as_deref(), Some(now));
        }
    }

    #[test]
    fn every_other_function_has_one_name() {
        for id in [
            "cockpit::open",
            "cockpit::sidebar::apply",
            // No release had it as `widgets::write`, which may be a function of
            // somebody's own.
            "cockpit::widgets::write",
            "widgets::write",
            "widget::call",
            "homes::get",
            "harness::send",
            "home",
            "",
        ] {
            assert_eq!(other_name(id), None, "{id}");
        }
    }
}
