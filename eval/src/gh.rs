//! Thin wrappers over the `gh` and `git` binaries. Auth is gh's own.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::store::{ApiError, R};

fn tail(s: &str, n: usize) -> String {
    let t = s.trim();
    let skip = t.chars().count().saturating_sub(n);
    t.chars().skip(skip).collect()
}

/// Run `bin args` (in `cwd`), return stdout. A failure carries the stderr tail.
pub async fn exec(bin: &str, cwd: Option<&Path>, args: &[&str]) -> R<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(Stdio::null()).kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = tokio::time::timeout(Duration::from_secs(600), cmd.output())
        .await
        .map_err(|_| {
            ApiError::new(
                "command_timeout",
                format!("{bin} {}: timed out", args.join(" ")),
            )
        })?
        .map_err(|e| ApiError::new("command_failed", format!("{bin}: {e}")))?;
    if !out.status.success() {
        let label: Vec<&str> = args.iter().take(3).copied().collect();
        return Err(ApiError::new(
            "command_failed",
            format!(
                "{bin} {}: {}",
                label.join(" "),
                tail(&String::from_utf8_lossy(&out.stderr), 500)
            ),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub async fn gh(bin: &str, args: &[&str]) -> R<String> {
    exec(bin, None, args).await
}

pub async fn git(dir: &Path, args: &[&str]) -> R<String> {
    exec("git", Some(dir), args).await
}

/// `gh api <path>` parsed as JSON.
pub async fn api_json(bin: &str, path: &str, extra: &[&str]) -> R<serde_json::Value> {
    let mut args = vec!["api", path];
    args.extend_from_slice(extra);
    Ok(serde_json::from_str(&gh(bin, &args).await?)?)
}

/// A file of a repository at its default branch, raw.
pub async fn raw_file(bin: &str, repo: &str, path: &str) -> R<String> {
    gh(
        bin,
        &[
            "api",
            &format!("repos/{repo}/contents/{path}"),
            "-H",
            "Accept: application/vnd.github.raw",
        ],
    )
    .await
}

/// Run `bin args` with stdout going to `path` (binary-safe, for `gh api .../zip`).
pub async fn gh_to_file(bin: &str, args: &[&str], path: &Path) -> R<()> {
    let file = std::fs::File::create(path)?;
    let out = tokio::time::timeout(
        Duration::from_secs(600),
        Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| ApiError::new("command_failed", format!("{bin}: {e}")))?
            .wait_with_output(),
    )
    .await
    .map_err(|_| ApiError::new("command_timeout", format!("{bin}: timed out")))?
    .map_err(|e| ApiError::new("command_failed", format!("{bin}: {e}")))?;
    if !out.status.success() {
        return Err(ApiError::new(
            "command_failed",
            format!(
                "{bin} {}: {}",
                args.join(" "),
                tail(&String::from_utf8_lossy(&out.stderr), 500)
            ),
        ));
    }
    Ok(())
}
