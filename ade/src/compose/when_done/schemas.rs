use super::*;

// Prevents changing the Workers page's wire contract without a visible diff.
#[test]
fn schemas_match_goldens() {
    fn keep<I: JsonSchema, O: JsonSchema>(name: &str) {
        let id = format!("ade::compose::when-done::{name}");
        let schema = json!({
            "function_id":id,
            "request_schema":schemars::schema_for!(I),
            "response_schema":schemars::schema_for!(O),
        });
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/schemas")
            .join(format!("{}.json", id.replace("::", ".")));
        let text = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        if std::env::var_os("UPDATE_GOLDENS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    }
    keep::<Request, Status>("start");
    keep::<Empty, Current>("get");
    keep::<Control, Current>("now");
    keep::<Control, Current>("cancel");
    keep::<Empty, Empty>("on-changed");
    keep::<Empty, Empty>("recheck");
}
