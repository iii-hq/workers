use std::collections::BTreeMap;

use iii_browser_sign_ins::Code;

use super::*;

#[test]
fn the_code_is_under_a_name_the_traces_leave_out() {
    let output = OfferOutput {
        ticket: "t".to_string(),
        secret_code: "iii-sign-ins-1.made-up".to_string(),
        seconds: 300,
        profile: "p".to_string(),
    };
    let output = serde_json::to_value(output).unwrap();
    let recorded = iii_helpers::observability::redact(&output);
    assert_eq!(recorded["ticket"], "t");
    assert!(!recorded.to_string().contains("made-up"), "{recorded}");
}

#[test]
fn an_answer_is_one_word_of_the_format() {
    assert_eq!(answer(Ok(())).answer, "yes");
    assert_eq!(answer(Err(Refusal::CodeOver)).answer, "code_over");
}

#[test]
fn the_page_is_told_counts_hosts_and_what_is_replaced() {
    let view = View::Arrived {
        left: Duration::from_secs(9),
        words: "one two three four".to_string(),
        sites: vec![SiteView {
            site: "example.com".to_string(),
            cookies: 2,
            left_out: BTreeMap::from([(LeftOut::OtherHost, 3)]),
            other_hosts: vec!["a.example.com".to_string()],
        }],
        already: Already::Known(BTreeMap::from([("example.com".to_string(), 5)])),
    };
    let status = serde_json::to_value(status_of(Some(view))).unwrap();
    assert_eq!(
        status,
        json!({
            "step": "arrived",
            "seconds": 9,
            "words": "one two three four",
            "sites": [{
                "site": "example.com", "cookies": 2, "replaces": 5,
                "left_out": { "other_host": 3 }, "other_hosts": ["a.example.com"],
            }],
            "replaces_known": true,
        })
    );
    let gone = serde_json::to_value(status_of(None)).unwrap();
    assert_eq!(
        (&gone["step"], &gone["ended"]),
        (&json!("over"), &json!("gone"))
    );
}

#[test]
fn a_site_of_which_nothing_arrived_replaces_nothing() {
    let already = Already::Known(BTreeMap::from([("example.com".to_string(), 5)]));
    let site = |cookies| SiteView {
        site: "example.com".to_string(),
        cookies,
        left_out: BTreeMap::new(),
        other_hosts: Vec::new(),
    };
    assert_eq!(site_output(site(0), &already).replaces, 0);
    assert_eq!(site_output(site(1), &already).replaces, 5);
}

/// The clock of a paused test goes on when it sleeps.
#[tokio::test(start_paused = true)]
async fn the_timer_wipes_what_nobody_asks_for_any_more() {
    let purpose = Purpose {
        receiver: Receiver::Browser,
        address: Address::parse("https://iii.example.com").unwrap(),
        into: "Work".to_string(),
        sites: Sites::Any,
    };
    let desk = Arc::new(Desk::default());
    let offer = Offer::new(purpose, now()).unwrap();
    assert!(Code::parse(offer.code().text()).is_ok());
    desk.offer("work-id".to_string(), false, offer, now());
    sweep_after(&desk, |desk| desk, VALID_FOR);
    tokio::time::sleep(VALID_FOR).await;
    assert!(!desk.holds_nothing());
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(desk.holds_nothing());
}

#[test]
fn a_call_without_a_name_is_refused_and_told_to_try_again() {
    let said = |wanted, who| only(wanted, who, "not yours").map_err(|e| e.to_string());
    for wanted in [Who::Page, Who::Program] {
        assert!(said(wanted, wanted).is_ok());
        let nameless = said(wanted, Who::Nameless).unwrap_err();
        assert!(nameless.contains("not yours"), "{nameless}");
        assert!(nameless.contains("try again"), "{nameless}");
        // Nobody else would get any further by that.
        let nobody = said(wanted, Who::Nobody).unwrap_err();
        assert!(!nobody.contains("try again"), "{nobody}");
    }
    assert!(said(Who::Page, Who::Program).is_err());
    assert!(said(Who::Program, Who::Page).is_err());
}
