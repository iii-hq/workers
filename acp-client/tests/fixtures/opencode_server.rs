//! The HTTP side of the made-up OpenCode. Each request gets a fresh
//! connection. One stays open to carry events, even before a POST answers.
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

fn request(stream: &TcpStream, auth: &str) -> (String, Value) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap().to_string();
    let mut size = 0;
    let mut authorized = false;
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("authorization") {
            authorized = value.trim() == auth;
        }
        if name.eq_ignore_ascii_case("content-length") {
            size = value.trim().parse().unwrap();
        }
    }
    assert!(authorized);
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).unwrap();
    let data = if size == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    let log = std::env::var("FAKE_ACP_LOG").unwrap();
    if path.ends_with("/environment") {
        let variables = data["variables"].as_object().unwrap();
        assert!(!variables.contains_key("OPENCODE_PASSWORD"));
        // Of the environment only its names are written down, and whose
        // conversation `iii call` is told.
        let names: Vec<&String> = variables.keys().collect();
        let whose = &data["variables"]["III_CALL_DEFAULTS"];
        let told = json!({"names": names, "whose": whose});
        super::append(&log, &json!({"method": path, "params": told}));
    } else {
        super::append(&log, &json!({"method":path,"params":data}));
    }
    (path, data)
}

fn answer(mut stream: TcpStream, status: &str, body: Value) {
    let text = body.to_string();
    write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",text.len()).unwrap();
}

fn send(stream: &mut TcpStream, name: &str, mut data: Value) {
    if data.get("sessionID").is_none() {
        data["sessionID"] = json!("ses_chat");
    }
    let event = json!({"type":name,"data":data});
    write!(stream, "data: {event}\r\n\r\n").unwrap();
}

pub(super) fn serve() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if std::env::var_os("FAKE_NO_STDIO").is_some() {
        eprintln!("Unknown flag: --stdio");
        std::process::exit(2);
    }
    assert!(args.len() == 4 && args[1] == "--stdio" && args[2] == "--hostname=127.0.0.1");
    let port: u16 = args[3].strip_prefix("--port=").unwrap().parse().unwrap();
    assert_ne!(port, 0);
    let password = std::env::var("OPENCODE_PASSWORD").unwrap();
    assert!(URL_SAFE_NO_PAD.decode(&password).unwrap().len() == 32);
    let auth = format!("Basic {}", STANDARD.encode(format!("opencode:{password}")));
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    print!("{{\"url\":\"http://127.0.0.1:");
    std::io::stdout().flush().unwrap();
    println!("{port}\"}}");
    let mut events = None;
    let mut prompts = 0;
    let model = json!({"providerID":"told","id":"m","name":"M","enabled":true,
        "limit":{"context":4000},"variants":[{"id":"high"}]});
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let (path, body) = request(&stream, &auth);
        let exists = |file: &str| std::path::Path::new(file).exists();
        let result = match path.as_str() {
            "/api/info" if std::env::var_os("FAKE_OLD_SERVER").is_some() => {
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html></html>").unwrap();
                return;
            }
            "/api/info" => json!({"version":"2.6.7","pid":std::process::id()}),
            "/api/event" => {
                assert!(events.is_none());
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: ready\r\n\r\n").unwrap();
                send(&mut stream, "server.connected", json!({}));
                events = Some(stream);
                continue;
            }
            "/api/model" => json!({"data":[model]}),
            "/api/agent" => json!({"data":[{"id":"build","name":"Build","mode":"primary"}]}),
            "/api/command" => json!({"data":[{"name":"local","description":"A local action"}]}),
            "/api/session/ses_chat/command" => Value::Null,
            "/api/session?parentID=ses_chat&limit=128" => json!({"data":[
                {"id":"ses_child","parentID":"ses_chat","title":"Inspect"},
                {"id":"ses_other","parentID":"ses_unknown"}
            ],"cursor":{"previous":"p","next":"n"}}),
            "/api/session?parentID=ses_child&limit=128" => json!({"data":[],"cursor":{}}),
            "/api/session/active" if exists("still-active") => json!({"data":{"ses_child":{}}}),
            "/api/session/active" => json!({"data":{}}),
            "/api/session/ses_chat" if exists("busy") => {
                answer(stream, "503 Unavailable", json!({}));
                continue;
            }
            "/api/session/ses_chat" if exists("gone") => {
                answer(
                    stream,
                    "404 Not Found",
                    json!({"_tag":"SessionNotFoundError","sessionID":"ses_chat"}),
                );
                continue;
            }
            "/api/session/ses_chat/inbox" => json!({"data":[
                {"id":"mine","sessionID":"ses_chat","type":"user","delivery":"steer","payload":{"metadata":{"iiiFollowup":true}}},
                {"id":"theirs","sessionID":"ses_chat","type":"user","delivery":"steer","payload":{"text":"someone else"}}
            ]}),
            "/api/session/ses_chat/inbox/mine" => json!({}),
            "/api/session/ses_chat/permission" | "/api/session/ses_chat/form" => {
                json!({"data":[]})
            }
            "/api/session" | "/api/session/ses_chat" => {
                json!({"data":{"id":"ses_chat","model":model,"agent":"build"}})
            }
            "/api/session/ses_child/environment" if exists("no-environment") => {
                answer(stream, "500 Error", json!({}));
                continue;
            }
            "/api/session/ses_chat/model"
            | "/api/session/ses_chat/environment"
            | "/api/session/ses_child/environment" => json!({}),
            "/api/session/ses_chat/prompt" => {
                prompts += 1;
                let key = format!("msg_{prompts}");
                let s = events.as_mut().unwrap();
                send(s, "session.execution.succeeded", json!({}));
                send(s, "session.inbox.enqueued", json!({"inboxID":key}));
                if body["text"] == "join" || body["text"] == "continue" {
                    send(s, "session.execution.succeeded", json!({}));
                    send(s, "session.execution.started", json!({}));
                }
                if body["text"] != "queued" && body["text"] != "withdraw" {
                    send(s, "session.inbox.delivered", json!({"inboxID":key}));
                }
                match body["text"].as_str().unwrap() {
                    "withdraw" => {
                        send(s, "session.execution.succeeded", json!({}));
                        send(
                            s,
                            "session.text.ended",
                            json!({"assistantMessageID":"tail","ordinal":0,"text":"Before withdrawal"}),
                        );
                        answer(
                            stream,
                            "200 OK",
                            json!({"data":{"id":key,"sessionID":"ses_chat"}}),
                        );
                        for _ in 0..400 {
                            if exists("withdraw-now") {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        send(s, "session.inbox.cancelled", json!({"inboxID":key}));
                        continue;
                    }
                    "resumed-child" => {
                        for (child, key) in [("ses_other", "foreign"), ("ses_child", "per_again")] {
                            send(s, "session.execution.started", json!({"sessionID":child}));
                            send(
                                s,
                                "permission.asked",
                                json!({"sessionID":child,"id":key,"action":"shell","resources":["echo again"]}),
                            );
                        }
                    }
                    "again" | "stop-both" => {
                        let child = json!({"sessionID":"ses_child"});
                        send(
                            s,
                            "session.created",
                            json!({"sessionID":"ses_child","parentID":"ses_chat","title":"Inspect"}),
                        );
                        send(s, "session.execution.succeeded", child.clone());
                        send(s, "session.execution.started", child);
                        if body["text"] == "again" {
                            send(
                                s,
                                "permission.asked",
                                json!({"id":"per_again","sessionID":"ses_child","action":"shell","resources":["echo again"]}),
                            );
                        } else {
                            send(
                                s,
                                "session.text.ended",
                                json!({"assistantMessageID":"m","ordinal":0,"text":"Both working"}),
                            );
                        }
                    }
                    "background" => {
                        send(s, "session.execution.succeeded", json!({}));
                        send(s, "session.execution.started", json!({}));
                        send(
                            s,
                            "session.text.ended",
                            json!({"assistantMessageID":"bg","ordinal":0,"text":"Background result"}),
                        );
                        send(
                            s,
                            "permission.asked",
                            json!({"id":"per_bg","action":"shell","resources":["echo test"]}),
                        );
                    }
                    "queued" => {}
                    "duplicate" | "many" => {
                        let duplicate = body["text"] == "duplicate";
                        for i in 0..if duplicate { 2 } else { 33 } {
                            let id = if duplicate { 1 } else { i };
                            send(
                                s,
                                "permission.asked",
                                json!({"id":format!("per_{id}"),"action":"shell","resources":["echo hi"]}),
                            );
                        }
                    }
                    "error" => send(
                        s,
                        "session.execution.failed",
                        json!({"error":{"message":"unknown\nprovider detail"}}),
                    ),
                    "child" => {
                        send(
                            s,
                            "session.created",
                            json!({"parentID":"ses_chat","sessionID":"ses_child","title":"Inspect"}),
                        );
                        send(
                            s,
                            "session.inbox.enqueued",
                            json!({"sessionID":"ses_child","inboxID":"msg_task",
                            "item":{"type":"user","payload":{"text":"Look around"}}}),
                        );
                        send(
                            s,
                            "session.text.ended",
                            json!({"sessionID":"ses_unrelated","assistantMessageID":"no","ordinal":0,"text":"Out of scope"}),
                        );
                        send(
                            s,
                            "session.text.ended",
                            json!({"sessionID":"ses_child","assistantMessageID":"sub","ordinal":0,"text":"Found it"}),
                        );
                        send(
                            s,
                            "session.execution.succeeded",
                            json!({"sessionID":"ses_child"}),
                        );
                        send(
                            s,
                            "session.text.ended",
                            json!({"assistantMessageID":"root","ordinal":0,"text":"Parent"}),
                        );
                        send(s, "session.execution.succeeded", json!({}));
                    }
                    "lose" => {
                        events.take();
                    }
                    "broken" => {
                        write!(s, "data: {{\r\n\r\n").unwrap();
                    }
                    "limit" => send(
                        s,
                        "session.execution.failed",
                        json!({"error":{"status":429,"message":password}}),
                    ),
                    "wait" => send(
                        s,
                        "session.text.delta",
                        json!({"assistantMessageID":"m","ordinal":0,"delta":"Waiting"}),
                    ),
                    "ask" => send(
                        s,
                        "permission.asked",
                        json!({"id":"per_1","action":"shell","resources":["echo hi"]}),
                    ),
                    "question" => send(
                        s,
                        "form.created",
                        json!({"form":{"sessionID":"ses_chat","id":"frm_1","title":"Pick one",
                        "fields":[{"type":"string","title":"Colour","key":"q0","options":[{"value":"r","label":"Red"},{"value":"b","label":"Blue"}]}]}}),
                    ),
                    _ => {
                        send(
                            s,
                            "session.reasoning.ended",
                            json!({"assistantMessageID":"m","ordinal":0,"text":"Thinking"}),
                        );
                        send(
                            s,
                            "session.tool.input.started",
                            json!({"id":"call","name":"edit"}),
                        );
                        send(
                            s,
                            "session.tool.called",
                            json!({"id":"call","input":{"filePath":"a.txt"}}),
                        );
                        send(
                            s,
                            "session.tool.success",
                            json!({"id":"call","content":[{"type":"text","text":"Updated"}],
                            "metadata":{"files":[{"file":"a.txt","patch":"-old\n+new"}]}}),
                        );
                        send(
                            s,
                            "session.text.delta",
                            json!({"assistantMessageID":"m","ordinal":1,"delta":"Do"}),
                        );
                        send(
                            s,
                            "session.text.ended",
                            json!({"assistantMessageID":"m","ordinal":1,"text":"Done"}),
                        );
                        send(
                            s,
                            "session.step.ended",
                            json!({"tokens":{"input":10,"output":3,"reasoning":1,"cache":{"read":6,"write":0}},"cost":0.25}),
                        );
                        send(s, "session.execution.succeeded", json!({}));
                    }
                }
                json!({"data":{"id":key,"sessionID":"ses_chat"}})
            }
            "/api/session/ses_chat/interrupt" => json!({"interrupted":true}),
            "/api/session/ses_other/permission/foreign/reply" => json!({}),
            "/api/session/ses_child/interrupt" if exists("http-error") => {
                answer(stream, "503 Unavailable", json!({}));
                continue;
            }
            "/api/session/ses_child/interrupt" if exists("still-active") => {
                json!({"interrupted":true})
            }
            "/api/session/ses_child/interrupt" => json!({"interrupted":false}),
            "/api/session/ses_child/permission/per_again/reply" => {
                let s = events.as_mut().unwrap();
                send(
                    s,
                    "session.text.ended",
                    json!({"sessionID":"ses_child","assistantMessageID":"new","ordinal":0,"text":"Second reply"}),
                );
                send(
                    s,
                    "session.execution.succeeded",
                    json!({"sessionID":"ses_child"}),
                );
                send(s, "session.execution.succeeded", json!({}));
                json!({})
            }
            "/api/session/ses_chat/inbox/msg_1" | "/api/session/ses_chat/inbox/msg_2" => json!({}),
            "/api/session/ses_chat/permission/per_bg/reply" => json!({}),
            "/api/session/ses_chat/form/frm_1/reply"
            | "/api/session/ses_chat/permission/per_1/reply" => {
                send(
                    events.as_mut().unwrap(),
                    "session.execution.succeeded",
                    json!({}),
                );
                json!({})
            }
            _ => panic!("unexpected request"),
        };
        answer(stream, "200 OK", result);
    }
}
