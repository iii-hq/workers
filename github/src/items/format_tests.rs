//! This worker's real answers against the shared vectors of the format
//! (`docs/sops/items-for-pages/vectors.json`), over `tests/fixtures/demo-gh.py`.
//! What a case says of a service is brought about at the stand-in here.

use std::collections::BTreeSet;
use std::sync::Arc;

use iii_sdk::errors::Error;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

use super::can_tests::{day, item, opened};
use super::change::{changes, wrote};
use super::changes::ChangesRequest;
use super::choices::{ChoicesRequest, choices};
use super::format::{Kind, id_of};
use super::list::LIST_ID;
use super::looks::Looks;
use super::on_change::{ItemsChanged, OnChangeArgs, event};
use super::on_change_tests::{PACE, shop};
use super::read::ReadRequest;
use super::read_tests::PULL;
use super::reports::{ReportRequest, ReportsRequest, report, reports};
use super::sources::sources;
use super::tests::{TWO_MINUTES, later, listed, reset};
use super::vectors::{
    ANSWERS, address, broken, cases, holds, schema, tells_right_from_wrong, vectors,
};
use super::whole_file::{WholeFileRequest, whole_file};
use crate::functions::writes;
use crate::reads::demo::{Day, asked};
use crate::reads::gh::{args, coded};

fn value(answer: impl Serialize) -> Value {
    serde_json::to_value(answer).unwrap()
}

/// A list of the day, as it goes out.
async fn list(day: &Day, request: Value) -> Value {
    let got = listed(day, request).await;
    value(got.unwrap())
}

fn rows(list: &Value) -> impl Iterator<Item = &Value> {
    list["items"].as_array().unwrap().iter()
}

/// All answers of `sources` and `list`, and the event as each of its two
/// callers makes it.
#[tokio::test]
async fn real_answers_hold_and_wrong_ones_do_not() {
    let day = Day::new().await;
    tells_right_from_wrong("sources", &value(sources(&day.cfg).await.unwrap()));
    let pulls = json!({ "kind": "pull_request", "places": ["acme/shop"], "state": "all" });
    tells_right_from_wrong("list", &list(&day, pulls).await);
    holds("list", &list(&day, json!({ "kind": "issue" })).await);

    // Somebody merges one at GitHub.
    let (told, mut seen) = unbounded_channel();
    let (cfg, args_of) = (Arc::new(day.cfg.clone()), [shop("pull_request")]);
    let mut looks = Looks::default();
    looks.round(&cfg, &args_of, &told, true).await;
    while seen.try_recv().is_ok() {}
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let pull = items.iter_mut().find(|i| i["number"] == 463).unwrap();
        pull["state"] = json!("MERGED");
    });
    later(PACE).await;
    looks.round(&cfg, &args_of, &told, false).await;
    let of_github = value(seen.try_recv().unwrap());
    assert_eq!(of_github["by"], "service");
    tells_right_from_wrong("on_change", &of_github);

    // And this worker writes to another.
    let mut heard = changes();
    wrote(&args(["pr", "comment", "482", "-R", "acme/shop"]), "");
    let mut all = std::iter::from_fn(|| heard.try_recv().ok());
    let own = all.find(|c| c.wrote && c.items == [(Kind::PullRequest, 482)]);
    let own = value(event(&day.cfg, &own.unwrap()).await);
    assert_eq!(own["by"], "worker");
    holds("on_change", &own);
}

/// Open and merged, an issue, and one that is hardly there.
#[tokio::test]
async fn an_item_holds_whatever_its_state() {
    let day = day(|state| {
        let long = json!("é".repeat(30_000));
        item(state, 484)["body"] = long.clone();
        // One's own words, of which only the start is read.
        let own = &mut item(state, 478)["talk"][0];
        own["author"] = json!("ana");
        own["body"] = long;
        let pull = item(state, 481);
        pull["auto"] = json!("SQUASH");
        pull["body"] = json!("");
        pull["threads"] = json!([]);
        pull["checks"] = json!([]);
    })
    .await;
    let pull = value(opened(&day, PULL).await);
    tells_right_from_wrong("read", &pull);
    for id in [
        "pull_request:github.com/acme/shop#481",
        "pull_request:github.com/acme/shop#475",
        "issue:github.com/acme/shop#478",
        "issue:github.com/acme/shop#484",
        "issue:github.com/acme/shop#473",
    ] {
        holds("read", &value(opened(&day, id).await));
    }
    day.change(|state| {
        state["permission"] = json!("READ");
        state["checks_hidden"] = json!(true);
        item(state, 482)["locked"] = json!(true);
    });
    later(TWO_MINUTES).await;
    holds("read", &value(opened(&day, PULL).await));
}

/// It has lines of every kind in its diff.
const PATH: &str = "inventory/src/sync.ts";
const HEAD: &str = "9f2c1ab000000000000000000000000000000000";
/// The commit before it, still in the pull request.
const BEFORE: &str = "a7733e1000000000000000000000000000000000";

/// What #482 changes, one file of it, and names to choose from.
#[tokio::test]
async fn the_files_and_the_names_hold() {
    let day = day(|state| {
        state["code"]["shop"] = json!({ PATH: "new\n" });
        let file = json!({ "filename": "f", "status": "added", "additions": 1, "deletions": 0, "patch": "+1" });
        state["diffs"][HEAD] = json!({ "message": "All of it", "files": [file] });
    })
    .await;
    let files = async |more: Value| {
        let mut ask = json!({ "id": PULL });
        ask.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let got = super::changes::changes(&day.cfg, &asked(ask)).await;
        value(got.unwrap())
    };
    tells_right_from_wrong("files", &files(json!({ "patches": true })).await);
    for more in [
        json!({}),
        json!({ "path": PATH }),
        json!({ "commit": HEAD }),
    ] {
        holds("files", &files(more).await);
    }
    let ask = asked(json!({ "id": PULL, "path": PATH, "head_sha": HEAD }));
    let file = whole_file(&day.cfg, &ask).await.unwrap();
    tells_right_from_wrong("file", &value(file));
    let names = async |field: &str| {
        let ask = json!({ "kind": "pull_request", "field": field, "id": PULL });
        value(choices(&day.cfg, &asked(ask)).await.unwrap())
    };
    tells_right_from_wrong("choices", &names("assignee").await);
    for field in ["reviewer", "label", "milestone"] {
        holds("choices", &names(field).await);
    }
}

/// What is attached to #482, where nothing is, and where GitHub has no such tab.
#[tokio::test]
async fn the_reports_hold() {
    let day = day(|_| {}).await;
    let all = async |id: &str| {
        let ask = asked(json!({ "id": id }));
        value(reports(&day.cfg, &ask).await.unwrap())
    };
    tells_right_from_wrong("reports", &all(PULL).await);
    for id in [
        "pull_request:github.com/acme/shop#481",
        "pull_request:github.com/acme/shop#9999",
    ] {
        holds("reports", &all(id).await);
    }
    let one = async |report_id: &str| {
        let ask = asked(json!({ "id": PULL, "report": report_id }));
        value(report(&day.cfg, &ask).await.unwrap())
    };
    tells_right_from_wrong("report", &one("1").await);
    holds("report", &one("2").await);
    day.change(|state| state["no_artifacts"] = json!(true));
    crate::reads::forget();
    holds("reports", &all(PULL).await);
}

#[tokio::test]
async fn a_comment_goes_to_the_line_that_was_read_or_nowhere() {
    for case in cases("lines") {
        let day = Day::new().await;
        let ask = asked(json!({ "id": PULL, "path": PATH }));
        let read = super::changes::changes(&day.cfg, &ask).await;
        let read = value(read.unwrap());
        assert_eq!(read["files"][0]["patch"], vectors()["lines"]["patch"]);
        let mut on =
            json!({ "path": PATH, "head_sha": read["head_sha"], "version": read["version"] });
        for (field, value) in case["on"].as_object().unwrap() {
            on[field] = match value.as_str() {
                Some("older") => json!(BEFORE),
                Some("another") => json!("release"),
                _ => value.clone(),
            };
        }
        if let Some(field) = case["without"].as_str() {
            assert!(on.as_object_mut().unwrap().remove(field).is_some());
        }
        let review = json!({ "repo": "acme/shop", "number": 482, "event": "comment",
            "comments": [{ "on": on, "body": "Why this line?" }] });
        let sent = review_of(&day, review).await;
        let sends = day.state()["calls"].to_string().matches("/reviews").count();
        let fails = &case["fails"];
        if fails.is_null() {
            assert_eq!((sent, sends), (Ok(()), 1), "{case}");
            crate::reads::forget();
            let got = value(opened(&day, PULL).await);
            let mut talk = got["talk"].as_array().unwrap().iter();
            let there = talk.find(|t| t["body"]["value"] == "Why this line?");
            let there = &there.unwrap()["on"];
            for field in ["path", "head_sha", "version", "start_new_line"] {
                assert_eq!(there[field], on[field], "{case}: {there}");
            }
            // GitHub names a line that did not change by its new number.
            let line = if on["new_line"].is_null() {
                "old_line"
            } else {
                "new_line"
            };
            assert_eq!(there[line], on[line], "{case}: {there}");
            continue;
        }
        assert_eq!(sends, 0, "{case}");
        let code = sent.expect_err("it went through");
        if let Some(wants) = fails.as_str() {
            assert_eq!(code, wants, "{case}");
        }
    }
}

/// The code it fails with.
async fn review_of(day: &Day, review: Value) -> Result<(), String> {
    match writes::review(&day.cfg, &asked(review)).await {
        Ok(_) => Ok(()),
        Err(Error::Remote { code, .. }) => Err(code),
        Err(other) => panic!("{other}"),
    }
}

#[test]
fn an_id_is_the_address_in_lower_case() {
    for case in cases("ids") {
        assert_eq!(case["id"], address(&case));
        // The others are of services that this worker does not read.
        if case["provider"] == "github" {
            let of = |field: &str| case[field].as_str().unwrap();
            let kind = asked::<Kind>(case["kind"].clone());
            let number = of("key").parse().unwrap();
            let id = id_of(kind, of("host"), of("scope"), number);
            assert_eq!(case["id"], id);
        }
    }
}

/// One whose `in` is misspelt would never be tried.
#[test]
fn each_answer_is_one_that_is_tested() {
    for case in ["right", "wrong"].into_iter().flat_map(cases) {
        let of = case["in"].as_str().unwrap();
        assert!(ANSWERS.contains(&of), "{case}");
    }
}

/// The same fields as every other worker takes.
#[test]
fn a_question_has_the_fields_of_the_format() {
    let names = |properties: &Value| -> BTreeSet<String> {
        let all = properties.as_object().unwrap();
        all.keys().cloned().collect()
    };
    let shared = &schema()["definitions"];
    let own = super::catalog();
    let own = own.iter().find(|f| f.function_id == LIST_ID).unwrap();
    let own = value(&own.request_schema);
    let list = &shared["list_request"]["properties"];
    assert_eq!(names(&own["properties"]), names(list));
    for (own, name) in [
        (value(schemars::schema_for!(ReadRequest)), "read_request"),
        (
            value(schemars::schema_for!(ChangesRequest)),
            "files_request",
        ),
        (
            value(schemars::schema_for!(WholeFileRequest)),
            "file_request",
        ),
        (
            value(schemars::schema_for!(ChoicesRequest)),
            "choices_request",
        ),
        (
            value(schemars::schema_for!(ReportsRequest)),
            "reports_request",
        ),
        (
            value(schemars::schema_for!(ReportRequest)),
            "report_request",
        ),
    ] {
        let wants = names(&shared[name]["properties"]);
        assert_eq!(names(&own["properties"]), wants, "{name}");
    }
    let filters = &own["definitions"]["Filters"]["properties"];
    assert_eq!(names(filters), names(&list["filters"]["properties"]));
    let args = value(schemars::schema_for!(OnChangeArgs));
    let shared = &shared["on_change_args"]["properties"];
    assert_eq!(names(&args["properties"]), names(shared));
}

/// A job as the stand-in has it. GitHub has none that is allowed to fail.
fn job(n: usize, how: &str) -> Option<Value> {
    let (conclusion, seconds) = match how {
        "passed" => ("SUCCESS", 60),
        "failed" => ("FAILURE", 60),
        "skipped" => ("SKIPPED", 1),
        "running" | "waits" => ("SUCCESS", 1_000_000),
        "may_fail" => return None,
        other => panic!("teach this test a job that {other}"),
    };
    let mut job = json!({ "name": format!("Job {n}"), "run": 482_009, "seconds": seconds,
        "startedAt": "2026-12-18T16:00:00Z", "conclusion": conclusion });
    if how == "waits" {
        job["status"] = json!("WAITING");
    }
    Some(job)
}

#[tokio::test]
async fn a_row_says_what_there_is() {
    let day = Day::new().await;
    // It becomes the day with the first question.
    list(&day, json!({ "kind": "issue" })).await;
    let first = day.state()["items"].clone();
    let mut done = 0;
    for case in cases("rows") {
        let (name, thing) = (&case["name"], &case["thing"]);
        let jobs = thing["jobs"].as_array();
        let jobs: Option<Option<Vec<Value>>> = jobs.map(|jobs| {
            let jobs = jobs.iter().enumerate();
            jobs.map(|(n, how)| job(n, how.as_str().unwrap())).collect()
        });
        if jobs == Some(None) {
            continue;
        }
        let number = if thing["kind"] == "issue" { 478 } else { 482 };
        day.change(|state| {
            state["items"] = first.clone();
            state["checks_hidden"] = json!(thing["jobs_kept_back"] == true);
            let unknown = thing["can_go_in"] == "unknown";
            state["unsettled"] = json!(if unknown { 99 } else { 0 });
            let items = state["items"].as_array_mut().unwrap();
            let item = items.iter_mut().find(|i| i["number"] == number).unwrap();
            if let Some(Some(jobs)) = jobs {
                item["checks"] = json!(jobs);
            }
            if let Some(state) = thing["state"].as_str() {
                item["state"] = json!(state.to_uppercase());
            }
            if thing["title"].is_string() {
                item["title"] = thing["title"].clone();
            }
            if number == 482 {
                item["draft"] = json!(thing["draft"] == true);
                item["conflicts"] = json!(thing["can_go_in"] == "conflict");
            }
        });
        crate::reads::forget();
        let ask = json!({ "kind": thing["kind"], "places": ["acme/shop"], "state": "all" });
        let got = list(&day, ask).await;
        holds("list", &got);
        let key = number.to_string();
        let row = rows(&got).find(|row| row["key"] == key);
        let row = row.unwrap_or_else(|| panic!("{name}: it is not listed"));
        for (at, wants) in case["row"].as_object().unwrap() {
            assert_eq!(row.pointer(at), Some(wants), "{name}: {at} of {row:#}");
        }
        for at in case["without"].as_array().into_iter().flatten() {
            let found = row.pointer(at.as_str().unwrap());
            assert_eq!(found, None, "{name}: {at}");
        }
        done += 1;
    }
    assert_eq!(done + 1, cases("rows").len(), "one is not for GitHub");
}

#[tokio::test]
async fn a_place_is_on_a_host_that_is_connected_or_nowhere() {
    let mut day = Day::new().await;
    let vectors = vectors();
    let connected = vectors["places"]["connected"].as_array().unwrap();
    let connected: Vec<&str> = connected.iter().filter_map(Value::as_str).collect();
    let own = connected[0];
    day.cfg.allowed_hosts = connected[1..].iter().map(|h| h.to_string()).collect();
    for case in cases("places") {
        // gh always has a host of its own.
        if case["own_host"] == false {
            continue;
        }
        let (name, place) = (&case["name"], &case["place"]);
        let beside = format!("{own}/acme/docs");
        let ask = json!({ "kind": "pull_request", "places": [place, beside] });
        let got = list(&day, ask).await;
        holds("list", &got);
        let of = |scope: &str| -> BTreeSet<&str> {
            let rows = rows(&got).filter(|row| row["scope"] == scope);
            rows.filter_map(|row| row["host"].as_str()).collect()
        };
        let on = case["on"].as_str();
        let wants: BTreeSet<&str> = on.into_iter().collect();
        assert_eq!(of("acme/shop"), wants, "{name}");
        assert_eq!(of("acme/docs"), BTreeSet::from([own]), "{name}");
        let problem = &got["problems"][0];
        assert_eq!(problem["code"], case["problem"], "{name}");
        if on.is_none() {
            assert_eq!(problem["place"], *place, "{name}");
        }
    }
}

/// `problem` has the code of the case, and what a page needs with it.
fn is_told(problem: &Value, case: &Value) {
    assert_eq!(problem["code"], case["code"], "{case}: {problem}");
    for field in case["has"].as_array().unwrap() {
        let field = field.as_str().unwrap();
        assert!(
            problem[field].is_string(),
            "{case}: no {field} in {problem}"
        );
    }
}

#[tokio::test]
async fn a_failure_is_said_and_costs_no_page() {
    for case in cases("failures") {
        let mut day = Day::new().await;
        let ask = |cursor: &Value| json!({ "kind": "pull_request", "places": ["acme/shop"], "limit": 2, "cursor": cursor });
        let first = list(&day, ask(&Value::Null)).await;
        assert!(first["next"].is_string());
        let host = format!("{}.github.com", day.cfg.token);
        match case["given"].as_str().unwrap() {
            "nobody is signed in" => std::fs::write(host, "out").unwrap(),
            "the service does not answer" => std::fs::write(host, "down").unwrap(),
            "the service takes too long" => {
                std::fs::write(host, "waits").unwrap();
                day.cfg.default_timeout_ms = 3_000;
            }
            "the limit is used up" => day.change(|state| {
                state["fails"] = json!("gh: API rate limit exceeded for user ID 1. (HTTP 403)");
                state["rate"] = json!({ "limit": 5000, "remaining": 0, "resetAt": reset() });
            }),
            "one of two places is gone" => {
                let ask = json!({ "kind": "pull_request", "places": ["acme/docs", "acme/gone"] });
                let got = list(&day, ask).await;
                holds("list", &got);
                is_told(&got["problems"][0], &case);
                assert!(rows(&got).next().is_some(), "{case}");
                continue;
            }
            "a cursor that is none" => {
                let refused = listed(&day, ask(&json!("none"))).await;
                let (code, message) = match refused.map_err(coded) {
                    Err(Error::Remote { code, message, .. }) => (code, message),
                    other => panic!("{case}: {other:?}"),
                };
                assert_eq!(case["fails"], code);
                assert!(message.starts_with(&format!("{code}: ")), "{message}");
                continue;
            }
            other => panic!("teach this test what it is when {other}"),
        }
        later(TWO_MINUTES).await;
        let next = list(&day, ask(&first["next"])).await;
        holds("list", &next);
        is_told(&next["problems"][0], &case);
        assert_eq!(rows(&next).count(), 0, "{case}");
        assert_eq!(next["next"], first["next"], "{case}: the same page again");
        let same = list(&day, ask(&Value::Null)).await;
        holds("list", &same);
        let ids = |list: &Value| -> Vec<Value> { rows(list).map(|r| r["id"].clone()).collect() };
        if case["late"] == true {
            is_told(&same["late"]["problem"], &case);
            assert_eq!(ids(&same), ids(&first), "{case}");
        } else {
            is_told(&same["problems"][0], &case);
            assert!(ids(&same).is_empty() && same["late"].is_null(), "{case}");
        }
    }
}

#[test]
fn an_observer_hears_what_it_chose() {
    for case in cases("observers") {
        let mut event = json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "by": "worker" });
        for field in ["items", "places"] {
            event[field] = case["event"][field].clone();
        }
        holds("on_change", &event);
        assert!(broken("on_change_args", &case["args"]).is_empty(), "{case}");
        let args: OnChangeArgs = asked(case["args"].clone());
        let event: ItemsChanged = asked(event);
        assert_eq!(args.wants(&event), case["hears"] == true, "{case}");
    }
}
