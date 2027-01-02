//! The functions of this repository that got a new name, and answer under the
//! one of before too.
//!
//! A person's rule that refuses such a function, or asks before it runs, holds
//! under both names, whichever it was written for. One that lets it run holds
//! for the name that it says and no other. So whoever reads a person's rules
//! asks for the [`other_name`] only as it weighs a refusal or an ask.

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

#[cfg(test)]
mod tests {
    use super::*;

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
