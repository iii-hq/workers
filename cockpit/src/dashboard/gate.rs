//! Whether this worker keeps the Dashboard yet. Until it does, a call waits a
//! moment for it, and is refused with the reason.

use std::time::Duration;

use tokio::sync::watch;

use crate::dashboard::keeper::unavailable;
use crate::dashboard::records::Unavailable;
use crate::dashboard::refusal::Refusal;

/// How long a call waits. Most callers wait longer, and read the reason.
const PATIENCE: Duration = Duration::from_secs(8);

/// Shut, for a reason, or open. It opens once.
pub struct Gate(watch::Sender<Option<String>>);

impl Default for Gate {
    fn default() -> Self {
        Self(watch::Sender::new(None))
    }
}

impl Gate {
    pub fn shut(&self, why: impl Into<String>) {
        self.0.send_replace(Some(why.into()));
    }

    pub fn open(&self) {
        self.0.send_replace(None);
    }

    pub fn is_open(&self) -> bool {
        self.0.borrow().is_none()
    }

    pub async fn opened(&self) {
        // It ends only with the gate itself.
        let _ = self.0.subscribe().wait_for(Option::is_none).await;
    }

    pub async fn passed(&self) -> Result<(), Refusal> {
        if self.is_open() || tokio::time::timeout(PATIENCE, self.opened()).await.is_ok() {
            return Ok(());
        }
        let why = self.0.borrow().clone();
        match why {
            Some(why) => Err(unavailable(Unavailable::nothing_done(why))),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_call_waits_for_it_and_then_hears_why() {
        let gate = Arc::new(Gate::default());
        gate.passed().await.unwrap();

        gate.shut("the state worker is not running");
        let refused = gate.passed().await.unwrap_err();
        assert!(refused.message.contains("the state worker is not running"));
        assert!(refused.message.ends_with("Nothing was changed"));

        let waits = tokio::spawn({
            let gate = gate.clone();
            async move { gate.passed().await }
        });
        tokio::time::sleep(PATIENCE / 2).await;
        gate.open();
        waits.await.unwrap().unwrap();
    }
}
