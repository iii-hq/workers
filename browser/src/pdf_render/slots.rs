//! A live limit. Lowering it leaves running contexts alone and blocks new
//! ones until enough permits have returned.

use tokio::sync::watch;

struct Capacity {
    active: usize,
    limit: usize,
}

pub(crate) struct RenderSlots(watch::Sender<Capacity>);

pub(crate) struct Permit(watch::Sender<Capacity>);

impl RenderSlots {
    pub(crate) fn new(limit: usize) -> Self {
        Self(watch::Sender::new(Capacity { active: 0, limit }))
    }

    pub(crate) fn resize(&self, limit: usize) {
        self.0.send_modify(|state| state.limit = limit);
    }

    pub(super) async fn run<T, Work>(
        &self,
        timeout_ms: u64,
        work: impl FnOnce(Permit) -> Work,
    ) -> Result<T, String>
    where
        Work: Future<Output = Result<T, String>>,
    {
        super::within_deadline(timeout_ms, async { work(self.acquire().await).await }).await
    }

    pub(crate) async fn acquire(&self) -> Permit {
        let mut changes = self.0.subscribe();
        loop {
            if self.0.send_if_modified(|state| {
                if state.active >= state.limit {
                    return false;
                }
                state.active += 1;
                true
            }) {
                return Permit(self.0.clone());
            }
            // Subscribed before checking, so a release cannot be missed.
            changes.changed().await.expect("slots own the sender");
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.send_modify(|state| state.active -= 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn third_render_times_out_before_decode_and_slots_return_on_success_and_error() {
        let slots = RenderSlots::new(2);
        let first = slots.acquire().await;
        let second = slots.acquire().await;
        let attempt = |result: Result<(), &str>| {
            let result = result.map_err(str::to_string);
            slots.run(100, move |_permit| async move { result })
        };
        let timeout = attempt(Ok(())).await.unwrap_err();
        assert!(timeout.contains("render_pdf_timeout_ms"));
        drop(first);
        assert_eq!(attempt(Ok(())).await, Ok(()));
        assert_eq!(attempt(Err("failed")).await, Err("failed".into()));
        assert_eq!(attempt(Ok(())).await, Ok(()));
        slots.resize(1);
        let next = slots.acquire();
        tokio::pin!(next);
        assert!(futures::poll!(&mut next).is_pending());
        drop(second);
        next.await;
    }
}
