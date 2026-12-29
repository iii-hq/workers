//! `browser::render-html` with a Chromium the settings pin (`render_chromium`):
//! it alone draws, for every caller, and whatever is wrong with it is a
//! refusal. No engine here: the renderer needs none.
#![cfg(target_os = "linux")]

#[path = "support/required.rs"]
mod required;

use std::path::{Path, PathBuf};

use browser::config::{RenderChromium, WorkerConfig};
use browser::functions::render_html::{Job, RenderHtmlInput};
use browser::html_render::{Rendered, Renderer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Chrome's own program: what stands on the `PATH` is often a script.
fn program() -> Option<PathBuf> {
    let found = browser::chromium::resolve_executable(&WorkerConfig::default());
    let beside = found.iter().flat_map(|found| {
        let path = found.path.canonicalize().unwrap_or(found.path.clone());
        [path.with_file_name("chrome"), path]
    });
    let installed = ["/opt/google/chrome/chrome", "/usr/lib/chromium/chromium"];
    let program = installed.map(PathBuf::from).into_iter().chain(beside);
    let mut programs = program.filter(|path| {
        std::fs::File::open(path).is_ok_and(|mut file| {
            let mut start = [0; 4];
            std::io::Read::read_exact(&mut file, &mut start).is_ok() && start == *b"\x7fELF"
        })
    });
    required::required(programs.next(), "a Chromium that is a program of its own")
}

fn sha256(path: &Path) -> String {
    let mut digest = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).unwrap(), &mut digest).unwrap();
    format!("{:x}", digest.finalize())
}

/// Settings whose tabs run in a browser that isn't there: whatever draws is
/// the pinned one.
fn pin(executable: &Path, sha256: &str) -> WorkerConfig {
    WorkerConfig {
        executable: "/nowhere/chromium".into(),
        render_chromium: Some(RenderChromium {
            executable: executable.display().to_string(),
            sha256: sha256.into(),
        }),
        ..WorkerConfig::default()
    }
}

async fn draw(renderer: &Renderer, config: &WorkerConfig, more: Value) -> Result<Rendered, String> {
    let mut all = json!({ "html": "<p>Hi", "width": 400, "height": 300, "measure": "1 + 1" });
    for (key, value) in more.as_object().expect("an object") {
        all[key] = value.clone();
    }
    let input: RenderHtmlInput = serde_json::from_value(all).expect("a valid shape");
    renderer.render(config, &Job::check(input).unwrap()).await
}

/// Those that draw and are asked for by nobody's `sandboxed`, too.
fn callers() -> [Value; 3] {
    [
        json!({}),
        json!({ "sandboxed": true }),
        json!({ "app": { "result": { "content": [] } } }),
    ]
}

fn refusal(drawn: Result<Rendered, String>) -> String {
    let error = drawn.err().expect("a refusal");
    assert!(error.starts_with("chromium_missing: "), "{error}");
    error
}

#[tokio::test]
async fn the_pinned_one_draws_for_every_caller_and_no_other_takes_its_place() {
    let Some(program) = program() else { return };
    let good = pin(&program, &sha256(&program));
    let wrong = pin(&program, &"0".repeat(64));
    let mut half = good.clone();
    half.render_chromium.as_mut().unwrap().sha256.clear();
    let gone = pin(&program.join("gone"), &"0".repeat(64));

    let renderer = Renderer::default();
    for caller in callers() {
        let drawn = draw(&renderer, &good, caller.clone()).await;
        let drawn = drawn.unwrap_or_else(|error| panic!("{caller}: {error}"));
        assert_eq!(drawn.measured, Some(json!(2)), "{caller}");
        // While that one waits for the next page.
        for (config, why) in [
            (&wrong, "isn't the one that is pinned"),
            (&half, "can't be used"),
            (&gone, "isn't installed"),
        ] {
            let said = refusal(draw(&renderer, config, caller.clone()).await);
            assert!(said.contains(why), "{caller}: {said}");
        }
    }
    renderer.close().await;
    // Cold.
    let renderer = Renderer::default();
    for config in [&wrong, &half, &gone] {
        refusal(draw(&renderer, config, json!({})).await);
    }
    renderer.close().await;
}

/// A folder with a copy of the program in it, and links to what lies beside it.
struct Copy(PathBuf);

impl Copy {
    fn of(program: &Path) -> Self {
        let folder = std::env::temp_dir().join(format!("browser-pin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        for beside in std::fs::read_dir(program.parent().unwrap()).unwrap() {
            let beside = beside.unwrap().path();
            let there = folder.join(beside.file_name().unwrap());
            match beside == program {
                true => drop(std::fs::copy(&beside, there).unwrap()),
                false => std::os::unix::fs::symlink(&beside, there).unwrap(),
            }
        }
        Self(folder)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn one_that_was_changed_or_replaced_by_a_script_draws_nothing_more() {
    let Some(original) = program() else { return };
    let copy = Copy::of(&original);
    let program = copy.0.join(original.file_name().unwrap());
    let good = pin(&program, &sha256(&program));
    let renderer = Renderer::default();
    // Where only the installed place has a sandbox, the copy draws nothing
    // from the start. It is refused for another reason afterwards.
    match draw(&renderer, &good, json!({})).await {
        Ok(drawn) => assert_eq!(drawn.measured, Some(json!(2))),
        Err(error) => assert!(error.starts_with("no_sandbox: "), "{error}"),
    }
    // One byte more, in a file of its own: the running one can't be written.
    let mut bytes = std::fs::read(&program).unwrap();
    bytes.push(0);
    std::fs::remove_file(&program).unwrap();
    std::fs::write(&program, &bytes).unwrap();
    let said = refusal(draw(&renderer, &good, json!({})).await);
    assert!(said.contains("isn't the one that is pinned"), "{said}");

    let script = format!(
        "#!/bin/sh\nexec '{}' --no-sandbox \"$@\"\n",
        original.display()
    );
    std::fs::write(&program, script).unwrap();
    let own = pin(&program, &sha256(&program));
    let said = refusal(draw(&renderer, &own, json!({})).await);
    assert!(said.contains("isn't a program"), "{said}");
    renderer.close().await;
}
