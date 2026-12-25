//! The checks here (spec §4): fast, read-only, on the workspace. Pure over a
//! `LocalInput`, so each rule is unit-tested without a network or a process.
//! Also the compose manifest reader and the install table the run reuses.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::bounded;
use crate::check::problem_id;
use crate::pipe::Look;
use crate::types::*;

// ------------------------------------------------------------ the manifest

/// The compose file the environment deploys, parsed loosely.
pub struct Manifest {
    pub file: PathBuf,
    pub dir: PathBuf,
    /// The repository root the file was read from (the workspace or the person's folder).
    pub root: PathBuf,
    pub text: String,
    pub yaml: Value,
}

/// Containers, names they read and env files that a compose file has at most: each is looked for in the whole file, or
/// in git.
const CONTAINERS: usize = 300;
const NAMES: usize = 2_000;
const ENV_FILES: usize = 300;

/// A compose file as a value, or why it isn't read.
fn parts(bytes: &[u8]) -> Result<Value, &'static str> {
    fn names(value: &Value) -> usize {
        match value {
            Value::String(text) => {
                text.matches("${").count() + usize::from(vault_reference(text).is_some())
            }
            Value::Array(items) => items.iter().map(names).sum(),
            Value::Object(fields) => fields.values().map(names).sum(),
            _ => 0,
        }
    }
    let yaml = crate::yaml::read(bytes)?;
    let containers = yaml.get("containers").and_then(Value::as_object);
    let env_files = containers.into_iter().flatten().map(|(_, c)| {
        c.get("env_file")
            .map_or(0, |files| files.as_array().map_or(1, Vec::len))
    });
    if containers.is_some_and(|c| c.len() > CONTAINERS)
        || env_files.sum::<usize>() > ENV_FILES
        || names(&yaml) > NAMES
    {
        return Err("has too many containers, variables or env files to be read.");
    }
    Ok(yaml)
}

/// How many references one in the other have their line told.
const INNER: usize = 20;

/// The first line of `text`, but for its comments, that has each of the references in it: what starts with `begins`
/// and goes on to where `ends` says, if it ends there. Each part of a line is gone through once.
fn first_lines<'t>(
    text: &'t str,
    begins: &str,
    ends: impl Fn(&str) -> Option<usize>,
) -> HashMap<&'t str, u32> {
    let mut found = HashMap::new();
    let lines = (1u32..).zip(text.lines());
    for (n, line) in lines.filter(|(_, l)| !l.trim_start().starts_with('#')) {
        let mut rest = line;
        while let Some(at) = rest.find(begins) {
            let from = &rest[at..];
            let Some(end) = ends(&from[begins.len()..]) else {
                break;
            };
            let (whole, after) = from.split_at(begins.len() + end);
            // One that doesn't end may stand before it, or before the one that it is in: not more than are read.
            let inner = whole.rmatch_indices(begins).take(INNER);
            for start in inner.map(|(at, _)| at).chain([0]) {
                found.entry(&whole[start..]).or_insert(n);
            }
            rest = after;
        }
    }
    found
}

impl Manifest {
    /// `manifest` is relative to the repository root (the environment's
    /// `manifest`); default `worker-compose.yaml` at the root.
    pub fn load(workspace: &Path, manifest: Option<&str>) -> Option<Manifest> {
        if manifest.is_some_and(|m| confined(m).is_none()) {
            return None;
        }
        let file = workspace.join(manifest.unwrap_or("worker-compose.yaml"));
        let text = bounded::text(&file, bounded::WRITTEN).ok()?;
        let yaml = parts(text.as_bytes()).ok()?;
        Some(Manifest {
            dir: file.parent()?.to_path_buf(),
            root: workspace.to_path_buf(),
            file,
            text,
            yaml,
        })
    }

    /// Why `load` left out a file that is there, when it is for what it may do and not for what it says: a pipe, a
    /// device, or more than is read.
    pub fn left_out(workspace: &Path, manifest: &str) -> Option<String> {
        let file = workspace.join(confined(manifest)?);
        let why = match bounded::plain(&file, bounded::WRITTEN) {
            Err(e) if e.kind() == std::io::ErrorKind::Other => format!("can't be read: {e}"),
            Err(_) => return None,
            Ok(bytes) => parts(&bytes)
                .err()
                .filter(|why| why.ends_with("to be read."))?
                .trim_end_matches('.')
                .to_string(),
        };
        Some(format!("{manifest} {why}."))
    }

    pub fn containers(&self) -> Vec<(String, &Value)> {
        self.yaml
            .get("containers")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v)).collect())
            .unwrap_or_default()
    }

    /// The containers that register with the engine: all but the one `cloud.web` serves `/` from
    /// (`serve: container`, the default), a plain server iii cloud never waits on to register.
    pub fn worker_names(&self) -> Vec<String> {
        let web = self.cloud().and_then(|c| c.get("web")).filter(|w| {
            w.get("serve")
                .and_then(Value::as_str)
                .unwrap_or("container")
                == "container"
        });
        let web = web.and_then(|w| w.get("container")).and_then(Value::as_str);
        self.containers()
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| Some(n.as_str()) != web)
            .collect()
    }

    /// The directory of a `path://` container's worker.
    pub fn path_worker_dir(&self, container: &Value) -> Option<PathBuf> {
        let rest = container.get("worker")?.as_str()?.strip_prefix("path://")?;
        let p = Path::new(rest);
        Some(if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.dir.join(p)
        })
    }

    /// The official registry's package `name`: `package://name` or
    /// `package://api.workers.iii.dev/name` (a version after `@` either way), the
    /// cloud's rule (`iii_plan::official_package`). Another registry's is not it.
    pub fn is_package(container: &Value, name: &str) -> bool {
        container
            .get("worker")
            .and_then(Value::as_str)
            .and_then(|w| w.strip_prefix("package://"))
            .map(|r| r.split('@').next().unwrap_or(r))
            .is_some_and(|r| {
                let (host, n) = r.rsplit_once('/').unwrap_or(("", r));
                n == name && (host.is_empty() || host == "api.workers.iii.dev")
            })
    }

    /// The cloud's rule: only `package://http` is the http worker.
    pub fn is_http_worker(&self, _name: &str, container: &Value) -> bool {
        Self::is_package(container, "http")
    }

    /// A container named `http` (in the manifest, or in its own `iii.worker.yaml`)
    /// that is not `package://http`: plain code in the cloud, serving no route.
    pub fn fake_http_containers(&self) -> Vec<String> {
        self.containers()
            .into_iter()
            .filter(|(n, c)| !self.is_http_worker(n, c) && self.named_http(n, c))
            .map(|(n, _)| n)
            .collect()
    }

    fn named_http(&self, name: &str, container: &Value) -> bool {
        name == "http"
            || self
                .path_worker_dir(container)
                .and_then(|dir| own_file(&dir))
                .and_then(|own| own.get("name").and_then(Value::as_str).map(str::to_owned))
                .is_some_and(|n| n == "http")
    }

    /// The names of the containers that are http workers.
    pub fn http_containers(&self) -> Vec<String> {
        self.containers()
            .into_iter()
            .filter(|(n, c)| self.is_http_worker(n, c))
            .map(|(n, _)| n)
            .collect()
    }

    pub fn cloud(&self) -> Option<&Value> {
        self.yaml.get("cloud")
    }

    /// `cloud.build`: `{command}`, or a plain string, or `build_command`.
    pub fn cloud_build(&self) -> Option<String> {
        let cloud = self.cloud()?;
        let build = cloud.get("build");
        build
            .and_then(|b| b.get("command"))
            .or(build.filter(|b| b.is_string()))
            .or_else(|| cloud.get("build_command"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    pub fn cloud_release(&self) -> Option<Release> {
        let r = self.cloud()?.get("release")?;
        Some(Release {
            worker: r.get("worker")?.as_str()?.to_string(),
            command: r.get("command")?.as_str()?.to_string(),
            timeout: r.get("timeout").and_then(Value::as_str).map(str::to_owned),
        })
    }

    pub fn cloud_healthcheck(&self) -> Option<Healthcheck> {
        let h = self.cloud()?.get("healthcheck")?;
        Some(Healthcheck {
            path: h.get("path")?.as_str()?.to_string(),
            timeout: h.get("timeout").and_then(Value::as_str).map(str::to_owned),
        })
    }

    /// What of `cloud.healthcheck` iii cloud can't read, by its own rule (`check_healthcheck`).
    pub fn healthcheck_wrong(&self) -> Option<String> {
        let check = self.cloud()?.get("healthcheck")?;
        if check.is_null() {
            return None;
        }
        let text = |key: &str| check.get(key).and_then(Value::as_str);
        let path =
            text("path").is_some_and(|p| p.starts_with('/') && !p.contains(char::is_whitespace));
        if !path {
            return Some("Its `path` is the path that iii cloud asks for, such as /health.".into());
        }
        let is_duration = |text: &str| {
            let amount = text.strip_suffix(['s', 'm']);
            amount
                .and_then(|n| n.parse::<u64>().ok())
                .is_some_and(|n| n > 0)
        };
        match check.get("timeout") {
            None | Some(Value::Null) => None,
            Some(_) if text("timeout").is_some_and(is_duration) => None,
            Some(other) => Some(format!(
                "Its `timeout` is {other}, and it takes text with its unit, such as 5s."
            )),
        }
    }

    /// `cloud.web.api.prefix` and `strip` (default true, as iii cloud's plan has it).
    pub fn web_prefix(&self) -> (Option<String>, bool) {
        let api = self
            .cloud()
            .and_then(|c| c.get("web"))
            .and_then(|w| w.get("api"));
        let prefix = api
            .and_then(|a| a.get("prefix"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let strip = api
            .and_then(|a| a.get("strip"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        (prefix, strip)
    }

    pub fn lock_path(&self) -> PathBuf {
        self.file.with_extension("lock")
    }

    /// Database resources the run starts: containers on `package://database`,
    /// with the aliases of `config_override.databases` (else `primary`, as the
    /// cloud's plan does: `crates/plan/src/resources.rs:83-90`).
    /// The names iii cloud binds for the declared databases (`DATABASE_<A>_URL`, `..._DIRECT_URL`).
    pub fn database_bindings(&self) -> Vec<String> {
        let mut out = vec![];
        for (_, aliases) in self.database_aliases() {
            for a in aliases {
                let b = database_binding(&a);
                out.push(b.replace("_URL", "_DIRECT_URL"));
                out.push(b);
            }
        }
        out
    }

    /// A name iii cloud binds for a managed resource the file declares, as its plan does
    /// (`crates/plan/src/resources.rs` `values_of`): `DATABASE_<A>_URL` and `_DIRECT_URL`,
    /// `STATE_URL`, `QUEUE_URL` and `STORAGE_<A>_*`. The deploy sets it: never the person's to give.
    pub fn binds(&self, name: &str) -> bool {
        let declares = |package| {
            self.containers()
                .iter()
                .any(|(_, c)| Self::is_package(c, package))
        };
        self.database_bindings().iter().any(|b| b == name)
            || (name == "STATE_URL" && declares("state"))
            || (name == "QUEUE_URL" && declares("queue"))
            || (storage_shaped(name) && declares("storage"))
    }

    pub fn database_aliases(&self) -> Vec<(String, Vec<String>)> {
        self.containers()
            .into_iter()
            .filter(|(_, c)| Self::is_package(c, "database"))
            .map(|(name, c)| {
                let aliases: Vec<String> = c
                    .pointer("/config_override/databases")
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect())
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| vec!["primary".to_string()]);
                (name, aliases)
            })
            .collect()
    }
}

/// `STORAGE_<A>_*`, as iii cloud binds a bucket.
// ponytail: any bucket alias counts (its default comes from the storage worker's lock);
// the plan's own SECRET_MISSING still names one the worker does not have.
fn storage_shaped(name: &str) -> bool {
    name.strip_prefix("STORAGE_").is_some_and(|rest| {
        STORAGE_VALUES
            .iter()
            .any(|v| rest.len() > v.len() + 1 && rest.ends_with(&format!("_{v}")))
    })
}

/// A name iii cloud binds when the compose file declares the worker it is of; which `binds` tells
/// once the file is read.
pub fn may_be_bound(name: &str) -> bool {
    matches!(name, "STATE_URL" | "QUEUE_URL") || storage_shaped(name)
}

/// `(containers, has a cloud: section)` of a compose file of the repository,
/// for the app file pickers. `None` containers: not here, or it does not parse.
pub fn compose_facts(root: &Path, path: &str) -> (Option<u32>, bool) {
    match Manifest::load(root, Some(path)) {
        Some(m) => (
            Some(m.containers().len() as u32),
            m.cloud().is_some_and(|c| !c.is_null()),
        ),
        None => (None, false),
    }
}

/// A path the cloud sent, kept inside the workspace: relative, no `..`, no
/// backslash.
pub fn confined(path: &str) -> Option<&str> {
    let p = Path::new(path);
    let ok = !path.contains('\\')
        && !p.is_absolute()
        && !p.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        });
    ok.then_some(path)
}

/// The cloud's rule for a compose file it plans (`iii_plan::manifest_path`):
/// a `worker-compose*.yaml` from the repository root, `/` separated, with no
/// empty, `.` or `..` segment, no control character, at most 1024 bytes.
pub fn manifest_path(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.starts_with("worker-compose")
        && file.ends_with(".yaml")
        && path.len() <= 1024
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub worker: String,
    pub command: String,
    pub timeout: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Healthcheck {
    pub path: String,
    pub timeout: Option<String>,
}

/// What iii cloud binds for each bucket of a storage resource, after `STORAGE_<ALIAS>_`.
const STORAGE_VALUES: [&str; 5] = [
    "BUCKET",
    "REGION",
    "ENDPOINT",
    "ACCESS_KEY_ID",
    "SECRET_ACCESS_KEY",
];

/// `DATABASE_<ALIAS>_URL`, as the cloud binds a Postgres resource
/// (`crates/plan/src/resources.rs:390-402`).
pub fn database_binding(alias: &str) -> String {
    format!("DATABASE_{}_URL", alias.to_uppercase().replace('-', "_"))
}

/// One name a container of the compose file reads, as iii cloud reads it: a `${NAME}`, a name of an
/// uncommitted env file's example, or a `secret://NAME` / `env://NAME` the `secrets` worker resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarUse {
    pub name: String,
    /// `None`: `${NAME}`; `Some("")`: `${NAME:-}`; else the default as written.
    pub default: Option<String>,
    pub container: String,
    /// The first line of the file with it written (1-based); comments don't count.
    pub line: Option<u32>,
    /// `secret://NAME` or `env://NAME` when the container reads it through the `secrets` worker:
    /// iii cloud gives the value to the environment's `secrets` worker, with the containers that
    /// name it as its readers, never to the container's environment.
    pub vault: Option<String>,
}

/// A `${…}` iii cloud delivers to the container as literal text: `${A:?}`,
/// `${A?}`, `${A-x}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    pub written: String,
    pub container: String,
    pub line: Option<u32>,
}

fn is_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The references of one value, a port of the cloud's `parts`
/// (`crates/plan/src/variables.rs`): `${NAME}`, `${NAME:-default}`
/// (`${NAME:default}` in `config_override`); `$$` is a literal `$`; anything
/// else is text. Returns (name, default, written) and the unsupported forms.
/// A reference: its name, its default and the `${…}` as written.
type Ref = (String, Option<String>, String);

fn value_refs(text: &str, in_config: bool) -> (Vec<Ref>, Vec<String>) {
    let (mut refs, mut bad) = (vec![], vec![]);
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("$$") {
            rest = after;
        } else if let Some(after) = rest.strip_prefix("${") {
            let Some(end) = after.find('}') else { break };
            let body = &after[..end];
            let written = rest[..end + 3].to_string();
            rest = &after[end + 1..];
            let split = body
                .split_once(":-")
                .or_else(|| in_config.then(|| body.split_once(':')).flatten());
            let (name, default) = match split {
                Some((name, default)) => (name.trim(), Some(default)),
                None => (body.trim(), None),
            };
            if is_var_name(name) {
                refs.push((name.to_string(), default.map(str::to_string), written));
                continue;
            }
            let cut = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(body.len());
            let (head, tail) = body.split_at(cut);
            if is_var_name(head) && (tail.starts_with(":?") || tail.starts_with(['?', '-'])) {
                bad.push(written);
            }
        } else {
            rest = &rest[1..];
        }
    }
    (refs, bad)
}

impl Manifest {
    /// Every reference in `containers.*`, in document order, as iii cloud
    /// scans them: only parsed YAML counts (a comment is not a reference).
    pub fn variable_uses(&self) -> (Vec<VarUse>, Vec<Unsupported>) {
        use serde_yaml_ng::Value as Yaml;
        type Found = Vec<(String, Option<String>, String, String)>;
        fn walk(
            value: &Yaml,
            container: &str,
            in_config: bool,
            out: &mut Found,
            bad: &mut Vec<(String, String)>,
        ) {
            match value {
                Yaml::String(text) => {
                    let (refs, unsupported) = value_refs(text, in_config);
                    out.extend(
                        refs.into_iter()
                            .map(|(n, d, w)| (n, d, w, container.to_string())),
                    );
                    bad.extend(unsupported.into_iter().map(|w| (w, container.to_string())));
                }
                Yaml::Mapping(map) => {
                    for (key, child) in map {
                        if key.as_str().is_some() {
                            walk(child, container, in_config, out, bad);
                        }
                    }
                }
                Yaml::Sequence(items) => {
                    for child in items {
                        walk(child, container, in_config, out, bad);
                    }
                }
                _ => {}
            }
        }
        // Parsed again for its order: the document's, as the cloud walks it.
        let raw: Yaml = serde_yaml_ng::from_str(&self.text).unwrap_or(Yaml::Null);
        let (mut out, mut bad) = (vec![], vec![]);
        for (key, container) in raw
            .get("containers")
            .and_then(Yaml::as_mapping)
            .into_iter()
            .flatten()
        {
            let Some(name) = key.as_str() else { continue };
            if sandbox_adapter(container.get("worker").and_then(Yaml::as_str)) {
                continue;
            }
            match container.as_mapping() {
                Some(fields) => {
                    for (field, child) in fields {
                        if let Some(field) = field.as_str() {
                            walk(child, name, field == "config_override", &mut out, &mut bad);
                        }
                    }
                }
                None => walk(container, name, false, &mut out, &mut bad),
            }
        }
        let lines = first_lines(&self.text, "${", |rest| Some(rest.find('}')? + 1));
        let line_of = |written: &str| lines.get(written).copied();
        (
            out.into_iter()
                .map(|(name, default, written, container)| VarUse {
                    line: line_of(&written),
                    name,
                    default,
                    container,
                    vault: None,
                })
                .collect(),
            bad.into_iter()
                .map(|(written, container)| Unsupported {
                    line: line_of(&written),
                    written,
                    container,
                })
                .collect(),
        )
    }
}

/// The suffixes of an env file's committed example, in the order iii cloud looks for them
/// (`crates/plan/src/environment.rs`, `EXAMPLES`).
const ENV_EXAMPLES: [&str; 4] = ["example", "sample", "template", "dist"];
/// The names iii cloud sets or reads itself (`iii_core::reserved_env`), plus the prefix: never
/// delivered from an env file, so never one of its names here.
const RESERVED_ENV: [&str; 6] = [
    "III_URL",
    "III_TOKEN",
    "III_NAMESPACE",
    "III_WORKER_NAME",
    "III_CONFIG_NAME",
    "III_COMPOSE_DIR",
];
const RESERVED_ENV_PREFIX: &str = "III_CLOUD_";
const TELEMETRY_ENV: &str = "III_TELEMETRY_ENABLED";
/// An example larger than this is not read, nor one of more lines than there may be names.
const MAX_EXAMPLE: u64 = 1 << 20;

/// An `env_file` of a container that the repository does not commit (a gitignored `.env`), with
/// the example committed beside it: iii cloud delivers each name the example lists to the
/// container when a value is saved for it (`ENV_FILE_MISSING` lists the ones still unset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvExample {
    pub container: String,
    /// The env file, from the repository root.
    pub file: String,
    /// Its example, from the repository root.
    pub example: String,
    /// The example's names, in its order, once each, as iii cloud takes them.
    pub names: Vec<String>,
    /// The line of the container's `env_file` key (1-based).
    pub line: Option<u32>,
}

/// `path` from the repository root with `.` and `..` resolved, lexically (iii cloud's
/// `within_repo`); `None` when it leaves the repository or is absolute.
fn within_root(path: &Path) -> Option<String> {
    let mut parts: Vec<&str> = vec![];
    for c in path.components() {
        match c {
            std::path::Component::Normal(part) => parts.push(part.to_str()?),
            std::path::Component::ParentDir => {
                parts.pop()?;
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The keys of an example, as iii cloud reads an env file (`crates/plan/src/environment.rs`,
/// `env_file`): `NAME=value` and `export NAME=value` lines, `#` lines skipped; first seen wins.
fn example_keys(text: &str) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, _)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let usable = is_var_name(name)
            && !RESERVED_ENV.contains(&name)
            && !name.starts_with(RESERVED_ENV_PREFIX)
            && name != TELEMETRY_ENV;
        if usable && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Whether the repository commits `rel` (from `root`). A file that is not there is not committed
/// (a worktree holds every committed file); one that is there counts unless git says it is
/// untracked (the run's own `.env`, which this worker writes).
fn committed(root: &Path, rel: &str) -> bool {
    if std::fs::symlink_metadata(root.join(rel)).is_err() {
        return false;
    }
    let untracked = crate::tool::git_command(root)
        .args(["--literal-pathspecs", "ls-files", "--error-unmatch", rel])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.code() == Some(1));
    !untracked
}

impl Manifest {
    /// Every `env_file` of a container that the repository does not commit and that has an
    /// example committed beside it, in compose order (iii cloud's `environment::absent` with an
    /// example). An entry that leaves the repository is the cloud's `PATH_OUTSIDE_BUNDLE`, not here.
    pub fn env_examples(&self) -> Vec<EnvExample> {
        let Ok(dir) = self.dir.strip_prefix(&self.root) else {
            return vec![];
        };
        let lines = self.env_file_lines();
        let mut out: Vec<EnvExample> = vec![];
        for (name, container) in self.containers() {
            if sandbox_adapter(container.get("worker").and_then(Value::as_str)) {
                continue;
            }
            let entries: Vec<&str> = match container.get("env_file") {
                Some(Value::String(one)) => vec![one.as_str()],
                Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
                _ => continue,
            };
            for entry in entries {
                let Some(file) = within_root(&dir.join(entry)) else {
                    continue;
                };
                if committed(&self.root, &file) {
                    continue;
                }
                let found = ENV_EXAMPLES.iter().find_map(|suffix| {
                    let example = format!("{file}.{suffix}");
                    // Only a committed example is the cloud's: an ignored one beside it is not.
                    committed(&self.root, &example).then_some(())?;
                    let path = crate::values::inside(&self.root, Path::new(&example))?;
                    let text = bounded::text(&path, MAX_EXAMPLE).ok()?;
                    (text.lines().count() <= NAMES).then_some(())?;
                    Some((example, example_keys(&text)))
                });
                let Some((example, names)) = found else {
                    continue;
                };
                out.push(EnvExample {
                    line: lines.get(name.as_str()).copied(),
                    container: name.clone(),
                    file,
                    example,
                    names,
                });
            }
        }
        out
    }

    /// The line of each container's `env_file` key: the first one under the container's own key.
    fn env_file_lines(&self) -> HashMap<&str, u32> {
        let (mut own, mut files) = (HashMap::new(), Vec::new());
        for (n, line) in (1u32..).zip(self.text.lines()) {
            let key = line.trim_start();
            if key.starts_with("env_file") {
                files.push(n);
            }
            if let Some((name, _)) = key.split_once(':')
                && key.len() < line.len()
            {
                let quoted = name.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
                own.entry(quoted.unwrap_or(name)).or_insert(n);
            }
        }
        own.retain(|_, n| {
            let next = files.get(files.partition_point(|file| file <= n));
            next.map(|file| *n = *file).is_some()
        });
        own
    }

    /// The names a container gets from an example of an env file the repository does not commit,
    /// each needing a value (iii cloud delivers an unset one empty).
    pub fn example_uses(&self) -> Vec<VarUse> {
        self.env_examples()
            .into_iter()
            .flat_map(|e| {
                let (container, line) = (e.container, e.line);
                e.names.into_iter().map(move |name| VarUse {
                    name,
                    default: None,
                    container: container.clone(),
                    line,
                    vault: None,
                })
            })
            .collect()
    }

    /// Every `secret://NAME` and `env://NAME` in a container's `config_override` (nested, lists
    /// too) or `environment:`, in document order, as iii cloud's plan reads them
    /// (`crates/plan/src/environment.rs`, `vault_references`): the whole value is the reference
    /// (spaces around it aside), the scheme in any case, then a variable name. A resource
    /// worker's (`database`, `storage`, `queue`, `state` of the official registry) is not one:
    /// iii cloud replaces its connection with the resource it connects.
    pub fn vault_uses(&self) -> Vec<VarUse> {
        use serde_yaml_ng::Value as Yaml;
        fn walk(value: &Yaml, container: &str, out: &mut Vec<(String, String, String)>) {
            match value {
                Yaml::String(text) => {
                    if let Some((scheme, name)) = vault_reference(text) {
                        out.push((
                            name.to_string(),
                            format!("{scheme}://{name}"),
                            container.to_string(),
                        ));
                    }
                }
                Yaml::Mapping(map) => {
                    for (key, child) in map {
                        if key.as_str().is_some() {
                            walk(child, container, out);
                        }
                    }
                }
                Yaml::Sequence(items) => {
                    for child in items {
                        walk(child, container, out);
                    }
                }
                _ => {}
            }
        }
        // Parsed again for its order: the document's, as the cloud walks it.
        let raw: Yaml = serde_yaml_ng::from_str(&self.text).unwrap_or(Yaml::Null);
        let parsed = self.containers();
        let mut found: Vec<(String, String, String)> = vec![];
        for (key, container) in raw
            .get("containers")
            .and_then(Yaml::as_mapping)
            .into_iter()
            .flatten()
        {
            let Some(name) = key.as_str() else { continue };
            if sandbox_adapter(container.get("worker").and_then(Yaml::as_str)) {
                continue;
            }
            let resource = parsed.iter().any(|(n, c)| {
                n == name
                    && RESOURCE_PACKAGES
                        .iter()
                        .any(|package| Self::is_package(c, package))
            });
            if resource {
                continue;
            }
            for field in ["config_override", "environment"] {
                if let Some(value) = container.get(field) {
                    walk(value, name, &mut found);
                }
            }
        }
        // The scheme may be written in any case: the line is the first with `://NAME`.
        let named = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let lines = first_lines(&self.text, "://", |rest| {
            Some(rest.find(|c| !named(c)).unwrap_or(rest.len()))
        });
        found
            .into_iter()
            .map(|(name, reference, container)| VarUse {
                line: lines.get(format!("://{name}").as_str()).copied(),
                name,
                default: None,
                container,
                vault: Some(reference),
            })
            .collect()
    }

    /// Every name the compose file gives a container, as iii cloud delivers them: the `${NAME}`
    /// references ([`Manifest::variable_uses`]), the names of an uncommitted env file's example
    /// ([`Manifest::example_uses`]), then the names read through the `secrets` worker
    /// ([`Manifest::vault_uses`]).
    pub fn reads(&self) -> Vec<VarUse> {
        let mut uses = self.variable_uses().0;
        uses.extend(self.example_uses());
        uses.extend(self.vault_uses());
        uses
    }

    /// Whether every use of `name` in the compose file is through the `secrets` worker: its value
    /// goes to that worker's vault, never to a container's environment or the run's `.env`.
    pub fn only_in_vault(&self, name: &str) -> bool {
        vault_only(&self.reads()).contains(name)
    }
}

/// The names of `uses` (one [`Manifest::reads`]) that every use reads through the `secrets` worker
/// ([`Manifest::only_in_vault`]), from one read for a whole list of names.
pub fn vault_only(uses: &[VarUse]) -> std::collections::BTreeSet<String> {
    uses.iter()
        .filter(|u| {
            uses.iter()
                .filter(|o| o.name == u.name)
                .all(|o| o.vault.is_some())
        })
        .map(|u| u.name.clone())
        .collect()
}

/// Whether a container's `worker` is the sandbox adapter (`package://sandbox-libkrun`, from the
/// official registry): the cloud leaves it out before it reads anything, its `${NAME}`,
/// `secret://NAME` and `env_file` alike.
fn sandbox_adapter(worker: Option<&str>) -> bool {
    worker
        .and_then(|w| w.strip_prefix("package://"))
        .is_some_and(|r| {
            let (host, package) = r.rsplit_once('/').unwrap_or(("", r));
            (host.is_empty() || host == "api.workers.iii.dev") && package == "sandbox-libkrun"
        })
}

/// The official registry's resource workers: iii cloud connects each to the resource it runs, so
/// a reference in their configuration is a local connection iii cloud replaces (`Class::Resource`).
const RESOURCE_PACKAGES: [&str; 4] = ["database", "storage", "queue", "state"];

/// `("secret", NAME)` or `("env", NAME)` when the whole value (spaces around it aside) is such a
/// reference, as the `secrets` worker reads one: the scheme in any case, then a variable name.
fn vault_reference(text: &str) -> Option<(&'static str, &str)> {
    let (scheme, rest) = text.trim().split_once("://")?;
    let scheme = if scheme.eq_ignore_ascii_case("secret") {
        "secret"
    } else if scheme.eq_ignore_ascii_case("env") {
        "env"
    } else {
        return None;
    };
    is_var_name(rest).then_some((scheme, rest))
}

/// The run's own `.env`: the workspace root's, then the compose file's
/// folder's (which wins), the last line of a name winning.
pub fn worktree_env(workspace: &Path, m: &Manifest) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let look = Look::to_use();
    for dir in [workspace, m.dir.as_path()] {
        if let Ok(text) = bounded::env(&dir.join(".env"), bounded::WRITTEN, look) {
            let own = parse_env(&text);
            let names: HashSet<&str> = own.iter().map(|(n, _)| n.as_str()).collect();
            out.retain(|(n, _)| !names.contains(n.as_str()));
            out.extend(own);
        }
    }
    out
}

/// Why a `.env` of the run that is there can't be read.
fn env_unread(workspace: &Path, m: &Manifest) -> Option<String> {
    let look = Look::to_use();
    [workspace, m.dir.as_path()].iter().find_map(|dir| {
        let e = bounded::env(&dir.join(".env"), bounded::WRITTEN, look).err()?;
        (e.kind() == std::io::ErrorKind::Other).then(|| e.to_string())
    })
}

/// Names the compose file reads with an empty default (`${NAME:-}`) and no read without a default.
/// iii cloud gives them their saved value when it has one, so the run here must too.
pub fn empty_default_variables(m: &Manifest) -> Vec<String> {
    let uses = m.variable_uses().0;
    let mut found: Vec<String> = vec![];
    for u in &uses {
        if u.default.as_deref() == Some("")
            && !found.contains(&u.name)
            && !uses.iter().any(|x| x.name == u.name && x.default.is_none())
        {
            found.push(u.name.clone());
        }
    }
    found
}

/// Names the compose file reads with no default (`${NAME}`), and the names of an uncommitted env
/// file's example, in order, without repeats. Not a name read only through the `secrets` worker:
/// the run takes no such value from its `.env`.
pub fn required_variables(m: &Manifest) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for u in m.reads() {
        // A name read through the `secrets` worker reaches the run from that worker's vault, never
        // from the run's `.env`.
        if u.default.is_none() && u.vault.is_none() && !found.contains(&u.name) {
            found.push(u.name);
        }
    }
    found
}

/// The lines of a `.env` file, as the console's import reads them (`parseEnv`,
/// `apps/web/src/plan/env-import.tsx`): `NAME=value`, `export NAME=value`, a
/// value in single or double quotes (in double quotes `\n` is a new line and
/// `\"` a quote), a `#` comment on its own line or after an unquoted value.
/// The last line of a name wins; the order is of those last lines.
// ponytail: no raw multi-line quoted values
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut found: Vec<Option<(String, String)>> = vec![];
    // Where each name's last line is: the file may be anybody's, with a name on each of its lines.
    let mut last = std::collections::HashMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = match line.strip_prefix("export") {
            Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
            _ => line,
        };
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim_end();
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        // The first closing quote ends the value; in double quotes `\"` does not close it.
        let close = |q: char| {
            rest.char_indices()
                .skip(1)
                .find(|&(i, c)| c == q && !(q == '"' && rest[..i].ends_with('\\')))
                .map(|(i, _)| (q, i))
        };
        let quote = rest.chars().next().filter(|q| *q == '"' || *q == '\'');
        let value = match quote.and_then(close) {
            Some(('"', end)) => rest[1..end].replace("\\n", "\n").replace("\\\"", "\""),
            Some((_, end)) => rest[1..end].to_string(),
            None => {
                let cut = rest
                    .char_indices()
                    .find(|&(i, c)| c == '#' && i > 0 && rest[..i].ends_with(char::is_whitespace))
                    .map(|(i, _)| i)
                    .unwrap_or(rest.len());
                rest[..cut].trim().to_string()
            }
        };
        if let Some(before) = last.insert(name.to_string(), found.len()) {
            found[before] = None;
        }
        found.push(Some((name.to_string(), value)));
    }
    found.into_iter().flatten().collect()
}

// ---------------------------------------------------------- install table

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    Npm,
    Pnpm,
    Yarn,
    Bun,
    Pip,
    Uv,
    Go,
    Cargo,
}

impl Lock {
    pub fn file(self) -> &'static str {
        match self {
            Self::Npm => "package-lock.json",
            Self::Pnpm => "pnpm-lock.yaml",
            Self::Yarn => "yarn.lock",
            Self::Bun => "bun.lock",
            Self::Pip => "requirements.txt",
            Self::Uv => "uv.lock",
            Self::Go => "go.sum",
            Self::Cargo => "Cargo.lock",
        }
    }

    pub fn present(self, root: &Path) -> bool {
        match self {
            Self::Bun => root.join("bun.lock").exists() || root.join("bun.lockb").exists(),
            Self::Go => root.join("go.sum").exists() || root.join("go.mod").exists(),
            other => root.join(other.file()).exists(),
        }
    }

    pub(crate) const ALL: [Lock; 8] = [
        Self::Npm,
        Self::Pnpm,
        Self::Yarn,
        Self::Bun,
        Self::Pip,
        Self::Uv,
        Self::Go,
        Self::Cargo,
    ];
}

/// The runtime name without its version: `node@24` is `node`.
pub fn runtime_base(runtime: &str) -> &str {
    runtime.split('@').next().unwrap_or(runtime)
}

/// Tools the cloud's image of a runtime is KNOWN not to hold: `(runtime base, tool)`. Only what is
/// confirmed goes here (a false block is worse than a miss); a row is one line.
const NOT_IN_IMAGE: &[(&str, &str)] = &[("node", "bun"), ("node", "bunx")];

/// The parts of a shell command, split on `&&`, `||`, `;` and `|`: each part's words from its command
/// word on (leading `NAME=value` words and `exec` skipped).
fn command_parts(command: &str) -> Vec<Vec<&str>> {
    // The body of a heredoc (`<<WORD` ... `WORD`) is data, not commands: its lines are skipped.
    let mut end: Option<String> = None;
    let mut code: Vec<&str> = vec![];
    for line in command.lines() {
        if let Some(word) = &end {
            if line.trim() == word {
                end = None;
            }
            continue;
        }
        code.push(line);
        // `<<<` (a here-string) and `$((1<<2))` start no heredoc: its word begins with a letter,
        // `_` or a quote.
        for (at, _) in line.match_indices("<<") {
            let raw = &line[at + 2..];
            let rest = raw.trim_start_matches('-').trim_start();
            let word = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['\'', '"']);
            if !raw.starts_with('<')
                && rest
                    .trim_start_matches(['\'', '"'])
                    .starts_with(|c: char| c.is_alphabetic() || c == '_')
                && !word.is_empty()
            {
                end = Some(word.to_string());
                break;
            }
        }
    }
    code.into_iter()
        .flat_map(|line| line.split(['&', '|', ';']))
        .map(|part| {
            // Redirections are not part of the command: `env > /tmp/x` is `env`.
            let mut words: Vec<&str> = vec![];
            let mut skip_target = false;
            for w in part.split_whitespace() {
                if skip_target {
                    skip_target = false;
                    continue;
                }
                let redirect = w.trim_start_matches(|c: char| c.is_ascii_digit());
                if redirect.starts_with('>') || redirect.starts_with('<') {
                    // `>`, `>>`, `2>`, `<`: the next word is its target; `>file` carries it.
                    skip_target = redirect.chars().all(|c| c == '>' || c == '<');
                    continue;
                }
                words.push(w);
            }
            words
                .into_iter()
                .skip_while(|w| {
                    *w == "exec"
                        || w.split_once('=').is_some_and(|(k, _)| {
                            !k.is_empty()
                                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                })
                .collect()
        })
        .filter(|words: &Vec<&str>| !words.is_empty())
        .collect()
}

/// The tools of `command` that the image of `runtime` is known not to have: the command word of
/// each part (see `command_parts`).
pub fn tools_missing_in_image(runtime: &str, command: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for words in command_parts(command) {
        let t = words[0];
        if NOT_IN_IMAGE.iter().any(|(r, x)| *r == runtime && x == &t)
            && !found.iter().any(|f| f == t)
        {
            found.push(t.to_string());
        }
    }
    found
}

/// The part of `command` that prints every variable of the environment: `env` alone, `printenv`
/// (with or without a name), `set` alone, `export -p`. (`env FOO=1 cmd` runs `cmd`: not this.)
pub fn prints_environment(command: &str) -> Option<String> {
    command_parts(command)
        .into_iter()
        .find(|w| {
            matches!(
                w.as_slice(),
                ["env"] | ["set"] | ["export"] | ["export", "-p"] | ["printenv", ..]
            )
        })
        .map(|w| w.join(" "))
}

fn accepted_locks(runtime: &str) -> &'static [Lock] {
    match runtime {
        "node" => &[Lock::Npm, Lock::Pnpm, Lock::Yarn],
        "bun" => &[Lock::Bun],
        "python" => &[Lock::Pip, Lock::Uv],
        "go" => &[Lock::Go],
        "rust" => &[Lock::Cargo],
        _ => &[],
    }
}

/// The lock the runtime installs from at `root`, in the cloud's preference order.
pub fn lock_for(runtime: &str, root: &Path) -> Option<Lock> {
    accepted_locks(runtime_base(runtime))
        .iter()
        .copied()
        .find(|l| l.present(root))
}

/// The cloud's frozen install (`crates/build/src/lib.rs:411-430`), with the
/// container-only parts dropped (corepack's install directory; the venv goes
/// to `<root>/.venv`). `(command, extra environment)`.
pub fn install_command(lock: Lock) -> (&'static str, &'static [(&'static str, &'static str)]) {
    match lock {
        Lock::Npm => ("npm ci", &[]),
        Lock::Pnpm => ("pnpm install --frozen-lockfile", &[]),
        Lock::Yarn => ("yarn install --frozen-lockfile", &[]),
        Lock::Bun => ("bun install --frozen-lockfile", &[]),
        Lock::Pip => (
            "python3 -m venv .venv && .venv/bin/pip install -r requirements.txt",
            &[],
        ),
        Lock::Uv => (
            "uv sync --frozen --inexact",
            &[("UV_PROJECT_ENVIRONMENT", ".venv")],
        ),
        Lock::Go => ("go mod download", &[]),
        Lock::Cargo => ("cargo fetch --locked", &[]),
    }
}

fn language_runtime(language: &str) -> &str {
    match language {
        "typescript" | "javascript" | "node" => "node",
        other => other,
    }
}

/// A worker's runtime: the plan's, else `cloud.runtimes`, else its own
/// `iii.worker.yaml`.
/// The runtime the cloud itself would use: the plan's, else `cloud.runtimes`. (Not the worker's
/// `iii.worker.yaml` language: the cloud detects a bun project from its start command, so that
/// guess may differ from what it will run.)
pub fn declared_runtime(
    manifest: &Manifest,
    name: &str,
    plan: Option<&[(String, Option<String>)]>,
) -> Option<String> {
    if let Some(r) = plan
        .and_then(|p| p.iter().find(|(n, _)| n == name))
        .and_then(|(_, r)| r.clone())
    {
        return Some(r);
    }
    manifest
        .cloud()
        .and_then(|c| c.pointer(&format!("/runtimes/{name}")))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// A worker's own `iii.worker.yaml`.
fn own_file(dir: &Path) -> Option<Value> {
    let bytes = bounded::plain(&dir.join("iii.worker.yaml"), bounded::WRITTEN).ok()?;
    crate::yaml::read(&bytes).ok()
}

/// The worker's files say its runtime by name: `cloud.runtimes`, or `runtime` in its own `iii.worker.yaml`. Its
/// `language` says none, as `declared_runtime` tells.
pub(crate) fn names_its_runtime(manifest: &Manifest, name: &str, dir: &Path) -> bool {
    declared_runtime(manifest, name, None).is_some()
        || own_file(dir).is_some_and(|own| own["runtime"].is_string())
}

pub fn worker_runtime(
    manifest: &Manifest,
    name: &str,
    dir: &Path,
    plan: Option<&[(String, Option<String>)]>,
) -> Option<String> {
    if let Some(r) = declared_runtime(manifest, name, plan) {
        return Some(r);
    }
    let own = own_file(dir)?;
    let r = own
        .get("runtime")
        .or_else(|| own.get("language"))?
        .as_str()?;
    Some(language_runtime(r).to_string())
}

// ----------------------------------------------------------- the checks

pub struct LocalInput<'a> {
    pub workspace: &'a Path,
    pub manifest: Option<&'a Manifest>,
    /// Names the run here takes from the person's folder's env files
    /// (`values::here_values`): they have a value here.
    pub filled: &'a [String],
    /// An env file of that folder that is a pipe and gave nothing, and why: a name may be in it.
    pub unread: Option<&'a str>,
    /// Names iii cloud has a value for in this environment (the plan's variables with status `set`).
    pub cloud_set: &'a [String],
    /// `settings` of the environment (`GET .../environments/{e}`).
    pub settings: &'a Value,
    /// `GET /support-matrix`, when it answered.
    pub matrix: Option<&'a Value>,
    pub local_iii: Option<&'a str>,
    pub plan_workers: Option<&'a [(String, Option<String>)]>,
}

pub fn here(
    code: &str,
    title: String,
    detail: Option<String>,
    owner: Owner,
    file: Option<String>,
) -> Problem {
    Problem {
        skipped: false,
        variable: None,
        id: problem_id(Source::CheckHere, code, file.as_deref(), None, &title),
        source: Source::CheckHere,
        code: code.to_string(),
        cloud_code: None,
        severity: Severity::Block,
        owner,
        title,
        detail,
        file,
        line: None,
        excerpt: None,
        fix: crate::problems::fix_for(code, true),
    }
}

/// A name that reads like a database connection URL.
pub fn database_shaped(name: &str) -> bool {
    let n = name.to_uppercase();
    n.ends_with("DATABASE_URL")
        || n.ends_with("DB_URL")
        || (n.starts_with("DATABASE_") && n.ends_with("_URL"))
        || (n.starts_with("POSTGRES") && n.contains("URL"))
        || (n.starts_with("PG") && n.ends_with("URL"))
}

/// The concrete fix for a database read from the environment.
pub fn database_fix(manifest: &str, container: &str, name: &str, alias: Option<&str>) -> String {
    match alias {
        Some(a) => format!(
            "Set `{name}: ${{{}}}` on {container} in {manifest}: the `database` worker is already declared, and iii cloud creates a managed Postgres (pgvector included) when you confirm the deploy; the run here starts a local one. Never ask the person for a database URL.",
            database_binding(a)
        ),
        None => format!(
            "Add the `database` worker (package://database, `version: latest`) to {manifest} and set `{name}: ${{DATABASE_PRIMARY_URL}}` on {container}. iii cloud creates a managed Postgres (pgvector included) when you confirm the deploy; the run here starts a local one. Never ask the person for a database URL."
        ),
    }
}

/// The first `major.minor.patch` token of `iii --version` output.
pub fn parse_version(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .map(|t| t.trim_start_matches('v'))
        .find(|t| t.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

/// Numeric `(major, minor, patch)`; a missing part is 0, a suffix is cut.
pub fn version_tuple(v: &str) -> (u64, u64, u64) {
    let mut parts = v
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .split('.')
        .map(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn accepts_cloud_block(iii_version: Option<&str>) -> bool {
    iii_version.is_some_and(|v| version_tuple(v) >= (0, 27, 0))
}

/// The resolved `iii-sdk` version of a worker directory, or the lowest
/// version of its declared range.
pub fn sdk_version(dir: &Path, root: &Path) -> Option<String> {
    for base in [dir, root] {
        if let Some(v) = lock_version(base) {
            return Some(v);
        }
    }
    // ponytail: the lowest version of the declared range, not what npm or pip would resolve.
    declared_version(dir)
}

fn lock_version(dir: &Path) -> Option<String> {
    if let Ok(text) = bounded::text(&dir.join("package-lock.json"), bounded::LONG) {
        let lock: Value = serde_json::from_str(&text).ok()?;
        let v = lock
            .pointer("/packages/node_modules~1iii-sdk/version")
            .or_else(|| {
                lock.get("packages")?
                    .get("node_modules/iii-sdk")?
                    .get("version")
            })
            .or_else(|| lock.pointer("/dependencies/iii-sdk/version"))
            .and_then(Value::as_str);
        if let Some(v) = v {
            return Some(v.to_string());
        }
    }
    for file in ["Cargo.lock", "uv.lock"] {
        let Ok(text) = bounded::text(&dir.join(file), bounded::LONG) else {
            continue;
        };
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line.trim() == r#"name = "iii-sdk""#
                && let Some(v) = lines
                    .next()
                    .and_then(|l| l.trim().strip_prefix("version = "))
            {
                return Some(v.trim_matches('"').to_string());
            }
        }
    }
    None
}

fn lowest(range: &str) -> Option<String> {
    let start = range.find(|c: char| c.is_ascii_digit())?;
    let v: String = range[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    (!v.is_empty()).then_some(v)
}

fn declared_version(dir: &Path) -> Option<String> {
    if let Ok(text) = bounded::text(&dir.join("package.json"), bounded::WRITTEN) {
        let pkg: Value = serde_json::from_str(&text).ok()?;
        for section in ["dependencies", "devDependencies", "peerDependencies"] {
            if let Some(r) = pkg
                .get(section)
                .and_then(|d| d.get("iii-sdk"))
                .and_then(Value::as_str)
            {
                return lowest(r);
            }
        }
    }
    for file in ["pyproject.toml", "requirements.txt", "Cargo.toml"] {
        let Ok(text) = bounded::text(&dir.join(file), bounded::WRITTEN) else {
            continue;
        };
        for line in text.lines() {
            let l = line.trim().trim_matches(|c| c == '"' || c == ',');
            if let Some(rest) = l.strip_prefix("iii-sdk") {
                if rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-') {
                    continue;
                }
                return lowest(rest);
            }
        }
    }
    None
}

const MIGRATIONS: [&str; 7] = [
    "db:migrate",
    "migrate deploy",
    "migrate up",
    "alembic upgrade",
    "sqlx migrate run",
    "diesel migration run",
    "knex migrate",
];

/// A workflow file that runs a migration: `(file, command)`.
pub fn migration_in_ci(workspace: &Path) -> Option<(String, String)> {
    let dir = workspace.join(".github/workflows");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for file in files {
        if !matches!(
            file.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let Ok(text) = bounded::text(&file, bounded::WRITTEN) else {
            continue;
        };
        for line in text.lines() {
            if let Some(cmd) = MIGRATIONS.iter().find(|m| line.contains(*m)) {
                let name = file.file_name()?.to_string_lossy();
                return Some((format!(".github/workflows/{name}"), (*cmd).to_string()));
            }
        }
    }
    None
}

/// The `iii` here is not the one iii cloud runs. A newer one runs the project as well, and iii cloud
/// checks it again with its own before it goes live: a warning. An older one may not know the
/// compose file, and there is no run here with it.
pub fn engine_version(local: Option<&str>, cloud: &str) -> Option<Problem> {
    if local == Some(cloud) {
        return None;
    }
    let newer = local.is_some_and(|local| version_tuple(local) >= version_tuple(cloud));
    let local = local.unwrap_or("none");
    let detail = match newer {
        true => format!(
            "The run here uses iii {local}. iii cloud checks the project again with {cloud} before it goes live."
        ),
        false => format!("The run here needs iii {cloud} or newer."),
    };
    let mut problem = here(
        "LOCAL_ENGINE_VERSION",
        format!("iii {local} here, the cloud runs {cloud}"),
        Some(detail),
        Owner::Person,
        None,
    );
    if newer {
        problem.severity = Severity::Warn;
        problem.owner = Owner::None;
        problem.fix = None;
    }
    Some(problem)
}

pub fn local_checks(i: &LocalInput) -> Vec<Problem> {
    let mut out = vec![];
    let engine = i
        .matrix
        .and_then(|m| m.get("engine"))
        .and_then(Value::as_str);
    out.extend(engine.and_then(|cloud| engine_version(i.local_iii, cloud)));
    let root_dir = i
        .settings
        .get("root_directory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let root = i.workspace.join(root_dir);
    if let Some(m) = i.manifest {
        for name in m.fake_http_containers() {
            out.push(here(
                "HTTP_WORKER_NOT_PACKAGE",
                format!("The worker {name} is not package://http"),
                Some("iii cloud routes traffic only to `package://http`; this path worker would serve nothing in the cloud. Use `package://http` with a pinned version in the cloud manifest.".into()),
                Owner::Agent,
                None,
            ));
        }
        let min = i
            .matrix
            .and_then(|m| m.get("minimum_sdk"))
            .and_then(Value::as_str);
        // Per runtime, the workers with no lock where the cloud looks for one.
        let mut unlocked: Vec<(String, Vec<(String, PathBuf)>)> = vec![];
        for (name, container) in m.containers() {
            let Some(dir) = m.path_worker_dir(container) else {
                continue;
            };
            if let (Some(min), Some(v)) = (min, sdk_version(&dir, &root))
                && version_tuple(&v) < version_tuple(min)
            {
                out.push(here(
                    "SDK_TOO_OLD",
                    format!("iii-sdk {v} is older than {min}"),
                    Some(
                        "The deploy would go green and the http group would serve no route.".into(),
                    ),
                    Owner::Agent,
                    Some(rel(i.workspace, &dir)),
                ));
            }
            // The commands that run in this worker's image: its run script, and the release
            // command when the manifest ties it to this worker. (`cloud.build` is one command
            // for the whole project, not tied to a worker's image: not read here.)
            let release = m.cloud_release().filter(|r| r.worker == name);
            let commands = [
                container
                    .pointer("/scripts/run")
                    .and_then(Value::as_str)
                    .map(|c| ("run", c)),
                release.as_ref().map(|r| ("release", r.command.as_str())),
            ];
            // A command that prints every variable puts the secrets in the log.
            for (what, command) in commands.into_iter().flatten() {
                if let Some(part) = prints_environment(command) {
                    out.push(here(
                        "COMMAND_PRINTS_ENVIRONMENT",
                        format!("{name}'s {what} command runs `{part}`"),
                        Some(format!(
                            "This command prints every variable, secrets included, into the log. Its {what} command is `{command}`. Take it out; read the whole log of the run with `iii-cloud::check::read` instead."
                        )),
                        Owner::Agent,
                        Some(rel(i.workspace, &dir)),
                    ));
                }
            }
            let Some(runtime) = worker_runtime(m, &name, &dir, i.plan_workers) else {
                continue;
            };
            let base = runtime_base(&runtime).to_string();
            // Only a runtime the cloud itself declares: not the folder's language guess.
            let declared =
                declared_runtime(m, &name, i.plan_workers).map(|r| runtime_base(&r).to_string());
            for (what, command) in commands.into_iter().flatten() {
                if declared.as_deref() != Some(base.as_str()) {
                    break;
                }
                for tool in tools_missing_in_image(&base, command) {
                    out.push(here(
                        "RUN_COMMAND_NOT_IN_IMAGE",
                        format!("{name} runs with {tool}, but its runtime is {base}"),
                        Some(format!(
                            "The cloud's {base} image has no {tool}: the worker would exit as it starts (127). Its {what} command is `{command}`."
                        )),
                        Owner::Agent,
                        Some(rel(i.workspace, &dir)),
                    ));
                }
            }
            // The cloud installs in the worker's folder when it has a lock of its own, else at the root
            // (`crates/build/src/lib.rs`, `lockfile`): a repository of workers each with its own lock has none at the root.
            if accepted_locks(&base).is_empty()
                || lock_for(&base, &dir).is_some()
                || lock_for(&base, &root).is_some()
            {
                continue;
            }
            match unlocked.iter_mut().find(|(b, _)| *b == base) {
                Some((_, ws)) => ws.push((name.clone(), dir.clone())),
                None => unlocked.push((base.clone(), vec![(name.clone(), dir.clone())])),
            }
        }
        for (base, ws) in unlocked {
            let names: Vec<String> = ws.iter().map(|(n, _)| n.clone()).collect();
            let who = match names.len() {
                1..=3 => crate::check::join_and(&names),
                n => format!("{} and {} more", names[..2].join(", "), n - 2),
            };
            let has = if names.len() == 1 { "has" } else { "have" };
            let found = Lock::ALL
                .iter()
                .find(|l| l.present(&ws[0].1) || l.present(&root))
                .map(|l| l.file());
            out.push(here(
                "RUNTIME_LOCK_MISSING",
                match found {
                    Some(f) => format!("Runs with {base}, but {who} {has} only a {f} lock"),
                    None => format!("Runs with {base}, but {who} {has} no lock"),
                },
                Some(format!(
                    "The cloud installs {base} workers from {}, in the worker's folder or else at the repository's root: nothing would be installed.",
                    accepted_locks(&base)
                        .iter()
                        .map(|l| l.file())
                        .collect::<Vec<_>>()
                        .join(" or ")
                )),
                // The agent's: the install of the package manager the repository already uses
                // writes it; changing the runtime is the only decision, and it has that default.
                Owner::Agent,
                (ws.len() == 1).then(|| rel(i.workspace, &ws[0].1)),
            ));
        }
        if let Some(command) = m.cloud_build()
            && let Some(part) = prints_environment(&command)
        {
            out.push(here(
                "COMMAND_PRINTS_ENVIRONMENT",
                format!("The build command runs `{part}`"),
                Some(format!(
                    "This command prints every variable, secrets included, into the log. The build command is `{command}`. Take it out; read the whole log of the run with `iii-cloud::check::read` instead."
                )),
                Owner::Agent,
                None,
            ));
        }
        let has_release =
            m.cloud_release().is_some() || !i.settings.get("release").is_none_or(Value::is_null);
        if !has_release && let Some((file, cmd)) = migration_in_ci(i.workspace) {
            out.push(here(
                "RELEASE_IN_CI",
                "Migrations run in your CD, not in the cloud".into(),
                Some(format!("{file} runs {cmd}; it moves to cloud.release.")),
                Owner::Agent,
                Some(file),
            ));
        }
        let has_health = m.cloud_healthcheck().is_some()
            || !i.settings.get("healthcheck").is_none_or(Value::is_null);
        if !has_health {
            out.push(here(
                "HEALTHCHECK_MISSING",
                "No healthcheck".into(),
                Some("iii cloud can't tell when your app is up: a deploy shows Ready even when nothing answers. Your agent adds a health path (for example /health) to the compose file.".into()),
                Owner::Agent,
                None,
            ));
        }
        // `${NAME}` with no default and no value here (the run's `.env`, or
        // the folder's env files it fills from), outside resource bindings.
        let env_unread = env_unread(i.workspace, m)
            .map(|why| format!("its `.env` can't be read: {why}"))
            .or_else(|| i.unread.map(str::to_owned));
        let mut env: Vec<String> = worktree_env(i.workspace, m)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        env.extend(i.filled.iter().cloned());
        let first_alias = m
            .database_aliases()
            .into_iter()
            .next()
            .and_then(|(_, a)| a.into_iter().next());
        let (uses, unsupported) = m.variable_uses();
        let empty_defaults = empty_default_variables(m);
        let manifest = rel(i.workspace, &m.file);
        let mut seen: Vec<&str> = vec![];
        for u in &uses {
            // iii cloud sets `IIICLOUD_*` on every deployment and iii sets `III_*`: never the person's.
            if seen.contains(&u.name.as_str())
                || m.binds(&u.name)
                || u.name.starts_with("IIICLOUD_")
                || u.name.starts_with("III_")
            {
                continue;
            }
            let name = u.name.as_str();
            let of_name = || uses.iter().filter(move |x| x.name == name);
            // A database URL is never the person's to give: iii cloud makes the
            // database. `${NAME:-}` reads one from the environment too.
            // A database iii cloud has a value for (the person's own, outside iii cloud) is an
            // ordinary value: the normal rule below applies.
            if database_shaped(name)
                && !i.cloud_set.iter().any(|n| n == name)
                && let Some(read) =
                    of_name().find(|x| x.default.as_deref().is_none_or(str::is_empty))
            {
                seen.push(name);
                let container = read.container.as_str();
                let mut problem = here(
                    "DATABASE_NOT_MANAGED",
                    format!("{name} is not a managed database"),
                    Some(format!(
                        "{container} reads {name} from the environment; iii cloud can create this database."
                    )),
                    Owner::Agent,
                    None,
                );
                problem.fix = Some(database_fix(
                    &manifest,
                    container,
                    name,
                    first_alias.as_deref(),
                ));
                out.push(problem);
                continue;
            }
            // `${NAME:-}` that iii cloud has a value for: the cloud gives it that value, so the run needs it too.
            if of_name().any(|x| x.default.is_none())
                || (i.cloud_set.iter().any(|n| n == name)
                    && empty_defaults.iter().any(|n| n == name))
            {
                seen.push(name);
                if !env.iter().any(|e| e == name) {
                    // Only an empty default that iii cloud has a value for is needed for that reason.
                    let because_cloud_has_it = of_name().all(|x| x.default.is_some());
                    let mut unset = here(
                        "LOCAL_VARIABLE_UNSET",
                        format!("{name} has no value here"),
                        Some(if because_cloud_has_it {
                            format!(
                                "{}, so the run here needs one too: add it to an env file of your folder, or skip it to run it empty.",
                                if database_shaped(name) {
                                    "iii cloud has a value for it, or it is your own database kept outside iii cloud"
                                } else {
                                    "iii cloud has a value for it"
                                }
                            )
                        } else {
                            "The run here needs it: it is not in the run's .env, nor in your folder's .env files."
                                .into()
                        }),
                        Owner::Person,
                        None,
                    );
                    // It may be there.
                    if let Some(why) = &env_unread {
                        unset.title = format!("{name} can't be read here");
                        unset.detail = Some(format!(
                            "The run here needs it, and {why}. Put it in a plain file, or in another env file of your folder."
                        ));
                    }
                    unset.variable = Some(name.to_string());
                    out.push(unset);
                }
            }
        }
        // `${A:?}`, `${A?}`, `${A-x}` reach the container as the text itself.
        let mut said: Vec<&str> = vec![];
        for u in &unsupported {
            if said.contains(&u.written.as_str()) {
                continue;
            }
            said.push(&u.written);
            let mut problem = here(
                "VARIABLE_SYNTAX_UNSUPPORTED",
                format!("{} reaches {} as text", u.written, u.container),
                Some(
                    "iii cloud reads `${NAME}` and `${NAME:-default}` (`${NAME:default}` in config_override); this form is delivered as written."
                        .into(),
                ),
                Owner::Agent,
                Some(manifest.clone()),
            );
            problem.line = u.line;
            out.push(problem);
        }
    }
    out
}

fn rel(workspace: &Path, path: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounded::{alone, worked};

    fn manifest(text: &str) -> Manifest {
        Manifest {
            file: PathBuf::from("/r/worker-compose.yaml"),
            dir: PathBuf::from("/r"),
            root: PathBuf::from("/r"),
            text: text.to_string(),
            yaml: serde_yaml_ng::from_str(text).unwrap(),
        }
    }

    #[test]
    fn an_examples_names_are_read_as_iii_cloud_reads_an_env_file() {
        let text = "# keys\n\nA=\nexport B=\"x\"\n  C = 1\nIII_URL=x\nIII_CLOUD_X=1\nIII_TELEMETRY_ENABLED=0\nIII_OTHER=1\nbad-name=1\nno equals\nA=again\n";
        assert_eq!(example_keys(text), vec!["A", "B", "C", "III_OTHER"]);
    }

    /// iii cloud's plan reads `secret://NAME` and `env://NAME` in a container's `config_override` and
    /// `environment:` as names the environment must have, given to its `secrets` worker with the containers
    /// that name them as readers; a resource worker's are its local connection, which iii cloud replaces.
    #[test]
    fn the_env_file_of_each_container_is_found_on_its_own_line() {
        let m = manifest(concat!(
            "x-env_file: none\n",
            "web: none\n",
            "containers:\n",
            "  api:\n",
            "    # env_file: ./old.env\n",
            "    env_file: ./api.env\n",
            "  \"web\":\n",
            "    worker: path://./web\n",
            "    env_file: ./web.env\n",
            "  jobs:\n",
            "    worker: path://./jobs\n",
        ));
        let lines = m.env_file_lines();
        let found = ["api", "web", "jobs", "none"].map(|name| lines.get(name).copied());
        assert_eq!(found, [Some(6), Some(9), None, None]);
    }

    #[test]
    fn names_read_through_the_secrets_worker_are_read_as_iii_cloud_reads_them() {
        let m = manifest(concat!(
            "containers:\n",
            "  database:\n",
            "    worker: package://database\n",
            "    config_override:\n",
            "      databases:\n",
            "        primary: { password: secret://PG_PASSWORD }\n",
            "  other-db:\n",
            "    worker: package://registry.example/database\n",
            "    config_override: { password: secret://OTHER_DB }\n",
            "  api:\n",
            "    worker: path://./api\n",
            "    environment:\n",
            "      GH_TOKEN: ${GH_TOKEN}\n",
            "      # TOKEN: secret://API_TOKEN\n",
            "      TOKEN: '  Secret://API_TOKEN  '\n",
            "    config_override:\n",
            "      deepkey: { chave_secreta: secret://DEEPKEY_SECRET_KEY }\n",
            "      keys: [ENV://SIGNING_KEY, plain, secret://bad-name, 'x secret://NOT_WHOLE']\n",
            "  web:\n",
            "    worker: path://./web\n",
            "    environment:\n",
            "      KEY: secret://DEEPKEY_SECRET_KEY\n",
            "      GH: secret://GH_TOKEN\n",
            "  vm:\n",
            "    worker: package://sandbox-libkrun\n",
            "    environment: { KEY: secret://VM_KEY }\n",
            "  vm2:\n",
            "    worker: package://api.workers.iii.dev/sandbox-libkrun\n",
            "    config_override: { key: env://VM_KEY }\n",
        ));
        let uses = m.vault_uses();
        let found: Vec<(&str, &str, &str, Option<u32>)> = uses
            .iter()
            .map(|u| {
                (
                    u.name.as_str(),
                    u.container.as_str(),
                    u.vault.as_deref().unwrap(),
                    u.line,
                )
            })
            .collect();
        // Each container's `config_override`, then its `environment:`, as the cloud walks them; another
        // registry's `database` is no resource of iii cloud's.
        assert_eq!(
            found,
            vec![
                ("OTHER_DB", "other-db", "secret://OTHER_DB", Some(9)),
                (
                    "DEEPKEY_SECRET_KEY",
                    "api",
                    "secret://DEEPKEY_SECRET_KEY",
                    Some(17)
                ),
                ("SIGNING_KEY", "api", "env://SIGNING_KEY", Some(18)),
                ("API_TOKEN", "api", "secret://API_TOKEN", Some(15)),
                (
                    "DEEPKEY_SECRET_KEY",
                    "web",
                    "secret://DEEPKEY_SECRET_KEY",
                    Some(17)
                ),
                ("GH_TOKEN", "web", "secret://GH_TOKEN", Some(23)),
            ]
        );
        assert!(m.reads().iter().all(|u| u.default.is_none()));
        // The run takes no name of the vault from its `.env`; one also read as `${NAME}` it still needs.
        assert_eq!(required_variables(&m), vec!["GH_TOKEN"]);
        assert!(m.only_in_vault("DEEPKEY_SECRET_KEY"));
        assert!(!m.only_in_vault("GH_TOKEN"));
        assert!(
            !m.only_in_vault("PG_PASSWORD"),
            "a resource's connection is iii cloud's to replace"
        );
        assert!(!m.only_in_vault("NOT_IN_THE_FILE"));
        // The sandbox adapter is left out, as the cloud leaves it out before it reads anything.
        assert!(!m.only_in_vault("VM_KEY"));
        // One read classifies every name at once, as each `only_in_vault` does.
        assert_eq!(
            vault_only(&m.reads()).into_iter().collect::<Vec<_>>(),
            ["API_TOKEN", "DEEPKEY_SECRET_KEY", "OTHER_DB", "SIGNING_KEY"]
        );
    }

    #[test]
    fn a_vault_reference_is_the_whole_value() {
        assert_eq!(vault_reference("secret://A_1"), Some(("secret", "A_1")));
        assert_eq!(vault_reference(" ENV://b "), Some(("env", "b")));
        assert_eq!(vault_reference("secret://a-b"), None);
        assert_eq!(vault_reference("secret://"), None);
        assert_eq!(vault_reference("vault://A"), None);
        assert_eq!(vault_reference("prefix secret://A"), None);
    }

    #[test]
    fn an_env_file_path_stays_in_the_repository() {
        assert_eq!(
            within_root(Path::new("api/./.env")).as_deref(),
            Some("api/.env")
        );
        assert_eq!(
            within_root(Path::new("api/../.env")).as_deref(),
            Some(".env")
        );
        assert_eq!(within_root(Path::new("../.env")), None);
        assert_eq!(within_root(Path::new("/etc/env")), None);
    }

    #[test]
    fn the_walker_reads_references_as_iii_cloud_does() {
        let m = manifest(concat!(
            "containers:\n",
            "  api:\n",
            "    env:\n",
            "      A: ${A}\n",
            "      B: ${B:-}\n",
            "      C: \"${C:-x} and $${D}\"\n",
            "    # E: ${E}\n",
            "    args: [\"--f=${F}\"]\n",
            "    config_override:\n",
            "      g: ${G:on}\n",
            "  web:\n",
            "    env:\n",
            "      A: ${A:-y}\n",
            "other:\n",
            "  H: ${H}\n",
        ));
        let (uses, bad) = m.variable_uses();
        let got: Vec<(&str, Option<&str>, &str, Option<u32>)> = uses
            .iter()
            .map(|u| {
                (
                    u.name.as_str(),
                    u.default.as_deref(),
                    u.container.as_str(),
                    u.line,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("A", None, "api", Some(4)),
                ("B", Some(""), "api", Some(5)),
                ("C", Some("x"), "api", Some(6)),
                ("F", None, "api", Some(8)),
                ("G", Some("on"), "api", Some(10)),
                ("A", Some("y"), "web", Some(13)),
            ],
            "a comment, `$$` and a reference outside containers are not read"
        );
        assert!(bad.is_empty());
        assert_eq!(required_variables(&m), vec!["A", "F"]);
    }

    #[test]
    fn forms_iii_cloud_delivers_as_text_are_unsupported_not_references() {
        let m = manifest(concat!(
            "containers:\n",
            "  api:\n",
            "    env:\n",
            "      A: ${A:?}\n",
            "      B: ${B?}\n",
            "      C: ${C-x}\n",
            "      D: ${D}\n",
        ));
        let (uses, bad) = m.variable_uses();
        assert_eq!(
            uses.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(),
            vec!["D"]
        );
        assert_eq!(
            bad.iter()
                .map(|b| (b.written.as_str(), b.container.as_str(), b.line))
                .collect::<Vec<_>>(),
            vec![
                ("${A:?}", "api", Some(4)),
                ("${B?}", "api", Some(5)),
                ("${C-x}", "api", Some(6)),
            ]
        );
        let problems = local_checks(&LocalInput {
            workspace: Path::new("/r"),
            manifest: Some(&m),
            filled: &[],
            unread: None,
            cloud_set: &[],
            settings: &serde_json::json!({}),
            matrix: None,
            local_iii: None,
            plan_workers: None,
        });
        let syntax: Vec<&Problem> = problems
            .iter()
            .filter(|p| p.code == "VARIABLE_SYNTAX_UNSUPPORTED")
            .collect();
        assert_eq!(syntax.len(), 3);
        assert_eq!(syntax[0].title, "${A:?} reaches api as text");
        assert_eq!(
            (syntax[0].owner, syntax[0].severity, syntax[0].line),
            (Owner::Agent, Severity::Block, Some(4))
        );
        assert!(
            syntax[0]
                .fix
                .as_deref()
                .is_some_and(|f| f.contains("literal text"))
        );
    }

    /// What `crates/plan/src/variables.rs` does with the same text: a nested
    /// default ends at the first `}`, `<<` is a key like any other (its alias
    /// expanded), only a `config_override` field of the container itself reads
    /// `${A:x}`, and the sandbox adapter is left out.
    #[test]
    fn the_walker_matches_the_cloud_on_nesting_merge_keys_and_the_adapter() {
        let m = manifest(concat!(
            "common: &common\n",
            "  C: ${C:c}\n",
            "  D: ${D:-d}\n",
            "containers:\n",
            "  api:\n",
            "    environment:\n",
            "      A: ${A:-${B}}\n",
            "      <<: *common\n",
            "    config_override:\n",
            "      <<: *common\n",
            "  web:\n",
            "    <<:\n",
            "      config_override:\n",
            "        E: ${E:e}\n",
            "  vm:\n",
            "    worker: package://sandbox-libkrun\n",
            "    environment:\n",
            "      F: ${F}\n",
            "  vm2:\n",
            "    worker: package://api.workers.iii.dev/sandbox-libkrun\n",
            "    environment:\n",
            "      G: ${G}\n",
            "  vm3:\n",
            "    worker: package://sandbox-libkrun@1.0.0\n",
            "    environment:\n",
            "      H: ${H}\n",
        ));
        let got: Vec<(String, Option<String>, String)> = m
            .variable_uses()
            .0
            .into_iter()
            .map(|u| (u.name, u.default, u.container))
            .collect();
        let row = |n: &str, d: Option<&str>, c: &str| {
            (n.to_string(), d.map(str::to_string), c.to_string())
        };
        assert_eq!(
            got,
            vec![
                row("A", Some("${B"), "api"),
                row("D", Some("d"), "api"),
                row("C", Some("c"), "api"),
                row("D", Some("d"), "api"),
                row("H", None, "vm3"),
            ]
        );
    }

    /// The fixture the page's `parseEnv` port is tested on too.
    #[test]
    fn parse_env_reads_a_dotenv_as_the_console_does() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/fixtures/env-parse.json")).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let text = case["text"].as_str().unwrap();
            let expected: Vec<(String, String)> = case["expected"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    (
                        e["name"].as_str().unwrap().to_string(),
                        e["value"].as_str().unwrap().to_string(),
                    )
                })
                .collect();
            assert_eq!(parse_env(text), expected, "{text:?}");
        }
    }

    /// A repository that somebody else wrote: its files lead to a pipe, to a device that never ends, or say more than
    /// they are.
    #[test]
    fn a_repository_that_would_hold_this_up_or_fill_the_memory_is_left_out() {
        const FILES: [&str; 10] = [
            "worker-compose.yaml",
            "iii.worker.yaml",
            ".env",
            "package.json",
            "package-lock.json",
            "Cargo.lock",
            "uv.lock",
            "pyproject.toml",
            "requirements.txt",
            ".github/workflows/ci.yml",
        ];
        for device in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_path_buf();
            std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
            let pipe = root.join("pipe");
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            assert!(made.unwrap().success());
            for file in FILES {
                let to = if device {
                    Path::new("/dev/zero")
                } else {
                    &pipe
                };
                std::os::unix::fs::symlink(to, root.join(file)).unwrap();
            }
            for args in [&["init", "-q"][..], &["add", "."]] {
                let mut git = std::process::Command::new("git");
                let done = git.args(args).current_dir(&root).status();
                assert!(done.unwrap().success());
            }
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let m = Manifest {
                    file: root.join("worker-compose.yaml"),
                    dir: root.clone(),
                    root: root.clone(),
                    text: String::new(),
                    yaml: Value::Null,
                };
                assert!(Manifest::load(&root, None).is_none());
                let why = Manifest::left_out(&root, "worker-compose.yaml").unwrap();
                assert_eq!(
                    why,
                    "worker-compose.yaml can't be read: it is not a plain file."
                );
                assert!(own_file(&root).is_none());
                assert!(worktree_env(&root, &m).is_empty());
                assert_eq!(sdk_version(&root, &root), None);
                assert_eq!(migration_in_ci(&root), None);
                assert!(crate::handoff::compose_files(&root).is_empty());
                done.send(()).unwrap();
            });
            let ended = wait.recv_timeout(std::time::Duration::from_secs(20));
            assert_eq!(ended, Ok(()), "device: {device}");
        }
    }

    #[test]
    fn a_compose_file_that_stands_for_a_huge_one_is_left_out_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let write = |text: &str| std::fs::write(dir.path().join("worker-compose.yaml"), text);
        let names = vec!["*a"; 20_000].join(",");
        let text = "A".repeat(400_000);
        for (file, why) in [
            (format!("x: &a {text}\ny: [{names}]\n"), Some("too large")),
            (
                format!("a: {}{}\n", "[".repeat(5_000), "]".repeat(5_000)),
                Some("one inside the other"),
            ),
            (format!("# {}", "x".repeat(5 << 20)), Some("too large")),
            ("containers: [".into(), None),
        ] {
            write(&file).unwrap();
            assert!(Manifest::load(dir.path(), None).is_none());
            let told = Manifest::left_out(dir.path(), "worker-compose.yaml");
            assert_eq!(told.is_some(), why.is_some(), "{told:?}");
            assert!(told.is_none_or(|told| told.contains(why.unwrap())));
        }
        // As many parts as are looked for, and one more.
        let _alone = alone();
        let started = worked();
        let refs = |n: usize| (0..n).map(|i| format!("${{A{i}}}")).collect::<String>();
        let each = |n: usize, of: &str| {
            let one = |i| format!("  c{i}:\n    {of}\n");
            format!("containers:\n{}", (0..n).map(one).collect::<String>())
        };
        let list = |n: usize| format!("env_file: [{}]", vec!["none"; n].join(","));
        for (file, most) in [
            (
                &(|n| each(1, &format!("args: \"{}\"", refs(n)))) as &dyn Fn(usize) -> String,
                NAMES,
            ),
            (&|n| each(n, "scale: 1"), CONTAINERS),
            (&|n| each(1, &list(n)), ENV_FILES),
            (&|n| each(n, "env_file: none"), ENV_FILES),
        ] {
            write(&file(most)).unwrap();
            let m = Manifest::load(dir.path(), None).unwrap();
            assert!(m.reads().len() <= NAMES && required_variables(&m).len() <= NAMES);
            write(&file(most + 1)).unwrap();
            assert!(Manifest::load(dir.path(), None).is_none(), "{most}");
            let why = Manifest::left_out(dir.path(), "worker-compose.yaml").unwrap();
            assert!(why.contains("too many"), "{why}");
        }
        // An address in a text is no name of a setting; a secret of the vault is one.
        let urls = |of: &str, n: usize| {
            let each: String = (0..n).map(|i| format!("      - {of}{i}\n")).collect();
            format!("containers:\n  a:\n    config_override:\n{each}")
        };
        for (file, read) in [
            (urls("https://a.example/", 3 * NAMES), true),
            (urls("secret://A", NAMES), true),
            (urls("secret://A", NAMES + 1), false),
        ] {
            write(&file).unwrap();
            assert_eq!(Manifest::load(dir.path(), None).is_some(), read);
        }
        // Many that don't end, where nothing but the search for their line sees them; the one after them is found.
        for ends in ["", "}"] {
            let open = "${".repeat(1_500_000);
            let file = format!("containers:\n  a:\n    b: c # {open}{ends}\n    d: ${{D}}\n");
            write(&file).unwrap();
            let uses = Manifest::load(dir.path(), None).unwrap().reads();
            assert_eq!((uses.len(), uses[0].line), (1, Some(4)));
        }
        // Nor does one that doesn't end hide the one after it on its line.
        write("containers:\n  a:\n    environment: {A: \"x ${\", B: \"${D}\"}\n").unwrap();
        let uses = Manifest::load(dir.path(), None).unwrap().reads();
        let named = uses.iter().find(|u| u.name == "D").unwrap();
        assert_eq!(named.line, Some(3));
        write("containers:\n  a:\n    environment: {A: \"x ${\", B: \"${D:?${E}}\"}\n").unwrap();
        let bad = Manifest::load(dir.path(), None).unwrap().variable_uses().1;
        assert!(bad.iter().any(|b| b.written == "${D:?${E}"), "none");
        assert!(bad.iter().all(|b| b.line == Some(3)));
        // And a `.env` with a name on each of its lines.
        write("containers: {}\n").unwrap();
        let m = Manifest::load(dir.path(), None).unwrap();
        let env: String = (0..100_000).map(|i| format!("A{i}={i}\n")).collect();
        std::fs::write(dir.path().join(".env"), env).unwrap();
        assert_eq!(worktree_env(dir.path(), &m).len(), 100_000);
        assert!(worked() - started < 30.0, "{}", worked() - started);
        // Parts that are named again, as people do.
        write(
            "x: &a {CITY: Natal}\ncontainers: {shop: {environment: *a}, van: {environment: *a}}\n",
        )
        .unwrap();
        let m = Manifest::load(dir.path(), None).unwrap();
        assert_eq!(m.containers().len(), 2);
        assert_eq!(Manifest::left_out(dir.path(), "worker-compose.yaml"), None);
    }
}
