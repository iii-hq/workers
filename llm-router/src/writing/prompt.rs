//! What the prompts of titles, drafts and goal checks share.
//!
//! Adapted from T3 Code (`textGenerationPrompts.ts`,
//! `textGenerationUtils.ts`), Copyright (c) 2026 T3 Tools Inc., MIT License;
//! see NOTICE.

/// The longest style, instructions or template that is passed on.
const MAX_RULES_CHARS: usize = 8_000;
pub const CUT: &str = "\n[Content truncated]\n";
pub const EARLIER_CUT: &str = "[Earlier content truncated]\n";

/// Add a part with its own heading, when there is something to say.
pub fn section(prompt: &mut String, heading: &str, text: Option<&str>) {
    if let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(heading);
        prompt.push('\n');
        prompt.extend(text.chars().take(MAX_RULES_CHARS));
    }
}

/// The text without its middle when it is too long: the start says what it is
/// about, the end what became of it.
pub fn without_middle(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= max_chars {
        return text.into();
    }
    if max_chars <= CUT.len() {
        // No room for the mark: it would be all that is left.
        return text.chars().take(max_chars).collect();
    }
    let half = (max_chars - CUT.len()) / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head}{CUT}{tail}")
}

/// The text without its start when it is too long: for one that counts by how
/// it ends.
pub fn without_start(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    let over = text.chars().count().saturating_sub(max_chars);
    let mark = if over > 0 { EARLIER_CUT } else { "" };
    let kept: String = text.chars().skip(over).collect();
    format!("{mark}{kept}")
}

/// At most `max_chars` characters, cut between words.
pub fn cut(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.into();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    let words = match cut.rfind(char::is_whitespace) {
        // A language without spaces, or one very long word, is cut inside.
        Some(at) if at >= cut.len() / 2 => &cut[..at],
        _ => &cut,
    };
    format!("{}…", words.trim_end())
}
