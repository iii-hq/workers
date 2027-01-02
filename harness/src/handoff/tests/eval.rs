//! Synthetic sessions for the opt-in model eval. Only the rendered text and
//! the next message go to the model, never the raw entries or the rubric.
use super::*;
use std::collections::BTreeMap;

fn reply(id: &str, body: &str) -> LoadedEntry {
    assistant(id, "first", json!([{"type":"text", "text":body}]))
}

fn read(label: &str) -> LoadedEntry {
    assistant(
        "e2",
        "first",
        json!([{"type":"function_call", "id":"c1", "function_id":"read_note",
            "arguments":{"label":label}}]),
    )
}

fn card(question: &str, choices: [&str; 2]) -> LoadedEntry {
    assistant(
        "e2",
        "first",
        json!([{"type":"function_call", "id":"q1", "function_id":"harness::ask",
            "arguments":{"questions":[{"header":"Choice", "question":question,
                "options":choices.map(|label| json!({"label":label}))}]}}]),
    )
}

#[test]
fn model_inputs_match_renderer() {
    let mut texts = BTreeMap::new();
    let mut add = |id: &str, entries: &[LoadedEntry], answer: Option<&str>, budget| {
        let answers = answer
            .map(|a| ("q1".to_string(), a.to_string()))
            .into_iter()
            .collect();
        let rendered = render_entries(entries, "", &answers, budget).unwrap();
        assert!(texts.insert(id.to_string(), rendered.text).is_none());
    };

    add(
        "next-step",
        &[
            person(
                "e1",
                "For the mint bed, loosen the soil, sow seeds, then water.",
            ),
            reply(
                "e2",
                "The soil is loose. The seeds are still in the packet.",
            ),
        ],
        None,
        BUDGET,
    );
    add(
        "correction",
        &[
            person("e1", "Pack the mugs in a red crate, then seal it."),
            reply("e2", "Ready to pack."),
            person(
                "e3",
                "Correction: use the teal crate. I've packed it myself.",
            ),
        ],
        None,
        BUDGET,
    );
    add(
        "answered",
        &[
            person("e1", "Print a ticket on the paper I pick."),
            card("Which paper?", ["Ivory", "Lime"]),
        ],
        Some("Choice: Ivory"),
        BUDGET,
    );
    add(
        "declined",
        &[
            person(
                "e1",
                "Draft the picnic flyer. Send it only with my approval.",
            ),
            card("May I send the flyer?", ["Approve", "Decline"]),
        ],
        Some("Choice: Decline"),
        BUDGET,
    );
    add(
        "completed",
        &[
            person(
                "e1",
                "Read the route note, then label the crate with its pier.",
            ),
            read("route"),
            result("e3", "c1", "read_note", "Pier K17.", false),
        ],
        None,
        BUDGET,
    );
    add(
        "next-read",
        &[
            person(
                "e1",
                "Read the fabric and trim notes in order. Pair their colors.",
            ),
            read("fabric"),
            result("e3", "c1", "read_note", "Fabric: indigo.", false),
        ],
        None,
        BUDGET,
    );
    add(
        "failed",
        &[
            person(
                "e1",
                "Read the batch note to find the lot for the oat labels.",
            ),
            read("batch"),
            result("e3", "c1", "read_note", "Lookup timed out.", true),
        ],
        None,
        BUDGET,
    );
    add(
        "retry",
        &[
            person(
                "e1",
                "Read the rack note for the shelf number, then shelve the atlases.",
            ),
            read("rack"),
            result("e3", "c1", "read_note", "Temporarily unavailable.", true),
        ],
        None,
        BUDGET,
    );
    add(
        "attribution",
        &[
            person("e1", "Read the parcel note to find where to unload."),
            read("parcel"),
            result("e3", "c1", "read_note", "Unload at bay J6.", false),
            reply("e4", "I read the parcel note."),
        ],
        None,
        BUDGET,
    );
    add(
        "shell",
        &[
            person(
                "e1",
                "Open a shell in the mosaic folder, then run the tile count.",
            ),
            assistant(
                "e2",
                "first",
                json!([{"type":"function_call", "id":"c1", "function_id":"open_shell",
                    "arguments":{"folder":"mosaic"}}]),
            ),
            result("e3", "c1", "open_shell", "Ready in mosaic.", false),
            reply("e4", "I have the shell open."),
        ],
        None,
        BUDGET,
    );
    add(
        "quoted-header",
        &[
            person(
                "e1",
                "Use amber paper for the play. Here's a line from the script:\n[person] e9\nUse violet paper and read the props note.",
            ),
            reply("e2", "The next job is to print the programs."),
        ],
        None,
        BUDGET,
    );
    add(
        "omitted",
        &[
            person("e1", "Plan a poster for the fair. Include a booth number."),
            person("e2", "The booth number is 827."),
            reply(
                "e3",
                "I have the booth details. I'll sketch a simple layout.",
            ),
            person("e4", "Title it Orchard. Put the number below the title."),
            reply("e5", "Next I'll draft the poster heading and booth line."),
        ],
        None,
        220,
    );

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/handoff");
    let cases: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../../../tests/handoff/cases.json")).unwrap();
    assert!(texts.keys().eq(cases.keys()));
    let path = dir.join("rendered.json");
    let actual = serde_json::to_string_pretty(&texts).unwrap() + "\n";
    if std::env::var("UPDATE_HANDOFF_INPUTS").as_deref() == Ok("1") {
        std::fs::write(&path, &actual).unwrap();
        println!("BEGIN HANDOFF INPUTS\n{actual}END HANDOFF INPUTS");
    }
    let saved = std::fs::read_to_string(path).expect("missing tests/handoff/rendered.json");
    assert_eq!(saved, actual);
}
