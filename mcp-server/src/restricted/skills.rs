//! Snapshot immutable operator files once. Neither a client argument nor
//! directory's merged view of project skills participates in path resolution.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
struct FrontMatter {
    #[serde(default, rename = "disable-model-invocation")]
    disabled: bool,
}

fn enabled_body(doc: &str) -> Option<&str> {
    let yaml = doc.strip_prefix("---\n")?;
    let (meta, body) = yaml.split_once("\n---\n")?;
    let meta: FrontMatter = serde_yaml_ng::from_str(meta).ok()?;
    (!meta.disabled).then_some(body)
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn packed_dir(path: &Path) -> anyhow::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => anyhow::bail!("invalid packed skill directory"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn load(
    policy: &Path,
    reads: &BTreeMap<String, String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut docs = BTreeMap::new();
    let parent = policy
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let root = parent.join("skills");
    if !packed_dir(&root)? {
        return Ok(docs);
    }
    anyhow::ensure!(root.canonicalize()? == root, "invalid packed skills root");
    for id in reads.values().collect::<BTreeSet<_>>() {
        anyhow::ensure!(valid_id(id), "invalid skill id");
        let dir = root.join(id);
        if !packed_dir(&dir)? {
            continue;
        }
        let file = dir.join("SKILL.md");
        let resolved = file.canonicalize()?;
        anyhow::ensure!(
            file.symlink_metadata()?.is_file() && resolved.starts_with(&root) && resolved == file,
            "invalid skill file"
        );
        let doc = fs::read_to_string(resolved)?.replace("\r\n", "\n");
        if let Some(body) = enabled_body(&doc) {
            docs.insert(id.clone(), body.to_owned());
        }
    }
    Ok(docs)
}
