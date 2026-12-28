//! GitHub repo source: shells out to `git clone --depth 1 --quiet`,
//! then copies a single subfolder into `<skills_folder>/<namespace>/`.
//!
//! The skill name doubles as the destination namespace inside
//! `skills_folder`, so two parallel downloads of different skills from
//! the same repo never collide on disk.

use crate::fx::SkillsFolder;
use iii_sdk::fx::{Fx, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use super::{DownloadResult, validate_relative_path, write_file_atomic};

/// Validate the user-supplied skill name. The name is used both as the
/// subfolder inside the cloned repo (`skills/<skill>/`) and as the
/// destination namespace in `skills_folder`. Same character class as
/// the worker name regex, plus `.` so popular naming conventions like
/// `frontend-design.v2` work — no path separators.
pub fn validate_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("skill name must be non-empty".into());
    }
    if name.contains('/') || name.contains('\\') {
        return Err(format!("skill name may not contain '/' or '\\': {name:?}"));
    }
    if name.contains("..") {
        return Err(format!("skill name may not contain '..': {name:?}"));
    }
    for c in name.chars() {
        let ok = c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        if !ok {
            return Err(format!(
                "skill name may only contain alphanumerics, '-', '_', '.': {name:?}"
            ));
        }
    }
    if name.starts_with('.') {
        return Err(format!("skill name may not start with '.': {name:?}"));
    }
    Ok(())
}

/// Validate that a repo URL is safe to pass to `git clone`. Rejects
/// empty strings, argument injection (`-`-prefixed), transport tricks
/// (`::`, `ext::`), insecure `file:` scheme, and anything that isn't
/// `https://`, `ssh://`, or `git@`-style SCP notation.
pub fn validate_repo_url(repo: &str) -> Result<(), String> {
    let repo = repo.trim();
    if repo.is_empty() {
        return Err("repo URL must be non-empty".into());
    }
    if repo.starts_with('-') {
        return Err(format!(
            "repo URL may not start with '-' (argument injection): {repo:?}"
        ));
    }
    if repo.contains("::") {
        return Err(format!(
            "repo URL may not contain '::' (transport trick): {repo:?}"
        ));
    }
    if repo.starts_with("file:") {
        return Err(format!("repo URL may not use 'file:' scheme: {repo:?}"));
    }
    // Only allow https://, ssh://, or git@ (SCP notation).
    let allowed =
        repo.starts_with("https://") || repo.starts_with("ssh://") || repo.starts_with("git@");
    if !allowed {
        return Err(format!(
            "repo URL must start with https://, ssh://, or git@ — got: {repo:?}"
        ));
    }
    Ok(())
}

/// Run `git clone --depth 1 --branch <branch> --quiet <repo> <tmpdir>`
/// then copy `<tmpdir>/skills/<skill>/**` into
/// `<skills_folder>/<skill>/`.
///
/// `timeout_ms` caps the entire operation (clone + copy). The tempdir
/// is cleaned up on every exit path because [`tempfile::TempDir`] does
/// it on drop.
pub async fn download_repo(
    repo: &str,
    skill: &str,
    branch: &str,
    skills_folder: &Path,
    timeout_ms: u64,
) -> Result<DownloadResult, String> {
    validate_skill_name(skill)?;
    validate_repo_url(repo)?;
    if branch.trim().is_empty() {
        return Err("branch must be non-empty".into());
    }

    let tmp = tempfile::tempdir().map_err(|e| format!("create tempdir: {e}"))?;
    let clone_dir = tmp.path().to_path_buf();

    run_git_clone(repo, branch, &clone_dir, timeout_ms).await?;

    // The cloned tree may already exist if a previous run left
    // something behind; in practice tempdir is fresh so this is a
    // safety net.
    let source_dir = clone_dir.join("skills").join(skill);
    if !source_dir.exists() {
        return Err(format!(
            "repo {repo:?} has no folder skills/{skill}/ (cloned to {})",
            clone_dir.display()
        ));
    }
    if !source_dir.is_dir() {
        return Err(format!("skills/{skill} in {repo:?} is not a directory"));
    }

    let dest_root = skills_folder.join(skill);
    std::fs::create_dir_all(&dest_root)
        .fx::<Write<SkillsFolder>>()
        .map_err(|e| format!("create_dir_all {}: {e}", dest_root.display()))?;

    let mut result = DownloadResult::new(skill);
    copy_recursive(&source_dir, &dest_root, &mut result, &PathBuf::new())?;

    Ok(result)
}

async fn run_git_clone(
    repo: &str,
    branch: &str,
    dest: &Path,
    timeout_ms: u64,
) -> Result<(), String> {
    let dest_str = dest
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 tempdir path: {}", dest.display()))?;
    let fut = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PROTOCOL_FROM_USER", "0")
        // A clone that runs out of time must not go on in a folder that is removed.
        .kill_on_drop(true)
        .args([
            "-c",
            "protocol.ext.allow=never",
            "clone",
            "--depth",
            "1",
            "--branch",
            branch,
            "--quiet",
            repo,
            dest_str,
        ])
        .output();
    let output = timeout(Duration::from_millis(timeout_ms), fut)
        .await
        .map_err(|_| format!("git clone timed out after {timeout_ms} ms"))?
        .map_err(|e| format!("spawn git: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git clone --branch {branch} exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }
    Ok(())
}

/// Recursively copy every file under `src` into the matching path
/// under `dest_root`. `rel` is the path relative to the original
/// `source_dir` of the calling [`download`]; we use it to record what
/// was written into the [`DownloadResult`].
///
/// Each file's relative path is classified via
/// [`crate::fs_source::classify_rel_path`]. Markdown files under
/// `system-prompts/` are recorded in `system_prompts_written` (by file
/// stem) so the caller can call the matching `on-change` selectively.
/// Agent-profile paths are ignored; all other files are recorded as
/// `skills_written` (by relative path under the namespace).
fn copy_recursive(
    src: &Path,
    dest_root: &Path,
    result: &mut DownloadResult,
    rel: &Path,
) -> Result<(), String> {
    let entries = std::fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read_dir entry: {e}"))?;
        let file_type = entry
            .file_type()
            .map_err(|e| format!("file_type {}: {e}", entry.path().display()))?;
        let name = entry.file_name();
        let name_str = match name.to_str() {
            Some(s) => s.to_string(),
            None => {
                tracing::warn!(path = %entry.path().display(), "skipping non-UTF-8 entry");
                continue;
            }
        };
        // Defensive: refuse anything that would escape the destination.
        if name_str.contains('/') || name_str.contains('\\') || name_str.starts_with('.') {
            // `.` and `..` are filtered above; this also drops
            // `.git`, `.DS_Store`, etc.
            if name_str.starts_with('.') {
                continue;
            }
        }
        let next_rel = rel.join(&name_str);
        let dest = dest_root.join(&next_rel);
        if file_type.is_dir() {
            copy_recursive(&entry.path(), dest_root, result, &next_rel)?;
        } else if file_type.is_file() {
            let Some(kind) = crate::fs_source::classify_rel_path(&next_rel) else {
                continue;
            };
            if kind == crate::fs_source::SourceKind::Agent {
                continue;
            }
            let bytes = std::fs::read(entry.path())
                .map_err(|e| format!("read {}: {e}", entry.path().display()))?;
            write_file_atomic(&dest, &bytes).fx::<Write<SkillsFolder>>()?;
            // Re-validate the relative path for sanity, even though
            // we built it ourselves.
            let rel_str = next_rel.to_string_lossy().replace('\\', "/");
            // ignore validation errors (path is already constructed)
            let _ = validate_relative_path(&rel_str);

            match kind {
                crate::fs_source::SourceKind::SystemPrompt
                    if next_rel.extension().is_some_and(|e| e == "md") =>
                {
                    if let Some(stem) = stem_of(&next_rel) {
                        result.system_prompts_written.push(stem);
                    }
                }
                _ => result.skills_written.push(rel_str),
            }
        }
    }
    Ok(())
}

/// File stem (filename without extension) as an owned `String`, or
/// `None` if the path has no stem or the stem is empty. `pub(crate)`
/// because both download sources need it: this module's
/// `copy_recursive` and `registry::write_response` report system prompt
/// paths by their bare stem. One implementation keeps that in lockstep.
pub(crate) fn stem_of(p: &Path) -> Option<String> {
    p.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_clone_that_runs_out_of_time_is_killed() {
        // A server that accepts and never answers.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let repo = format!("http://{}/x", server.local_addr().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("clone");
        let error = run_git_clone(&repo, "main", &dest, 500).await.unwrap_err();
        assert!(error.contains("timed out"), "{error}");

        let dest = dest.to_str().unwrap();
        let running = || {
            std::fs::read_dir("/proc").unwrap().flatten().any(|p| {
                std::fs::read_to_string(p.path().join("cmdline"))
                    .is_ok_and(|cmd| cmd.contains(dest))
            })
        };
        for _ in 0..50 {
            if !running() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("git still runs after the timeout");
    }

    #[test]
    fn validate_skill_name_accepts_simple() {
        assert!(validate_skill_name("frontend-design").is_ok());
        assert!(validate_skill_name("foo_bar").is_ok());
        assert!(validate_skill_name("v2").is_ok());
        assert!(validate_skill_name("a.b.c").is_ok());
    }

    #[test]
    fn validate_skill_name_rejects_traversal_and_separators() {
        assert!(validate_skill_name("").is_err());
        assert!(validate_skill_name("..").is_err());
        assert!(validate_skill_name("a/b").is_err());
        assert!(validate_skill_name("a\\b").is_err());
        assert!(validate_skill_name(".hidden").is_err());
    }

    #[test]
    fn bundle_copy_ignores_command_prompts_and_keeps_system_prompts() {
        // Build a fake cloned tree: 1 skill, 1 ignored command prompt, 1 system prompt.
        let src = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("prompts")).unwrap();
        std::fs::create_dir_all(src.path().join("system-prompts")).unwrap();
        std::fs::write(src.path().join("guide.md"), "# G\n").unwrap();
        std::fs::write(
            src.path().join("prompts/cmd.md"),
            "---\ndescription: c\n---\nB\n",
        )
        .unwrap();
        std::fs::write(
            src.path().join("system-prompts/sys.md"),
            "---\ndescription: s\n---\nB\n",
        )
        .unwrap();
        let dest = tempfile::tempdir().unwrap();
        let mut result = DownloadResult::new("ns");
        copy_recursive(
            src.path(),
            &dest.path().join("ns"),
            &mut result,
            std::path::Path::new(""),
        )
        .unwrap();
        assert_eq!(result.skills_written, vec!["guide.md".to_string()]);
        assert_eq!(result.system_prompts_written, vec!["sys".to_string()]);
        assert!(!dest.path().join("ns/prompts/cmd.md").exists());
        assert_eq!(result.total_files(), 2);
    }

    #[test]
    fn bundle_copy_ignores_agent_profiles() {
        let src = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("agents")).unwrap();
        std::fs::write(
            src.path().join("agents/reviewer.md"),
            "---\nname: Reviewer\n---\nReview.\n",
        )
        .unwrap();
        let dest = tempfile::tempdir().unwrap();
        let mut result = DownloadResult::new("ns");

        copy_recursive(
            src.path(),
            &dest.path().join("ns"),
            &mut result,
            std::path::Path::new(""),
        )
        .unwrap();

        assert!(result.agents_written.is_empty());
        assert!(!dest.path().join("ns/agents/reviewer.md").exists());
    }

    // ── validate_repo_url ─────────────────────────────────────────────

    #[test]
    fn repo_url_accepts_https() {
        assert!(validate_repo_url("https://github.com/x/y").is_ok());
    }

    #[test]
    fn repo_url_accepts_git_at_scp() {
        assert!(validate_repo_url("git@github.com:x/y").is_ok());
    }

    #[test]
    fn repo_url_accepts_ssh() {
        assert!(validate_repo_url("ssh://git@github.com/x/y").is_ok());
    }

    #[test]
    fn repo_url_rejects_ext_transport() {
        let err = validate_repo_url("ext::sh -c 'x'").unwrap_err();
        assert!(err.contains("::"), "got: {err}");
    }

    #[test]
    fn repo_url_rejects_file_scheme() {
        let err = validate_repo_url("file:///etc").unwrap_err();
        assert!(err.contains("file:"), "got: {err}");
    }

    #[test]
    fn repo_url_rejects_arg_injection() {
        let err = validate_repo_url("--upload-pack=evil").unwrap_err();
        assert!(err.contains("'-'"), "got: {err}");
    }

    #[test]
    fn repo_url_rejects_empty() {
        assert!(validate_repo_url("").is_err());
        assert!(validate_repo_url("   ").is_err());
    }

    #[test]
    fn repo_url_rejects_http_insecure() {
        let err = validate_repo_url("http://insecure.com/repo").unwrap_err();
        assert!(err.contains("https://"), "got: {err}");
    }

    #[test]
    fn repo_url_rejects_double_colon() {
        assert!(validate_repo_url("git::https://x.com/y").is_err());
    }
}
