//! Runs the shared cases (`fixtures/sentences.json`) from the reader's side.
//! The console runs them from the writer's (`lib/attachments/marks.test.ts`).

use iii_attachment_names::{Names, Reader};
use serde_json::Value;

#[test]
fn what_the_console_writes_is_read_as_the_files_names() {
    let fixtures: Value = serde_json::from_str(include_str!("../fixtures/sentences.json")).unwrap();
    let cases = fixtures["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let mut names = Names::new(Reader::Agent);
        for file in case["files"].as_array().unwrap() {
            names.add(file["id"].as_str(), file["name"].as_str().unwrap());
        }
        let read = names.in_text(case["sent"].as_str().unwrap());
        assert_eq!(read, case["read"].as_str().unwrap(), "{}", case["name"]);
    }
}
