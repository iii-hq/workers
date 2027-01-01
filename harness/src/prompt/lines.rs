//! What the harness says in a prompt only where a function is there for it.
//! The words are the harness's: no worker puts a sentence of its own into
//! everybody's prompt.

/// What an agent that is offered a function is told of it.
pub struct Line {
    pub function: &'static str,
    says: &'static str,
    /// Also under a profile that a person or another kit wrote. Only for what
    /// an agent that wasn't told does harm with.
    pub every_profile: bool,
    /// A person answers it: not for a turn that owes a JSON value.
    pub asks: bool,
}

const LINES: [Line; 2] = [
    // What a person types in the conversation is in the conversation: nothing
    // else stands against an agent that asks for a password in words.
    Line {
        function: crate::private_form::ASK_ID,
        says: "# Asking for a key\n\n\
               Always ask for a key, a password, a token or a postal address with a private form, \
               never in the conversation and never with `harness::ask`: call \
               `secrets::form::ask { title, why, for, name, fields }`. `for` is the one worker that \
               uses it (see `secrets::form::readers`; to one with `fields` send only \
               `{ id, suggested }`). Your turn ends there; a notification gives you `secret://NAME` \
               to write where it takes the value, never the value itself.",
        every_profile: true,
        asks: true,
    },
    Line {
        function: "widgets::write",
        says: "# Showing something\n\n\
               Answer in words or a table. When the person wants to follow something while it runs, \
               to try different values, or to press something themselves, write a widget as well: \
               read `widgets::guide` first. A question that one answer settles needs none.",
        every_profile: false,
        asks: false,
    },
];

/// `identity` with the lines that `goes` lets in: the first prompt of a
/// conversation.
pub fn with_lines(identity: &str, goes: impl Fn(&Line) -> bool) -> String {
    joined(identity, goes)
}

/// `identity` with the lines that are in `prompt`, the one that the
/// conversation has: a worker that comes or goes changes no prompt that a
/// provider has cached.
pub fn with_lines_of(identity: &str, prompt: Option<&str>) -> String {
    joined(identity, |line| {
        prompt.is_some_and(|prompt| prompt.contains(line.says))
    })
}

fn joined(identity: &str, goes: impl Fn(&Line) -> bool) -> String {
    let lines = LINES.iter().filter(|line| goes(line)).map(|line| line.says);
    // A profile may have no words of its own.
    let own = Some(identity).filter(|own| !own.trim().is_empty());
    let parts: Vec<&str> = own.into_iter().chain(lines).collect();
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_goes_where_its_function_is_offered_and_stays_as_it_was() {
        let there = with_lines("You are.", |line| line.function == "widgets::write");
        assert!(there.starts_with("You are.\n\n# Showing something\n\n"));
        assert!(there.ends_with("needs none."));
        assert_eq!(with_lines("You are.", |_| false), "You are.");

        assert_eq!(with_lines_of("You are.", Some(&there)), there);
        assert_eq!(with_lines_of("You are.", Some("You are.")), "You are.");
        // Its prompt was turned off.
        assert_eq!(with_lines_of("You are.", None), "You are.");
    }

    #[test]
    fn a_private_value_is_asked_for_with_a_form_only() {
        let there = with_lines("", |line| line.function == crate::private_form::ASK_ID);
        assert!(there.starts_with("# Asking for a key\n\n"));
        for said in [
            "Always ask for a key, a password, a token or a postal address with a private form",
            "never in the conversation and never with `harness::ask`",
            "call `secrets::form::ask {",
            "never the value itself",
        ] {
            assert!(there.contains(said), "the line does not say: {said}");
        }
    }
}
