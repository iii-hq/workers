//! `iiic serve`: the compiler as a worker of the mesh, so that the ADE, an agent and any other worker ask it the same
//! way. Every other command is the one of the command line.
use iii_sdk::{
    CallRequest, Error, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use iiic::ide::{self, Offer, Place, Problem, Symbol, Work};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct Lang {
    iii: IIIClient,
    root: PathBuf,
    /* what the folder of a worker may lie in: the project, and the other working trees of its repository */
    places: Vec<PathBuf>,
    live: Mutex<BTreeMap<String, (Value, Value)>>,
    old: AtomicBool,
    asking: tokio::sync::Mutex<()>,
}
type L = Arc<Lang>;
fn fail(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        details: None,
        stacktrace: None,
    }
}

/// Files that are open somewhere and not saved yet.
type Open = BTreeMap<String, String>;
#[derive(Deserialize, JsonSchema)]
struct Folder {
    /// The folder of the worker, with its `iii.worker.yaml`. Relative to where this worker was started.
    folder: String,
    /// The text of files that are not saved yet, by their path in the folder, such as `src/main.iii`.
    #[serde(default)]
    open: Open,
}
#[derive(Deserialize, JsonSchema)]
struct At {
    /// The folder of the worker.
    folder: String,
    #[serde(default)]
    open: Open,
    /// The file, as its path in the folder: `src/main.iii`.
    file: String,
    /// The first line is 1.
    line: u32,
    /// The first column is 1, counted in UTF-16 units, as editors do.
    column: u32,
}
#[derive(Deserialize, JsonSchema)]
struct Rename {
    folder: String,
    #[serde(default)]
    open: Open,
    file: String,
    line: u32,
    column: u32,
    /// What it is called from now on.
    name: String,
    /// Writes the files. Without it, only their new text is in the answer.
    #[serde(default)]
    write: bool,
}
#[derive(Deserialize, JsonSchema)]
struct Format {
    /// The text of one file. Or:
    #[serde(default)]
    text: Option<String>,
    /// a folder whose files are written again.
    #[serde(default)]
    folder: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct Test {
    folder: String,
    /// Only the test with this name.
    #[serde(default)]
    name: Option<String>,
    /// How many orders of the messages between the workers it tries.
    #[serde(default)]
    orders: Option<u32>,
    /// Also says which lines of the worker no test ran.
    #[serde(default)]
    cover: bool,
}
#[derive(Deserialize, JsonSchema)]
struct New {
    folder: String,
    /// What the worker is called on the mesh. Without it: the name of the folder.
    #[serde(default)]
    name: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct Build {
    folder: String,
    /// A build for development takes milliseconds, and one for production is as fast as it gets when it runs.
    #[serde(default)]
    production: bool,
}
#[derive(Deserialize, JsonSchema)]
struct Learn {
    /// What to read about: `start`, or a name such as `String` or `observers`. Without it: the list.
    #[serde(default)]
    topic: Option<String>,
}
#[derive(Serialize, JsonSchema)]
struct Checked {
    /// Nothing is wrong.
    ok: bool,
    problems: Vec<Value>,
    /// What the worker gives to the mesh, and what each function of it touches. Empty when something is wrong.
    functions: Vec<Touched>,
}
#[derive(Serialize, JsonSchema)]
struct Linted {
    /// It compiles, and nothing was found.
    ok: bool,
    /// Why it does not compile. Nothing else is looked for then.
    problems: Vec<Value>,
    /// What is most likely not meant, each with its place, its fix, and the name of its rule at the end of the message.
    found: Vec<Value>,
}
#[derive(Serialize, JsonSchema)]
struct Touched {
    id: String,
    description: String,
    touches: Vec<String>,
    grade: String,
}
#[derive(Deserialize, JsonSchema)]
struct Plan {
    /// The folder of the worker, in the project.
    folder: String,
    /// Whether its process is held to what it says it touches, by the system it runs on. Without it: as the mesh asks, which is no on an open mesh and yes on a strict one.
    contained: Option<bool>,
}
#[derive(Serialize, JsonSchema)]
struct Planned {
    worker: String,
    /// It is right, its tests pass, it is built, and `call` starts it.
    ready: bool,
    problems: Vec<Value>,
    build: Option<Ran>,
    tests: Option<Ran>,
    /// The answer of `engine::fx::needs`: what it will touch, in words, and the least that it has to be allowed.
    needs: Value,
    /// The function to call, and with what, to have it run. Nothing ran yet.
    call: Option<Value>,
    /// What to do now.
    next: String,
}
#[derive(Serialize, JsonSchema)]
struct Ran {
    ok: bool,
    output: String,
}

/// Agents work in git worktrees of the project, which come and go.
fn trees(places: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    places
        .iter()
        .flat_map(|g| {
            std::fs::read_dir(g.join("worktrees"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .chain([g.clone()])
        })
        .filter_map(|g| {
            // `gitdir` is the `.git` file of that tree. The main tree is beside its `.git`.
            let at = std::fs::read_to_string(g.join("gitdir"))
                .map_or_else(|_| g.clone(), |t| PathBuf::from(t.trim()));
            at.parent()?.canonicalize().ok()
        })
}
/// The `.git` folder that the project shares with its other working trees.
fn shared_git(root: &Path) -> Option<PathBuf> {
    let git = root
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|g| g.exists())?;
    if git.is_dir() {
        return Some(git);
    }
    let own = PathBuf::from(
        std::fs::read_to_string(&git)
            .ok()?
            .trim()
            .strip_prefix("gitdir:")?
            .trim(),
    );
    Some(own.parent()?.parent()?.to_path_buf())
}
impl Lang {
    /// A folder of the project, and nothing outside of it.
    fn folder(&self, f: &str) -> Result<PathBuf, Error> {
        let p = if Path::new(f).is_absolute() {
            PathBuf::from(f)
        } else {
            self.root.join(f)
        };
        if p.components().any(|c| c == Component::ParentDir) {
            return Err(fail("folder_outside", format!("`{f}` leaves the project")));
        }
        let mut real = p.as_path();
        while !real.exists() {
            real = real
                .parent()
                .ok_or_else(|| fail("folder_outside", "there is no such folder"))?
        }
        let real = real
            .canonicalize()
            .map_err(|e| fail("folder", e.to_string()))?;
        if !real.starts_with(&self.root) && !trees(&self.places).any(|t| real.starts_with(t)) {
            return Err(fail(
                "folder_outside",
                format!("`{f}` is not in {}", self.root.display()),
            ));
        }
        Ok(p)
    }
    fn work(&self, folder: &str, open: &Open) -> Result<Work, Error> {
        if let Some(f) = open
            .keys()
            .find(|f| !f.starts_with("src/") || !f.ends_with(".iii") || f.contains(".."))
        {
            return Err(fail(
                "file",
                format!("`{f}` is not a file of a worker, such as `src/main.iii`"),
            ));
        }
        Work::read(&self.folder(folder)?, open).map_err(|m| fail("folder", m))
    }
    /// What runs now. It is asked again only after a function came, went or changed.
    async fn live(&self) -> Vec<Value> {
        let _one = self.asking.lock().await;
        if self.old.swap(false, Ordering::SeqCst) && self.ask().await.is_err() {
            self.old.store(true, Ordering::SeqCst)
        }
        self.live
            .lock()
            .unwrap()
            .values()
            .map(|v| v.1.clone())
            .collect()
    }
    async fn ask(&self) -> Result<(), Error> {
        let all = self
            .iii
            .call(CallRequest::new(
                "engine::functions::list",
                json!({"include_internal": true}),
            ))
            .await?;
        let rows: BTreeMap<String, Value> = all["functions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| Some((f["function_id"].as_str()?.to_string(), f.clone())))
            .collect();
        let want: Vec<String> = {
            let mut live = self.live.lock().unwrap();
            live.retain(|k, v| rows.get(k) == Some(&v.0));
            rows.keys()
                .filter(|k| !live.contains_key(*k))
                .cloned()
                .collect()
        };
        for some in want.chunks(32) {
            let r = self
                .iii
                .call(CallRequest::new(
                    "engine::functions::info",
                    json!({"function_ids": some}),
                ))
                .await?;
            let mut live = self.live.lock().unwrap();
            for f in r["functions"].as_array().into_iter().flatten() {
                let Some(id) = f["function_id"].as_str() else {
                    continue;
                };
                live.insert(id.into(), (rows[id].clone(), iiic::live::entry(f)));
            }
        }
        Ok(())
    }
    async fn run(&self, args: Vec<String>, seconds: u64) -> Result<Ran, Error> {
        // On Linux this is the program that runs, also when its file was replaced in the meantime.
        let exe = if cfg!(target_os = "linux") {
            "/proc/self/exe".into()
        } else {
            std::env::current_exe().map_err(|e| fail("run", e.to_string()))?
        };
        let o = tokio::process::Command::new(exe)
            .args(args)
            .current_dir(&self.root)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let o = tokio::time::timeout(std::time::Duration::from_secs(seconds), o)
            .await
            .map_err(|_| fail("timeout", format!("it took longer than {seconds} s")))?
            .map_err(|e| fail("run", e.to_string()))?;
        let output = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        Ok(Ran {
            ok: o.status.success(),
            output: output.trim().into(),
        })
    }
}
fn value<T: Serialize>(v: T) -> Value {
    serde_json::to_value(v).unwrap()
}

async fn check(l: L, a: Folder) -> Result<Checked, Error> {
    let (w, live) = (l.work(&a.folder, &a.open)?, l.live().await);
    let s = w.look(&live);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Ok(Checked {
        ok: s.problems.is_empty(),
        problems: s.problems.iter().map(value::<&Problem>).collect(),
        functions: s
            .functions
            .iter()
            .map(|f| Touched {
                id: text(&f["id"]),
                description: text(&f["description"]),
                touches: ide::touches(f["effects"].as_array().map_or(&[], |v| v)),
                grade: text(&f["grade"]),
            })
            .collect(),
    })
}
async fn lint(l: L, a: Folder) -> Result<Linted, Error> {
    let (w, live) = (l.work(&a.folder, &a.open)?, l.live().await);
    let problems = w.look(&live).problems;
    let found = if problems.is_empty() {
        w.lint(&live)
    } else {
        vec![]
    };
    Ok(Linted {
        ok: problems.is_empty() && found.is_empty(),
        problems: problems.iter().map(value::<&Problem>).collect(),
        found: found.iter().map(value::<&Problem>).collect(),
    })
}
async fn complete(l: L, a: At) -> Result<Value, Error> {
    let (w, live) = (l.work(&a.folder, &a.open)?, l.live().await);
    Ok(
        json!({"items": w.complete(&live, &a.file, a.line, a.column).iter().map(value::<&Offer>).collect::<Vec<_>>()}),
    )
}
async fn hover(l: L, a: At) -> Result<Value, Error> {
    let (w, live) = (l.work(&a.folder, &a.open)?, l.live().await);
    let s = w.look(&live);
    Ok(w.hover(&s, &a.file, a.line, a.column).map_or(Value::Null, |(o, p)| json!({"label": o.label, "kind": o.kind, "detail": o.detail, "doc": o.doc, "place": value::<Place>(p)})))
}
async fn definition(l: L, a: At) -> Result<Value, Error> {
    Ok(l.work(&a.folder, &a.open)?
        .definition(&a.file, a.line, a.column)
        .map_or(Value::Null, value))
}
async fn references(l: L, a: At) -> Result<Value, Error> {
    Ok(
        json!({"places": l.work(&a.folder, &a.open)?.places(&a.file, a.line, a.column).into_iter().map(value).collect::<Vec<_>>()}),
    )
}
async fn symbols(l: L, a: Folder) -> Result<Value, Error> {
    Ok(
        json!({"symbols": l.work(&a.folder, &a.open)?.symbols().into_iter().map(value::<Symbol>).collect::<Vec<_>>()}),
    )
}
async fn rename(l: L, a: Rename) -> Result<Value, Error> {
    let (w, live) = (l.work(&a.folder, &a.open)?, l.live().await);
    let files = w
        .rename(&live, &a.file, a.line, a.column, &a.name)
        .map_err(|m| fail("rename", m))?;
    if a.write {
        for (f, t) in &files {
            std::fs::write(w.dir.join(f), t).map_err(|e| fail("write", format!("{f}: {e}")))?
        }
    }
    Ok(json!({"files": files}))
}
async fn format(l: L, a: Format) -> Result<Value, Error> {
    if let Some(t) = a.text {
        return Ok(json!({"text": ide::format(&t).map_err(|m| fail("format", m))?}));
    }
    let d = l.folder(
        a.folder
            .as_deref()
            .ok_or_else(|| fail("format", "give a `text` or a `folder`"))?,
    )?;
    ide::fmt(&[&d], false).map_err(|m| fail("format", m))?;
    Ok(json!({}))
}
async fn test(l: L, a: Test) -> Result<Ran, Error> {
    let mut v = vec!["test".into(), l.folder(&a.folder)?.display().to_string()];
    v.extend(a.name);
    v.extend(a.orders.map(|n| format!("--orders={n}")));
    v.extend(a.cover.then(|| "--cover".into()));
    l.run(v, 600).await
}
async fn build(l: L, a: Build) -> Result<Ran, Error> {
    let d = l.folder(&a.folder)?.display().to_string();
    l.run(
        if a.production {
            vec!["build".into(), d]
        } else {
            vec!["build".into(), "--dev".into(), d]
        },
        600,
    )
    .await
}
/// Whether it has what two of it can not have at once: a folder to write in, or a place where others
/// connect to it. A connection to somewhere else is no such thing.
fn of_its_own(interface: &Value, own: &str) -> bool {
    let all = interface["functions"].as_array().into_iter().flatten();
    all.flat_map(|f| f["effects"].as_array().into_iter().flatten())
        .filter(|e| e["name"].as_str().is_some_and(|n| n.starts_with(own)))
        .any(|e| {
            let has = |key: &str| e["place"].get(key).is_some();
            let writes = e["kind"] != "read" && e["kind"] != "get";
            has("listen")
                || writes
                    && !has("protocol")
                    && ["folder", "file", "env", "config"].into_iter().any(has)
        })
}
/// What stands between a folder of source and a worker that runs, in one answer.
async fn plan(l: L, a: Plan) -> Result<Planned, Error> {
    let dir = l.folder(&a.folder)?;
    let (w, live) = (l.work(&a.folder, &Open::new())?, l.live().await);
    let seen = w.look(&live);
    let mut out = Planned {
        worker: w.name.clone(),
        ready: false,
        problems: seen.problems.iter().map(value::<&Problem>).collect(),
        tests: None,
        build: None,
        needs: Value::Null,
        call: None,
        next: String::new(),
    };
    if !out.problems.is_empty() {
        out.next = "Fix the problems and ask again.".into();
        return Ok(out);
    }
    let used = w.settle(&seen, &live).map_err(|m| fail("folder", m))?;
    let path = dir.display().to_string();
    // The program for production and the tests do not wait for each other.
    let (built, tested) = tokio::join!(
        l.run(vec!["build".into(), path.clone()], 600),
        l.run(vec!["test".into(), path], 600)
    );
    let (built, tested) = (built?, tested?);
    let good = built.ok && tested.ok;
    (out.build, out.tests) = (Some(built), Some(tested));
    if !good {
        out.next = "Fix what the build or the tests say and ask again.".into();
        return Ok(out);
    }
    let text = std::fs::read_to_string(dir.join("interface.json"))
        .map_err(|e| fail("interface", e.to_string()))?;
    let i: Value = serde_json::from_str(&text).map_err(|e| fail("interface", e.to_string()))?;
    let n = l.iii.call(CallRequest::new("engine::fx::needs", json!({"worker": i["worker"], "functions": i["functions"], "observes": i.get("observes").cloned().unwrap_or(json!([]))}))).await?;
    let empty = |k: &str| n[k].as_array().is_none_or(|v| v.is_empty());
    if !empty("missing") || !empty("refused") {
        out.next = if empty("missing") { "It calls something whose effects nobody knows, behind another function, and no permission covers that. Take another function, or get a worker that says what it does." } else { "It uses functions that no worker serves now. Start those workers first." }.into();
        out.needs = n;
        return Ok(out);
    }
    let real = dir
        .canonicalize()
        .map_err(|e| fail("folder", e.to_string()))?;
    let rel = real
        .strip_prefix(&l.root)
        .map_err(|_| fail("folder_outside", "it is not in the project"))?;
    // What it uses starts before it, as far as this project starts it.
    let held = l
        .iii
        .call(CallRequest::new("compose::status", json!({})))
        .await?;
    let after: Vec<&String> = used
        .iter()
        .filter(|u| {
            held["containers"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|c| c["container"] == **u || c["name"] == **u)
        })
        .collect();
    // An older engine says nothing of it, and asks for nothing.
    let contained = a.contained.unwrap_or(n["sealed"] == true);
    // One that runs already and needs nothing new goes on without a gap. Nobody has to be asked again.
    let held_now = held["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| {
            (c["container"] == i["worker"] || c["name"] == i["worker"])
                && !c["sealed_run"].is_null()
        });
    let same = !n["now"].is_null()
        && n["now"]["allowed_effects"] == n["allowed_effects"]
        && (held_now || !contained);
    // A worker with a file of its own stops before the new one starts, as no two can have the file. Any other changes over without a gap.
    let own = format!("{}::", i["worker"].as_str().unwrap_or_default()).replace("::", ":");
    let alone = of_its_own(&i, &own);
    let mut fx = json!({"allowed_effects": n["allowed_effects"]});
    if contained {
        fx["sealed"] = true.into();
    }
    let order = if alone { "stop-first" } else { "start-first" };
    out.call = Some(if same {
        json!({"function_id": "compose::restart", "payload": {"worker": real.file_name().map(|f| f.to_string_lossy())}})
    } else {
        json!({"function_id": "compose::add", "payload": {"workers": [{"worker": format!("./{}", rel.display()), "start_after": after, "fx": fx, "restart": {"condition": "on-failure", "order": order}}]}})
    });
    out.ready = true;
    out.next = if same { "Make this call. It may touch what it could touch before, and it changes over in an instant." } else { "Make this call as it stands. A person may have to approve it: what it allows is all that the worker can ever touch through others. Then `compose::operation` with the `operation_id` of the answer says when it runs; call its functions to see that it works." }.into();
    out.needs = n;
    Ok(out)
}
async fn new(l: L, a: New) -> Result<Value, Error> {
    let d = l.folder(&a.folder)?;
    Ok(json!({"files": ide::new(&d, a.name.as_deref()).map_err(|m| fail("new", m))?}))
}
/// What an editor of any kind asks about the file that somebody has open.
#[derive(Deserialize, JsonSchema)]
struct Editor {
    /// `colors`, `check`, `complete`, `hover`, `definition`, `references`, `rename`, `format` or `symbols`.
    #[serde(rename = "do")]
    task: String,
    /// The whole path of the file. `colors` needs none.
    #[serde(default)]
    path: String,
    /// Its text as it is in the editor. Without it, the file on the disk.
    text: Option<String>,
    /// The text of other files that are open and not saved, by their whole path.
    #[serde(default)]
    open: Open,
    /// The first line and the first column are 1, counted in UTF-16 units.
    #[serde(default)]
    line: u32,
    #[serde(default)]
    column: u32,
    /// The new name, for `rename`.
    #[serde(default)]
    name: String,
    /// `rename` writes the other files, and leaves this one to the editor that has it.
    #[serde(default)]
    write: bool,
}
/// How the words of iii are told apart, as a grammar for Monarch.
fn colors() -> Value {
    json!({
        "keywords": ["import", "from", "export", "fn", "const", "let", "type", "event", "resource", "config", "test", "expect", "where", "return", "for", "in", "while", "loop", "break", "continue", "throw", "throws", "spawn", "using", "with", "yield", "if", "else", "at", "most", "as", "mut"],
        "constants": ["true", "false", "None", "Some", "Ok", "Err"],
        "tokenizer": {
            "root": [
                ["///.*$", "comment.doc"],
                ["//.*$", "comment"],
                ["[a-z_][\\w]*(?:-[a-z]\\w*)*::[\\w-]+", "type"],
                ["[A-Z]\\w*", {"cases": {"@constants": "constant", "@default": "type"}}],
                ["[a-z_]\\w*", {"cases": {"@keywords": "keyword", "@constants": "constant", "@default": "identifier"}}],
                ["\\d[\\d_]*(?:\\.\\d+)?(?:ms|s|m|h|d|kb|mb|gb)?\\b", "number"],
                ["\"", {"token": "string", "next": "@text"}],
                ["~>|=>|\\?>|\\|>|\\.\\.\\.?|[-+*/%=<>!&|?]+", "operator"],
                ["[{}()\\[\\]]", "@brackets"],
                ["[,:;.]", "delimiter"]
            ],
            "text": [
                ["\\\\.", "string.escape"],
                ["\\$\\{", {"token": "delimiter.bracket", "next": "@hole"}],
                ["[^\"\\\\$]+", "string"],
                ["\\$", "string"],
                ["\"", {"token": "string", "next": "@pop"}]
            ],
            "hole": [["\\}", {"token": "delimiter.bracket", "next": "@pop"}], {"include": "root"}]
        }
    })
}
async fn editor(l: L, a: Editor) -> Result<Value, Error> {
    if a.task == "colors" {
        return Ok(
            json!({"monarch": colors(), "comment": "//", "brackets": [["{", "}"], ["(", ")"], ["[", "]"]], "triggers": [".", ":", "\"", "{", " "]}),
        );
    }
    if a.task == "format" {
        let t = a.text.ok_or_else(|| fail("format", "give the `text`"))?;
        return Ok(json!({"text": ide::format(&t).map_err(|m| fail("format", m))?}));
    }
    let p = PathBuf::from(&a.path);
    let Some(d) = p
        .ancestors()
        .skip(1)
        .find(|d| d.join("iii.worker.yaml").is_file())
        .map(Path::to_path_buf)
    else {
        return Err(fail(
            "folder",
            format!(
                "{} is in no worker: no folder above it has an `iii.worker.yaml`",
                a.path
            ),
        ));
    };
    let mut open = Open::new();
    for (f, t) in a
        .open
        .into_iter()
        .chain(a.text.map(|t| (a.path.clone(), t)))
    {
        if let Ok(f) = Path::new(&f).strip_prefix(&d) {
            open.insert(f.display().to_string(), t);
        }
    }
    let file = p
        .strip_prefix(&d)
        .expect("it is in there")
        .display()
        .to_string();
    let (w, live) = (l.work(&d.display().to_string(), &open)?, l.live().await);
    let at = |f: &str| {
        let mut o = PathBuf::new();
        for c in d.join(f).components() {
            if c == Component::ParentDir {
                o.pop();
            } else {
                o.push(c)
            }
        }
        o.display().to_string()
    };
    let place =
        |p: Place| json!({"path": at(&p.file), "line": p.line, "column": p.column, "end": p.end});
    Ok(match a.task.as_str() {
        "check" => {
            json!({"problems": w.look(&live).problems.iter().map(|p| json!({"path": at(&p.file), "line": p.line, "column": p.column, "end": p.end, "message": p.message, "fix": p.fix})).collect::<Vec<_>>()})
        }
        "complete" => {
            json!({"items": w.complete(&live, &file, a.line, a.column).iter().map(value::<&Offer>).collect::<Vec<_>>()})
        }
        "hover" => {
            let s = w.look(&live);
            w.hover(&s, &file, a.line, a.column).map_or(Value::Null, |(o, p)| json!({"label": o.label, "kind": o.kind, "detail": o.detail, "doc": o.doc, "place": place(p)}))
        }
        "definition" => w
            .definition(&file, a.line, a.column)
            .map_or(Value::Null, place),
        "references" => {
            json!({"places": w.places(&file, a.line, a.column).into_iter().map(place).collect::<Vec<_>>()})
        }
        "symbols" => {
            json!({"symbols": w.symbols().into_iter().filter(|s| s.place.file == file).map(|s| json!({"name": s.name, "kind": s.kind, "exported": s.exported, "place": place(s.place)})).collect::<Vec<_>>()})
        }
        "rename" => {
            let files = w
                .rename(&live, &file, a.line, a.column, &a.name)
                .map_err(|m| fail("rename", m))?;
            if a.write {
                for (f, t) in files.iter().filter(|f| *f.0 != file) {
                    std::fs::write(w.dir.join(f), t)
                        .map_err(|e| fail("write", format!("{f}: {e}")))?
                }
            }
            json!({"files": files.into_iter().map(|(f, t)| (at(&f), t)).collect::<BTreeMap<_, _>>()})
        }
        t => return Err(fail("do", format!("an editor does not ask for `{t}`"))),
    })
}
async fn learn(_: L, a: Learn) -> Result<Value, Error> {
    ide::learn(a.topic.as_deref())
        .map(|t| json!({"text": t}))
        .map_err(|m| fail("topic", m))
}

/// What every agent of the harness reads about iii. The guide itself stays behind `lang::learn`.
const AGENTS: &str = r#"## Writing workers in iii

iii is the language of this mesh. Prefer it for a new worker, unless the work needs a library of another language: a call
of any function of any worker reads like a local call, the compiler knows the types of all of them, and it proves what the
worker touches. A file that ends in `.iii` belongs to a worker in iii. The `lang::*` functions are the compiler.

Before you write a worker, look for one that does it already, with `engine::functions::list`. Call it, and never copy its code.

1. Before you write iii for the first time in this conversation: `lang::learn { topic: "start" }`. It is not a language that
   you know from elsewhere. It names the other topics.
2. `lang::new { folder }` makes a worker. Write its files like all code. After every write you read what the compiler found,
   with the fix in each message. Fix those before you go on.
3. Write tests beside the code. They run with the workers that it calls, in many orders of their messages. `lang::test` with
   `cover: true` names the lines that no test ran, and `lang::lint { folder }` finds what compiles and is most likely not meant.
4. `lang::plan { folder }` checks, tests and builds it, and says all that it will be able to touch. Tell the user that list
   in your own words, then make the `call` in the answer exactly as it stands. The engine refuses whatever goes beyond it.
5. After an edit, `lang::plan` again. Never start or edit the worker in another way."#;
/// The functions that write files, by the workers that have them.
const WRITES: [&str; 7] = [
    "coder::create-file",
    "coder::update-file",
    "coder::move",
    "coder::delete-file",
    "shell::fs::write",
    "shell::fs::mv",
    "shell::fs::sed",
];
/// What the harness says after a call.
#[derive(Deserialize, JsonSchema)]
struct After {
    call: Value,
    result: Value,
    /// Where the files of this conversation are.
    #[serde(default)]
    metadata: Value,
}
/// The files of iii that a call names, wherever its arguments have them.
fn named(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.ends_with(".iii") && !s.contains('\n') => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|v| named(v, out)),
        // The text of a file is not a place.
        Value::Object(o) => o
            .iter()
            .filter(|(k, _)| !["content", "text", "old", "new", "ops"].contains(&k.as_str()))
            .for_each(|(_, v)| named(v, out)),
        _ => {}
    }
}
/// After an agent wrote a file of a worker in iii: what the compiler says about that worker, in the same answer.
async fn after_write(l: L, a: After) -> Result<Value, Error> {
    let go_on = json!({"decision": "continue"});
    if a.result["is_error"] == true {
        return Ok(go_on);
    }
    let at = a.metadata["fs_scope"]["root"]
        .as_str()
        .map_or_else(|| l.root.clone(), PathBuf::from);
    let (mut files, mut folders) = (vec![], std::collections::BTreeSet::new());
    named(&a.call["arguments"], &mut files);
    for f in files {
        let p = at.join(f);
        if p.components().any(|c| c == Component::ParentDir) {
            continue;
        }
        if let Some(d) = p
            .ancestors()
            .skip(1)
            .take_while(|d| d.starts_with(&at))
            .find(|d| d.join("iii.worker.yaml").is_file())
        {
            folders.insert(d.to_path_buf());
        }
    }
    if folders.is_empty() {
        return Ok(go_on);
    }
    let (live, mut said) = (l.live().await, vec![]);
    for d in folders {
        let show = d.strip_prefix(&at).unwrap_or(&d).display().to_string();
        let Ok(w) = Work::read(&d, &Open::new()) else {
            continue;
        };
        let s = w.look(&live);
        if s.problems.is_empty() {
            said.push(format!("iii: {show} has no problems."));
        } else {
            said.push(format!(
                "iii: {} in {show}. Fix them before you go on.\n{}",
                if s.problems.len() == 1 {
                    "1 problem".into()
                } else {
                    format!("{} problems", s.problems.len())
                },
                s.problems
                    .iter()
                    .take(20)
                    .map(|p| format!(
                        "{}:{}:{} {}{}",
                        p.file,
                        p.line,
                        p.column,
                        p.message,
                        if p.fix.is_empty() {
                            String::new()
                        } else {
                            format!("\n  fix: {}", p.fix)
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
    }
    if said.is_empty() {
        return Ok(go_on);
    }
    let mut content = a.result["content"].as_array().cloned().unwrap_or_default();
    content.push(json!({"type": "text", "text": said.join("\n\n")}));
    Ok(
        json!({"decision": "continue", "mutations": {"content": content}, "annotations": {"iii": {"checked": true}}}),
    )
}

#[tokio::main]
async fn serve() {
    let url = std::env::var("III_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or("ws://127.0.0.1:49134".into());
    // Under compose: the project. Else what III_LANG_ROOT says, or where it was started.
    let root = ["III_LANG_ROOT", "III_COMPOSE_DIR"]
        .iter()
        .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("a folder"))
        .canonicalize()
        .expect("the folder of the project");
    let iii = register_worker(
        &url,
        InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: "lang".into(),
                os: std::env::consts::OS.into(),
                pid: Some(std::process::id()),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let places = shared_git(&root).into_iter().collect();
    let l: L = Arc::new(Lang {
        iii: iii.clone(),
        root,
        places,
        live: Default::default(),
        old: AtomicBool::new(true),
        asking: Default::default(),
    });
    macro_rules! give { ($($f:ident: $t:ty, $d:expr;)*) => { $({ let l = l.clone(); iii.register_function(concat!("lang::", stringify!($f)), RegisterFunction::new_async(move |a: $t| $f(l.clone(), a)).description($d)); })* } }
    give! {
        check: Folder, "Checks a worker written in iii: every problem with its place and its fix, and when there is none, each function with all that it can touch. Files that are not saved yet go in `open`.";
        lint: Folder, "Finds what compiles and is most likely not meant in a worker written in iii: values that are read, and written back after a wait, files copied from another worker, names that nothing uses, and more. `// allow <rule>: <why>` above a line says that it is meant.";
        complete: At, "What can stand at a place in a file: names in reach, fields and methods of a value, functions of every worker that runs now, and what they take.";
        hover: At, "What a name in a file is: its type or how it is called, what it does, and what it touches. Null where there is nothing to say.";
        definition: At, "Where a name is made, also in the source of another worker beside this one.";
        references: At, "Every place of a name in the worker.";
        symbols: Folder, "The functions, events, types, resources and tests of a worker, with their places.";
        rename: Rename, "Another name for a value, a function or a type, in every place. It is refused when the worker would not be the same afterwards.";
        format: Format, "Writes a text, or the files of a worker, in the one way that iii is written.";
        test: Test, "Runs the tests of a worker. One that calls other workers runs with those workers, in many orders of their messages, and a failure says how to run it again.";
        build: Build, "Makes the native program of a worker.";
        plan: Plan, "Everything before a worker goes live: checks it, runs its tests, builds it, and says in words all that it will be able to touch, with the exact call that starts it with no more than that. Starts nothing.";
        new: New, "Makes the folder of a new worker, with a function, a test and its manifest.";
        learn: Learn, "How iii is written, in parts. Read `start` first.";
    }
    let m = l.clone();
    iii.register_function(
        "lang::mesh-changed",
        RegisterFunction::new_async(move |_: Value| {
            let m = m.clone();
            async move {
                m.old.store(true, Ordering::SeqCst);
                Ok::<Value, Error>(Value::Null)
            }
        })
        .description("Looks at the mesh again the next time that somebody asks."),
    );
    iii.observe(
        Source::function("engine::on-functions-changed"),
        "lang::mesh-changed",
    );
    // An editor finds the language by this, and never has to know iii itself.
    let e = l.clone();
    iii.register_function("lang::editor", RegisterFunction::new_async(move |a: Editor| editor(e.clone(), a)).metadata(json!({"language": {"id": "iii", "name": "iii", "extensions": [".iii"]}})).description("For an editor: colours, problems, completion, hover, definition, references, rename, format and symbols of an open `.iii` file."));
    // The harness is there or comes later: an observer waits for the function that it observes.
    let w = l.clone();
    iii.register_function("lang::after-write", RegisterFunction::new_async(move |a: After| after_write(w.clone(), a)).description("Internal: after an agent wrote a file of a worker in iii, adds what the compiler says to the answer that the agent gets."));
    iii.observe(
        Source::function("harness::hook::on-post-call")
            .args(json!({"functions": WRITES, "timeout_ms": 10_000, "on_error": "fail_open"})),
        "lang::after-write",
    );
    iii.observe(
        Source::function("harness::hook::on-pre-generate")
            .args(json!({"inject_prompt": AGENTS, "on_error": "fail_open"})),
        "lang::after-write",
    );
    eprintln!("lang: the iii language, for {}", l.root.display());
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("a signal");
    tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    iii.shutdown_async().await;
}
fn main() {
    let mut args = std::env::args();
    let own = args
        .next()
        .is_some_and(|a| Path::new(&a).file_stem().is_some_and(|n| n == "lang"));
    // Compose starts the program of a package without an argument. The command line has the name `iiic`.
    match args.next().as_deref() {
        Some("serve") => serve(),
        None if own => serve(),
        _ => iiic::cli(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_two_can_not_have_at_once_stops_the_old_one_first() {
        let one = |kind: &str, place: Value| {
            let effect = json!({"kind": kind, "name": "a:Thing", "place": place});
            of_its_own(&json!({"functions": [{"effects": [effect]}]}), "a:")
        };
        assert!(one("write", json!({"folder": "notes"})));
        assert!(one("write", json!({"folder": null, "config": "at"})));
        assert!(one(
            "connect",
            json!({"protocol": "tcp", "listen": "127.0.0.1:7000"})
        ));
        assert!(!one("read", json!({"folder": "notes"})));
        assert!(!one(
            "connect",
            json!({"protocol": "tls", "host": "a.example.com", "port": 443})
        ));
        assert!(!one("connect", json!({"protocol": "tcp", "config": "url"})));
    }
}
