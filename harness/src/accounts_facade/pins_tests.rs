//! `resolve`'s folder rule (contract §4.3).

use serde_json::json;

use super::*;

fn project(id: &str, folders: &[&str], created_at_ms: i64) -> Project {
    serde_json::from_value(json!({
        "id": id, "name": id, "color": "blue", "folders": folders,
        "account": { "mode": "global" },
        "created_at_ms": created_at_ms, "updated_at_ms": created_at_ms,
    }))
    .unwrap()
}

// Prevents: a window on the account of the wrong project.
#[test]
fn a_folder_belongs_to_its_deepest_then_oldest_project() {
    let projects = [
        project("late", &["/srv/acme"], 30),
        project("acme", &["/srv/other", "/srv/acme"], 10),
        project("api", &["/srv/acme/api"], 20),
    ];
    let of = |folder: &str| project_of(folder, &projects).map(|project| project.id.as_str());
    assert_eq!(of("/srv/acme/api"), Some("api"), "equal");
    assert_eq!(of("/srv/acme/api/src"), Some("api"), "inside, the deepest");
    assert_eq!(of("/srv/acme"), Some("acme"), "a tie: the oldest");
    assert_eq!(of("/srv/acme/web"), Some("acme"), "inside, a tie");
    assert_eq!(of("/srv/acme/apixyz"), Some("acme"), "by whole components");
    assert_eq!(of("/srv"), None, "outside");
}
