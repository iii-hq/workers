//! Against `wire/test-data.json`, which another implementation made.

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hpke::Deserializable;
use serde_json::Value;

use super::package::PrivateKey;
use super::*;
use crate::{Address, Cookie, LeftOut, SameSite, Secret, SiteCookies};

fn data() -> Value {
    serde_json::from_str(include_str!("../../wire/test-data.json")).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn list(value: &Value) -> &Vec<Value> {
    value.as_array().unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text(value)).unwrap()
}

/// The receiver of the test data, with one of its codes made `now`.
fn receiver(data: &Value, code: &Value, now: Instant) -> Offer {
    let key = PrivateKey::from_bytes(&bytes(&data["receiver"]["private_key"])).unwrap();
    Offer::with(Code::parse(text(code)).unwrap(), Box::new(key), now)
}

fn refused(offer: &mut Offer, package: &[u8], now: Instant) -> &'static str {
    offer.open(package, now).map_or_else(Refusal::name, |_| "")
}

/// The sites as the document writes them.
fn as_written(sites: &mut [SiteCookies]) -> Value {
    serde_json::from_slice(&content::write(sites).unwrap()).unwrap()
}

/// The library, held to the RFC's own numbers for the suite used here.
#[test]
fn the_encryption_is_the_one_of_rfc_9180() {
    use hpke::{OpModeR, aead::AesGcm256, kdf::HkdfSha256, kem::X25519HkdfSha256};
    type SenderKey = <X25519HkdfSha256 as hpke::Kem>::EncappedKey;

    let vector: Value = serde_json::from_str(include_str!("../../wire/rfc9180.json")).unwrap();
    let hex = |field: &str| -> Vec<u8> {
        text(&vector[field])
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    };
    let opened = hpke::single_shot_open::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
        &OpModeR::Base,
        &PrivateKey::from_bytes(&hex("skRm")).unwrap(),
        &SenderKey::from_bytes(&hex("enc")).unwrap(),
        &hex("info"),
        &hex("ct"),
        &hex("aad"),
    );
    assert_eq!(opened, Ok(hex("pt")));
}

#[test]
fn the_known_packages_open_with_the_known_words() {
    let data = data();
    for known in list(&data["known"]) {
        let now = Instant::now();
        let mut offer = receiver(&data, &known["code"], now);
        let mut opened = offer.open(&bytes(&known["package"]), now).unwrap();
        assert_eq!(as_written(&mut opened.sites), known["kept"]);
        let words: Vec<&str> = list(&known["words"]).iter().map(text).collect();
        assert_eq!(opened.words.to_string(), words.join(" "));
    }
}

#[test]
fn the_known_codes_say_what_they_are_for() {
    let data = data();
    for known in list(&data["known"]) {
        let code = Code::parse(&format!("  {}\n", text(&known["code"]))).unwrap();
        assert_eq!(code.text(), text(&known["code"]));
        assert_eq!(format!("{code:?}"), "Code([hidden])");
        let purpose = code.purpose();
        let payload = &known["payload"];
        assert_eq!(purpose.into, text(&payload["into"]));
        assert_eq!(purpose.address.as_str(), text(&payload["address"]));
        assert_eq!(
            serde_json::to_value(&purpose.sites).unwrap(),
            payload["sites"]
        );
        assert_eq!(
            serde_json::to_value(purpose.receiver).unwrap(),
            payload["receiver"]
        );
    }
}

#[test]
fn a_sender_compares_the_address_and_the_end() {
    let data = data();
    for case in list(&data["sender"]) {
        let code = Code::parse(text(&case["code"])).unwrap();
        let typed = Address::parse(text(&case["address"])).unwrap();
        let answer = code.check(&typed, case["now"].as_u64().unwrap());
        assert_eq!(
            answer.err().map(CodeError::name),
            case["answer"].as_str(),
            "{}",
            case["what"]
        );
    }
}

#[test]
fn every_wrong_code_is_refused_by_its_name() {
    let data = data();
    for case in list(&data["refused_codes"]) {
        let refusal = Code::parse(text(&case["code"])).map_or_else(CodeError::name, |_| "");
        assert_eq!(refusal, text(&case["refusal"]), "{}", case["what"]);
    }
    for case in list(&data["unusable_keys"]) {
        let code = Code::parse(text(&case["code"])).unwrap();
        assert_eq!(seal(&code, &mut []), Err(SealError::BadKey));
    }
}

#[test]
fn every_wrong_package_is_refused_by_its_name() {
    let data = data();
    for case in list(&data["refused_packages"]) {
        let known = usize::try_from(case["known"].as_u64().unwrap()).unwrap();
        let now = Instant::now();
        let mut offer = receiver(&data, &data["known"][known]["code"], now);
        let mut package = bytes(&case["package"]);
        if let Some(size) = case["padded_to"].as_u64() {
            package.resize(usize::try_from(size).unwrap(), 0);
        }
        let refusal = refused(&mut offer, &package, now);
        assert_eq!(refusal, text(&case["refusal"]), "{}", case["what"]);
    }
}

#[test]
fn a_code_is_over_after_one_package_five_minutes_or_five_wrong_ones() {
    let data = data();
    let known = &data["known"][0];
    let good = bytes(&known["package"]);
    let mut changed = good.clone();
    *changed.last_mut().unwrap() ^= 1;
    for case in list(&data["sequences"]) {
        let made = Instant::now();
        let mut offer = receiver(&data, &known["code"], made);
        for step in list(&case["steps"]) {
            let now = made + Duration::from_secs(step["at"].as_u64().unwrap());
            let answer = if step["ask"].is_string() {
                let known = offer.knows(&bytes(&step["ask"]), now);
                known.map_or_else(Refusal::name, |()| "")
            } else if step["package"] == "good" {
                refused(&mut offer, &good, now)
            } else {
                refused(&mut offer, &changed, now)
            };
            let expected = step["answer"].as_str().unwrap_or("");
            assert_eq!(answer, expected, "{} at {}", case["what"], step["at"]);
        }
    }
}

#[test]
fn a_package_of_another_code_does_not_count_as_a_try() {
    let data = data();
    let now = Instant::now();
    let mut offer = receiver(&data, &data["known"][0]["code"], now);
    for _ in 0..9 {
        let other = bytes(&data["known"][1]["package"]);
        assert_eq!(refused(&mut offer, &other, now), "other_code");
    }
    assert!(
        offer
            .open(&bytes(&data["known"][0]["package"]), now)
            .is_ok()
    );
}

fn cookie(host: &str, value: &str) -> Cookie {
    Cookie {
        host: host.to_string(),
        host_only: true,
        name: Secret::new("made-up-name".to_string()),
        value: Secret::new(value.to_string()),
        path: "/".to_string(),
        secure: true,
        http_only: true,
        expires: None,
        same_site: SameSite::Unspecified,
    }
}

fn work() -> Purpose {
    Purpose {
        receiver: Receiver::Browser,
        address: Address::parse("https://iii.example.com").unwrap(),
        into: "Work".to_string(),
        sites: Sites::Any,
    }
}

fn site(name: &str, cookies: Vec<Cookie>) -> SiteCookies {
    SiteCookies {
        cookies,
        ..SiteCookies::new(name)
    }
}

#[test]
fn what_is_sealed_opens_only_there_and_shows_nothing_on_the_way() {
    let now = Instant::now();
    let mut offer = Offer::new(work(), now).unwrap();
    let mut other = Offer::new(work(), now).unwrap();
    let mut sites = [site(
        "example.com",
        vec![cookie("a.example.com", "made-up-value")],
    )];
    let code = Code::parse(offer.code().text()).unwrap();
    let sealed = seal(&code, &mut sites).unwrap();
    let again = seal(&code, &mut sites).unwrap();
    assert_ne!(sealed.package, again.package, "a new key each time");
    for shown in ["made-up-name", "made-up-value", "example.com"] {
        let found = sealed
            .package
            .windows(shown.len())
            .any(|window| window == shown.as_bytes());
        assert!(!found, "{shown} can be read");
    }

    assert_eq!(refused(&mut other, &sealed.package, now), "other_code");
    let opened = offer.open(&sealed.package, now).unwrap();
    assert_eq!(opened.words, sealed.words);
    assert_eq!(opened.sites[0].cookies[0].value.expose(), "made-up-value");
    let printed = format!("{opened:?} {offer:?}");
    assert!(!printed.contains("made-up"), "{printed}");
}

#[test]
fn a_changed_byte_anywhere_is_noticed() {
    let data = data();
    let known = &data["known"][0];
    let good = bytes(&known["package"]);
    for at in 0..good.len() {
        let mut changed = good.clone();
        changed[at] ^= 0x80;
        let now = Instant::now();
        let mut offer = receiver(&data, &known["code"], now);
        // The highest bit of an X25519 key is one that nobody looks at, but the
        // key as it was sent is part of what is encrypted.
        assert!(offer.open(&changed, now).is_err(), "byte {at}");
    }
}

#[test]
fn a_cookie_the_format_cannot_carry_is_counted_not_changed() {
    let odd_path = Cookie {
        path: "no slash".to_string(),
        ..cookie("example.com", "v")
    };
    let wide_office = Cookie {
        host_only: false,
        ..cookie("wiki", "v")
    };
    let mut sites = [
        site(
            "example.com",
            vec![
                odd_path,
                cookie("exa mple.com", "v"),
                cookie("Example.com", "v"),
            ],
        ),
        site("wiki", vec![wide_office, cookie("wiki", "v")]),
    ];
    let now = Instant::now();
    let mut offer = Offer::new(work(), now).unwrap();
    let sealed = seal(offer.code(), &mut sites).unwrap();
    let opened = offer.open(&sealed.package, now).unwrap();
    for sites in [&sites[..], &opened.sites[..]] {
        let counts: Vec<_> = sites
            .iter()
            .map(|site| (site.cookies.len(), site.left_out.get(&LeftOut::Damaged)))
            .collect();
        assert_eq!(counts, [(1, Some(&2)), (1, Some(&1))]);
    }
    assert_eq!(opened.sites[0].cookies[0].host, "example.com");
}

#[test]
fn a_site_the_format_cannot_name_does_not_spoil_the_others() {
    let mut sites = [
        site("example.com.", vec![cookie("example.com.", "v")]),
        site("example.org", vec![cookie("example.org", "v")]),
    ];
    let now = Instant::now();
    let mut offer = Offer::new(work(), now).unwrap();
    let sealed = seal(offer.code(), &mut sites).unwrap();
    let opened = offer.open(&sealed.package, now).unwrap();
    assert_eq!(opened.sites.len(), 1);
    assert_eq!(opened.sites[0].site, "example.org");
    assert_eq!(sites[0].left_out.get(&LeftOut::Damaged), Some(&1));
}

#[test]
fn too_much_is_refused_before_it_is_sent() {
    let offer = Offer::new(work(), Instant::now()).unwrap();
    let mut sites = [site(
        "example.com",
        vec![cookie("example.com", &"x".repeat(MAX_PACKAGE))],
    )];
    assert_eq!(seal(offer.code(), &mut sites), Err(SealError::TooLarge));
}

#[test]
fn a_receiver_keeps_only_its_hosts_whatever_was_sent() {
    let now = Instant::now();
    let mut offer = Offer::new(for_example(&["app.example.com"]), now).unwrap();
    // This sender doesn't look at the hosts.
    let mut sites = [
        site(
            "example.com",
            vec![
                cookie("app.example.com", "kept"),
                cookie("example.com", "not kept"),
            ],
        ),
        site("example.net", vec![cookie("example.net", "not kept")]),
    ];
    let sealed = seal(offer.code(), &mut sites).unwrap();
    let opened = offer.open(&sealed.package, now).unwrap();
    let values: Vec<_> = opened
        .sites
        .iter()
        .flat_map(|site| &site.cookies)
        .map(|cookie| cookie.value.expose())
        .collect();
    assert_eq!(values, ["kept"]);
    for site in &opened.sites {
        assert_eq!(site.left_out.get(&LeftOut::OtherHost), Some(&1));
        assert_eq!(site.other_hosts, [site.site.clone()].into());
    }
}

fn for_example(hosts: &[&str]) -> Purpose {
    Purpose {
        receiver: Receiver::Account,
        sites: Sites::Of(Service {
            name: "Example".to_string(),
            hosts: hosts.iter().map(ToString::to_string).collect(),
        }),
        ..work()
    }
}

#[test]
fn the_hosts_left_behind_are_the_first_sixteen() {
    let now = Instant::now();
    let mut offer = Offer::new(for_example(&["app.example.com"]), now).unwrap();
    let mut site = site("example.com", Vec::new());
    for n in (0..40).rev() {
        site.leave_out_of(&format!(".H{n:02}.example.com"));
        site.leave_out_of(&format!("h{n:02}.example.com"));
    }
    let sealed = seal(offer.code(), &mut [site]).unwrap();
    let opened = offer.open(&sealed.package, now).unwrap();
    let site = &opened.sites[0];
    assert_eq!(site.left_out.get(&LeftOut::OtherHost), Some(&80));
    let first: Vec<String> = (0..16).map(|n| format!("h{n:02}.example.com")).collect();
    assert!(site.other_hosts.iter().eq(&first));
}

#[test]
fn a_receiver_cannot_make_a_code_that_breaks_the_rules() {
    let nowhere = Purpose {
        into: String::new(),
        ..work()
    };
    let any_account = Purpose {
        receiver: Receiver::Account,
        ..work()
    };
    let long = "a".repeat(60) + ".example";
    let many = vec![long.as_str(); 16];
    for (what, purpose) in [
        ("goes nowhere", nowhere),
        ("an account of any site", any_account),
        ("no host", for_example(&[])),
        (
            "an address as a host",
            for_example(&["https://example.com"]),
        ),
        ("more than a code holds", for_example(&many)),
    ] {
        assert!(Offer::new(purpose, Instant::now()).is_none(), "{what}");
    }
    let code = Offer::new(for_example(&["example.com"]), Instant::now()).unwrap();
    let here = Address::parse("https://iii.example.com").unwrap();
    let now = crate::unix_now();
    assert_eq!(code.code().check(&here, now), Ok(()));
    assert_eq!(code.code().check(&here, now + 400), Err(CodeError::Over));
}

#[test]
fn the_word_list_is_whole() {
    let list: Vec<&str> = include_str!("../../wire/words.txt").lines().collect();
    assert_eq!(list.len(), 2048);
    assert!(list.is_sorted());
    assert_eq!((word(0), word(2047)), (list[0], list[2047]));
}
