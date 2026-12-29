//! Who gets it, with several devices, and what happens when nobody
//! says that it was shown.

use super::*;

#[test]
fn n10_on_screen_with_somebody_there_nobody_is_told() {
    let mut w = world();
    w.awake = vec!["mac", "tablet"];
    w.present("mac", 0, &["a"]).present("tablet", HOUR, &[]);
    w.ended("a", Kind::Done)
        .waits("a", &["q1"])
        .at(20 * SECOND)
        .present("mac", 0, &["a"])
        .at(HOUR);
    assert!(w.is_silent(), "{:?}", w.log);
}

#[test]
fn n11_of_three_devices_the_one_in_use_rings() {
    let mut w = world();
    w.awake = vec!["desk", "laptop", "tablet"];
    w.present("desk", HOUR, &["a"])
        .present("tablet", 5 * MINUTE, &[])
        .present("laptop", 30 * SECOND, &["b"])
        .ended("a", Kind::Done)
        .at(MINUTE);
    assert_eq!(w.rings(), [(4 * SECOND, "laptop", Kind::Done)]);
    assert!(!w.last_shown().2, "nowhere else");
}

/// On screen, and nobody touches that device: it isn't seen. Every console
/// shows it, once with a sound.
#[test]
fn n10_n36_on_screen_with_nobody_there() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 10 * SECOND, &["a"])
        .waits("a", &["q1"])
        .at(HOUR);
    assert_eq!(w.rings(), [(50 * SECOND + 1, "mac", Kind::NeedsYou)]);
    assert!(w.last_shown().2, "on every console");
}

#[test]
fn n12_the_one_used_last_rings() {
    // Neither was heard of for long: an idle console says nothing.
    let mut w = world();
    w.awake = vec!["desk", "laptop"];
    w.present("desk", HOUR, &[])
        .present("laptop", 5 * MINUTE, &[]);
    w.at(HOUR).ended("a", Kind::Done).at(HOUR + MINUTE);
    assert_eq!(w.rings(), [(HOUR + 4 * SECOND, "laptop", Kind::Done)]);
}

/// The next device rings, and in the end nobody is asked in
/// circles.
#[test]
fn n32_the_next_device_rings() {
    let mut w = world();
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[])
        .present("laptop", 20 * SECOND, &[])
        .waits("a", &["q1"])
        .at(HOUR);
    let rings: Vec<(i64, &str)> = w.rings().iter().map(|r| (r.0, r.1)).collect();
    assert_eq!(rings, [(2 * SECOND, "laptop"), (12 * SECOND, "desk")]);
}

#[test]
fn n36_every_console_shows_what_needs_the_person() {
    let mut w = world();
    w.awake = vec!["desk", "laptop"];
    w.present("desk", HOUR, &[]).present("laptop", 0, &[]);
    w.waits("a", &["q1"]).at(HOUR);
    assert_eq!(w.rings(), [(2 * SECOND, "laptop", Kind::NeedsYou)]);
    assert!(w.last_shown().2);
    assert_eq!(w.state.notices().len(), 1, "until it is settled");
}
