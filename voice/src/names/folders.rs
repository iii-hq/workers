//! Match the harness's absolute, slash-separated folders lexically. Their
//! filesystem may be different from Voice's, or unavailable altogether.

use std::path::Path;

use serde_json::Value;

use super::sendable;

pub(crate) fn normalized(raw: &str) -> Option<String> {
    let path = raw.trim().strip_prefix('/')?;
    if path.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

fn included(folders: &Value, excluded: &[String]) -> bool {
    if excluded.is_empty() {
        return true;
    }
    let Some(folders) = folders
        .as_array()
        .filter(|list| (1..=20).contains(&list.len()))
    else {
        return false;
    };
    folders.iter().all(|folder| {
        let Some(path) = folder.as_str().and_then(normalized) else {
            return false;
        };
        !excluded
            .iter()
            .any(|base| Path::new(&path).starts_with(base))
    })
}

/// Apply the exclusions before the cap. An entirely excluded list is a
/// successful empty result, so it always replaces the previous names.
pub(super) fn projects_in(reply: &Value, excluded: &[String]) -> Option<Vec<String>> {
    let rows = reply["projects"].as_array()?;
    if !rows.is_empty() && !rows.iter().any(|row| row["name"].is_string()) {
        return None;
    }
    let names = rows
        .iter()
        .filter(|row| included(&row["folders"], excluded))
        .filter_map(|row| row["name"].as_str());
    Some(sendable(names))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn any_folder_can_keep_a_project_out() {
        let omitted = [normalized("/a/./c/../b//").unwrap(), "/m".into()];
        for folders in [
            json!(["/a/b"]),
            json!(["/a/b/c"]),
            json!(["/a/q/../b/./"]),
            json!(["/sky", "/m/cloud"]),
            json!(["/a/b", "/sky"]),
        ] {
            assert!(!included(&folders, &omitted));
        }
        assert!(included(&json!(["/a/bc", "/a/b/../c", "/a"]), &omitted));
        assert!(!included(&json!(["/a"]), &["/".into()]));
        assert_eq!(normalized("/../../a/").as_deref(), Some("/a"));
    }

    #[test]
    fn missing_or_unreadable_folders_count_only_with_exclusions() {
        for folders in [
            Value::Null,
            json!([]),
            json!("/a"),
            json!(["/a", null]),
            json!(["relative"]),
            json!(["/a\0b"]),
            json!(vec!["/a"; 21]),
        ] {
            assert!(!included(&folders, &["/b".into()]));
            assert!(included(&folders, &[]));
        }
        let projects = json!({"projects":[{"name":"Sky"}, {"name":"Cloud","folders":["/a"]}]});
        assert_eq!(projects_in(&projects, &["/a".into()]), Some(vec![]));
        assert_eq!(projects_in(&projects, &[]).unwrap(), ["Sky", "Cloud"]);
    }
}
