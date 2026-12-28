//! The worker's side of `tests/fixtures/protected-paths.json`. The IDE's page reads
//! the same globs with a matcher of its own (`ui/src/page/protected-paths.ts`)
//! and runs the same cases, so the two can't drift apart unseen.

use ide::code::config::CoderConfig;
use ide::code::path::PathResolver;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    glob: String,
    path: String,
    protected: bool,
}

#[test]
fn a_glob_protects_what_the_shared_cases_say() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("fixtures/protected-paths.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    for Case {
        glob,
        path,
        protected,
    } in cases
    {
        let resolver = PathResolver::new(&CoderConfig {
            base_paths: vec![base.clone()],
            non_accessible_globs: vec![glob.clone()],
            ..CoderConfig::default()
        })
        .unwrap();
        assert_eq!(
            resolver.is_non_accessible(&base.join(&path)),
            protected,
            "{glob} {path}"
        );
    }
}
