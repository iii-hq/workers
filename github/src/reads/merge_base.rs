//! The commit at which the branch of a pull request left the one it goes into.
//! That, and not the other branch as it is now, is what GitHub compares it with
//! (docs.github.com, "Three-dot Git diff comparison").

use std::sync::LazyLock;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::facts::some;
use super::gh::{Repo, failure, rest};
use super::kept::Kept;
use super::who::answered;
use crate::config::Config;

/// Between two commits it never changes.
const ALWAYS: Duration = Duration::from_secs(24 * 60 * 60);

static KEPT: LazyLock<Kept<String>> = LazyLock::new(Kept::new);

/// Costs a REST request the first time, and no points.
pub(crate) async fn merge_base(
    cfg: &Config,
    repo: &Repo,
    base: &str,
    head: &str,
) -> Result<String, Error> {
    let host = repo.host.as_deref();
    let of = json!([repo.lower().full(), base, head]);
    let got = answered(&KEPT, cfg, host, &of, false, || async {
        let at = |page: u8| {
            let path = repo.path(&format!("compare/{base}...{head}?per_page=1&page={page}"));
            async move { rest(cfg, host, &path).await }
        };
        let sha = |said: &Value| some(&said["merge_base_commit"]["sha"]);
        // Only the first page has the files, up to 300 with their patches. That
        // the second one names the commit too, GitHub does not promise.
        let second = at(2).await.ok();
        let sha = match second.as_ref().and_then(sha) {
            Some(sha) => Some(sha),
            None => sha(&at(1).await?),
        };
        let why = "GitHub did not say where the branch began";
        let sha = sha.ok_or_else(|| failure("github_error", why))?;
        Ok((sha, ALWAYS))
    })
    .await?;
    Ok((*got.value).clone())
}
