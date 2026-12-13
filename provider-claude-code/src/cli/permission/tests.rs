use serde_json::{Value, json};

use super::*;

/// A recorded PermissionRequest (Claude Code 2.1.346, tests/fixtures/permission).
fn fixture(name: &str) -> (Value, Vec<String>) {
    let path = format!(
        "{}/tests/fixtures/permission/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let dialog = file["dialog"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().to_string())
        .collect();
    (file["hook"].clone(), dialog)
}

fn place() -> Place {
    Place {
        cwd: "/home/dev/acme/acme-web".into(),
        home: Some("/home/dev".into()),
        host: "devbox".into(),
        dirs: Vec::new(),
        others_content: vec!["comment".into(), "message".into(), "issue".into()],
    }
}

fn object_of(name: &str) -> (Value, Vec<String>) {
    let (hook, dialog) = fixture(name);
    (object(&Request::from_event(&hook, 1), &place()), dialog)
}

fn labels_of(perm: &Value) -> Vec<String> {
    perm["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["label"].as_str().unwrap().to_string())
        .collect()
}

fn mark_names(perm: &Value) -> Vec<String> {
    perm["risk"]["marks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["mark"].as_str().unwrap().to_string())
        .collect()
}

// Prevents: a Bash request's card offering a rule Claude Code did not
// suggest, or writing the rule in a syntax Claude Code no longer uses
// (2.1.346 suggests `npm test *`, not `npm test:*`).
#[test]
fn a_bash_request_offers_the_suggested_rule_in_both_scopes() {
    let (perm, dialog) = object_of("bash");
    assert_eq!(dialog[1], "Yes, and don’t ask again for: npm test *");
    assert_eq!(perm["v"], 2);
    assert_eq!(perm["kind"], "shell");
    assert_eq!(perm["kind_label"], "Bash command");
    assert_eq!(perm["plain"], "Run npm test in acme-web");
    assert_eq!(perm["always"], "available");
    assert_eq!(
        labels_of(&perm),
        [ALLOW_ONCE, ALWAYS_SESSION, ALWAYS_PROJECT, DENY]
    );
    let session = &perm["choices"][1]["rule"];
    assert_eq!(session["text"], "Bash(npm test *)");
    assert_eq!(session["plain"], "npm test, with any arguments");
    assert_eq!(
        session["update"],
        json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" })
    );
    assert_eq!(
        perm["choices"][2]["rule"]["update"]["destination"],
        "localSettings"
    );
    let d = &perm["details"];
    assert_eq!(d["command"], "npm test");
    assert_eq!(d["description"], "Run the tests");
    assert_eq!(d["cwd"], "/home/dev/acme/acme-web");
    assert_eq!(d["lines_total"], 1);
    assert_eq!(mark_names(&perm), ["runs_command"]);
    assert_eq!(perm["risk"]["level"], "normal");
    assert_eq!(
        perm["risk"]["marks"][0]["text"],
        "Runs a command in acme-web, on devbox."
    );
}

// Prevents: an edit's Always choice dropping Claude Code's only suggestion
// (the accept-edits mode for the session), or offering a project scope that
// has no rule to save.
#[test]
fn an_edit_offers_all_edits_for_the_conversation_only() {
    let (perm, dialog) = object_of("edit");
    assert!(dialog[1].contains("accept edits"), "{dialog:?}");
    assert_eq!(perm["kind"], "edit");
    assert_eq!(perm["plain"], "Edit src/billing.ts");
    assert_eq!(perm["always"], "session_only");
    assert_eq!(labels_of(&perm), [ALLOW_ONCE, ALL_EDITS_SESSION, DENY]);
    let rule = &perm["choices"][1]["rule"];
    assert_eq!(
        rule["update"],
        json!({ "type": "setMode", "mode": "acceptEdits", "destination": "session" })
    );
    assert_eq!(rule["text"], "acceptEdits mode");
    let d = &perm["details"];
    assert_eq!(d["rel"], "src/billing.ts");
    assert_eq!(d["outside"], false);
    assert_eq!(d["added"], 1);
    assert_eq!(d["removed"], 1);
    assert_eq!(
        d["hunks"][0]["lines"],
        json!(["-const RETRIES = 3;", "+const RETRIES = 5;"])
    );
    assert!(mark_names(&perm).is_empty());
    assert_eq!(perm["risk"]["level"], "normal");
}

// Prevents: a Write outside the project being answered "always" with only
// one of the two things Claude Code needs (the folder and the edit mode),
// so the next write there asks again; and the card hiding that it is
// outside the project.
#[test]
fn a_write_outside_the_project_carries_every_suggestion_and_is_high_risk() {
    let (perm, dialog) = object_of("write-outside");
    assert_eq!(dialog.len(), 3, "{dialog:?}");
    assert_eq!(perm["kind"], "write");
    assert_eq!(perm["kind_label"], "Create file");
    assert_eq!(perm["plain"], "Create ../acme-api/src/retry.ts");
    assert_eq!(perm["always"], "session_only");
    assert_eq!(labels_of(&perm), [ALLOW_ONCE, ALWAYS_SESSION, DENY]);
    let updates = perm["choices"][1]["rule"]["updates"].as_array().unwrap();
    assert_eq!(updates.len(), 2);
    assert!(updates.iter().all(|u| u["destination"] == "session"));
    assert_eq!(updates[0]["type"], "setMode");
    assert_eq!(updates[1]["type"], "addDirectories");
    assert_eq!(
        perm["choices"][1]["rule"]["plain"],
        "Claude Code's “accept edits” mode, until this conversation ends; Adds ../acme-api/src to this conversation's folders"
    );
    assert_eq!(perm["details"]["outside"], true);
    assert_eq!(perm["details"]["exists"], false);
    assert_eq!(mark_names(&perm), ["outside_project"]);
    assert_eq!(
        perm["risk"]["marks"][0]["text"],
        "Outside this conversation's folder: it writes to acme-api, not acme-web."
    );
    assert_eq!(perm["risk"]["level"], "high");
}

// Prevents: a page fetch not saying it reaches the internet, or its rule
// reading as Claude Code's raw syntax only.
#[test]
fn a_fetch_names_the_host_and_its_domain_rule() {
    let (perm, _) = object_of("webfetch");
    assert_eq!(perm["kind"], "fetch");
    assert_eq!(perm["plain"], "Fetch docs.acme.dev/webhooks");
    assert_eq!(perm["details"]["host"], "docs.acme.dev");
    assert_eq!(perm["details"]["scheme"], "https");
    assert_eq!(
        perm["choices"][1]["rule"]["text"],
        "WebFetch(domain:docs.acme.dev)"
    );
    assert_eq!(
        perm["choices"][1]["rule"]["plain"],
        "pages on docs.acme.dev"
    );
    assert_eq!(mark_names(&perm), ["network"]);
    assert_eq!(perm["risk"]["level"], "high");
}

// Prevents: an MCP tool that writes for the team reading as "others'
// content", or a tool that reads others' words (O7) not being marked.
#[test]
fn mcp_tools_mark_shared_changes_and_others_content() {
    let (perm, _) = object_of("mcp-create-ticket");
    assert_eq!(perm["kind"], "mcp");
    assert_eq!(perm["kind_label"], "MCP tool · tracker");
    assert_eq!(perm["plain"], "Create a ticket in tracker");
    assert_eq!(perm["details"]["server"], "tracker");
    assert_eq!(perm["details"]["tool"], "create_ticket");
    assert_eq!(mark_names(&perm), ["shared_change"]);
    assert_eq!(perm["risk"]["level"], "normal");
    assert_eq!(
        perm["choices"][1]["rule"]["text"],
        "mcp__tracker__create_ticket"
    );
    assert_eq!(
        perm["choices"][1]["rule"]["plain"],
        "every call to create ticket (tracker)"
    );

    let (perm, _) = object_of("mcp-read-all-comments");
    assert_eq!(perm["plain"], "Read all comments in tracker");
    assert_eq!(mark_names(&perm), ["others_content"]);
    assert_eq!(perm["risk"]["marks"][0]["tone"], "danger");
    assert_eq!(perm["risk"]["level"], "high");
}

// Prevents: `rm -rf` reading like any other command, and a command that
// reaches the project folder itself being marked as outside it.
#[test]
fn a_destructive_command_is_marked() {
    let (perm, dialog) = object_of("bash-rm");
    assert_eq!(dialog.len(), 4, "{dialog:?}");
    assert_eq!(mark_names(&perm), ["destructive", "runs_command"]);
    assert_eq!(perm["risk"]["level"], "normal");
    assert_eq!(labels_of(&perm), [ALLOW_ONCE, ALWAYS_SESSION, DENY]);
    for command in [
        "rm -rf build",
        "git push --force origin main",
        "git reset --hard HEAD~3",
        "cd x && rm -f a.txt",
        "psql -c 'DROP TABLE users'",
    ] {
        assert!(destructive_command(command), "{command}");
    }
    for command in ["npm test", "git push origin main", "ls -rf", "grep -r rm ."] {
        assert!(!destructive_command(command), "{command}");
    }
}

// Prevents: a request with no suggestions offering an Always that Claude
// Code would not apply (P9).
#[test]
fn no_suggestions_no_always() {
    let req = Request {
        tool: "Bash".into(),
        input: json!({ "command": "make" }),
        ..Default::default()
    };
    let perm = object(&req, &place());
    assert_eq!(perm["always"], "none");
    assert_eq!(labels_of(&perm), [ALLOW_ONCE, DENY]);
    // Deny-behaviour and unknown suggestions are never echoed as an allow.
    let req = Request {
        suggestions: vec![
            json!({ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "deny", "destination": "localSettings" }),
            json!({ "type": "somethingNew", "destination": "session" }),
        ],
        ..req
    };
    assert_eq!(object(&req, &place())["always"], "none");
}

// Prevents: a huge input (a long file write) making the object too big for
// harness::ask::open (16 KiB), so the card never opens.
#[test]
fn the_object_fits_its_cap() {
    let req = Request {
        tool: "mcp__tracker__create_ticket".into(),
        input: json!({ "title": "x", "body": "y".repeat(40_000), "labels": (0..500).map(|i| format!("l{i}")).collect::<Vec<_>>() }),
        ..Default::default()
    };
    let perm = object(&req, &place());
    assert!(
        perm.to_string().len() <= MAX_BYTES,
        "{}",
        perm.to_string().len()
    );
    assert_eq!(perm["details"]["args"]["truncated"], true);
    let req = Request {
        tool: "Bash".into(),
        input: json!({ "command": "echo ".to_string() + &"z".repeat(9000) }),
        ..Default::default()
    };
    let perm = object(&req, &place());
    assert!(perm.to_string().len() <= MAX_BYTES);
    assert_eq!(perm["details"]["truncated"], true);
    assert_eq!(perm["details"]["bytes_total"], 9005);
}

// Prevents: the generic question older apps show disagreeing with the
// choices (the answer maps by label), or the card losing its security class.
#[test]
fn the_card_asks_one_question_with_the_choice_labels() {
    let (perm, _) = object_of("bash");
    let card = card(&perm);
    let options: Vec<&str> = card["questions"][0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["label"].as_str().unwrap())
        .collect();
    assert_eq!(options, labels_of(&perm));
    assert_eq!(card["questions"][0]["header"], "Permission");
    assert_eq!(
        card["questions"][0]["question"],
        "Claude Code asks: Run npm test in acme-web"
    );
    assert_eq!(card["about"]["class"], "security");
    assert_eq!(card["about"]["why"], "Bash: npm test");
    assert_eq!(card["permission"], perm);
}

fn answer(label: &str) -> Value {
    json!({ "answers": [{ "choice": label }] })
}

// Prevents: a choice landing as another one; a v1 card's "Allow" or a
// stale Always label after a restart denying; words alone allowing.
#[test]
fn answers_map_to_decisions() {
    let (perm, _) = object_of("bash");
    let request = card(&perm);
    assert_eq!(decide(&request, &answer(ALLOW_ONCE)), Decision::AllowOnce);
    assert_eq!(decide(&request, &answer(V1_ALLOW)), Decision::AllowOnce);
    match decide(&request, &answer(ALWAYS_PROJECT)) {
        Decision::Always {
            scope,
            updates,
            text,
            ..
        } => {
            assert_eq!(scope, "project");
            assert_eq!(updates[0]["destination"], "localSettings");
            assert_eq!(text, "Bash(npm test *)");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        decide(&request, &answer(DENY)),
        Decision::Deny { message: None }
    );
    assert_eq!(
        decide(
            &request,
            &json!({ "answers": [{ "choice": DENY, "other": "use pnpm" }] })
        ),
        Decision::Deny {
            message: Some("use pnpm".into())
        }
    );
    assert_eq!(
        decide(&request, &json!({ "answers": [{ "other": "not now" }] })),
        Decision::Deny {
            message: Some("not now".into())
        }
    );
    assert_eq!(
        decide(&request, &json!({ "dismissed": true })),
        Decision::Deny { message: None }
    );
    // An Always label this card does not offer allows once.
    let v1 = json!({ "questions": [] });
    assert_eq!(decide(&v1, &answer(ALWAYS_SESSION)), Decision::AllowOnce);
    assert_eq!(
        decide(&v1, &answer("Maybe")),
        Decision::Deny { message: None }
    );
}

// Prevents: the hook's answer drifting from what Claude Code 2.1.346 was
// seen to apply (contract §4): allow once with no updates, Always with its
// echoed entries, a deny that lets the model go on with the person's note,
// and an ended turn that interrupts.
#[test]
fn hook_outputs_match_the_contract() {
    let (perm, _) = object_of("bash");
    let request = card(&perm);
    let out = |d: &Decision| hook_output(d, &[]);
    assert_eq!(
        out(&Decision::AllowOnce),
        json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" } } })
    );
    assert_eq!(
        out(&decide(&request, &answer(ALWAYS_SESSION))),
        json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": {
            "behavior": "allow",
            "updatedPermissions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" }],
        } } })
    );
    assert_eq!(
        out(&Decision::Deny {
            message: Some("use pnpm".into())
        }),
        json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "deny", "message": "use pnpm", "interrupt": false } } })
    );
    assert_eq!(
        out(&Decision::Deny { message: None })["hookSpecificOutput"]["decision"]["message"],
        DENIED
    );
    assert_eq!(
        out(&Decision::Cancelled { stopped: true }),
        json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "deny", "message": STOPPED, "interrupt": true } } })
    );
    // A removed conversation rule rides on the next allow (D13).
    let undo = undo(&json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" })).unwrap();
    assert_eq!(
        hook_output(&Decision::AllowOnce, std::slice::from_ref(&undo)),
        json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": {
            "behavior": "allow",
            "updatedPermissions": [{ "type": "removeRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "session" }],
        } } })
    );
}

// Prevents: a rule matched or missed for its destination alone (the
// ledger's re-arm compares entries without it).
#[test]
fn canonical_ignores_the_destination_and_key_order() {
    let a = json!({ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }], "behavior": "allow", "destination": "localSettings" });
    let b: Value = serde_json::from_str(
        r#"{"destination":"session","behavior":"allow","rules":[{"ruleContent":"npm test *","toolName":"Bash"}],"type":"addRules"}"#,
    )
    .unwrap();
    assert_eq!(canonical(&a), canonical(&b));
    assert_ne!(
        canonical(&a),
        canonical(&with_destination(
            &json!({ "type": "setMode", "mode": "acceptEdits" }),
            "session"
        ))
    );
}

// Prevents: a folder the conversation was given (an added directory)
// still reading as outside the project.
#[test]
fn added_folders_are_inside() {
    let mut place = place();
    assert!(place.outside("/home/dev/acme/acme-api/src/retry.ts"));
    assert!(!place.outside("/home/dev/acme/acme-web/src/x.ts"));
    assert!(!place.outside("/home/dev/acme/acme-web"));
    assert!(place.outside("/home/dev/acme/acme-web-old/x"));
    place.dirs.push("/home/dev/acme/acme-api".into());
    assert!(!place.outside("/home/dev/acme/acme-api/src/retry.ts"));
}

// Prevents: a sub-agent's request not naming the sub-agent (contract §1.2).
#[test]
fn a_subagents_request_names_it() {
    let (hook, _) = fixture("bash");
    let mut req = Request::from_event(&hook, 7);
    req.subagent = Some(json!({ "session_id": "s_child", "name": "Fix the tests" }));
    let perm = object(&req, &place());
    assert_eq!(perm["subagent"]["name"], "Fix the tests");
    assert_eq!(perm["asked_ms"], 7);
    assert_eq!(perm["project"]["name"], "acme-web");
    assert_eq!(perm["host"], "devbox");
}
