//! A single task owns both looks and the one hand-off to Compose.
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Notify, oneshot};
use tokio::task::AbortHandle;
use tokio::time::sleep;

use super::plan::{File, Plan, Request};

#[async_trait]
pub(super) trait Backend: Send + Sync + 'static {
    async fn file(&self) -> Result<File, String>;
    async fn preview(&self, input: &Value) -> Result<Preview, String>;
    async fn compose(
        &self,
        function: &'static str,
        payload: Value,
        timeout: u64,
    ) -> Result<Value, String>;
    fn changed(&self);
}

#[derive(Deserialize)]
pub(super) struct Preview {
    chats: Vec<Chat>,
    commands: u64,
    terminals: u64,
    #[serde(default)]
    unread: Vec<String>,
}

#[derive(Deserialize)]
struct Chat {
    effect: String,
    waiting: Option<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub(super) struct Counts {
    pub chats: usize,
    pub waiting: usize,
    pub commands: u64,
    pub terminals: u64,
    pub unread: bool,
}

impl Counts {
    fn clear(&self) -> bool {
        !self.unread && self.chats == 0
    }
}

impl From<Preview> for Counts {
    fn from(found: Preview) -> Self {
        let mut counts = Self {
            unread: !found.unread.is_empty(),
            commands: found.commands,
            terminals: found.terminals,
            ..Self::default()
        };
        for chat in found.chats {
            if chat.effect != "goes_on" {
                counts.chats += 1;
                counts.waiting += usize::from(chat.waiting.is_some());
            }
        }
        counts
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Waiting,
    Running,
    Failed,
}

#[derive(Clone, Serialize, JsonSchema)]
pub(super) struct Status {
    pub id: String,
    pub since_ms: u64,
    pub request: Request,
    pub phase: Phase,
    pub counts: Option<Counts>,
    pub error: Option<String>,
}

struct Job {
    status: Status,
    now: Option<oneshot::Sender<()>>,
    task: AbortHandle,
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    closed: bool,
}

impl State {
    fn available(&self) -> Result<(), String> {
        if self.closed {
            return Err("The console is stopping.".into());
        }
        if let Some(job) = &self.job
            && job.status.phase != Phase::Failed
        {
            let first = &job.status.request;
            return Err(format!(
                "There's already a request to {} {}.",
                first.operation.verb(),
                first.workers.join(", ")
            ));
        }
        Ok(())
    }
}

pub(super) struct Queue {
    backend: Arc<dyn Backend>,
    state: Mutex<State>,
    wake: Notify,
}

impl Queue {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> {
        Arc::new(Self {
            backend,
            state: Mutex::default(),
            wake: Notify::new(),
        })
    }

    pub fn get(&self) -> Option<Status> {
        self.state
            .lock()
            .unwrap()
            .job
            .as_ref()
            .map(|j| j.status.clone())
    }

    pub fn shutdown(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        if let Some(job) = state.job.take() {
            job.task.abort();
        }
    }

    pub fn recheck(&self) {
        if self.state.lock().unwrap().job.is_some() {
            self.wake.notify_one();
        }
    }

    pub async fn start(self: &Arc<Self>, request: Request) -> Result<Status, String> {
        self.state.lock().unwrap().available()?;
        let plan = Plan::new(request, self.backend.file().await?)?;
        let mut state = self.state.lock().unwrap();
        state.available()?;
        let status = Status {
            id: uuid::Uuid::new_v4().to_string(),
            since_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            request: plan.request.clone(),
            phase: Phase::Waiting,
            counts: None,
            error: None,
        };
        let queue = self.clone();
        let id = status.id.clone();
        let (now, force) = oneshot::channel();
        let task = tokio::spawn(async move {
            tokio::select! {
                _ = queue.wait(&id, &plan) => {},
                signal = force => if signal.is_err() { return; },
            }
            let result = queue.execute(&id, &plan).await;
            queue.finish(&id, result);
        });
        state.job = Some(Job {
            status: status.clone(),
            task: task.abort_handle(),
            now: Some(now),
        });
        drop(state);
        self.backend.changed();
        Ok(status)
    }

    pub fn control(&self, id: Option<&str>, now: bool) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let job = state
            .job
            .as_mut()
            .filter(|job| id.is_none_or(|id| job.status.id == id))
            .ok_or("That request is no longer waiting.")?;
        if job.status.phase == Phase::Running {
            return Err("The change has already started.".into());
        }
        if now {
            if job.status.phase != Phase::Waiting {
                return Err("That request has already ended.".into());
            }
            let _ = job.now.take().unwrap().send(());
            job.status.phase = Phase::Running;
        } else {
            job.task.abort();
            state.job = None;
        }
        drop(state);
        self.backend.changed();
        Ok(())
    }

    async fn wait(&self, id: &str, plan: &Plan) {
        let mut clear = false;
        loop {
            let counts = self
                .backend
                .preview(&plan.preview)
                .await
                .map(Counts::from)
                .unwrap_or_else(|_| Counts {
                    unread: true,
                    ..Counts::default()
                });
            let ready = counts.clear();
            {
                let mut state = self.state.lock().unwrap();
                let Some(job) = state.job.as_mut().filter(|j| j.status.id == id) else {
                    return;
                };
                if job.status.counts.as_ref() != Some(&counts) {
                    job.status.counts = Some(counts);
                    self.backend.changed();
                }
            }
            if ready && clear {
                return;
            }
            clear = ready;
            if ready {
                // A burst of events must not shorten the second look.
                sleep(Duration::from_secs(2)).await;
            } else {
                tokio::select! {
                    _ = sleep(Duration::from_secs(30)) => {},
                    _ = self.wake.notified() => {},
                }
            }
        }
    }

    async fn execute(&self, id: &str, plan: &Plan) -> Result<(), String> {
        plan.verify(self.backend.file().await?)?;
        {
            // Cancel wins until this point, even during the final read.
            let mut state = self.state.lock().unwrap();
            let Some(job) = state.job.as_mut().filter(|j| j.status.id == id) else {
                return Ok(());
            };
            job.status.phase = Phase::Running;
        }
        self.backend.changed();
        super::run(self.backend.as_ref(), plan, &self.wake).await
    }

    fn finish(&self, id: &str, result: Result<(), String>) {
        let mut state = self.state.lock().unwrap();
        let Some(job) = state.job.as_mut().filter(|j| j.status.id == id) else {
            return;
        };
        if let Err(error) = result {
            job.status.phase = Phase::Failed;
            job.status.error = Some(error);
        } else {
            state.job = None;
        }
        drop(state);
        self.backend.changed();
    }
}
