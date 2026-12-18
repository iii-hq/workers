//! Keeps `ui/src/__tests__/worker-codes.json` honest: the page's invariant test runs every code in it through
//! `plainMessage`, so a code the worker can send must be listed there.

use std::collections::BTreeSet;
use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(std::fs::read_to_string(&path).unwrap());
        }
    }
}

/// The code literal that follows `CloudError::new(` (after any whitespace), and the named constructors' codes.
fn codes_in(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (ctor, code) in [
        ("CloudError::invalid(", "INVALID_REQUEST"),
        ("CloudError::not_connected(", "NOT_CONNECTED"),
        ("CloudError::no_project(", "NO_PROJECT"),
    ] {
        if text.contains(ctor) {
            found.insert(code.to_string());
        }
    }
    // The code is the first literal after each constructor or helper that turns into an error code
    // (`code: "X".into()` of a record, `failed("X", ..)`, `refuse("X", ..)`, `gh_error("X", ..)`).
    // Unit tests at the end of a file are not the worker's own.
    let text = text.split("#[cfg(test)]").next().unwrap_or(text);
    for marker in [
        "CloudError::new(",
        "failed(",
        "fail(",
        " with(",
        "refuse(",
        "gh_error(",
        "code: ",
        ".code = ",
    ] {
        for part in text.split(marker).skip(1) {
            let rest = part.trim_start();
            if let Some(rest) = rest.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                let code = &rest[..end];
                if code.len() > 2 && code.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
                    found.insert(code.to_string());
                }
            }
        }
    }
    // Codes that reach the page without one of the markers before them (`tool::run(.., missing_code)`,
    // the arms that read a sign-in refusal, the cloud's own code the worker keeps).
    for code in ["TOOL_MISSING", "SIGN_IN_REQUIRED", "IDEMPOTENCY_KEY_REUSED"] {
        if text.contains(&format!("\"{code}\"")) {
            found.insert(code.to_string());
        }
    }
    found
}

#[test]
fn every_code_the_worker_sends_is_in_the_pages_list() {
    let mut files = vec![];
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let listed: BTreeSet<String> = {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src/__tests__/worker-codes.json");
        let list: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        list.iter()
            .map(|e| e["code"].as_str().unwrap().to_string())
            .collect()
    };
    let sent: BTreeSet<String> = files.iter().flat_map(|f| codes_in(f)).collect();
    let missing: Vec<_> = sent.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "add these codes, with a sample message, to ui/src/__tests__/worker-codes.json: {missing:?}"
    );
}
