//! What Compose says of the workers of this engine. One that its project
//! declares was added once: when it is not here, it was stopped or has not come
//! back from a restart yet, and to add it again is no way out.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

const TIMEOUT_MS: u64 = 3_000;
/// A list is drawn without Compose rather than later than this.
const SOON: Duration = Duration::from_millis(400);

/// The daemon that started this worker.
#[derive(Debug, Clone)]
pub struct Daemon {
    /// Its functions are here, not in the namespace of the project.
    pub namespace: String,
    pub file: Option<String>,
}

impl Daemon {
    fn from_env() -> Option<Self> {
        let given = |name: &str| std::env::var(name).ok().filter(|it| !it.trim().is_empty());
        Some(Self {
            namespace: given("III_COMPOSE_NAMESPACE")?,
            file: given("III_COMPOSE_FILE"),
        })
    }

    /// The names of the workers of the project, running or not. `None`: it does
    /// not answer.
    async fn declared(&self, iii: &IIIClient) -> Option<HashSet<String>> {
        let mut payload = json!({ "namespace": self.namespace });
        if let Some(file) = &self.file {
            payload["file"] = json!(file);
        }
        let request = CallRequest {
            function_id: "compose::status".into(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        let request = request.namespace(self.namespace.clone());
        names(&iii.call(request).await.ok()?)
    }
}

fn names(status: &Value) -> Option<HashSet<String>> {
    let rows = status["containers"].as_array()?.iter();
    Some(
        rows.filter_map(|row| row["container"].as_str().map(str::to_string))
            .collect(),
    )
}

/// The names of the workers in the project that started this one, running or
/// not. `None`: Compose did not start it, or does not answer.
pub async fn declared(iii: &IIIClient) -> Option<HashSet<String>> {
    Daemon::from_env()?.declared(iii).await
}

/// The project as a list that is drawn now may know it: what Compose says at
/// once, else what it said last.
pub struct Project {
    daemon: Option<Daemon>,
    told: Arc<Mutex<HashSet<String>>>,
}

impl Default for Project {
    fn default() -> Self {
        Self::of(Daemon::from_env())
    }
}

fn locked<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Project {
    pub fn of(daemon: Option<Daemon>) -> Self {
        Self {
            daemon,
            told: Arc::default(),
        }
    }

    /// Compose started this worker, so it is known who was added.
    pub fn is_known(&self) -> bool {
        self.daemon.is_some()
    }

    /// These run now. When the engine starts again they are away for a moment,
    /// and so is Compose, which would know them.
    pub fn saw<'a>(&self, workers: impl Iterator<Item = &'a String>) {
        if self.is_known() {
            locked(&self.told).extend(workers.cloned());
        }
    }

    /// Those of `missing` that the project declares, and whether Compose said so
    /// now. It is asked only when one is missing. `late`: it took longer, and
    /// says something else than what is answered here.
    pub async fn has(
        &self,
        iii: &Arc<IIIClient>,
        missing: HashSet<String>,
        late: impl Future<Output = ()> + Send + 'static,
    ) -> (HashSet<String>, bool) {
        let Some(daemon) = self.daemon.clone().filter(|_| !missing.is_empty()) else {
            return Default::default();
        };
        let known: HashSet<String> = &missing & &*locked(&self.told);
        let (iii, told) = (iii.clone(), self.told.clone());
        let mut asking = tokio::spawn(async move {
            let names = daemon.declared(&iii).await?;
            let has = &missing & &names;
            *locked(&told) = names;
            Some(has)
        });
        if let Ok(answer) = tokio::time::timeout(SOON, &mut asking).await {
            let has = answer.ok().flatten();
            let told = has.is_some();
            return (has.unwrap_or(known), told);
        }
        let said = known.clone();
        tokio::spawn(async move {
            if asking.await.ok().flatten().is_some_and(|has| has != said) {
                late.await;
            }
        });
        (known, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_worker_is_declared_and_another_answer_tells_nothing() {
        let status = json!({ "containers": [
            { "container": "provider-elevenlabs", "state": "stopped", "owned": false },
            { "container": "voice", "state": "ready", "owned": true } ] });
        let declared = names(&status).unwrap();
        assert!(declared.contains("provider-elevenlabs") && declared.contains("voice"));
        assert_eq!(names(&json!({ "containers": [] })), Some(HashSet::new()));
        assert_eq!(names(&Value::Null), None);
    }
}
