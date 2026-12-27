use super::*;
use crate::bus::{BusError, fake::FakeBus};
use axum::body::Body;
use std::sync::atomic::{AtomicBool, Ordering};

mod grants;

async fn legacy_run(
    bus: &FakeBus,
    policy: &Policy,
    session: &str,
    params: &Value,
) -> Result<Value, tools::Refusal> {
    tools::run(bus, policy, &Grant::Legacy, session, params).await
}

fn policy() -> Policy {
    Policy {
        port: 8000,
        public_host: Some("mcp.example.org".into()),
        skills: BTreeMap::new(),
        clients_function: "accounts::clients".into(),
        guard_function: "policy::guard".into(),
        reads: BTreeMap::from([("books::list".into(), "books".into())]),
        hints: BTreeMap::from([("Library".into(), vec!["books::list".into()])]),
    }
}
fn hooks() -> Value {
    let hook = |id: &str, priority: i32| json!({"function_id":"harness::hook::on-pre-call","namespace":"default","args":{"priority":priority,"functions":["*"],"on_error":"fail_closed"},"filters":{},"state":"active","target":{"function_id":id,"namespace":"default"}});
    json!({"observers":[hook("approval::gate",0),hook("policy::guard",-1000)]})
}
fn row() -> Value {
    json!({"function_id":"books::list","namespace":"default","worker_name":"books","description":"List books","metadata":{"read_only":true},"request_schema":{"properties":{"page":{"type":"integer"}}},"response_schema":{"type":"object"}})
}
fn base() -> FakeBus {
    FakeBus::new()
        .on("engine::observers::list", |_| Ok(hooks()))
        .on("policy::guard", |_| Ok(json!({"decision":"continue"})))
        .on("approval::evaluate", |_| Ok(json!({"verdict":"allow"})))
        .on("engine::functions::info", |q| {
            if q.get("function_ids").is_some() {
                Ok(json!({"functions":[row()]}))
            } else {
                Ok(row())
            }
        })
        .on("books::list", |_| Ok(json!({"books":[]})))
}

fn request() -> Value {
    json!({"name":"call","arguments":{"function_id":"books::list","input":{"page":1}}})
}

#[tokio::test]
async fn each_read_goes_through_both_checks_in_order() {
    let b = base();
    let result = legacy_run(&b, &policy(), "session", &request())
        .await
        .unwrap();
    assert_eq!(result, json!({"books":[]}));
    let calls = b.calls();
    assert_eq!(
        calls.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
        [
            "engine::observers::list",
            "policy::guard",
            "approval::evaluate",
            "engine::functions::info",
            "engine::observers::list",
            "policy::guard",
            "approval::evaluate",
            "books::list"
        ]
    );
    assert_eq!(calls[6].1["arguments"], calls[7].1);
}

#[tokio::test]
async fn a_missing_hook_deny_hold_or_unknown_verdict_never_dispatches() {
    let mut pending = hooks();
    pending["observers"][1]["state"] = json!("pending");
    for bus in [
        base().on("engine::observers::list", move |_| Ok(pending.clone())),
        base().on("engine::observers::list", |_| Ok(json!({"observers":[]}))),
        base().on("approval::evaluate", |_| {
            Err(BusError::new("TIMEOUT", "private detail"))
        }),
        base().on("approval::evaluate", |_| Ok(json!({"verdict":"unknown"}))),
        base().on("approval::evaluate", |q| {
            Ok(json!({"verdict":if q["function_id"]=="books::list"{"needs_approval"}else{"allow"}}))
        }),
        base().on("policy::guard", |_| Ok(json!({"decision":"deny"}))),
        base().on("policy::guard", |_| {
            Ok(json!({"decision":"continue","mutations":{}}))
        }),
    ] {
        let e = legacy_run(&bus, &policy(), "session", &request())
            .await
            .unwrap_err();
        assert!(!e.contains("private detail"));
        assert!(!bus.calls().iter().any(|(id, _)| id == "books::list"));
    }
}

#[tokio::test]
async fn the_guards_reason_reaches_the_client_and_nothing_else_it_says_does() {
    let ask = |answer: Value| {
        let bus = base().on("policy::guard", move |q| {
            Ok(if q["call"]["function_id"] == "books::list" {
                answer.clone()
            } else {
                json!({"decision":"continue"})
            })
        });
        async move {
            let error = legacy_run(&bus, &policy(), "session", &request())
                .await
                .unwrap_err();
            assert!(!bus.calls().iter().any(|(id, _)| id == "books::list"));
            error.into_owned()
        }
    };
    let why = "books::list reached its limit of 50 calls a day; it resets at 00:00 UTC.";
    assert_eq!(
        ask(json!({"decision":"deny","reason":why})).await,
        format!("Refused by this server's policy. {why}")
    );
    assert_eq!(
        ask(json!({"decision":"deny","reason":"Limit\u{1b}[31m reached.\r\n\tTry later.\n"})).await,
        "Refused by this server's policy. Limit[31m reached. Try later."
    );
    for answer in [
        json!({"decision":"deny"}),
        json!({"decision":"deny","reason":""}),
        json!({"decision":"deny","reason":" \n\u{0}"}),
        json!({"decision":"deny","reason":{"text":why}}),
        json!({"decision":"deny","reason":"use secret://books/key"}),
        json!({"decision":"deny","reason":"use secret:\u{1}//books/key"}),
        json!({"decision":"deny","reason":"send Bea\u{1}rer abc"}),
        json!({"decision":"deny","reason":"Authorization: Bearer\nabc"}),
        json!({"decision":"deny","reason":"-----BEGIN PRIVATE\u{0} KEY-----"}),
        json!({"decision":"deny","reason":"-----BEGIN PGP PRIVATE KEY BLOCK-----"}),
        json!({"decision":"deny","reason":"---- BEGIN SSH2 ENCRYPTED PRIVATE KEY ----"}),
        json!({"decision":"deny","reason":"PuTTY-User-Key-File-3: ssh-ed25519"}),
        json!({"decision":"hold","reason":why}),
        json!({"decision":"continue","mutations":{},"reason":why}),
        json!({"reason":why}),
    ] {
        assert_eq!(
            ask(answer.clone()).await,
            "Not an available read. This client cannot perform writes or approve calls.",
            "{answer}"
        );
    }
}

#[tokio::test]
async fn stale_grants_and_unsafe_metadata_refuse() {
    for change in [
        json!({"worker_name":"other"}),
        json!({"namespace":"other"}),
        json!({"metadata":{}}),
        json!({"metadata":{"read_only":true,"internal":true}}),
        json!({"metadata":{"read_only":true,"ui":{"visibility":["app"]}}}),
        json!({"metadata":{"read_only":true,"returns_credential":"private"}}),
    ] {
        let mut item = row();
        item.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        let b = base().on("engine::functions::info", move |_| Ok(item.clone()));
        assert!(
            legacy_run(&b, &policy(), "session", &request())
                .await
                .is_err()
        );
        assert!(!b.calls().iter().any(|(id, _)| id == "books::list"));
    }
}
#[tokio::test]
async fn discovery_intersects_ranked_ids_and_hints_with_live_grants() {
    let b = base().on("directory::search_functions", |_| {
        Ok(json!({"workers":[{"functions":[{"function_id":"other::hidden"}]}]}))
    });
    let found = legacy_run(
        &b,
        &policy(),
        "s",
        &json!({"name":"search","arguments":{"query":"my library"}}),
    )
    .await
    .unwrap();
    assert_eq!(found["items"][0]["input"]["page"], "integer");
    assert!(!found.to_string().contains("hidden"));
    assert_eq!(
        tools::list(&Grant::Legacy)["tools"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    for bad in [
        json!({"name":"iii_call"}),
        json!({"name":"call","arguments":{"function_id":"books::list","void":true}}),
        json!({"name":"call","arguments":{"function_id":"accounts::clients"}}),
        json!({"name":"call","arguments":{"function_id":"books::list","input":{"apiKey":"private"}}}),
    ] {
        let b = base();
        assert!(legacy_run(&b, &policy(), "s", &bad).await.is_err());
        assert!(b.calls().is_empty());
    }
}

async fn found(bus: &FakeBus, args: Value) -> Result<Value, tools::Refusal> {
    let query = json!({"name":"search","arguments":args});
    legacy_run(bus, &policy(), "s", &query).await
}

#[tokio::test]
async fn a_search_that_ranks_nothing_readable_says_so_without_saying_what_exists() {
    let answers = |workers: Value| {
        base().on("directory::search_functions", move |_| {
            Ok(json!({"workers":workers,"guidance":"Not loaded yet: 7 of the engine's functions."}))
        })
    };
    let query = || json!({"query":"mail"});
    let nothing = found(&answers(json!([])), query()).await.unwrap();
    assert_eq!(nothing["items"], json!([]));
    let note = nothing["note"].as_str().unwrap();
    assert!(note.starts_with("Nothing you can call was found"), "{note}");
    assert!(!note.contains('7'), "{note}");
    // A function outside the grant was found: word for word the same answer.
    let outside = json!([{"functions":[{"function_id":"secrets::read"}]}]);
    assert_eq!(found(&answers(outside), query()).await.unwrap(), nothing);
    // One that is matched by name as well counts as found.
    let both = json!([{"functions":[{"function_id":"books::list"}]}]);
    let answer = found(&answers(both), json!({"query":"books"}))
        .await
        .unwrap();
    assert!(answer.get("note").is_none(), "{answer}");
}

#[tokio::test]
async fn a_failed_search_is_an_error_unless_a_name_matched() {
    let failing = || {
        base().on("directory::search_functions", |_| {
            Err(BusError::new("TIMEOUT", "private words"))
        })
    };
    let refused = found(&failing(), json!({"query":"mail"}))
        .await
        .unwrap_err();
    assert!(refused.starts_with("The search failed"), "{refused}");
    let answer = found(&failing(), json!({"query":"books"})).await.unwrap();
    assert_eq!(answer["items"].as_array().unwrap().len(), 1);
    let note = answer["note"].as_str().unwrap();
    assert!(note.contains("Search again"), "{note}");
    assert!(!note.contains("private"), "{note}");
    // An answer that is none of the directory's counts as failed too.
    let odd = base().on("directory::search_functions", |_| Ok(json!("soon")));
    assert!(found(&odd, json!({"query":"mail"})).await.is_err());
}

#[tokio::test]
async fn a_namespace_lists_everything_so_the_ranking_leaves_no_note_and_no_error() {
    let nothing = base().on("directory::search_functions", |_| Ok(json!({"workers":[]})));
    let failing = base().on("directory::search_functions", |_| {
        Err(BusError::new("TIMEOUT", "private words"))
    });
    for bus in [&nothing, &failing] {
        let listed = found(bus, json!({"query":"mail","namespace":"books"}))
            .await
            .unwrap();
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert!(listed.get("note").is_none(), "{listed}");
        let empty = found(bus, json!({"query":"mail","namespace":"other"}))
            .await
            .unwrap();
        assert_eq!(empty, json!({"items":[],"next_offset":null}));
    }
}

#[tokio::test]
async fn a_match_that_cannot_be_described_is_counted_and_a_whole_answer_has_no_note() {
    let whole = base().on("directory::search_functions", |_| {
        Ok(json!({"workers":[{"functions":[{"function_id":"books::list"}]}],"guidance":"Rules."}))
    });
    let answer = found(&whole, json!({"query":"library"})).await.unwrap();
    assert!(answer.get("note").is_none(), "{answer}");
    assert!(
        found(&whole, json!({}))
            .await
            .unwrap()
            .get("note")
            .is_none()
    );
    let gone = base().on("engine::functions::info", |_| Ok(json!({"functions":[]})));
    let answer = found(&gone, json!({"namespace":"books"})).await.unwrap();
    assert_eq!(answer["items"], json!([]));
    assert!(
        answer["note"]
            .as_str()
            .unwrap()
            .starts_with("1 more matched"),
        "{answer}"
    );
}

fn msg(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
}
async fn post(
    server: &Arc<Server<FakeBus>>,
    key: &str,
    sid: Option<&str>,
    body: Value,
) -> Response {
    let mut r = Request::builder()
        .method(Method::POST)
        .header("host", "mcp.example.org")
        .header("authorization", format!("Bearer {key}"));
    if let Some(id) = sid {
        r = r.header(SESSION_HEADER, id)
    }
    endpoint(
        State(server.clone()),
        r.body(Body::from(body.to_string())).unwrap(),
    )
    .await
}
#[tokio::test]
async fn credentials_stop_at_transport_and_sessions_require_the_same_active_account() {
    let a = Uuid::new_v4().simple().to_string().repeat(2);
    let b = Uuid::new_v4().simple().to_string().repeat(2);
    let digest = |s: &String| format!("{:x}", Sha256::digest(s.as_bytes()));
    let records =
        json!({"clients":[{"id":"a","digest":digest(&a)},{"id":"b","digest":digest(&b)}]});
    let active = Arc::new(AtomicBool::new(true));
    let flag = active.clone();
    let bus = base()
        .on("accounts::clients", move |_| {
            Ok(if flag.load(Ordering::SeqCst) {
                records.clone()
            } else {
                json!({"clients":[]})
            })
        })
        .on("books::list", |_| {
            Ok(json!({"data":[{"access_token":"private detail"}]}))
        });
    let s = Arc::new(Server {
        bus: Arc::new(bus),
        policy: policy(),
        sessions: Mutex::default(),
        authentication: Mutex::default(),
        accounts: Mutex::default(),
        requests: tokio::sync::Semaphore::new(4),
        idle: Duration::from_secs(30),
        limit: 5,
    });
    let before = Instant::now();
    let first = s.clients(before).await;
    let reused = s.clients(before).await;
    assert!(Arc::ptr_eq(&first, &reused));
    assert_eq!(s.bus.calls().len(), 1);
    let init = post(&s, &a, None, msg("initialize", json!({}))).await;
    let id = one(init.headers(), SESSION_HEADER).unwrap();
    let status = msg("mcp::status", json!({}));
    assert_eq!(post(&s, &b, Some(id), status.clone()).await.status(), 404);
    let health = post(&s, &a, Some(id), status).await;
    let health = to_bytes(health.into_body(), 4096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&health).unwrap()["result"]["ready"],
        true
    );
    let call = msg("tools/call", request());
    assert_eq!(post(&s, &b, Some(id), call.clone()).await.status(), 404);
    let good = post(&s, &a, Some(id), call.clone()).await;
    let body = to_bytes(good.into_body(), 4096).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("withheld"));
    assert!(!text.contains("private detail"));
    let invocations = format!("{:?}", s.bus.calls());
    for forbidden in [&a, &b, id] {
        assert!(!invocations.contains(forbidden))
    }
    let slots = Arc::new(tokio::sync::Semaphore::new(0));
    s.accounts
        .lock()
        .await
        .insert("a".into(), Arc::downgrade(&slots));
    assert_eq!(post(&s, &a, Some(id), call.clone()).await.status(), 429);
    assert_eq!(
        post(&s, &b, None, msg("initialize", json!({})))
            .await
            .status(),
        200
    );
    active.store(false, Ordering::SeqCst);
    assert_eq!(post(&s, &a, Some(id), call).await.status(), 401);
}

#[tokio::test]
async fn a_guards_reason_is_cut_and_never_holds_the_bearer() {
    let key = "a1".repeat(32);
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    for (reason, expected) in [
        (
            format!("{}{key}", "b".repeat(440)),
            "Not an available read. This client cannot perform writes or approve calls.".into(),
        ),
        (
            "b".repeat(900),
            format!("Refused by this server's policy. {}", "b".repeat(467)),
        ),
    ] {
        let digest = digest.clone();
        let bus = base()
            .on("accounts::clients", move |_| {
                Ok(json!({"clients":[{"id":"a","digest":digest}]}))
            })
            .on("policy::guard", move |_| {
                Ok(json!({"decision":"deny","reason":reason}))
            });
        let s = Arc::new(Server {
            bus: Arc::new(bus),
            policy: policy(),
            sessions: Mutex::default(),
            authentication: Mutex::default(),
            accounts: Mutex::default(),
            requests: tokio::sync::Semaphore::new(4),
            idle: Duration::from_secs(30),
            limit: 5,
        });
        let init = post(&s, &key, None, msg("initialize", json!({}))).await;
        let id = one(init.headers(), SESSION_HEADER).unwrap();
        let answer = post(&s, &key, Some(id), msg("tools/call", request())).await;
        let body = to_bytes(answer.into_body(), 4096).await.unwrap();
        let result = &serde_json::from_slice::<Value>(&body).unwrap()["result"];
        assert_eq!(result["isError"], true);
        assert_eq!(result["content"][0]["text"], expected);
    }
}

#[tokio::test]
async fn directory_failure_keeps_the_manifest_fallback_but_policy_failure_does_not() {
    let query = json!({"name":"search","arguments":{"query":"books"}});
    let result = legacy_run(&base(), &policy(), "s", &query).await.unwrap();
    assert_eq!(result["items"][0]["function_id"], "books::list");
    let denied = base().on("policy::guard", |_| Ok(json!({"decision":"deny"})));
    assert!(legacy_run(&denied, &policy(), "s", &query).await.is_err());
    assert!(
        !denied
            .calls()
            .iter()
            .any(|(id, _)| id == "engine::functions::info")
    );
}

#[test]
fn only_expected_hosts_with_the_right_port_are_admitted() {
    let allowed = |headers: &[&str], uri: &str| {
        let mut builder = Request::builder().uri(uri);
        for host in headers {
            builder = builder.header("host", *host);
        }
        expected_host(&policy(), &builder.body(Body::empty()).unwrap())
    };
    for h in ["mcp.example.org", "MCP.example.org:443"] {
        assert!(allowed(&[h], "/mcp"));
    }
    for h in [
        "localhost",
        "localhost:8000",
        "127.0.0.1:8000",
        "127.0.0.1:9000",
        "mcp.example.org:80",
        "mcp.example.org.invalid",
        "@mcp.example.org",
    ] {
        assert!(!allowed(&[h], "/mcp"));
    }
    assert!(!allowed(&[], "/mcp"));
    assert!(!allowed(&["mcp.example.org", "mcp.example.org"], "/mcp"));
    assert!(!allowed(
        &["mcp.example.org"],
        "http://other.example.org/mcp"
    ));
}

#[test]
fn loopback_hosts_are_only_for_direct_local_mode() {
    let mut local = policy();
    local.public_host = None;
    for host in ["127.0.0.1:8000", "LOCALHOST:8000"] {
        let request = || Request::builder().uri("/mcp").header("host", host);
        let direct = request().body(Body::empty()).unwrap();
        assert!(expected_host(&local, &direct));
        assert!(!expected_host(&policy(), &direct));
        for header in ["x-forwarded-for", "x-forwarded-host", "forwarded"] {
            let forwarded = request()
                .header(header, "example.org")
                .body(Body::empty())
                .unwrap();
            assert!(!expected_host(&local, &forwarded));
            assert!(!expected_host(&policy(), &forwarded));
        }
    }
    let proxied = Request::builder()
        .uri("/mcp")
        .header("host", "mcp.example.org")
        .header("x-forwarded-for", "192.0.2.1")
        .body(Body::empty())
        .unwrap();
    assert!(expected_host(&policy(), &proxied));
    assert!(!expected_host(&local, &proxied));
}

#[test]
fn a_nonstandard_https_port_is_required_exactly_as_configured() {
    for bad in [
        "127.0.0.1:8000",
        "LocalHost",
        "localhost:9443",
        ":9443",
        "name:",
        "name:0",
        "mcp.example.org:65536",
        "name:+80",
        "name:080",
        "name:443:443",
        "name:80/path",
        "user@name:80",
    ] {
        assert!(!valid_public_host(bad), "{bad}");
    }
    for port in ["443", "9443", "65535"] {
        let authority = format!("mcp.example.org:{port}");
        assert!(valid_public_host(&authority));
        let mut p = policy();
        p.public_host = Some(authority.clone());
        let allowed = |host: &str| {
            let request = Request::builder()
                .uri("/mcp")
                .header("host", host)
                .body(Body::empty())
                .unwrap();
            expected_host(&p, &request)
        };
        assert!(allowed(&authority.to_uppercase()));
        assert_eq!(allowed("mcp.example.org"), port == "443");
        assert_eq!(allowed("mcp.example.org:443"), port == "443");
        assert!(!allowed("mcp.example.org:8443"));
        assert!(!allowed(&format!("{authority}:443")));
        assert!(!allowed("other.example.org:9443"));
        assert!(!allowed("127.0.0.1:8000"));
        assert!(!allowed("localhost:8000"));
    }
}

#[tokio::test]
async fn health_reports_current_hook_state_without_running_a_read() {
    assert_eq!(tools::status(&base(), &policy()).await["ready"], true);
    let mut only_guard = hooks();
    only_guard["observers"].as_array_mut().unwrap().remove(0);
    let b = base().on("engine::observers::list", move |_| Ok(only_guard.clone()));
    let result = tools::status(&b, &policy()).await;
    assert_eq!(result["ready"], false);
    assert!(result["message"].as_str().unwrap().contains("gate absent"));
    assert_eq!(b.calls().len(), 1);
}

#[cfg(unix)]
fn fixture(dir: &Path) -> String {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    let mut hash = Sha256::new();
    for name in [
        "mcp-server",
        "seed.yaml",
        "skills",
        "skills/books",
        "skills/books/SKILL.md",
    ] {
        let file = dir.join(name);
        let meta = fs::metadata(&file).unwrap();
        let mode = meta.mode() & 0o7777;
        if meta.is_dir() {
            hash.update(format!("D {name} {mode:o}\n"));
        } else {
            let digest = Sha256::digest(fs::read(file).unwrap());
            hash.update(format!("F {name} {mode:o} {digest:x}\n"));
        }
    }
    format!("{:x}", hash.finalize())
}

#[cfg(unix)]
fn seed_bundle(root: &Path) -> std::path::PathBuf {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join("mcp-server"), "binary").unwrap();
    let seed = root.join("seed.yaml");
    std::fs::write(&seed, json!({"port":8000, "clients_function":"accounts::clients", "guard_function":"policy::guard","reads":{"books::list":"books"}}).to_string()).unwrap();
    seed
}

#[cfg(unix)]
#[tokio::test]
async fn skills_ignore_project_overrides_disabled_files_and_ungranted_ids() {
    use std::fs;
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(Uuid::new_v4().to_string());
    let bundle = root.join("workers/server");
    let seed = seed_bundle(&bundle);
    for (folder, body) in [
        (root.join(".agents/skills/books"), "project"),
        (root.join("skills/books"), "override"),
        (bundle.join("skills/books"), "packed"),
    ] {
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: books\n---\n{body}"),
        )
        .unwrap();
    }
    let p = skills::load(&seed, &fixture(&bundle)).unwrap();
    let b = base();
    let get = |id: &str| json!({"name":"skills","arguments":{"id":id}});
    let list = json!({"name":"skills"});
    assert_eq!(
        legacy_run(&b, &p, "s", &list).await.unwrap(),
        json!({"skills":["books"]})
    );
    assert_eq!(
        legacy_run(&b, &p, "s", &get("books")).await.unwrap()["body"],
        "packed"
    );
    for bad in ["..", "../books", "books/../books", "absent", "books/index"] {
        assert!(legacy_run(&b, &p, "s", &get(bad)).await.is_err());
    }
    assert!(
        !b.calls()
            .iter()
            .any(|(id, _)| id.starts_with("directory::"))
    );
    let denied = base().on("policy::guard", |_| Ok(json!({"decision":"deny"})));
    assert!(legacy_run(&denied, &p, "s", &get("books")).await.is_err());
    let file = bundle.join("skills/books/SKILL.md");
    for contents in [
        "---\ndisable-model-invocation: true\n---\nprivate",
        "---\nbad: [\n---\nprivate",
        "no metadata",
    ] {
        fs::write(&file, contents).unwrap();
        assert!(
            skills::load(&seed, &fixture(&bundle))
                .unwrap()
                .skills
                .is_empty()
        );
    }
    for owner in ["../books", "other"] {
        let policy = json!({
            "port": 8000, "clients_function": "accounts::clients",
            "guard_function": "policy::guard", "reads": {"other::list": owner}
        });
        fs::write(&seed, policy.to_string()).unwrap();
        let error = skills::load(&seed, &fixture(&bundle)).err().unwrap();
        assert_eq!(error.to_string(), "skill outside the read map");
    }
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn packed_skills_reject_links_at_each_level_and_non_regular_files() {
    use std::{fs, os::unix::fs::symlink};
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(Uuid::new_v4().to_string());
    let outside = root.join("project/books");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("SKILL.md"), "---\nname: books\n---\nprivate").unwrap();
    let bundle = root.join("bundle");
    let seed = seed_bundle(&bundle);
    for (link, dest) in [
        ("skills", "missing"),
        ("skills", "project"),
        ("skills/books", "missing"),
        ("skills/books", "project/books"),
        ("skills/books/SKILL.md", "project/books/SKILL.md"),
    ] {
        let link = bundle.join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(root.join(dest), &link).unwrap();
        let digest = if dest == "missing" {
            String::new()
        } else {
            fixture(&bundle)
        };
        assert!(skills::load(&seed, &digest).is_err());
        fs::remove_file(link).unwrap();
    }
    fs::create_dir(bundle.join("skills/books/SKILL.md")).unwrap();
    assert!(skills::load(&seed, &fixture(&bundle)).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn bundle_rejects_external_hard_links_large_skills_and_changes_before_restart() {
    use std::fs;
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(Uuid::new_v4().to_string());
    let bundle = root.join("worker");
    let seed = seed_bundle(&bundle);
    let skill = bundle.join("skills/books/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "---\nname: books\n---\noriginal").unwrap();
    let pin = fixture(&bundle);
    let initial = skills::load(&seed, &pin).unwrap();
    let recorded = bundle.join(".content-sha256");
    fs::write(&recorded, format!("{pin}\n")).unwrap();
    assert!(skills::load(&seed, &pin).is_ok());
    fs::write(&skill, "---\nname: books\n---\nreplaced").unwrap();
    assert_eq!(initial.skills["books"], "original");
    assert!(skills::load(&seed, &pin).is_err());
    assert!(skills::load(&seed, &fixture(&bundle)).is_err());
    fs::remove_file(recorded).unwrap();
    fs::hard_link(&skill, root.join("outside")).unwrap();
    assert!(skills::load(&seed, &fixture(&bundle)).is_err());
    fs::remove_file(root.join("outside")).unwrap();
    fs::write(&skill, vec![b'a'; 65536]).unwrap();
    assert!(skills::load(&seed, &fixture(&bundle)).is_ok());
    for len in [65537, 1024 * 1024] {
        fs::write(&skill, vec![b'a'; len]).unwrap();
        assert!(skills::load(&seed, &fixture(&bundle)).is_err());
    }
    fs::remove_dir_all(root).unwrap();
}
