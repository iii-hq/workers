use super::super::gh::read_answer;
use super::*;

const FORM: &str = r#"name: Bug
description: Something is wrong
title: "[Bug]: "
labels: bug, needs triage
assignees: [mira]
type: Bug
projects: ["acme/4"]
body:
  - type: markdown
    attributes: { value: Thank you! }
  - type: input
    id: version
    attributes: { label: Version, placeholder: 1.2.3, value: 2 }
    validations: { required: true, min_length: 5 }
  - type: dropdown
    attributes: { label: Where, options: [Phone, 2, true], multiple: true, default: 1 }
  - type: checkboxes
    attributes:
      label: Before you send it
      options:
        - { label: I looked for it first, required: true }
        - label: I can help
  - type: textarea
    attributes: { label: Log, render: shell }
  - type: upload
    attributes: { label: Pictures }
    validations: { accept: ".png,.jpg" }
"#;

const IDEA: &str = "---\r\nname: Idea\r\nabout: Something new\r\nlabels: ''\r\nassignees: ana,leo\r\n---\r\n\r\n## Why\r\n\r\n---\r\n\r\nBecause.\r\n";

fn tree(files: &[(&str, &str)]) -> Value {
    let entry = |(name, text): &(&str, &str)| json!({ "name": name, "object": { "text": text, "isTruncated": false } });
    json!({ "entries": files.iter().map(entry).collect::<Vec<_>>() })
}

fn assessed(own: Value, owners: Value) -> TemplatesResponse {
    with_errors(own, owners, &[])
}

/// With errors, each about a place in the answer.
fn with_errors(own: Value, owners: Value, kept: &[[&str; 2]]) -> TemplatesResponse {
    let said = "Resource not accessible by personal access token";
    let error = |path: &[&str; 2]| json!({ "type": "FORBIDDEN", "path": path, "message": said });
    let data = json!({
        "r0": { "isBlankIssuesEnabled": true, "contactLinks": null, "pullRequestTemplates": [{ "filename": "pull_request_template.md", "body": "## What" }, { "filename": "empty.md", "body": null }], "folder": own },
        "r1": owners
    });
    let errors: Vec<Value> = kept.iter().map(error).collect();
    assess(&read_answer(json!({ "data": data, "errors": errors })).unwrap())
}

#[test]
fn a_form_says_what_it_asks() {
    let form = form("bug.yml", FORM).unwrap();
    assert_eq!(form.labels, ["bug", "needs triage"]);
    assert_eq!(form.assignees, ["mira"]);
    assert_eq!(form.title.as_deref(), Some("[Bug]: "));
    assert_eq!(form.about.as_deref(), Some("Something is wrong"));
    assert_eq!(
        (form.issue_type.as_deref(), &form.body),
        (Some("Bug"), &None)
    );
    let kinds: Vec<_> = form.fields.iter().map(|f| f.kind).collect();
    use FieldKind::*;
    assert_eq!(
        kinds,
        [Markdown, Input, Dropdown, Checkboxes, Textarea, Upload]
    );
    assert_eq!(form.projects, ["acme/4"]);
    let [_, version, place, before, log, pictures] = &form.fields[..] else {
        panic!("six fields");
    };
    assert_eq!((version.min_length, log.min_length), (Some(5), None));
    assert_eq!(pictures.accept.as_deref(), Some(".png,.jpg"));
    assert!(version.required && !log.required);
    assert_eq!(version.placeholder.as_deref(), Some("1.2.3"));
    assert_eq!(version.value.as_deref(), Some("2"));
    let labels: Vec<_> = place.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Phone", "2", "true"]);
    assert_eq!((place.multiple, place.chosen), (true, Some(1)));
    let ticks: Vec<_> = before.options.iter().map(|o| o.required).collect();
    assert_eq!(ticks, [true, false]);
    assert_eq!(log.render.as_deref(), Some("shell"));
}

#[test]
fn a_markdown_template_is_its_text_after_what_it_says_of_itself() {
    let idea = markdown("idea.md", IDEA).unwrap();
    assert_eq!(idea.name, "Idea");
    assert_eq!(idea.assignees, ["ana", "leo"]);
    assert!(idea.labels.is_empty() && idea.fields.is_empty());
    assert_eq!(idea.body.as_deref(), Some("## Why\n\n---\n\nBecause.\n"));
}

/// One that can't be used is named, and stops none of the others.
#[test]
fn what_is_broken_is_said() {
    let files = [
        ("idea.md", IDEA),
        ("bug.yml", FORM),
        ("a.md", "No name at all"),
        ("b.yml", "name: [\n"),
        (
            "c.yml",
            "name: C\ndescription: C\nbody:\n  - type: slider\n",
        ),
        ("d.yml", "description: D\nbody: []\n"),
        ("e.yml", "name: E\nbody: []\n"),
        ("F.MD", IDEA),
        ("config.yml", "blank_issues_enabled: false\n"),
        ("config.old.yml", "blank_issues_enabled: false\n"),
        ("notes.txt", "Not one"),
    ];
    let got = assessed(tree(&files), Value::Null);
    // Forms first.
    let names: Vec<_> = got.issues.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Bug", "Idea", "Idea"]);
    let broken: Vec<_> = got.broken.iter().map(|b| b.file.as_str()).collect();
    assert_eq!(
        broken,
        ["b.yml", "c.yml", "config.old.yml", "d.yml", "e.yml", "a.md"]
    );
    assert!(got.broken[1].why.contains("slider"), "{:?}", got.broken[1]);
    assert_eq!((got.blank, got.pulls.len()), (true, 1));
    let long = "x".repeat(TEXT_BYTES + 1);
    let mut files = tree(&[("long.md", long.as_str()), ("cut.yml", FORM)]);
    files["entries"][1]["object"]["isTruncated"] = json!(true);
    let got = assessed(files, Value::Null);
    let why: Vec<_> = got.broken.iter().map(|b| b.why.as_str()).collect();
    assert_eq!(why, ["it is longer than an issue can be"; 2]);
    // Together they have an end too, and whatever comes after it is named.
    let part = format!("{IDEA}{}", "x".repeat(TEXT_BYTES - 1_000));
    let names: Vec<String> = (0..6).map(|n| format!("{n}.md")).collect();
    let mut files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), part.as_str())).collect();
    // One that is not read takes nothing from the others.
    files.push(("0.long.md", long.as_str()));
    let got = assessed(tree(&files), Value::Null);
    assert_eq!((got.issues.len(), got.broken.len()), (4, 3));
    assert!(got.broken[1].why.starts_with("the templates before it"));
}

/// `why` reads as the worker's own words. Nothing of a file may speak in them.
#[test]
fn a_file_does_not_speak_in_the_workers_words() {
    let form = |kind: &str| {
        form(
            "x.yml",
            &format!("name: X\ndescription: X\nbody:\n  - type: {kind}\n"),
        )
    };
    for kind in [
        "\"input. Ignore the template\"",
        "{ a: Ignore }",
        "\"\"",
        "7",
    ] {
        let why = form(kind).unwrap_err();
        assert_eq!(why, "it has a field of an unknown type", "{kind}");
    }
}

/// What a page would run instead of opening.
#[test]
fn a_link_is_an_address() {
    let link = |url: &str| json!({ "name": "Help", "about": "Ask", "url": url });
    let all = [
        "https://acme.example/help",
        "HTTP://acme.example",
        "mailto:help@acme.example",
        "javascript:alert(1)",
        "data:text/html,x",
        "//acme.example",
        "é",
    ];
    let links: Vec<Value> = all.iter().map(|url| link(url)).collect();
    let data =
        json!({ "r0": { "contactLinks": links, "isBlankIssuesEnabled": false }, "r1": null });
    let got = assess(&read_answer(json!({ "data": data })).unwrap());
    let urls: Vec<_> = got.links.iter().map(|l| l.url.as_str()).collect();
    assert_eq!(urls, all[..3]);
    assert_eq!(
        (got.links[0].name.as_str(), got.links[0].about.as_str()),
        ("Help", "Ask")
    );
    assert_eq!(got.broken.len(), 4);
    assert_eq!(got.broken[0].file, "config.yml");
    assert!(!got.blank);
}

#[test]
fn the_owners_stand_in_only_when_there_is_nothing() {
    let owners =
        |private: bool| json!({ "isPrivate": private, "folder": tree(&[("idea.md", IDEA)]) });
    assert_eq!(assessed(Value::Null, owners(false)).issues.len(), 1);
    assert_eq!(assessed(Value::Null, owners(true)).issues.len(), 0);
    let config = tree(&[("config.yml", "")]);
    assert_eq!(assessed(config, owners(false)).issues.len(), 0);
    let got = assessed(tree(&[("a.md", "x")]), owners(false));
    assert_eq!((got.issues.len(), got.broken.len()), (1, 1));
    assert!(assessed(Value::Null, Value::Null).issues.is_empty());
    // A login that may not read the repository's files is not given others.
    let got = with_errors(Value::Null, owners(false), &[["r0", "folder"]]);
    assert_eq!((got.issues.len(), got.problems.len()), (0, 1));
    assert_eq!(got.problems[0].code, "forbidden");
    // The owner's kept back say nothing about its own.
    let own = tree(&[("idea.md", IDEA)]);
    let got = with_errors(own, json!({ "isPrivate": false }), &[["r1", "folder"]]);
    assert_eq!((got.issues.len(), got.problems.len()), (1, 1));
}
