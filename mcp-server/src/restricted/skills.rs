//! Verify the same bytes we serve, before binding the listener. Neither a client argument nor
//! directory's merged view of project skills participates in path resolution.
use super::Policy;
#[cfg(unix)]
use serde::Deserialize;
#[cfg(not(unix))]
use std::path::Path;

#[cfg(unix)]
#[derive(Deserialize)]
struct FrontMatter {
    #[serde(default, rename = "disable-model-invocation")]
    disabled: bool,
}

#[cfg(unix)]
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

#[cfg(not(unix))]
pub(super) fn load(_: &Path, _: &str) -> anyhow::Result<Policy> {
    anyhow::bail!("restricted bundles require Unix descriptor-relative file access")
}

#[cfg(unix)]
pub(super) use bundle::load;

#[cfg(unix)]
mod bundle {
    use super::{Policy, enabled_body, valid_id};
    use anyhow::{Result, ensure};
    use rustix::fs::{Dir, Mode, OFlags, open, openat};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Component, Path};

    const SKILL_LIMIT: u64 = 64 * 1024;
    const POLICY_LIMIT: u64 = 4 * 1024 * 1024;
    const BINARY_LIMIT: u64 = 256 * 1024 * 1024;

    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY
    }

    fn directory(parent: &File, name: &str) -> Result<File> {
        Ok(openat(parent, name, flags() | OFlags::DIRECTORY, Mode::empty())?.into())
    }

    fn root(path: &Path) -> Result<File> {
        let start = if path.is_absolute() { "/" } else { "." };
        let mut dir = File::from(open(start, flags() | OFlags::DIRECTORY, Mode::empty())?);
        for part in path.components() {
            match part {
                Component::RootDir | Component::CurDir => (),
                Component::Normal(name) => {
                    dir = openat(&dir, name, flags() | OFlags::DIRECTORY, Mode::empty())?.into();
                }
                _ => anyhow::bail!("invalid bundle path"),
            }
        }
        Ok(dir)
    }

    fn entries(dir: &File) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_str()?;
            if name != "." && name != ".." {
                names.insert(name.to_owned());
            }
        }
        Ok(names)
    }

    // All names are a single literal component or a validated worker id.
    // Never reopen a pathname after checking it. Bound even a growing file.
    fn read(parent: &File, name: &str, max: u64) -> Result<(u32, Vec<u8>)> {
        let file = File::from(openat(parent, name, flags(), Mode::empty())?);
        read_opened(file, max)
    }

    fn read_opened(mut file: File, max: u64) -> Result<(u32, Vec<u8>)> {
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.nlink() == 1 && meta.len() <= max,
            "invalid bundle file"
        );
        let mut bytes = Vec::new();
        (&mut file).take(max + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == meta.len() && file.metadata()?.nlink() == 1,
            "bundle file changed"
        );
        Ok((meta.mode() & 0o7777, bytes))
    }

    fn hash_dir(hash: &mut Sha256, name: &str, dir: &File) -> Result<()> {
        hash.update(format!("D {name} {:o}\n", dir.metadata()?.mode() & 0o7777));
        Ok(())
    }

    fn hash_file(hash: &mut Sha256, name: &str, (mode, bytes): (u32, Vec<u8>)) -> Vec<u8> {
        hash.update(format!("F {name} {mode:o} {:x}\n", Sha256::digest(&bytes)));
        bytes
    }

    pub(in crate::restricted) fn load(path: &Path, expected: &str) -> Result<Policy> {
        ensure!(
            path.file_name().is_some_and(|n| n == "seed.yaml"),
            "expected seed.yaml"
        );
        let dir = root(path.parent().unwrap_or(Path::new(".")))?;
        let mut names = entries(&dir)?;
        names.remove(".commit");
        if names.remove(".content-sha256") {
            let (_, recorded) = read(&dir, ".content-sha256", 65)?;
            ensure!(
                recorded == format!("{expected}\n").as_bytes(),
                "recorded bundle digest differs"
            );
        }
        ensure!(
            names == BTreeSet::from(["mcp-server".into(), "seed.yaml".into(), "skills".into()]),
            "unexpected bundle contents"
        );
        let mut hash = Sha256::new();
        hash_file(
            &mut hash,
            "mcp-server",
            read(&dir, "mcp-server", BINARY_LIMIT)?,
        );
        let seed = hash_file(
            &mut hash,
            "seed.yaml",
            read(&dir, "seed.yaml", POLICY_LIMIT)?,
        );
        let skills = directory(&dir, "skills")?;
        hash_dir(&mut hash, "skills", &skills)?;
        let names = entries(&skills)?;
        ensure!(
            names.len() <= 1024 && names.iter().all(|id| valid_id(id)),
            "invalid skill id or count"
        );
        // Sorted entries in each directory, then descend in the same order.
        let mut snapshot = Vec::new();
        for id in names {
            let worker = directory(&skills, &id)?;
            hash_dir(&mut hash, &format!("skills/{id}"), &worker)?;
            ensure!(
                entries(&worker)? == BTreeSet::from(["SKILL.md".into()]),
                "unexpected skill contents"
            );
            let (mode, bytes) = read(&worker, "SKILL.md", SKILL_LIMIT)?;
            snapshot.push((id, mode, bytes));
        }
        for (id, mode, bytes) in &snapshot {
            hash.update(format!(
                "F skills/{id}/SKILL.md {mode:o} {:x}\n",
                Sha256::digest(bytes)
            ));
        }
        ensure!(
            format!("{:x}", hash.finalize()) == expected,
            "restricted bundle checksum mismatch"
        );
        let mut policy: Policy = serde_yaml_ng::from_slice(&seed)?;
        let workers = policy.reads.values().collect::<BTreeSet<_>>();
        for (id, _, bytes) in snapshot {
            ensure!(workers.contains(&id), "skill outside the read map");
            let doc = String::from_utf8(bytes)?.replace("\r\n", "\n");
            if let Some(body) = enabled_body(&doc) {
                policy.skills.insert(id, body.to_owned());
            }
        }
        Ok(policy)
    }

    #[test]
    fn a_path_swapped_after_open_cannot_supply_the_bytes() {
        use std::fs;
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let file = dir.join("SKILL.md");
        fs::write(&file, b"packed").unwrap();
        let handle = File::open(&file).unwrap();
        fs::rename(&file, dir.join("moved")).unwrap();
        fs::write(&file, b"forged").unwrap();
        assert_eq!(read_opened(handle, SKILL_LIMIT).unwrap().1, b"packed");
        fs::remove_dir_all(dir).unwrap();
    }
}
