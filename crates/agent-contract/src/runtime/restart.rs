use super::{Command, Context, Duration, Result, Stack, ensure, sleep, timeout};
use crate::{Suite, discovery};

const SUBJECT: &str = "worker under test";

impl Stack {
    pub(super) fn launch_subject(&mut self) -> Result<()> {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!("exec {}", self.worker));
        self.children
            .launch(SUBJECT, &mut cmd, self.dir.path(), &self.url)
    }

    async fn interrupt(&mut self, id: &str) -> Result<()> {
        let children = &mut self.children.0;
        let (name, child) = children.last_mut().context("no worker to restart")?;
        ensure!(
            name.as_str() == SUBJECT,
            "the chat worker isn't the last program"
        );
        ensure!(
            child.try_wait()?.is_none(),
            "the worker quit before the interruption"
        );
        child.kill()?;
        child.wait()?;
        children.pop();
        // See the gap so a stale registration cannot stand in for a new one.
        let turn = format!("{id}::harness::turn");
        timeout(Duration::from_secs(6), async {
            while self.functions().await?.contains(&turn) {
                sleep(Duration::from_millis(30)).await
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("the old connection did not go away")??;
        self.launch_subject()
    }
}

impl Suite<'_> {
    pub(crate) async fn relaunch(&mut self) -> Result<()> {
        self.stack.interrupt(self.id).await?;
        self.features = discovery::check(&mut self.stack, self.id).await?;
        Ok(())
    }
}
