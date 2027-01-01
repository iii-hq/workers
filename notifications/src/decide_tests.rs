use super::*;

const T: i64 = 1_800_000_000_000;

/// A state, and what came of the last step.
pub(in crate::decide) struct Desk {
    pub(in crate::decide) state: State,
    pub(in crate::decide) now: i64,
    pub(in crate::decide) actions: Vec<Action>,
    pub(in crate::decide) outcome: Option<Outcome>,
    pub(in crate::decide) rules: Rules,
}

impl Desk {
    pub(in crate::decide) fn new() -> Self {
        Self {
            state: State::default(),
            now: T,
            actions: Vec::new(),
            outcome: None,
            rules: Rules::default(),
        }
    }

    pub(in crate::decide) fn step(&mut self, event: Event) -> &mut Self {
        let state = std::mem::take(&mut self.state);
        let (state, actions, outcome) = decide(state, event, &self.rules, self.now);
        (self.state, self.actions, self.outcome) = (state, actions, outcome);
        self
    }

    pub(in crate::decide) fn after(&mut self, ms: i64) -> &mut Self {
        self.now += ms;
        self
    }

    /// The device says that it is there, used `ago`, with `chats` on screen.
    pub(in crate::decide) fn here(
        &mut self,
        device: &str,
        ago: Option<i64>,
        chats: &[&str],
    ) -> &mut Self {
        self.step(Event::Present(Presence {
            device: device.into(),
            used_ago: ago,
            chats: chats.iter().map(|chat| (*chat).to_string()).collect(),
            ..Presence::default()
        }))
    }

    pub(in crate::decide) fn send(&mut self, key: &str, urgency: Urgency) -> &mut Self {
        self.step(Event::Send(about(key, urgency)))
    }

    /// The device that was asked to ring says that it showed it.
    pub(in crate::decide) fn confirm(&mut self) -> &mut Self {
        let (device, it) = self.rung().expect("somebody rings");
        self.step(Event::Shown {
            device,
            id: it.id,
            revision: it.revision,
        })
    }

    pub(in crate::decide) fn rung(&self) -> Option<(String, Notification)> {
        self.actions.iter().find_map(|action| match action {
            Action::Show {
                notification,
                ring: Some(device),
                ..
            } => Some((device.clone(), notification.clone())),
            _ => None,
        })
    }

    pub(in crate::decide) fn ringing(&self) -> Option<String> {
        self.rung().map(|(device, _)| device)
    }

    pub(in crate::decide) fn taken_back(&self) -> usize {
        let back = |action: &&Action| matches!(action, Action::TakeBack { .. });
        self.actions.iter().filter(back).count()
    }

    pub(in crate::decide) fn restart(&mut self) -> &mut Self {
        let stored = serde_json::to_value(&self.state).unwrap();
        self.state = serde_json::from_value(stored).unwrap();
        self.step(Event::Restarted)
    }
}

pub(in crate::decide) fn withdraw(key: &str) -> Event {
    Event::Withdraw {
        key: key.into(),
        sender: "me".into(),
        id: key.into(),
    }
}

/// As the harness tells of what stands in the chat.
pub(in crate::decide) fn own(key: &str, urgency: Urgency) -> Event {
    Event::Send(Sending {
        topic: Some("needs-you".into()),
        ..about(key, urgency)
    })
}

pub(in crate::decide) fn about(key: &str, urgency: Urgency) -> Sending {
    Sending {
        key: key.into(),
        sender: "me".into(),
        named: true,
        id: format!("id-{key}"),
        title: "The build failed".into(),
        session_id: Some("c".into()),
        urgency,
        ..Sending::default()
    }
}

#[test]
fn the_device_in_use_rings_and_no_other() {
    let mut desk = Desk::new();
    desk.here("mac", Some(5_000), &[]);
    desk.here("tablet", Some(300_000), &[]);
    desk.send("a", Urgency::Normal);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    assert_eq!(desk.actions.len(), 1);
    assert_eq!(desk.outcome, Some(Outcome::Told));
}

#[test]
fn with_none_in_use_the_one_used_last_rings() {
    let mut desk = Desk::new();
    desk.here("mac", Some(500_000), &[]);
    desk.here("tablet", Some(300_000), &[]);
    desk.send("a", Urgency::Normal);
    assert_eq!(desk.ringing().as_deref(), Some("tablet"));
}

#[test]
fn a_device_that_does_not_say_that_it_showed_it_is_passed_over() {
    let mut desk = Desk::new();
    desk.here("mac", Some(5_000), &[]);
    desk.here("tablet", Some(300_000), &[]);
    desk.send("a", Urgency::Normal);
    desk.after(SHOWN_MS).step(Event::Tick);
    assert_eq!(desk.ringing().as_deref(), Some("tablet"));
    desk.confirm().after(SHOWN_MS).step(Event::Tick);
    assert_eq!(desk.actions, []);
}

#[test]
fn a_device_that_never_says_so_does_not_ring_for_ever() {
    let mut desk = Desk::new();
    let mut rings = 0;
    desk.here("mac", Some(0), &[]).send("a", Urgency::Urgent);
    for _ in 0..50 {
        rings += usize::from(desk.ringing().is_some());
        desk.after(SHOWN_MS).step(Event::Tick);
        rings += usize::from(desk.ringing().is_some());
        desk.after(1_000).here("mac", Some(0), &[]);
    }
    assert_eq!(rings, MOST_ASKS as usize);
}

#[test]
fn with_nobody_there_it_waits_and_rings_once_somebody_is() {
    let mut desk = Desk::new();
    desk.send("a", Urgency::Normal);
    assert_eq!(
        (desk.ringing(), desk.outcome),
        (None, Some(Outcome::Waiting))
    );
    desk.send("b", Urgency::Normal);
    desk.after(3_600_000).here("mac", Some(0), &[]);
    let rings = |action: &&Action| matches!(action, Action::Show { ring: Some(_), .. });
    assert_eq!(desk.actions.iter().filter(rings).count(), 1, "one sound");
    assert_eq!(desk.actions.len(), 2, "both are shown");
}

#[test]
fn the_same_one_never_rings_twice() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Normal)
        .confirm();
    desk.after(1_000).send("a", Urgency::Normal);
    assert_eq!((desk.actions.len(), desk.outcome), (0, Some(Outcome::Told)));
    desk.step(Event::Close { id: "id-a".into() });
    assert_eq!(desk.taken_back(), 1);
    desk.after(60_000).send("a", Urgency::Normal);
    assert_eq!((desk.actions.len(), desk.outcome), (0, Some(Outcome::Over)));
    desk.after(DAY_MS)
        .here("mac", Some(0), &[])
        .send("a", Urgency::Normal);
    assert!(desk.ringing().is_some(), "a day later it is another one");
}

#[test]
fn other_words_replace_it_without_a_sound_unless_asked_to() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Urgent)
        .confirm();
    let mut other = about("a", Urgency::Urgent);
    other.title = "The build failed twice".into();
    desk.step(Event::Send(other.clone()));
    let [
        Action::Show {
            notification,
            ring: None,
            all: true,
        },
    ] = &desk.actions[..]
    else {
        panic!("{:?}", desk.actions);
    };
    assert_eq!(notification.id, "id-a");
    other.again = true;
    desk.step(Event::Send(other));
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    assert_eq!(desk.state.open().len(), 1);
}

#[test]
fn nothing_for_what_stands_in_the_chat_on_screen() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &["c"])
        .step(own("a", Urgency::Normal));
    assert_eq!((desk.actions.len(), desk.outcome), (0, Some(Outcome::Seen)));
}

#[test]
fn what_the_person_asked_to_be_told_rings_with_the_chat_on_screen_too() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &["c"]).step(Event::Send(Sending {
        by_agent: true,
        topic: Some("build-red".into()),
        ..about("a", Urgency::Normal)
    }));
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    // They go on typing before the console has shown it.
    desk.after(3_000).here("mac", Some(0), &["c"]);
    assert_eq!(desk.taken_back(), 0);
}

#[test]
fn what_is_urgent_rings_if_nobody_was_there_after_all() {
    let mut desk = Desk::new();
    desk.here("mac", Some(50_000), &["c"])
        .step(own("a", Urgency::Urgent));
    assert_eq!((desk.actions.len(), desk.outcome), (0, Some(Outcome::Seen)));
    desk.after(REACTION_MS).step(Event::Tick);
    assert!(desk.ringing().is_some());
}

#[test]
fn what_is_urgent_stays_silent_when_the_person_was_there() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &["c"])
        .step(own("a", Urgency::Urgent));
    desk.after(5_000).here("mac", Some(0), &["c"]);
    assert_eq!(desk.ringing(), None);
    desk.after(REACTION_MS).step(Event::Tick);
    assert_eq!(desk.actions, []);
    assert_eq!(desk.state.open().len(), 1, "it stays until it is settled");
}

#[test]
fn what_a_person_sent_for_stays_until_it_was_up_long_enough() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Normal)
        .confirm();
    desk.after(3_000).here("mac", Some(0), &[]);
    assert_eq!((desk.taken_back(), desk.state.open().len()), (0, 1));
    desk.after(DAY_MS).step(Event::Tick);
    assert_eq!(desk.taken_back(), 1);
}

#[test]
fn what_stands_in_a_chat_goes_once_the_person_used_the_device_that_showed_it() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .step(own("a", Urgency::Normal))
        .confirm();
    // A touch from before it was shown, said late.
    desk.after(3_000).here("mac", Some(3_500), &[]);
    assert_eq!(desk.taken_back(), 0);
    desk.after(3_000).here("mac", Some(0), &[]);
    assert_eq!(desk.taken_back(), 1);
}

#[test]
fn what_is_urgent_goes_only_when_it_is_closed_or_withdrawn() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Urgent)
        .confirm();
    desk.after(3_000).here("mac", Some(0), &[]);
    desk.after(3 * DAY_MS).step(Event::Tick);
    assert_eq!(desk.state.open().len(), 1);
    desk.step(withdraw("a"));
    assert_eq!((desk.taken_back(), desk.state.open().len()), (1, 0));
}

#[test]
fn a_restart_rings_nothing_again_and_loses_nothing() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("told", Urgency::Urgent)
        .confirm();
    desk.step(Event::Present(Presence {
        device: "mac".into(),
        gone: true,
        ..Presence::default()
    }));
    desk.send("waits", Urgency::Urgent);
    desk.restart();
    assert_eq!(desk.actions, []);
    desk.after(5_000).here("mac", Some(0), &[]);
    let (_, rung) = desk.rung().unwrap();
    assert_eq!(rung.id, "id-waits");
    assert_eq!(desk.state.open().len(), 2);
}

#[test]
fn a_restart_gives_who_was_asked_its_time_again() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .here("tablet", Some(300_000), &[]);
    desk.send("a", Urgency::Normal);
    let (device, it) = desk.rung().unwrap();
    desk.after(SHOWN_MS - 1).restart();
    desk.after(5_000).step(Event::Tick);
    assert_eq!(desk.actions, [], "its time is not over");
    desk.step(Event::Shown {
        device,
        id: it.id,
        revision: it.revision,
    });
    desk.after(SHOWN_MS).step(Event::Tick);
    assert_eq!(desk.actions, []);
}

/// How often `send(count)` is heard, once every five seconds for ten minutes.
fn heard(send: impl Fn(usize) -> Sending) -> (usize, Desk) {
    let mut desk = Desk::new();
    let mut rings = 0;
    for count in 0..120 {
        desk.after(5_000).here("mac", Some(0), &[]);
        desk.step(Event::Send(send(count)));
        if desk.ringing().is_some() {
            rings += 1;
            desk.confirm();
        }
    }
    (rings, desk)
}

#[test]
fn a_loop_is_shown_each_time_and_heard_now_and_then() {
    let (rings, desk) = heard(|count| Sending {
        by_agent: true,
        ..about(&format!("n{count}"), Urgency::Normal)
    });
    // Five at once, then one every two minutes.
    assert_eq!(rings, MOST_OF_CHAT + 4);
    // Each is there until the person sees it; the ones that rang were.
    assert!(desk.state.open().len() > 90, "{}", desk.state.open().len());
}

#[test]
fn another_topic_each_time_does_not_make_it_louder() {
    let (rings, _) = heard(|count| Sending {
        by_agent: true,
        topic: Some(format!("topic-{count}")),
        ..about(&format!("n{count}"), Urgency::Normal)
    });
    assert_eq!(rings, MOST_OF_CHAT + 4);
}

#[test]
fn who_is_not_known_shares_one_limit_whatever_chat_they_name() {
    let (rings, _) = heard(|count| Sending {
        session_id: Some(format!("chat-{count}")),
        ..about(&format!("n{count}"), Urgency::Normal)
    });
    assert!(
        (MOST_OF_OTHERS..=MOST_OF_OTHERS + 5).contains(&rings),
        "{rings}"
    );
}

#[test]
fn many_chats_together_have_a_limit_too() {
    let (rings, _) = heard(|count| Sending {
        by_agent: true,
        session_id: Some(format!("chat-{count}")),
        ..about(&format!("n{count}"), Urgency::Normal)
    });
    assert!((MOST_OF_ALL..=MOST_OF_ALL + 5).contains(&rings), "{rings}");
}

#[test]
fn one_thing_at_a_time_is_urgent_for_an_agent() {
    let mut desk = Desk::new();
    let urgent = |key: &str, by_agent| Sending {
        by_agent,
        ..about(key, Urgency::Urgent)
    };
    desk.step(Event::Send(urgent("a", true)));
    desk.step(Event::Send(urgent("b", true)));
    desk.step(Event::Send(urgent("c", false)));
    let of =
        |desk: &Desk| -> Vec<Urgency> { desk.state.open().iter().map(|it| it.urgency).collect() };
    assert_eq!(
        of(&desk),
        [Urgency::Urgent, Urgency::Normal, Urgency::Urgent]
    );
    desk.step(withdraw("a"));
    desk.step(Event::Send(urgent("d", true)));
    assert_eq!(of(&desk).last(), Some(&Urgency::Urgent));
}

#[test]
fn a_silent_one_and_a_device_without_a_sound() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Low);
    assert_eq!((desk.ringing(), desk.actions.len()), (None, 1));
    desk.step(Event::Present(Presence {
        device: "mac".into(),
        used_ago: Some(0),
        shows: Shows {
            sound: false,
            system: false,
        },
        ..Presence::default()
    }));
    desk.send("b", Urgency::Normal);
    assert_eq!(desk.outcome, Some(Outcome::Waiting));
}

#[test]
fn a_clock_that_was_set_back_holds_nothing_up() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Normal);
    desk.now -= 3 * 3_600_000;
    desk.step(Event::Tick);
    assert!(desk.state.next_due().unwrap() <= desk.now + SHOWN_MS);
    let before = desk.state.open()[0].revision;
    desk.send("b", Urgency::Low);
    assert!(desk.state.open().iter().any(|it| it.revision > before));
}

#[test]
fn what_is_over_keeps_no_word() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Normal)
        .confirm();
    desk.step(Event::Close { id: "id-a".into() });
    let stored = serde_json::to_string(&desk.state).unwrap();
    assert!(!stored.contains("build"), "{stored}");
}

#[test]
fn one_too_many_is_heard_later_when_nobody_was_there() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[]);
    for count in 0..MOST_OF_CHAT {
        desk.step(Event::Send(Sending {
            by_agent: true,
            ..about(&format!("n{count}"), Urgency::Normal)
        }))
        .confirm();
    }
    desk.step(Event::Present(Presence {
        device: "mac".into(),
        gone: true,
        ..Presence::default()
    }));
    desk.after(1_000).step(Event::Send(Sending {
        by_agent: true,
        ..about("last", Urgency::Urgent)
    }));
    assert_eq!(
        (desk.ringing(), desk.outcome),
        (None, Some(Outcome::Waiting))
    );
    desk.after(3_600_000).here("mac", Some(0), &[]);
    assert_eq!(desk.rung().map(|(_, it)| it.id).as_deref(), Some("id-last"));
}

#[test]
fn without_a_device_that_rings_every_console_shows_it() {
    let mut desk = Desk::new();
    desk.send("a", Urgency::Normal);
    let [
        Action::Show {
            ring: None,
            all: true,
            ..
        },
    ] = &desk.actions[..]
    else {
        panic!("{:?}", desk.actions);
    };
}

#[test]
fn what_was_withdrawn_is_news_when_it_happens_again() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .send("a", Urgency::Urgent)
        .confirm();
    desk.step(withdraw("a"));
    assert_eq!(desk.outcome, Some(Outcome::Withdrawn));
    desk.step(withdraw("a"));
    assert_eq!(desk.outcome, Some(Outcome::NotThere));
    desk.after(3_600_000)
        .here("mac", Some(0), &[])
        .send("a", Urgency::Urgent);
    assert!(desk.ringing().is_some());
}

#[test]
fn it_is_withdrawn_by_the_id_it_has_here_and_only_by_its_sender() {
    let mut desk = Desk::new();
    desk.send("a", Urgency::Urgent);
    let by = |sender: &str| Event::Withdraw {
        key: "another".into(),
        sender: sender.into(),
        id: "id-a".into(),
    };
    desk.step(by("somebody else"));
    assert_eq!(desk.outcome, Some(Outcome::NotThere));
    desk.step(by("me"));
    assert_eq!(desk.outcome, Some(Outcome::Withdrawn));
}

#[test]
fn a_chat_takes_its_own_with_it() {
    let mut desk = Desk::new();
    desk.send("a", Urgency::Urgent).step(Event::Send(Sending {
        session_id: Some("other".into()),
        ..about("b", Urgency::Urgent)
    }));
    desk.step(Event::ChatGone {
        session_id: "c".into(),
        off: false,
    });
    let left = desk.state.open();
    assert_eq!((left.len(), left[0].id.as_str()), (1, "id-b"));
}

#[test]
fn a_full_list_still_takes_a_new_one() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[]);
    for count in 0..300 {
        desk.after(1).step(Event::Send(Sending {
            session_id: Some(format!("chat-{count}")),
            by_agent: count % 2 == 0,
            ..about(&format!("n{count}"), Urgency::Urgent)
        }));
        let open = desk.state.open();
        assert!(open.len() <= MOST_OPEN);
        assert!(
            open.iter().any(|it| it.id == format!("id-n{count}")),
            "{count}"
        );
    }
    let of_others = |it: &&Notification| !it.by_agent && it.urgency == Urgency::Urgent;
    assert!(desk.state.open().iter().filter(of_others).count() <= MOST_URGENT);
}

#[test]
fn what_is_kept_of_those_that_are_over_does_not_grow() {
    let mut desk = Desk::new();
    for count in 0..(MOST_OVER + 50) {
        desk.after(1)
            .step(own(&format!("n{count}"), Urgency::Normal));
        desk.step(Event::Close {
            id: format!("id-n{count}"),
        });
    }
    assert_eq!(desk.state.over.len(), MOST_OVER);
    let unnamed = Sending {
        named: false,
        ..about("x", Urgency::Normal)
    };
    desk.step(Event::Send(unnamed))
        .step(Event::Close { id: "id-x".into() });
    assert!(!desk.state.over.contains_key("x"));
}

#[test]
fn a_device_hears_of_what_it_shows_and_of_nothing_else() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[])
        .here("tablet", Some(300_000), &[]);
    desk.send("a", Urgency::Normal).confirm();
    desk.send("b", Urgency::Urgent);
    let of = |device: &str| -> Vec<String> {
        desk.state
            .open_on(device)
            .into_iter()
            .map(|it| it.id)
            .collect()
    };
    assert_eq!(of("mac"), ["id-a", "id-b"]);
    assert_eq!(of("tablet"), ["id-b"]);
}

#[test]
fn a_clock_set_back_a_little_forgets_no_device() {
    let mut desk = Desk::new();
    desk.here("mac", Some(0), &[]);
    desk.now -= 1;
    desk.send("a", Urgency::Normal);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
}

/// Three thousand sequences with a fixed seed.
#[test]
fn whatever_happens() {
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut any = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for _ in 0..3_000 {
        let mut desk = Desk::new();
        // The news each device was asked to ring for.
        let mut asked: BTreeMap<(String, String, u64), u32> = BTreeMap::new();
        let mut confirmed: BTreeSet<(String, u64)> = BTreeSet::new();
        for _ in 0..40 {
            desk.after(any(20_000) as i64);
            let device = ["mac", "tablet", "phone"][any(3) as usize];
            let key = ["a", "b", "c"][any(3) as usize];
            match any(9) {
                0 | 1 => {
                    let urgency = [Urgency::Low, Urgency::Normal, Urgency::Urgent];
                    let mut send = about(key, urgency[any(3) as usize]);
                    send.again = any(4) == 0;
                    send.title = format!("Words {}", any(3));
                    desk.step(Event::Send(send));
                }
                2 => {
                    desk.step(withdraw(key));
                    assert!(
                        desk.state
                            .open()
                            .iter()
                            .all(|it| it.id != format!("id-{key}"))
                    );
                }
                3 => {
                    let chats: &[&str] = [&["c"][..], &[]][any(2) as usize];
                    desk.here(device, Some(any(200_000) as i64), chats);
                }
                4 => {
                    desk.restart();
                }
                5 => {
                    desk.step(Event::Present(Presence {
                        device: device.into(),
                        gone: true,
                        ..Presence::default()
                    }));
                }
                6 if desk.rung().is_some() => {
                    let (_, it) = desk.rung().unwrap();
                    confirmed.insert((it.id, it.news));
                    desk.confirm();
                }
                _ => {
                    desk.step(Event::Tick);
                }
            }
            for action in &desk.actions {
                let Action::Show {
                    notification,
                    ring: Some(device),
                    ..
                } = action
                else {
                    continue;
                };
                let news = (notification.id.clone(), notification.news);
                assert!(
                    !confirmed.contains(&news),
                    "rang after it was shown: {news:?}"
                );
                let count = asked.entry((device.clone(), news.0, news.1)).or_default();
                *count += 1;
                assert!(*count <= MOST_ASKS, "{device} was asked {count} times");
            }
            let due = desk.state.next_due();
            assert!(
                due.is_none_or(|due| due > desk.now),
                "something due was left"
            );
        }
    }
}
