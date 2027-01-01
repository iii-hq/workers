//! What the harness's own prompt says only where a function is there for it.
//! The words are the harness's: no worker puts a sentence of its own into
//! everybody's prompt.

/// A function, and what an agent that is offered it is told.
const LINES: [(&str, &str); 1] = [(
    "widgets::write",
    "# Showing something\n\n\
     Answer in words or a table. When the person wants to follow something while it runs, to try \
     different values, or to press something themselves, write a widget as well: read \
     `widgets::guide` first. A question that one answer settles needs none.",
)];

/// `identity` with the lines of the functions that `offered` knows: the first
/// prompt of a conversation.
pub fn with_lines(identity: &str, offered: impl Fn(&str) -> bool) -> String {
    joined(identity, |id, _| offered(id))
}

/// `identity` with the lines that are in `prompt`, the one that the
/// conversation has: a worker that comes or goes changes no prompt that a
/// provider has cached.
pub fn with_lines_of(identity: &str, prompt: Option<&str>) -> String {
    joined(identity, |_, line| {
        prompt.is_some_and(|prompt| prompt.contains(line))
    })
}

fn joined(identity: &str, goes: impl Fn(&str, &str) -> bool) -> String {
    let lines = LINES.iter().filter(|(id, line)| goes(id, line));
    let parts: Vec<&str> = std::iter::once(identity)
        .chain(lines.map(|(_, line)| *line))
        .collect();
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_goes_where_its_function_is_offered_and_stays_as_it_was() {
        let there = with_lines("You are.", |id| id == "widgets::write");
        assert!(there.starts_with("You are.\n\n# Showing something\n\n"));
        assert!(there.ends_with("needs none."));
        assert_eq!(with_lines("You are.", |_| false), "You are.");

        assert_eq!(with_lines_of("You are.", Some(&there)), there);
        assert_eq!(with_lines_of("You are.", Some("You are.")), "You are.");
        // Its prompt was turned off.
        assert_eq!(with_lines_of("You are.", None), "You are.");
    }
}
