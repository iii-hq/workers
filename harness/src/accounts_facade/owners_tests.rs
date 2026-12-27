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
    said.failing = Some(Failing::Unheard);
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

// Prevents: a person's accounts gone from the list because their worker was
// updated before the harness; or a family taken from the worker that serves
// it by one that nobody can read.
#[test]
fn a_worker_of_another_contract_keeps_its_families_listed() {
    let speaks = |contract| Said {
        failing: Some(Failing::Foreign(contract)),
        ..Said::default()
    };
    let shown = |owned: &[Owned]| -> Vec<(String, String, bool)> {
        let one = |of: &Owned| {
            assert_eq!(
                of.failing.is_some(),
                of.failing == Some(Failing::Foreign(Some(2)))
            );
            (of.info.id.clone(), of.prefix.clone(), of.failing.is_some())
        };
        owned.iter().map(one).collect()
    };
    let is = |id: &str, prefix: &str, failing| (id.to_string(), prefix.to_string(), failing);

    // It held one that hasn't its name, and has it still, as it said it.
    let (before, _) = settle(&all([("one", says(true, &["team"]))]), &[]);
    let later = all([("one", speaks(Some(2))), ("two", says(true, &["team"]))]);
    let (owned, ignored) = settle(&later, &before);
    assert_eq!(shown(&owned), [is("team", "one", true)]);
    assert!(owned[0].info.multi);
    assert_eq!(ignored.len(), 1, "{ignored:?}");
    assert_eq!(settle(&later, &owned).0, owned);

    // Never heard before: the one it has the name of.
    let named = all([("provider::acme", speaks(Some(2)))]);
    let (owned, ignored) = settle(&named, &[]);
    assert_eq!(shown(&owned), [is("acme", "provider::acme", true)]);
    assert!(ignored.is_empty());
    // Only while nobody says that it holds that one, now or later.
    let served = all([
        ("one", says(true, &["acme"])),
        ("provider::acme", speaks(Some(2))),
    ]);
    for before in [&[][..], &owned[..]] {
        let (owned, ignored) = settle(&served, before);
        assert_eq!(shown(&owned), [is("acme", "one", false)]);
        assert!(ignored.is_empty(), "{ignored:?}");
    }
    // Two of that name are neither, no name is another's, and a worker whose
    // answer has no contract has accounts of another kind.
    let nobody = all([
        ("aaa::acme", speaks(Some(2))),
        ("bank", speaks(None)),
        ("bbb::acme", speaks(Some(2))),
        ("ccc::claude-code", speaks(Some(2))),
        ("ccc::codex", speaks(Some(2))),
        ("ddd::Bad id", speaks(Some(2))),
    ]);
    assert_eq!(settle(&nobody, &[]).0, []);
    // The known ones are listed whatever they answer.
    let known = all([("provider::antigravity", speaks(None))]);
    let (owned, _) = settle(&known, &[]);
    assert_eq!(holders(&owned), [("antigravity", "provider::antigravity")]);
    assert_eq!(owned[0].info.name, "Antigravity");
}

// Prevents: what a worker answered (an e-mail, a link) in the log, quoted by
// serde.
#[test]
fn a_describe_that_cannot_be_read_tells_its_field_only() {
    let with = |path: &str, value: Value| {
        let mut answer = json!({ "contract": 1, "families": [family("acme"), family("team")],
            "owner": true, "can_own": true });
        *answer.pointer_mut(path).unwrap() = value;
        assert!(DescribeResponse::deserialize(&answer).is_err(), "{path}");
        misread(&answer)
    };
    let secret = || json!("sam@acme.test");
    for (path, field) in [
        ("/families", "families"),
        ("/owner", "owner"),
        ("/can_own", "can_own"),
        ("/families/0/multi", "families[0].multi"),
        ("/families/1/sign_in", "families[1].sign_in"),
        ("/families/1/sign_in/0", "families[1].sign_in"),
        ("/families/1/can", "families[1].can"),
        ("/families/1/can/pin", "families[1].can"),
        ("/families/0/runs", "families[0].runs"),
    ] {
        assert_eq!(with(path, secret()), field);
    }
    for (path, field) in [
        ("/families/1/id", "families[1].id"),
        ("/families/1/name", "families[1].name"),
        ("/families/1", "families[1].id"),
    ] {
        assert_eq!(with(path, json!([])), field);
    }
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
