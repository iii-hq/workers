use super::*;

fn first() -> Turn {
    Turn {
        session: "s".into(),
        id: "first".into(),
        merged: false,
        queued: false,
    }
}

#[test]
fn a_turn_id_is_optional_but_a_wrong_one_or_two_deliveries_fail() {
    let calls = Calls::default();
    let t = first();
    let mut receipts = vec![
        json!({"session":"s","event":"received","text":"one"}),
        json!({"session":"s","event":"received","text":"two"}),
    ];
    calls
        .turns
        .lock()
        .unwrap()
        .push(json!({"session":"s","turn":"first","text":"one","accepted":true}));
    calls
        .reports
        .lock()
        .unwrap()
        .push(json!({"session_id":"s","turn_id":"first","kind":"completed","status":"completed"}));
    calls.pair(&t, "one", "two", "first", &receipts).unwrap();
    assert!(calls.pair(&t, "one", "two", "second", &receipts).is_err());
    calls
        .turns
        .lock()
        .unwrap()
        .push(json!({"session":"s","turn":"second","text":"two","accepted":true}));
    calls
        .reports
        .lock()
        .unwrap()
        .push(json!({"session_id":"s","turn_id":"second","kind":"completed","status":"completed"}));
    calls.pair(&t, "one", "two", "second", &receipts).unwrap();
    receipts[1]["turn"] = json!("first");
    assert!(calls.pair(&t, "one", "two", "second", &receipts).is_err());
    receipts[1]["turn"] = json!("second");
    receipts.push(receipts[1].clone());
    assert!(calls.pair(&t, "one", "two", "second", &receipts).is_err());
}

#[test]
fn stop_counts_reports_even_when_the_harness_only_ends_once() {
    let calls = Calls::default();
    calls
        .turns
        .lock()
        .unwrap()
        .push(json!({"session":"s","turn":"first","text":"one","accepted":true}));
    for n in 1..=2 {
        calls.reports.lock().unwrap().push(
            json!({"session_id":"s","turn_id":"first","kind":"completed","status":"cancelled"}),
        );
        assert_eq!(calls.cancelled(&first(), "one").is_ok(), n == 1);
    }
}

#[test]
fn a_failed_start_needs_both_a_reason_and_a_visible_error() {
    let t = first();
    let calls = Calls::default();
    calls
        .turns
        .lock()
        .unwrap()
        .push(json!({"session":"s","turn":"first","text":"Refuse","accepted":false}));
    let end = json!({"session_id":"s","turn_id":"first","status":"failed","terminal":true,
        "reason":"Cannot start"});
    let notice = [
        json!({"entry_id":"e_first_error","custom":{"custom_type":"error","data":{"code":"harness_start_failed","message":"Cannot start"}}}),
    ];
    calls.failed_start(&t, &end, &notice).unwrap();
    let mut blank = end.clone();
    blank["reason"] = json!(" ");
    assert!(calls.failed_start(&t, &blank, &notice).is_err());
    calls.turns.lock().unwrap()[0]["accepted"] = json!(true);
    let mut rows = [
        json!({"entry_id":"e_first_1","origin":{"turn_id":"first"},"message":{
            "role":"assistant","agent":"acp-pine","provider":"acp-pine","model":"fake-smart",
            "timestamp":1,"stop_reason":"error","content":[{"type":"text","text":"Cannot start"}]
        }}),
    ];
    assert!(calls.failed_start(&t, &end, &rows).is_err());
    calls.reports.lock().unwrap().push(
        json!({"session_id":"s","turn_id":"first","kind":"completed","status":"failed","reason":"Cannot start"}),
    );
    calls.failed_start(&t, &end, &rows).unwrap();
    rows[0]["origin"]["turn_id"] = json!("other");
    assert!(calls.failed_start(&t, &end, &rows).is_err());
    rows[0]["origin"]["turn_id"] = json!("first");
    rows[0]["message"]["stop_reason"] = json!("end");
    assert!(calls.failed_start(&t, &end, &rows).is_err());
    assert!(calls.failed_start(&t, &end, &[]).is_err());
}
