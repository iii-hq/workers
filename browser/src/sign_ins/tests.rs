use iii_browser_sign_ins::{
    Address, Code, Cookie, Purpose, Receiver, SameSite, Secret, Sites, seal,
};

use super::*;

fn purpose() -> Purpose {
    Purpose {
        receiver: Receiver::Browser,
        address: Address::parse("https://iii.example.com").unwrap(),
        into: "Work".to_string(),
        sites: Sites::Any,
    }
}

/// A desk that waits, the ticket, and the code a program would paste.
fn waiting(now: Instant) -> (Desk, String, Code) {
    let desk = Desk::default();
    let offer = Offer::new(purpose(), now).unwrap();
    let code = Code::parse(offer.code().text()).unwrap();
    let ticket = desk.offer("work-id".to_string(), false, offer, now);
    (desk, ticket, code)
}

fn package(code: &Code) -> Vec<u8> {
    let mut sites = [SiteCookies {
        site: "example.com".to_string(),
        cookies: vec![Cookie {
            host: "example.com".to_string(),
            host_only: true,
            name: Secret::new("made-up-name".to_string()),
            value: Secret::new("made-up-value".to_string()),
            path: "/".to_string(),
            secure: true,
            http_only: true,
            expires: None,
            same_site: SameSite::Lax,
        }],
        left_out: BTreeMap::from([(LeftOut::Expired, 2)]),
        other_hosts: Default::default(),
    }];
    seal(code, &mut sites).unwrap().package
}

fn arrived(now: Instant) -> (Desk, String, Code) {
    let (desk, ticket, code) = waiting(now);
    let told = desk.receive(&package(&code), now).unwrap();
    assert_eq!(told, (ticket.clone(), "work-id".to_string()));
    (desk, ticket, code)
}

fn over(why: Why) -> Option<View> {
    Some(View::Over(why))
}

#[test]
fn a_package_arrives_and_shows_counts_and_words_only() {
    let now = Instant::now();
    let (desk, ticket, code) = waiting(now);
    assert_eq!(desk.knows(&code.id(), now), Ok(()));
    assert!(matches!(
        desk.view(&ticket, now),
        Some(View::Waiting { .. })
    ));
    desk.receive(&package(&code), now).unwrap();
    let view = desk.view(&ticket, now).unwrap();
    let View::Arrived { words, sites, .. } = &view else {
        panic!("nothing arrived");
    };
    assert_eq!(words.split(' ').count(), 4);
    assert_eq!(
        (sites[0].site.as_str(), sites[0].cookies),
        ("example.com", 1)
    );
    assert_eq!(sites[0].left_out.get(&LeftOut::Expired), Some(&2));
    let printed = format!("{view:?}");
    assert!(!printed.contains("made-up"), "{printed}");
    assert_eq!(desk.view("another ticket", now), None);
}

#[test]
fn a_code_works_once() {
    let now = Instant::now();
    let (desk, _, code) = arrived(now);
    assert_eq!(desk.knows(&code.id(), now), Err(Refusal::CodeOver));
    assert_eq!(desk.receive(&package(&code), now), Err(Refusal::CodeOver));
}

#[test]
fn another_code_is_not_known() {
    let now = Instant::now();
    let (desk, ticket, _) = waiting(now);
    let (_, _, other) = waiting(now);
    assert_eq!(desk.knows(&other.id(), now), Err(Refusal::OtherCode));
    assert_eq!(desk.knows(b"", now), Err(Refusal::OtherCode));
    assert_eq!(desk.receive(&package(&other), now), Err(Refusal::OtherCode));
    assert_eq!(
        Desk::default().knows(&other.id(), now),
        Err(Refusal::OtherCode)
    );
    assert!(matches!(
        desk.view(&ticket, now),
        Some(View::Waiting { .. })
    ));
}

#[test]
fn loading_takes_everything_and_leaves_nothing() {
    let now = Instant::now();
    let (desk, ticket, _) = arrived(now);
    assert!(desk.take("another ticket", now).is_none());
    let (profile, sites) = desk.take(&ticket, now).unwrap();
    assert_eq!((profile.as_str(), sites.len()), ("work-id", 1));
    assert!(desk.holds_nothing());
    // Until the loader says so, it counts as failed: an error in between
    // needs no step of its own.
    assert_eq!(desk.view(&ticket, now), over(Why::Failed));
    assert!(desk.take(&ticket, now).is_none());
    desk.loaded(&ticket);
    assert_eq!(desk.view(&ticket, now), over(Why::Loaded));
}

#[test]
fn cancelling_ends_it_before_and_after_it_arrived() {
    let now = Instant::now();
    for (desk, ticket, code) in [waiting(now), arrived(now)] {
        assert!(desk.cancel(&ticket, now).ended);
        assert!(desk.holds_nothing());
        assert_eq!(desk.view(&ticket, now), over(Why::Cancelled));
        assert_eq!(desk.knows(&code.id(), now), Err(Refusal::CodeOver));
        assert!(desk.take(&ticket, now).is_none());
        assert_eq!(desk.cancel(&ticket, now), Cancelled::default());
    }
}

#[test]
fn time_ends_a_code_after_five_minutes_and_what_arrived_after_ten() {
    let now = Instant::now();
    let second = Duration::from_secs(1);
    for ((desk, ticket, code), lasts) in [(waiting(now), VALID_FOR), (arrived(now), HOLD)] {
        desk.sweep(now + lasts);
        assert!(!desk.holds_nothing());
        desk.sweep(now + lasts + second);
        assert!(desk.holds_nothing());
        let late = now + lasts + second;
        assert_eq!(desk.view(&ticket, late), over(Why::TimeOver));
        assert_eq!(desk.receive(&package(&code), late), Err(Refusal::CodeOver));
        assert!(desk.take(&ticket, late).is_none());
    }
}

#[test]
fn what_ran_out_is_gone_at_the_next_step_without_a_timer() {
    let now = Instant::now();
    let (desk, ticket, _) = arrived(now);
    assert!(
        desk.take(&ticket, now + HOLD + Duration::from_secs(1))
            .is_none()
    );
    assert!(desk.holds_nothing());
}

#[test]
fn five_wrong_packages_end_the_code() {
    let now = Instant::now();
    let (desk, ticket, code) = waiting(now);
    let good = package(&code);
    let mut wrong = good.clone();
    *wrong.last_mut().unwrap() ^= 1;
    for _ in 0..5 {
        assert_eq!(desk.receive(&wrong, now), Err(Refusal::NotOpened));
    }
    assert!(desk.holds_nothing());
    assert_eq!(desk.receive(&good, now), Err(Refusal::CodeOver));
    assert_eq!(desk.view(&ticket, now), over(Why::WrongPackages));
}

#[test]
fn another_code_and_the_end_of_the_worker_end_it() {
    let now = Instant::now();
    let (desk, ticket, code) = arrived(now);
    desk.offer(
        "x".to_string(),
        false,
        Offer::new(purpose(), now).unwrap(),
        now,
    );
    assert_eq!(desk.view(&ticket, now), None);
    assert_eq!(desk.knows(&code.id(), now), Err(Refusal::OtherCode));

    let (desk, ticket, _) = arrived(now);
    desk.wipe();
    assert!(desk.lock().is_none());
    assert_eq!(desk.view(&ticket, now), None);
}

#[test]
fn a_step_that_panics_leaves_nothing_behind() {
    let now = Instant::now();
    let (desk, ticket, _) = arrived(now);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = desk.lock();
        panic!("made up");
    }));
    assert!(panicked.is_err());
    assert_eq!(desk.view(&ticket, now), None);
    assert!(desk.holds_nothing());
}

#[test]
fn what_the_profile_has_is_noted_for_the_present_one_only() {
    let now = Instant::now();
    let (desk, ticket, _) = arrived(now);
    assert_eq!(desk.sites(&ticket, now), ["example.com"]);
    assert!(desk.sites("another ticket", now).is_empty());
    let known = Already::Known(BTreeMap::from([("example.com".to_string(), 3)]));
    desk.note_already("another ticket", Already::Unknown, now);
    desk.note_already(&ticket, known.clone(), now);
    let Some(View::Arrived { already, .. }) = desk.view(&ticket, now) else {
        panic!("nothing arrived");
    };
    assert_eq!(already, known);
}

#[test]
fn one_package_is_read_at_a_time_and_only_for_the_code_that_waits() {
    let now = Instant::now();
    let (desk, _, code) = waiting(now);
    assert!(matches!(desk.admit(&[7; 16], now), Err(Refusal::OtherCode)));
    let reading = desk.admit(&code.id(), now).ok().unwrap();
    assert!(matches!(
        desk.admit(&code.id(), now),
        Err(Refusal::CodeOver)
    ));
    // The one that is read isn't in its own way.
    desk.receive(&package(&code), now).unwrap();
    drop(reading);
    assert!(matches!(
        desk.admit(&code.id(), now),
        Err(Refusal::CodeOver)
    ));
    let (desk, _, code) = waiting(now);
    drop(desk.admit(&code.id(), now));
    assert!(desk.admit(&code.id(), now).is_ok());
}

/// Reads a package that stops after its first bytes.
fn stalled(desk: &Desk, id: [u8; 16], now: Instant) -> tokio::task::JoinHandle<Option<NotRead>> {
    let reads = desk.admit(&id, now);
    let start = Ok::<_, ()>([&[1u8][..], &id].concat());
    let stream =
        futures::StreamExt::chain(futures::stream::iter([start]), futures::stream::pending());
    tokio::spawn(async move {
        let read = read_package(stream, Duration::from_secs(60), |_| reads);
        read.await.err()
    })
}

#[tokio::test(start_paused = true)]
async fn a_stalled_package_is_in_nobodys_way_when_its_code_is_over() {
    let now = Instant::now();
    let other = || Offer::new(purpose(), now).unwrap();
    type Step = fn(&Desk, &str, Instant);
    let ways: [Step; 3] = [
        |desk, ticket, now| {
            desk.cancel(ticket, now);
        },
        |desk, _, now| desk.sweep(now + VALID_FOR + Duration::from_secs(1)),
        |_, _, _| {},
    ];
    for way in ways {
        let (desk, ticket, code) = waiting(now);
        let old = stalled(&desk, code.id(), now);
        tokio::task::yield_now().await;
        assert!(!old.is_finished());
        way(&desk, &ticket, now);
        let next = other();
        let id = next.code().id();
        desk.offer("work-id".to_string(), false, next, now);
        // At once, and not when its minute is over.
        assert_eq!(desk.knows(&id, now), Ok(()));
        assert!(desk.admit(&id, now).is_ok());
        let begun = tokio::time::Instant::now();
        let over = NotRead::Refused(Refusal::CodeOver);
        assert_eq!(old.await.unwrap(), Some(over));
        assert!(begun.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn a_profile_made_for_a_code_is_unused_until_something_arrives() {
    let now = Instant::now();
    let made = |desk: &Desk, made_for_it| {
        let offer = Offer::new(purpose(), now).unwrap();
        let code = Code::parse(offer.code().text()).unwrap();
        (
            desk.offer("new-id".to_string(), made_for_it, offer, now),
            code,
        )
    };
    let unused = Some("new-id".to_string());
    let desk = Desk::default();
    let (ticket, _) = made(&desk, true);
    assert_eq!(desk.cancel("another ticket", now), Cancelled::default());
    assert_eq!(desk.cancel(&ticket, now).unused_profile, unused);
    // Said once.
    assert_eq!(desk.cancel(&ticket, now), Cancelled::default());

    // The next code for it, after the time was over.
    made(&desk, true);
    let late = now + VALID_FOR + Duration::from_secs(1);
    desk.sweep(late);
    let (ticket, _) = made(&desk, false);
    assert_eq!(desk.cancel(&ticket, now).unused_profile, unused);

    let (ticket, code) = made(&desk, true);
    desk.receive(&package(&code), now).unwrap();
    let cancelled = desk.cancel(&ticket, now);
    assert_eq!((cancelled.ended, cancelled.unused_profile), (true, None));
    // One that was there before is nobody's to remove.
    let (ticket, _) = made(&desk, false);
    assert_eq!(desk.cancel(&ticket, now).unused_profile, None);
}
