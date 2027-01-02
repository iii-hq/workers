use super::*;
use iii_sdk::{Activation, Caller};

struct Engine {
    workers: Value,
    /// Of whoever is asked for by name.
    hosts: Vec<&'static str>,
    /// The function it says nothing to, or "" for each.
    silent: Option<&'static str>,
}

#[async_trait::async_trait]
impl Directory for Engine {
    async fn ask(&self, function: &'static str, payload: Value) -> Result<Option<Value>, Silence> {
        if self.silent.is_some_and(|start| function.starts_with(start)) {
            return Err(Silence);
        }
        if function == "engine::workers::list" {
            return Ok(Some(json!({ "workers": self.workers })));
        }
        let worker = self.workers.as_array().unwrap().iter().find(|worker| {
            worker["name"] == payload["name"]
                && (payload["namespace"].is_null() || worker["namespace"] == payload["namespace"])
        });
        let Some(worker) = worker else {
            return Ok(None);
        };
        let own = worker["hosts"].as_array().cloned();
        let hosts = own.unwrap_or_else(|| self.hosts.iter().map(|id| json!(id)).collect());
        let functions: Vec<Value> = hosts
            .into_iter()
            .map(|id| json!({ "function_id": id }))
            .collect();
        Ok(Some(
            json!({ "worker": { "id": worker["id"] }, "functions": functions }),
        ))
    }
}

fn callers(workers: Value, hosts: Vec<&'static str>) -> Callers {
    let engine = Engine {
        workers,
        hosts,
        silent: None,
    };
    Callers::new(Arc::new(engine), None)
}

fn call(id: &str, name: &str) -> Call {
    Call {
        worker_id: Some(id.to_owned()),
        worker_name: Some(name.to_owned()),
        ..Call::default()
    }
}

fn email() -> Value {
    json!([{ "id": "w1", "name": "email", "namespace": "default" }])
}

#[tokio::test]
async fn a_worker_is_known_by_the_engines_name_for_it() {
    let callers = callers(email(), vec!["email::send"]);
    assert_eq!(callers.reader(&call("w1", "email")).await.unwrap(), "email");
}

#[tokio::test]
async fn o4_a_call_with_a_chats_mark_is_refused() {
    let callers = callers(email(), vec![]);
    let marked = Call {
        chat: true,
        ..call("w1", "email")
    };
    let error = callers.reader(&marked).await.unwrap_err();
    assert_eq!(error.code, codes::TOKEN_FORBIDDEN);
    let marked = Call {
        chat: true,
        ..call("w1", "iii-cli:call")
    };
    let error = callers.person(&marked).await.unwrap_err();
    assert_eq!(error.code, codes::PERSON_ONLY);
}

#[test]
fn o4_the_mark_counts_whatever_it_holds() {
    let invocation = |metadata: Option<Value>| InvocationCtx {
        function_id: "auth::get_token".into(),
        invocation_id: "i".into(),
        caller: Some(Caller {
            worker_id: Some("w1".into()),
            worker_name: Some("email".into()),
            ..Caller::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage: None,
    };
    for mark in [json!("chat"), json!(true), Value::Null] {
        let metadata = json!({ "__harness_session": mark });
        assert!(Call::of(invocation(Some(metadata))).chat);
    }
    assert!(!Call::of(invocation(None)).chat);
    assert!(!Call::of(invocation(Some(json!({ "tenant": "x" })))).chat);
    let mut observed = invocation(None);
    observed.activation = Some(Activation {
        observer_id: "o1".into(),
        activation_id: None,
    });
    assert_eq!(Call::of(observed).observer.as_deref(), Some("o1"));
}

#[tokio::test]
async fn o5_a_relay_is_refused_by_name_and_by_what_it_hosts() {
    for name in ["queue", "fp", "mesh-2", "rbac-proxy:abc:fp", "cron"] {
        let workers = json!([{ "id": "w1", "name": name, "namespace": "default" }]);
        let callers = callers(workers, vec![]);
        assert!(callers.reader(&call("w1", name)).await.is_err(), "{name}");
        // The name on the call alone is enough, and so is the engine's.
        assert!(
            callers.reader(&call("w1", "email")).await.is_err(),
            "{name}"
        );
    }
    for hosted in ["engine::queue::enqueue", "code-runner::run", "bridge.x"] {
        let callers = callers(email(), vec!["email::send", hosted]);
        let error = callers.reader(&call("w1", "email")).await.unwrap_err();
        assert_eq!(error.code, codes::TOKEN_FORBIDDEN, "{hosted}");
    }
}

#[tokio::test]
async fn o6_nobody_knows_who_calls() {
    let callers = callers(email(), vec![]);
    let unnamed = Call::default();
    let gone = call("w9", "email");
    let observed = Call {
        observer: Some("o1".into()),
        ..call("w1", "email")
    };
    for call in [unnamed, gone, observed] {
        let error = callers.reader(&call).await.unwrap_err();
        assert_eq!(error.code, codes::TOKEN_FORBIDDEN, "{call:?}");
    }
    let engine = Engine {
        workers: email(),
        hosts: vec![],
        silent: Some(""),
    };
    let silent = Callers::new(Arc::new(engine), None);
    let error = silent.reader(&call("w1", "email")).await.unwrap_err();
    assert_eq!(error.code, codes::CALLER_LOOKUP_FAILED);
}

#[tokio::test]
async fn o7_the_same_name_in_another_namespace_is_another_worker() {
    let workers = json!([
        { "id": "w1", "name": "email", "namespace": "default" },
        { "id": "w2", "name": "email", "namespace": "other" }
    ]);
    let callers = callers(workers, vec![]);
    assert!(callers.reader(&call("w1", "email")).await.is_ok());
    assert!(callers.reader(&call("w2", "email")).await.is_err());
}

#[tokio::test]
async fn the_page_and_the_terminal_may_sign_in_and_workers_may_not() {
    let none = callers(json!([]), vec![]);
    for name in [
        "browser:0a1b2c3d",
        "ide-android-Pixel9-0a1b2c3d",
        "ide-apple-abc123-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
        "iii-cli:call",
        "laptop:4711",
    ] {
        none.person(&call("w1", name)).await.unwrap();
    }
    for name in [
        "email",
        "browser",
        "browser:nothex00",
        "iii-cli",
        "iii-cli:",
        "queue",
        "cron",
        "sandbox-code-runner:run",
        "rbac-proxy:abc:4711",
        "ide-android--0a1b2c3d",
    ] {
        let error = none.person(&call("w1", name)).await.unwrap_err();
        assert_eq!(error.code, codes::PERSON_ONLY, "{name}");
    }
    assert!(none.person(&Call::default()).await.is_err());
}

#[tokio::test]
async fn nobody_is_let_in_when_the_engine_says_nothing() {
    let page = "browser:0a1b2c3d";
    let engine = Engine {
        workers: json!([
            { "id": "w1", "name": page, "namespace": "default" },
            { "id": "w2", "name": "email", "namespace": "default" }
        ]),
        hosts: vec![],
        silent: Some("engine::workers::info"),
    };
    let silent = Callers::new(Arc::new(engine), None);
    for name in [
        page,
        "iii-cli:call",
        "laptop:4711",
        "ide-android-Pixel9-0a1b2c3d",
    ] {
        let error = silent.person(&call("w1", name)).await.unwrap_err();
        assert_eq!(error.code, codes::CALLER_LOOKUP_FAILED, "{name}");
    }
    let error = silent.reader(&call("w2", "email")).await.unwrap_err();
    assert_eq!(error.code, codes::CALLER_LOOKUP_FAILED);
}

#[tokio::test]
async fn a_program_without_a_name_that_offers_functions_is_a_worker() {
    let of = |name: &str| json!([{ "id": "w1", "name": name, "namespace": "default" }]);
    let terminal = callers(of("laptop:4711"), vec![]);
    let who = terminal.person(&call("w1", "laptop:4711")).await.unwrap();
    assert_eq!(who, "laptop:4711");
    let worker = callers(of("laptop:4711"), vec!["anything::at-all"]);
    let error = worker.person(&call("w1", "laptop:4711")).await.unwrap_err();
    assert_eq!(error.code, codes::PERSON_ONLY);
    // Another connection of the same program says the same of it.
    assert!(worker.person(&call("w2", "laptop:4711")).await.is_err());
}

#[tokio::test]
async fn a_relay_with_a_screens_name_is_no_screen() {
    let page = "browser:0a1b2c3d";
    let workers = json!([{ "id": "w1", "name": page, "namespace": "default" }]);
    let queue = callers(workers.clone(), vec!["engine::queue::enqueue"]);
    assert!(queue.person(&call("w1", page)).await.is_err());
    let copy = callers(workers, vec![]);
    copy.person(&call("w1", page)).await.unwrap();
    assert!(copy.person(&call("w2", page)).await.is_err());
}

#[tokio::test]
async fn the_persons_terminal_is_looked_up_where_it_is_connected() {
    // The same name twice, as from one process with two connections. The engine finds the default one first.
    let twice = |name: &str| {
        json!([
            { "id": "w1", "name": name, "namespace": "default", "hosts": [] },
            { "id": "w2", "name": name, "namespace": "elsewhere", "hosts": ["fp::pipe"] },
        ])
    };
    for name in ["laptop:4711", "iii-cli:call"] {
        let callers = callers(twice(name), vec![]);
        assert_eq!(callers.person(&call("w1", name)).await.unwrap(), name);
        let error = callers.person(&call("w2", name)).await.unwrap_err();
        assert_eq!(error.code, codes::PERSON_ONLY, "{name}");
        // One the engine has in no list is looked up by its name alone.
        assert_eq!(callers.person(&call("gone", name)).await.unwrap(), name);
    }
}
