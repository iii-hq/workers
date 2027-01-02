use super::*;

#[test]
fn all_selection_returns_the_checked_in_fixtures() {
    let fixtures = scenario_fixtures("all").unwrap();
    let ids = fixtures
        .iter()
        .map(|fixture| fixture.scenario.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        ids,
        std::collections::BTreeSet::from([
            "INT-001",
            "INT-002",
            "INT-003",
            "INT-005",
            "INT-006",
            "INT-010",
            "INT-011",
            "INT-012",
            "INT-013",
            "INT-014",
            "INT-015",
            "INT-016",
            "INT-017",
            "INT-018",
            "INT-019",
            "INT-020",
            "INT-021",
            "INT-022",
            "INT-023",
            "INT-024",
            "INT-025",
            "INT-026",
            "INT-027",
            "INT-028",
            "INT-029",
            "INT-030",
            "INT-031",
            "INT-032",
            "INT-033",
            "INT-034",
            "INT-035",
            "INT-036",
            "INT-037",
            "INT-038",
            "INT-039",
            "INT-040",
            "INT-041",
            "INT-042",
            "INT-043",
            "INT-044",
            "INT-046",
            "INT-047",
            "INT-048",
            "INT-049",
            "INT-050",
            "INT-051",
            "INT-052",
            "INT-053",
            "INT-054",
            "INT-055",
            "INT-056",
            "INT-057",
            "INT-058",
            "INT-059",
            "INT-060",
            "INT-061",
            "INT-062",
            "INT-066",
            "INT-068",
            "INT-069",
            "INT-075",
            "INT-079",
            "INT-080",
            "INT-081",
            "INT-099",
            "INT-101",
            "INT-106",
            "UI-001",
            "UI-002",
            "UI-003",
            "UI-004",
            "UI-005",
            "UI-007",
            "UI-008",
            "UI-009",
            "UI-SEC-001"
        ])
    );
    assert_eq!(
        fixtures
            .iter()
            .filter(|fixture| fixture.driver == crate::scenarios::ScenarioDriver::Direct)
            .count(),
        67
    );
}

#[test]
fn explicit_selection_accepts_slug_or_id() {
    assert_eq!(
        scenario_fixtures("streamed-text").unwrap()[0].scenario.id,
        "INT-001"
    );
    assert_eq!(
        scenario_fixtures("INT-002").unwrap()[0].slug,
        "exactly-once-function"
    );
    assert!(scenario_fixtures("missing").is_err());
}

#[test]
fn duplicate_identities_are_rejected() {
    let mut fixtures = crate::scenarios::all();
    fixtures[1].scenario.id = fixtures[0].scenario.id.clone();
    let error = super::discovery::select_fixtures(fixtures, "all").unwrap_err();
    assert!(format!("{error:#}").contains("duplicate scenario id"));

    let mut fixtures = crate::scenarios::all();
    fixtures[1].slug = fixtures[0].slug.clone();
    let error = super::discovery::select_fixtures(fixtures, "all").unwrap_err();
    assert!(format!("{error:#}").contains("duplicate scenario slug"));
}

#[test]
fn malformed_terminal_sequence_is_rejected() {
    let mut fixture = crate::scenarios::all().remove(0);
    fixture.script.generations[0].frames.pop();
    let error = fixture.validate().unwrap_err();
    assert!(format!("{error:#}").contains("terminal frame"));
}
