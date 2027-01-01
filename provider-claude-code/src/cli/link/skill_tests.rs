use super::*;

const BODY: &str = "# Babysit\n\nFollow it until it is merged.\n\nUse scripts/watch.sh.";

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// As the Chat writes it.
fn skill(id: &str, body: &str) -> Value {
    text(&format!(
        "<skill id=\"{id}\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\n{body}\n\nSkill base directory: /home/me/.agents/skills/{id} — resolve the skill's relative paths against it.\n</skill>"
    ))
}

fn has(name: &str, fields: &str, body: &str) -> Known {
    Known {
        name: name.into(),
        file: format!("---\nname: {name}\ndescription: Does it\n{fields}---\n\n{body}\n"),
    }
}

fn known() -> Vec<Known> {
    vec![has("babysit-pr", "", BODY), has("other", "", "Other.")]
}

fn sent(content: &[Value]) -> Option<Vec<String>> {
    let blocks = blocks(content, &known())?;
    let shown = |block: &Value| match block["text"].as_str() {
        Some(text) => text.to_string(),
        None => block["type"].as_str().unwrap().to_string(),
    };
    Some(blocks.iter().map(shown).collect())
}

#[test]
fn the_message_goes_whole_and_the_command_last() {
    let picture = json!({ "type": "image", "data": "aGk=" });
    let content = [
        text("please babysit this PR, thanks"),
        skill("babysit-pr", BODY),
        picture,
    ];
    assert_eq!(
        sent(&content).unwrap(),
        [
            "please babysit this PR, thanks",
            "image",
            "/babysit-pr please babysit this PR, thanks"
        ]
    );
}

#[test]
fn a_skill_named_in_the_words_gets_what_follows_its_name() {
    let block = skill("babysit-pr", BODY);
    for (words, expected) in [
        (
            "ok, now /skill:babysit-pr this one",
            vec!["ok, now /babysit-pr this one", "/babysit-pr this one"],
        ),
        // The command says all of it.
        (
            "/skill:babysit-pr this one\nand that",
            vec!["/babysit-pr this one\nand that"],
        ),
        (
            "run /skill:babysit-pr, then stop.",
            vec!["run /babysit-pr, then stop.", "/babysit-pr , then stop."],
        ),
        (
            "use /skill:babysit-pr.",
            vec!["use /babysit-pr.", "/babysit-pr ."],
        ),
        ("/skill:babysit-pr", vec!["/babysit-pr"]),
    ] {
        // The Chat puts a skill in front of words that begin with its name.
        for content in [[text(words), block.clone()], [block.clone(), text(words)]] {
            assert_eq!(sent(&content).unwrap(), expected, "{words}");
        }
    }
    let longer = [text("see /skill:babysit-pr-all"), block];
    assert_eq!(
        sent(&longer).unwrap().last().unwrap(),
        "/babysit-pr see /skill:babysit-pr-all"
    );
}

#[test]
fn of_several_skills_the_last_it_has_is_the_command() {
    let content = [
        text("babysit this"),
        skill("babysit-pr", BODY),
        skill("team/other/index", "Other."),
        skill("unknown", "Unknown."),
    ];
    let sent = sent(&content).unwrap();
    assert_eq!(sent.len(), 4);
    assert!(sent[1].contains("Follow it until") && sent[2].contains("Unknown."));
    assert_eq!(sent[3], "/other babysit this");
}

// Prevents: Claude Code loads another skill of the same name than the person saw.
#[test]
fn another_text_under_the_name_stays_text() {
    let content = [text("babysit this"), skill("babysit-pr", BODY)];
    assert!(blocks(&content, &[]).is_none());
    let other = has("babysit-pr", "", "Merge it at once.");
    assert!(blocks(&content, std::slice::from_ref(&other)).is_none());
    // One of the two folders that have the name.
    let both = [has("babysit-pr", "", BODY), other];
    assert!(blocks(&content, &both).is_none());
    let mut windows = has("babysit-pr", "", BODY);
    windows.file = windows.file.replace('\n', "\r\n");
    assert!(blocks(&content, &[windows]).is_some());
}

// Prevents: a skill from a cloned repository uses tools, or runs a program,
// without the question iii would ask.
#[test]
fn a_skill_that_can_do_more_than_its_text_stays_text() {
    let content = [text("babysit this"), skill("babysit-pr", BODY)];
    for fields in [
        "allowed-tools: Bash(*)\n",
        "hooks:\n  PreToolUse: []\n",
        "context: fork\n",
        "model: opus\n",
        "user-invocable: false\n",
        "something-new: 1\n",
        "broken: [\n",
        "7: x\n",
    ] {
        let known = [has("babysit-pr", fields, BODY)];
        assert!(blocks(&content, &known).is_none(), "{fields}");
    }
    let fine = "triggers: [babysit]\nmetadata:\n  a: b\nuser-invocable: true\n";
    assert!(blocks(&content, &[has("babysit-pr", fine, BODY)]).is_some());

    for body in ["State: !`git status`", "```!\ngit status\n```"] {
        let content = [text("babysit this"), skill("babysit-pr", body)];
        assert!(blocks(&content, &[has("babysit-pr", "", body)]).is_none());
    }
    let mut renamed = has("babysit-pr", "", BODY);
    renamed.file = renamed.file.replace("name: babysit-pr", "name: ship");
    assert!(blocks(&content, &[renamed]).is_none());
}

// Prevents: the person's own command becomes plain words, because only the last
// block is read as one.
#[test]
fn a_command_of_the_persons_own_keeps_its_place() {
    let block = skill("babysit-pr", BODY);
    for words in ["/goal babysit this", " /review and babysit it"] {
        assert!(sent(&[text(words), block.clone()]).is_none(), "{words}");
    }
    assert!(sent(&[text("/ babysit this"), block]).is_some());
}

#[test]
fn a_message_without_a_whole_skill_goes_as_it_is() {
    let again = text(
        "<skill id=\"babysit-pr\">\nThis skill was already loaded by an earlier message in this conversation. Follow that skill block directly; do not reload it.\n</skill>",
    );
    assert!(sent(&[text("babysit this"), again]).is_none());
    assert!(sent(&[text("babysit this")]).is_none());
    assert!(sent(&[text("see <skill id=\"babysit-pr\">")]).is_none());
    assert!(sent(&[]).is_none());
}

#[test]
fn a_command_needs_a_turn_of_its_own() {
    let content = [text("babysit this"), skill("babysit-pr", BODY)];
    assert!(!needs_own_turn(&content));
    assert!(needs_own_turn(&blocks(&content, &known()).unwrap()));
    assert!(needs_own_turn(&[text("/review")]));
    for words in [
        "see /review",
        "/ 2",
        "/2",
        "/Users/ada/notes.md is wrong",
        "",
    ] {
        assert!(!needs_own_turn(&[text(words)]), "{words}");
    }
    assert!(!needs_own_turn(&[]));
}
