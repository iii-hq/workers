//! A turn must not end on an announcement. A model that writes a progress
//! update ("I've read the CSV. Next I'll check a few edge cases…") and makes
//! no function call has ended its step, and with no call the turn completes on
//! that text: the work it announced never runs and the chat just stops.
//!
//! When a text-contract step would end the turn on reply text whose last
//! paragraph announces work not yet started ([`announces`]), the turn loop
//! appends one machine-authored note and runs another step instead, at most
//! [`MAX_GO_ONS`] times per turn. Asking again after a real answer draws a
//! reworded second answer, so the match is narrow: an English announcement
//! ("Next I'll", "Now let me", "I'm going to") that asks the user nothing and
//! does not hand off ("Then I'll need your answer", "Let me know"). Anything
//! else ends the turn as before.
//!
//! The judge is not asked: the default hub's local classifier scored real
//! announcements (0.63-0.71) no higher than final replies (0.48-0.76), so it
//! could only overrule a correct match. Replies in other languages rely on the
//! system prompt's rule that an update goes beside the calls it announces.

use std::sync::LazyLock;

use regex::Regex;

/// Go-on notes one turn may send. Past it the turn ends on its reply.
pub const MAX_GO_ONS: u32 = 2;
/// Longest tail of the reply looked at, in characters.
const TAIL_CHARS: usize = 600;

/// The note that sends the model back to the work it announced.
pub const NOTE: &str = "Your last message said what you would do next but made no function \
     call, so nothing ran and your turn would have ended there. Carry on with that work now, \
     making the calls in this message. If the work is in fact finished, give your final reply \
     instead, without repeating what you already wrote.";

/// "Next I'll …", "Now let me …", "I'll now", "I'm going to". The word after
/// the announcement is captured where there is one, to tell work from a
/// hand-off.
static ANNOUNCEMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        \b(?:next|now|then|first|after\ that|afterwards)\b(?:\s*[,:;\-–—])?\s+
            (?:i'll|i\ will|i'm\ going\ to|i\ am\ going\ to|let\ me|let's|we'll)\s+(\w+)
        | \b(?:i'll|i\ will)\s+(?:now|next|then)\b
        | \bi'm\s+(?:now\s+)?going\s+to\b
        ",
    )
    .expect("announcement pattern compiles")
});

/// "Let me …" opening a sentence, with the word after it captured.
static LET_ME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[.!:;]\s+)let me\s+(\w+)").expect("let-me pattern compiles")
});

/// Words after an announcement that hand the turn to the user instead of
/// starting work: "let me know", "then I'll need your answer", "next I'll
/// wait for you".
const HAND_OFFS: [&str; 7] = ["know", "hear", "need", "wait", "await", "leave", "be"];

/// The reply's last non-empty paragraph, cut to [`TAIL_CHARS`] from its end.
pub fn tail(text: &str) -> &str {
    let last = text
        .trim_end()
        .rsplit("\n\n")
        .map(str::trim)
        .find(|paragraph| !paragraph.is_empty())
        .unwrap_or("");
    match last.char_indices().rev().nth(TAIL_CHARS - 1) {
        Some((at, _)) => &last[at..],
        None => last,
    }
}

/// Whether the reply's last paragraph announces work in English, asks the
/// user nothing and hands nothing off.
pub fn announces(text: &str) -> bool {
    let tail = tail(text);
    // A question anywhere in it hands the turn to the user.
    if tail.is_empty() || tail.contains('?') {
        return false;
    }
    // Markdown emphasis and code marks never change what is announced:
    // `**Next:** I'll read …` reads as "Next: I'll read …".
    let normalized = tail
        .replace(['\u{2019}', '\u{2018}'], "'")
        .replace(['*', '_', '`'], "")
        .to_lowercase();
    let work = |word: Option<regex::Match<'_>>| {
        word.is_none_or(|word| !HAND_OFFS.contains(&word.as_str()))
    };
    ANNOUNCEMENT
        .captures_iter(&normalized)
        .any(|captures| work(captures.get(1)))
        || LET_ME
            .captures_iter(&normalized)
            .any(|captures| work(captures.get(1)))
}

/// Whether the turn goes on after a reply with no calls: budget left, and
/// the reply announces work it has not started.
pub fn should_go_on(go_ons: u32, text: &str) -> bool {
    go_ons < MAX_GO_ONS && announces(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reported_reply_announces_work() {
        assert!(announces(
            "I've read the CSV. Next I'll check a few edge cases in the data and how the \
             project is set up before writing the brief."
        ));
    }

    #[test]
    fn common_announcements_match() {
        for text in [
            "Done with the schema. Now let me run the migrations.",
            "The build passes. I'll now update the docs.",
            "Got it. Let me read the config file.",
            "Next, I will open the pull request.",
            "I'm going to rerun the failing test with logging on.",
            "Tests are green; then I’ll push the branch.",
        ] {
            assert!(announces(text), "{text}");
        }
    }

    #[test]
    fn final_replies_and_questions_do_not_match() {
        for text in [
            "The brief is written to docs/brief.md. Let me know if you want changes.",
            "All 42 tests pass and the branch is pushed.",
            "Should I go ahead and delete the old table? Next I'll need your answer.",
            "Want me to fix it next?",
            "I'll leave the formatting to you.",
            "The brief is in BRIEF.md. Then I'll need your answer on storage before building.",
            "Next I'll wait for your export before going further.",
            "",
            "   \n\n  ",
        ] {
            assert!(!announces(text), "{text:?}");
        }
    }

    #[test]
    fn only_the_last_paragraph_counts() {
        assert!(!announces(
            "Next I'll check the tests.\n\nDone: every test passes and the PR is open."
        ));
        assert!(announces(
            "Read the file.\n\nNow I'll patch the parser.\n\n"
        ));
    }

    #[test]
    fn the_tail_is_bounded_on_a_char_boundary() {
        let long = format!("{}é Next I'll go on.", "é".repeat(2_000));
        let tail = tail(&long);
        assert_eq!(tail.chars().count(), TAIL_CHARS);
        assert!(tail.ends_with("Next I'll go on."));
    }

    #[test]
    fn the_replies_seen_in_live_runs_announce_work() {
        for text in [
            "Next: I'll scan the whole file for more problems: totals that don't match the \
             serving count. Then I'll read the README and write the brief to `BRIEF.md`.",
            "Next I'll count every kind of problem, check how the project is set up: its \
             files, any code, and any docs. Then I'll write `BRIEF.md`.",
        ] {
            assert!(announces(text), "{text}");
        }
    }

    #[test]
    fn markdown_and_punctuation_around_the_announcement_are_ignored() {
        for text in [
            "**The project:** only a README.\n\n**Next:** I'll read the README, count these \
             problems across the whole file with a script, and then write `BRIEF.md`.",
            "Next: I'll scan the whole file for more problems.",
            "_Now_ — let me run the importer.",
        ] {
            assert!(announces(text), "{text}");
        }
    }

    #[test]
    fn the_budget_caps_go_ons_per_turn() {
        let text = "Next I'll run the tests.";
        assert!(should_go_on(0, text));
        assert!(should_go_on(MAX_GO_ONS - 1, text));
        assert!(!should_go_on(MAX_GO_ONS, text));
        assert!(!should_go_on(0, "All tests pass."));
    }
}
