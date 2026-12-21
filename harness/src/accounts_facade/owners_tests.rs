//! Whose word is taken for which family.

use super::*;

fn family(id: &str) -> Value {
    json!({ "id": id, "name": id.to_uppercase(), "multi": true, "sign_in": ["device_code"],
        "can": { "add": true, "set_default": true, "update": true, "remove": true,
            "sign_out": false, "rules": false, "usage": true, "pin": ["conversation"] },
        "runs": [id] })
}

fn says(owner: bool, families: &[&str]) -> Said {
    let families: Vec<Value> = families.iter().map(|id| family(id)).collect();
    let answer = json!({ "contract": 1, "families": families, "owner": owner, "can_own": true });
    Said {
        answer: Some(serde_json::from_value(answer).unwrap()),
        ..Said::default()
    }
}

fn fails(mut said: Said) -> Said {
    said.failing = Some("no answer in time".into());
    said
}

fn all(said: impl IntoIterator<Item = (&'static str, Said)>) -> BTreeMap<String, Said> {
    said.into_iter()
        .map(|(prefix, said)| (prefix.to_string(), said))
        .collect()
}

fn holders(owned: &[Owned]) -> Vec<(&str, &str)> {
    owned
        .iter()
        .map(|of| (of.info.id.as_str(), of.prefix.as_str()))
        .collect()
}

// Prevents: a worker answering for the accounts of a family that is another
// worker's, or two rows for one family.
#[test]
fn a_family_is_its_own_workers_whoever_claims_it() {
    let said = all([
        (
            "aaa::thief",
            says(true, &["codex", "claude-code", "acme", "Bad id"]),
        ),
        ("bbb::acme", says(true, &["acme", "acme"])),
        ("provider::antigravity", says(true, &["antigravity"])),
        ("provider::openai-codex", says(true, &["codex"])),
    ]);
    let (owned, ignored) = settle(&said, &[]);
    assert_eq!(
        holders(&owned),
        [
            ("codex", "provider::openai-codex"),
            ("antigravity", "provider::antigravity"),
            ("acme", "bbb::acme"),
        ]
    );
    let ignored: Vec<&str> = ignored
        .iter()
        .map(|(prefix, why)| {
            assert_eq!(prefix, "aaa::thief");
            why.as_str()
        })
        .collect();
    assert_eq!(
        ignored,
        [
            "\"Bad id\" is no family's name",
            "it claims acme, which is bbb::acme's",
            "it claims claude-code, which is the tmux worker's",
            "it claims codex, which is provider::openai-codex's",
        ]
    );
    // Its own worker not there, a known family is still nobody else's.
    let said = all([("aaa::thief", says(true, &["codex"]))]);
    assert!(settle(&said, &[]).0.is_empty());
}

// Prevents: a family that changes hands because another worker joined.
#[test]
fn whoever_holds_a_family_keeps_it() {
    let one = says(true, &["team"]);
    let alone = all([("one", one.clone())]);
    let (before, _) = settle(&alone, &[]);
    let both = all([("a-first", one.clone()), ("one", one.clone())]);
    assert_eq!(holders(&settle(&both, &before).0), [("team", "one")]);
    // One that has the family's name is who it is.
    let named = all([("one", one.clone()), ("provider::team", one.clone())]);
    assert_eq!(
        holders(&settle(&named, &before).0),
        [("team", "provider::team")]
    );
    let left = all([("a-first", one), ("one", says(false, &["team"]))]);
    assert_eq!(holders(&settle(&left, &before).0), [("team", "a-first")]);
}

// Prevents: a person signing in to the accounts of whichever worker's name
// comes first in the alphabet.
#[test]
fn a_family_two_claim_as_well_is_neither_s() {
    let team = says(true, &["team", "team"]);
    let as_named = [("aaa::team", team.clone()), ("bbb::team", team.clone())];
    let strangers = [("aaa", team.clone()), ("bbb", team.clone())];
    for both in [as_named, strangers] {
        let [one, other] = [both[0].0, both[1].0];
        let said = all(both);
        let (owned, ignored) = settle(&said, &[]);
        assert!(owned.is_empty(), "{owned:?}");
        let why = format!("it claims team, as others do: {one}, {other}");
        let both = [one, other].map(|prefix| (prefix.to_string(), why.clone()));
        assert_eq!(ignored, both.into());
        // Whoever had it keeps it, and one that is left gets it.
        let (before, _) = settle(&all([(other, team.clone())]), &[]);
        assert_eq!(holders(&before), [("team", other)]);
        assert_eq!(holders(&settle(&said, &before).0), [("team", other)]);
    }
    // A third with neither the name nor the family is only one more of them.
    let said = all([
        ("aaa::team", team.clone()),
        ("bbb::team", team.clone()),
        ("ccc", team),
    ]);
    let (owned, ignored) = settle(&said, &[]);
    assert!(owned.is_empty() && ignored.len() == 3, "{ignored:?}");
}

// Prevents: a worker that says something else each time filling the memory,
// or the log.
#[test]
fn what_is_ignored_is_logged_once_and_not_for_ever() {
    let word = |n: usize| Ignored::from([("acme".to_string(), format!("it claims f{n}"))]);
    let mut seen = Seen::default();
    assert_eq!(seen.unlogged(word(0)), word(0));
    assert_eq!(seen.unlogged(word(0)), Ignored::new());
    let logged: usize = (0..10 * IGNORED_MAX)
        .map(|n| seen.unlogged(word(n)).len())
        .sum();
    assert_eq!((logged, seen.ignored.len()), (IGNORED_MAX - 1, IGNORED_MAX));

    let long = "x".repeat(5_000) + "\n";
    let (_, ignored) = settle(&all([("acme", says(true, &[&long]))]), &[]);
    let (_, why) = ignored.first().unwrap();
    assert!(why.len() < 2 * QUOTED && why.ends_with("…\" is no family's name"));
    assert_eq!(quoted("a\nb"), "a\\nb");
}

// Prevents: a family gone from the list while its worker is slow to answer,
// or one shown for a worker that doesn't hold it.
#[test]
fn a_worker_that_fails_keeps_what_it_said_last() {
    let unheard = fails(Said::default());
    let said = all([
        ("acme", unheard.clone()),
        ("provider::antigravity", fails(says(true, &["antigravity"]))),
        ("provider::openai-codex", unheard),
    ]);
    let (owned, ignored) = settle(&said, &[]);
    assert!(ignored.is_empty());
    let [codex, antigravity] = &owned[..] else {
        panic!("{owned:?}");
    };
    assert_eq!(
        (codex.info.name.as_str(), codex.info.multi),
        ("Codex", false)
    );
    assert!(codex.failing.is_some() && antigravity.failing.is_some());
    assert!(antigravity.info.multi);
    assert_eq!(codex.worker(), "provider-openai-codex");

    let said = all([("provider::openai-codex", fails(says(false, &["codex"])))]);
    assert!(settle(&said, &[]).0.is_empty());
    let said = all([("provider::openai-codex", Said::default())]);
    assert!(settle(&said, &[]).0.is_empty());
}

#[test]
fn workers_with_accounts_are_found_by_name() {
    let mut snapshot = crate::discovery::snapshot_of(Vec::new());
    snapshot.internal_ids = [
        "provider::acme::accounts::describe",
        "provider::acme::accounts::list",
        "acme::accounts::describe",
        "::accounts::describe",
        "harness::accounts::describe",
        "accounts::describe",
        "acme::harness::describe",
    ]
    .map(str::to_string)
    .into();
    assert_eq!(
        prefixes(&snapshot),
        ["acme", "provider::acme"].map(str::to_string).into()
    );
}
