//! The program as a command, and what `interface.json` says of it as a worker.
use std::process::Command;

fn lang(folder: &std::path::Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_lang"))
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(text).unwrap())
}

#[test]
fn a_new_worker_passes_its_check_and_a_wrong_one_says_how_to_fix_it() {
    let folder = std::env::temp_dir().join(format!("lang-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    assert!(lang(&folder, &["new", "hello"]).0);
    let (ok, said) = lang(&folder, &["check", "hello"]);
    assert!(ok, "{said}");
    std::fs::write(
        folder.join("hello/src/main.iii"),
        "export fn one(): Int { return \"1\" }\n",
    )
    .unwrap();
    let (ok, said) = lang(&folder, &["check", "hello"]);
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(
        !ok && said.contains("main.iii:1") && said.contains("Int"),
        "{said}"
    );
}

#[test]
fn every_function_has_its_effects_in_the_interface() {
    let text = include_str!("../interface.json");
    let interface: serde_json::Value = serde_json::from_str(text).unwrap();
    let source = include_str!("../src/main.rs");
    let listed = interface["functions"].as_array().unwrap();
    for f in listed {
        let id = f["id"].as_str().unwrap();
        // By its name, or as a line of the list that `give!` registers.
        let line = format!("{}: ", id.strip_prefix("lang::").unwrap());
        let there = source.contains(&format!("\"{id}\""))
            || source.lines().any(|l| l.trim_start().starts_with(&line));
        assert!(there, "{id} is not registered");
    }
    let registered = source.match_indices("\"lang::").map(|(at, _)| {
        let rest = &source[at + 1..];
        &rest[..rest.find('"').unwrap()]
    });
    for id in registered.filter(|id| *id != "lang::") {
        assert!(listed.iter().any(|f| f["id"] == id), "{id} has no effects");
    }
}
