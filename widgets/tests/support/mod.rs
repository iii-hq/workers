//! A worker with its compiler, and a harness, a session-manager and an engine
//! that say what a test told them.
#![allow(dead_code, reason = "each test file takes what it needs")]

pub mod app;
pub mod engine;
pub mod harness;
pub mod mini;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iii_widgets::compiler::child::Compiler;
use iii_widgets::error::{Res, codes, refuse};
use iii_widgets::others::{
    Called, Decision, Function, Harness, Judged, Made, Others, Outcome, Talk,
};
use iii_widgets::worker::{App, Worker, Writing};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Semaphore;

pub const TALK: &str = "session-a";

#[derive(Default)]
pub struct Said {
    /// None: session-manager is away.
    pub talks: Option<HashMap<String, Talk>>,
    /// Functions whose worker says that they only read.
    pub functions: HashMap<String, Function>,
    /// What the rules say. Allowed, unless said here.
    pub rules: HashMap<String, Judged>,
    pub harness_away: bool,
    pub harness_older: bool,
    /// What a call answers. Done, with what it was given, unless said here.
    pub answers: HashMap<String, Called>,
    pub made: Vec<Made>,
    pub told: Vec<(String, String, String)>,
}

pub struct Fake {
    pub said: Mutex<Said>,
    /// A call waits for one of these.
    pub gate: Semaphore,
}

impl Fake {
    pub fn new() -> Arc<Self> {
        let talk = Talk {
            busy: true,
            archived: false,
        };
        let functions = [
            ("orders::by-day", "Read the orders of each day", true),
            ("photos::pause", "Pause the photos", false),
        ];
        let functions = functions.map(|(id, title, read_only)| {
            let title = Some(title.to_string());
            let function = Function {
                title,
                read_only,
                ..Function::default()
            };
            (id.to_string(), function)
        });
        let tells = Function {
            tells_only: true,
            ..Function::default()
        };
        // Each reads, or tells, unless it is given this.
        let more_with = vec!["no_cache".to_string()];
        let [reads, tells_more] = [true, false].map(|read_only| Function {
            read_only,
            tells_only: !read_only,
            more_with: more_with.clone(),
            ..Function::default()
        });
        let spends = Function {
            read_only: true,
            spends_quota: true,
            ..Function::default()
        };
        let functions = functions.into_iter().chain(
            [
                ("parcels::where-is", spends),
                ("orders::on-new", tells),
                ("orders::list", reads),
                ("orders::on-each", tells_more),
            ]
            .map(|(id, function)| (id.to_string(), function)),
        );
        Arc::new(Self {
            said: Mutex::new(Said {
                talks: Some(HashMap::from([(TALK.to_string(), talk)])),
                functions: functions.collect(),
                ..Said::default()
            }),
            gate: Semaphore::new(Semaphore::MAX_PERMITS),
        })
    }

    pub fn say<T>(&self, change: impl FnOnce(&mut Said) -> T) -> T {
        change(&mut self.said.lock().unwrap())
    }

    pub fn talk(&self, busy: bool, archived: bool) {
        let talk = Talk { busy, archived };
        self.say(|said| said.talks = Some(HashMap::from([(TALK.to_string(), talk)])));
    }

    pub fn rule(&self, id: &str, decision: Decision, code: &str) {
        let judged = Judged {
            decision,
            code: Some(code.to_string()),
            reason: Some("the rules say so".to_string()),
        };
        self.say(|said| said.rules.insert(id.to_string(), judged));
    }

    pub fn answer(&self, id: &str, called: Called) {
        self.say(|said| said.answers.insert(id.to_string(), called));
    }

    pub fn made(&self) -> Vec<Made> {
        self.say(|said| said.made.clone())
    }
}

pub fn done(value: Value) -> Called {
    Called {
        outcome: Outcome::Done,
        value: Some(value),
        code: None,
        message: None,
        ask_id: None,
        expires_ms: None,
        retry_ms: None,
    }
}

#[async_trait]
impl Others for Fake {
    async fn harness(&self) -> Res<Harness> {
        self.say(|said| {
            Ok(match (said.harness_away, said.harness_older) {
                (true, _) => Harness::Away,
                (false, true) => Harness::Older,
                (false, false) => Harness::KeepsAgentsOut,
            })
        })
    }

    async fn talk(&self, session_id: &str) -> Res<Option<Talk>> {
        self.say(|said| match &said.talks {
            Some(talks) => Ok(talks.get(session_id).copied()),
            None => Err(refuse(codes::OFFLINE, "session-manager is away")),
        })
    }

    async fn judge(&self, _: &str, function_id: &str, _: bool) -> Res<Judged> {
        self.say(|said| {
            if said.harness_away {
                return Err(refuse(codes::OFFLINE, "harness is away"));
            }
            Ok(said.rules.get(function_id).cloned().unwrap_or(Judged {
                decision: Decision::Allow,
                code: None,
                reason: None,
            }))
        })
    }

    async fn call(&self, made: &Made) -> Res<Called> {
        self.say(|said| said.made.push(made.clone()));
        self.gate.acquire().await.unwrap().forget();
        self.say(|said| {
            if said.harness_away {
                return Err(refuse(codes::OFFLINE, "harness is away"));
            }
            let answer = said.answers.get(&made.function_id).cloned();
            Ok(answer.unwrap_or_else(|| done(made.arguments.clone())))
        })
    }

    async fn functions(&self, ids: &[String]) -> Res<HashMap<String, Function>> {
        let known = self.say(|said| said.functions.clone());
        Ok(known
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .collect())
    }

    async fn tell(&self, session_id: &str, text: &str, key: &str) -> Res<()> {
        let told = (session_id.to_string(), text.to_string(), key.to_string());
        self.say(|said| said.told.push(told));
        Ok(())
    }
}

pub struct Bench {
    pub worker: Arc<Worker>,
    pub fake: Arc<Fake>,
    folder: TempDir,
}

impl Bench {
    pub fn folder(&self) -> &std::path::Path {
        self.folder.path()
    }

    /// The file that says what a widget is.
    pub fn about(&self, id: &str) -> std::path::PathBuf {
        self.folder
            .path()
            .join("widgets")
            .join(id)
            .join("widget.json")
    }

    /// The worker, as it is after it started again.
    pub fn again(&self) -> Arc<Worker> {
        start(&self.folder, &self.fake)
    }
}

/// An app that draws widgets up to the catalogue `draws`, and has no pages.
pub fn draws(draws: u32) -> App {
    App {
        draws,
        pages: false,
    }
}

/// The app of the bench, which draws widgets.
pub const PHONE: &str = "phone";

fn start(folder: &TempDir, fake: &Arc<Fake>) -> Arc<Worker> {
    let compiler = Compiler::new(env!("CARGO_BIN_EXE_widgets").into());
    let worker = Worker::new(folder.path().join("widgets"), compiler, fake.clone()).unwrap();
    worker.app_came(PHONE, draws(10));
    worker
}

pub fn bench() -> Bench {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    Bench {
        worker: start(&folder, &fake),
        fake,
        folder,
    }
}

pub fn ids(ids: &[&str]) -> Option<Vec<String>> {
    Some(ids.iter().map(ToString::to_string).collect())
}

/// A file that compiles, and calls all of `calls`.
pub fn source(calls: &[&str]) -> String {
    let calls: String = calls
        .iter()
        .map(|id| format!("  iii.call('{id}')\n"))
        .collect();
    format!(
        "import {{ iii, Text }} from '@iii-dev/native-ui'\n\nexport default function Main() {{\n{calls}  void iii\n  \
         return <Text>Hello, Ana</Text>\n}}\n"
    )
}

/// A new widget that calls `calls`.
pub fn writing(calls: &[&str]) -> Writing {
    Writing {
        session_id: TALK.to_string(),
        title: Some("Orders by day".to_string()),
        text: Some("Orders of this week".to_string()),
        source: source(calls),
        calls: ids(calls),
        ..Writing::default()
    }
}

pub fn payload() -> Value {
    json!({ "weeks": 4 })
}
