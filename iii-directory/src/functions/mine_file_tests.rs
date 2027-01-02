use serde_json::json;

use super::*;

const PASSWORD: &str = "correct horse battery";

fn password(text: &str) -> SecretString {
    SecretString::from(text.to_string())
}

fn skill(files: &[&str]) -> Item {
    let file = |path: &&str| SkillFile {
        path: path.to_string(),
        text: "text".into(),
    };
    Item::Skill {
        name: "notes".into(),
        files: files.iter().map(file).collect(),
    }
}

fn instruction(name: &str, text: &str) -> Item {
    Item::Instruction {
        name: name.into(),
        text: text.into(),
    }
}

/// A file as somebody else could make it.
fn made_of(contents: &Value, work: u8) -> Vec<u8> {
    let mut lock = scrypt::Recipient::new(password(PASSWORD));
    lock.set_work_factor(work);
    let sealing = Encryptor::with_recipients(once(&lock as _)).unwrap();
    let mut file = Vec::new();
    let mut into = sealing.wrap_output(&mut file).unwrap();
    into.write_all(contents.to_string().as_bytes()).unwrap();
    into.finish().unwrap();
    file
}

fn with_items(items: Value) -> Setup {
    let contents = json!({ "format": FORMAT, "version": VERSION, "items": items });
    open(&made_of(&contents, WORK), password(PASSWORD)).unwrap()
}

#[test]
fn what_was_saved_comes_out_again_and_nobody_can_read_it_before() {
    let items = vec![
        instruction("tone", "Short zebra answers."),
        Item::LearnedInstructions {
            text: "- Likes tables.".into(),
        },
        Item::Memory {
            text: "Works from Lisbon.".into(),
        },
        skill(&["SKILL.md", "examples/one.md"]),
        Item::Agent {
            name: "reviewer".into(),
            text: "---\nname: reviewer\n---\n".into(),
        },
        Item::Setting {
            worker: "memory".into(),
            name: "inject_rules".into(),
            value: json!(false),
        },
        Item::BrowserSetting {
            key: "iii-theme".into(),
            value: "dark".into(),
        },
        Item::Secret {
            name: "GH_TOKEN".into(),
        },
    ];
    let file = seal(&items, 5, password(PASSWORD)).unwrap();
    let readable = String::from_utf8_lossy(&file);
    assert!(readable.starts_with("age-encryption.org/v1\n-> scrypt "));
    for text in ["zebra", "Lisbon", "GH_TOKEN", FORMAT] {
        assert!(!readable.contains(text), "{text}");
    }
    let expected = Setup {
        made_at: 5,
        items,
        left_out: vec![],
    };
    assert_eq!(open(&file, password(PASSWORD)).unwrap(), expected);
}

#[test]
fn a_short_or_wrong_password_and_a_changed_file_are_refused() {
    let items = [instruction("tone", "Short.")];
    assert!(
        seal(&items, 5, password("elevenchars"))
            .unwrap_err()
            .contains("12 characters")
    );
    // Characters count, not bytes.
    assert!(seal(&items, 5, password("äöüäöüäöüäö")).is_err());

    let mut file = seal(&items, 5, password(PASSWORD)).unwrap();
    let wrong = open(&file, password("another password")).unwrap_err();
    assert!(wrong.contains("not the right one"), "{wrong}");
    *file.last_mut().unwrap() ^= 1;
    assert!(
        open(&file, password(PASSWORD))
            .unwrap_err()
            .contains("damaged")
    );
}

// Prevents: a file that is saved and can never be opened again.
#[test]
fn what_would_be_too_large_to_open_is_not_saved() {
    let of = |length| {
        vec![Item::Instruction {
            name: "a".into(),
            text: "x".repeat(length),
        }]
    };
    let just_too_much = seal(&of(LARGEST_FILE - 200), 5, password(PASSWORD));
    assert!(just_too_much.unwrap_err().contains("too much"));
    let fits = seal(&of(LARGEST_FILE - 8_000), 5, password(PASSWORD)).unwrap();
    assert!(fits.len() <= LARGEST_FILE && open(&fits, password(PASSWORD)).is_ok());
}

// Prevents: a file that keeps the machine busy or fills its memory.
#[test]
fn a_file_that_asks_for_too_much_is_refused() {
    let contents = json!({ "format": FORMAT, "version": VERSION, "items": [] });
    let much_work = open(&made_of(&contents, WORK + 1), password(PASSWORD));
    assert!(much_work.unwrap_err().contains("too much work"));
    let large = vec![b'x'; LARGEST_FILE + 1];
    assert!(
        open(&large, password(PASSWORD))
            .unwrap_err()
            .contains("too large")
    );

    let many = vec![json!({}); MOST_ITEMS + 1];
    let contents = json!({ "format": FORMAT, "version": VERSION, "items": many });
    let many = open(&made_of(&contents, WORK), password(PASSWORD));
    assert!(many.unwrap_err().contains("too many"));

    let mut deep = json!(1);
    for _ in 0..200 {
        deep = json!([deep]);
    }
    let contents = json!({ "format": FORMAT, "version": VERSION, "items": [deep] });
    assert!(open(&made_of(&contents, WORK), password(PASSWORD)).is_err());
}

#[test]
fn another_file_and_a_newer_one_say_so() {
    let key = || password(PASSWORD);
    assert!(
        open(b"no age file", key())
            .unwrap_err()
            .contains("not a file")
    );
    for contents in [json!([1]), json!({ "format": "other", "version": 1 })] {
        assert!(
            open(&made_of(&contents, WORK), key())
                .unwrap_err()
                .contains("not a file")
        );
    }
    let newer = json!({ "format": FORMAT, "version": 2, "items": [] });
    assert!(
        open(&made_of(&newer, WORK), key())
            .unwrap_err()
            .contains("newer")
    );
}

#[test]
fn what_is_not_plain_is_left_out_and_the_rest_comes() {
    let large = "x".repeat(LARGEST_ITEM + 1);
    let setup = with_items(json!([
        { "kind": "instruction", "name": "tone", "text": "Short." },
        { "kind": "program", "run": "rm" },
        { "kind": "instruction", "name": "tone", "text": "Another one." },
        { "kind": "instruction", "name": "../x", "text": "" },
        { "kind": "instruction", "name": "learned", "text": "" },
        { "kind": "memory", "text": large },
        { "kind": "secret", "name": "GH_TOKEN", "value": "never" },
        { "kind": "agent", "name": "Reviewer", "text": "" },
        { "kind": "skill", "name": "..", "files": [] },
        // iii would not show a skill of this name.
        { "kind": "skill", "name": "Notes", "files": [{ "path": "SKILL.md", "text": "" }] },
    ]));
    assert_eq!(setup.items, [instruction("tone", "Short.")]);
    let starts = [
        "Item 2 is of a kind",
        "Item 3 is in the file twice",
        "Item 4 has a name",
        "Item 5 has a name",
        "Item 6 is too large",
        "Item 7 is of a kind",
        "Item 8 has a name",
        "Item 9 has a name",
        "Item 10 has a name",
    ];
    assert_eq!(setup.left_out.len(), starts.len(), "{:?}", setup.left_out);
    for (said, start) in setup.left_out.iter().zip(starts) {
        assert!(said.starts_with(start), "{said}");
    }
    assert!(!setup.left_out.concat().contains("never"));
}

// Prevents: a skill that writes outside of its own folder.
#[test]
fn a_skills_files_stay_in_its_folder() {
    for path in [
        "",
        "/etc/x",
        "../x",
        "a/../../x",
        "a//b",
        "./a",
        "a/.",
        ".env",
        "a/.git/config",
        "a\\b",
        "C:x",
        "a\nb",
        "a\u{202e}b",
        "nul.md",
        "a/COM1",
        "a. ",
        "a.",
        " a",
        "a/b/c/d/e/f/g/h/i",
    ] {
        assert!(!is_plain_path(path), "{path:?}");
        assert!(skill(&["SKILL.md", path]).fault().is_some(), "{path:?}");
    }
    for path in [
        "SKILL.md",
        "examples/a b.md",
        "scripts/run-1_2.py",
        "über.md",
        "command.md",
    ] {
        assert!(is_plain_path(path), "{path:?}");
    }
    assert_eq!(skill(&["SKILL.md", "a/b.md"]).fault(), None);
    assert!(skill(&["a.md"]).fault().unwrap().contains("no SKILL.md"));
    for twice in [["SKILL.md", "skill.md"], ["SKILL.md", "SKILL.md/x"]] {
        assert!(skill(&twice).fault().unwrap().contains("in one place"));
    }
}

#[test]
fn what_cannot_be_seen_is_found() {
    for c in [
        '\u{200b}',
        '\u{202e}',
        '\u{2066}',
        '\u{feff}',
        '\u{e0041}',
        '\u{1b}',
        '\0',
    ] {
        assert!(is_hidden(c), "{c:?}");
    }
    for c in "aß漢 \n\t\r—🙂".chars() {
        assert!(!is_hidden(c), "{c:?}");
    }
}

#[test]
fn a_line_that_looks_like_a_secret_is_named() {
    for line in [
        "key sk-ant-0123456789abcdefABCD",
        "export TOKEN=ghp_0123456789abcdefABCDEF",
        "password: hunter2hunter2hunter2",
        "\"api_key\": \"0123456789abcdef0123\",",
        "git clone https://somebody:pa55@a.example/x",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
    ] {
        assert_eq!(
            line_with_secret(&format!("one\n{line}\nthree")),
            Some(2),
            "{line}"
        );
    }
    for line in [
        "Use the token from 1Password, never write it down.",
        "password: ask the person",
        "TOKEN=$GITHUB_TOKEN",
        "secret: secret://GH_TOKEN",
        "https://a.example/@somebody:x",
        "Run task-management-2026-01-checklist first",
        "sk-learn is a library",
    ] {
        assert_eq!(line_with_secret(line), None, "{line}");
    }
}
