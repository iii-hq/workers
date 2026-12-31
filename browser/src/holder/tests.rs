use super::*;

/// A clock that the tests move.
struct Clock(Now);

impl Clock {
    fn new() -> Self {
        Self(Now {
            at: Instant::now(),
            ms: 1_000_000,
        })
    }

    fn goes(&mut self, secs: u64) -> Now {
        self.0.at += Duration::from_secs(secs);
        self.0.ms += secs as i64 * 1000;
        self.0
    }
}

fn who(name: &str) -> Who {
    Some(name.to_string())
}

fn at(title: &str) -> Place {
    Place {
        url: format!("https://shop.example/{title}"),
        title: title.to_string(),
    }
}

fn kind(holds: &Holds, tab: &str) -> Option<HolderKind> {
    holds.holder(tab).map(|holder| holder.kind)
}

/// Whether the page is another agent's from now on.
fn acts(holds: &mut Holds, tab: &str, who: &Who, now: Now) -> Result<bool, Held> {
    holds.acts(tab, who, now).map(|begun| begun.is_new)
}

/// The turn of the agent that has a page.
fn turn(holds: &Holds, tab: &str) -> u64 {
    let agent = holds.pages[tab].agent.as_ref();
    agent.expect("an agent").turn
}

fn nobody() -> HashSet<String> {
    HashSet::new()
}

fn on_screen(tab: &str) -> HashSet<String> {
    HashSet::from([tab.to_string()])
}

/// The ends that observers were not told of yet.
fn ends(holds: &mut Holds) -> Vec<(String, How)> {
    let untold = holds.untold().into_iter();
    let ends = untold.filter_map(|untold| match untold {
        Untold::Ended(ended) => Some((ended.id, ended.how)),
        Untold::Asked { .. } | Untold::Free(_) => None,
    });
    ends.collect()
}

#[test]
fn an_agent_has_a_page_from_its_first_act_until_two_minutes_after_its_last() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    assert_eq!(holds.holder("b1"), None);
    assert!(holds.is_idle());
    // A look alone takes nothing.
    holds.looks("b1", &who("a"), clock.0);
    assert_eq!(holds.holder("b1"), None);

    assert_eq!(acts(&mut holds, "b1", &who("a"), clock.0), Ok(true));
    let (since, act) = (clock.0.ms, turn(&holds, "b1"));
    // A script that takes its time is still an act.
    holds.pass(&nobody(), clock.goes(300));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Agent));
    holds.acted("b1", act, clock.0);
    holds.pass(&nobody(), clock.goes(119));
    // It looks at what it did.
    holds.looks("b1", &who("a"), clock.0);
    holds.pass(&nobody(), clock.goes(119));
    let holder = holds.holder("b1").expect("the agent's");
    assert_eq!((holder.kind, holder.since), (HolderKind::Agent, since));
    assert_eq!(holder.conversation, Some(Conversation::unnamed("a")));
    assert!(!holds.is_idle());
    holds.pass(&nobody(), clock.goes(1));
    assert_eq!(holds.holder("b1"), None);
    assert!(holds.is_idle());
}

#[test]
fn of_two_agents_on_a_page_the_last_that_acts_has_it() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    assert_eq!(acts(&mut holds, "b1", &who("a"), clock.0), Ok(true));
    let (first, now) = (turn(&holds, "b1"), clock.goes(5));
    assert_eq!(acts(&mut holds, "b1", &who("b"), now), Ok(true));
    let second = turn(&holds, "b1");
    // The end of the first one's act is none of the second's.
    holds.acted("b1", first, now);
    holds.looks("b1", &who("a"), clock.goes(60));
    holds.pass(&nobody(), clock.goes(600));
    let holder = holds.holder("b1").expect("its act is not over");
    assert_eq!(holder.conversation, Some(Conversation::unnamed("b")));
    assert_eq!(holder.since, now.ms);
    holds.acted("b1", second, clock.0);
    assert_eq!(acts(&mut holds, "b1", &who("b"), clock.goes(1)), Ok(false));
}

#[test]
fn an_act_of_an_agents_earlier_time_does_not_end_what_it_does_now() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let first = holds.acts("b1", &who("a"), clock.0).unwrap();
    let other = holds.acts("b1", &who("b"), clock.0).unwrap();
    let now = holds.acts("b1", &who("a"), clock.0).unwrap();
    assert!(first.turn != now.turn && now.is_new);
    holds.acted("b1", other.turn, clock.0);
    holds.acted("b1", first.turn, clock.0);
    holds.pass(&nobody(), clock.goes(600));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Agent));
    // Two at once are of one turn.
    let more = holds.acts("b1", &who("a"), clock.0).unwrap();
    assert_eq!((more.turn, more.is_new), (now.turn, false));
    holds.acted("b1", more.turn, clock.0);
    holds.pass(&nobody(), clock.goes(600));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Agent));
    holds.acted("b1", now.turn, clock.0);
    holds.pass(&nobody(), clock.goes(120));
    assert_eq!(kind(&holds, "b1"), None);
}

#[test]
fn who_waited_knows_that_a_person_came_also_when_they_are_gone() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let act = |holds: &mut Holds, tab: &str| holds.acts(tab, &who("a"), clock.0).unwrap().times;
    let (one, other, all) = (act(&mut holds, "b1"), act(&mut holds, "b2"), holds.times());
    holds.did("b1", Deed::Touched, clock.0);
    assert!(!holds.came_since(Some("b1"), one));
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    assert!(holds.came_since(Some("b1"), one));
    holds.give_back("b1", clock.0);
    assert!(holds.came_since(Some("b1"), one) && holds.came_since(None, all));
    assert!(!holds.came_since(Some("b2"), other));
    // It hears of them, though it had no answer yet when they came.
    let news = holds.news("b1", &who("a"));
    assert_eq!((news.touched, news.had), (1, 1));
    // Whoever calls after that comes after them.
    let one = act(&mut holds, "b1");
    assert!(!holds.came_since(Some("b1"), one));
    holds.ask("b1", &who("b"), "Sign in", "Done", at("In"), clock.0);
    holds.confirm(None, Some("b1"), None, How::Confirmed, clock.0);
    assert!(holds.came_since(Some("b1"), one));
    // A closed tab says for itself that it is.
    holds.gone("b1", clock.0);
    assert!(!holds.came_since(Some("b1"), one));
}

#[test]
fn a_page_that_is_free_again_is_told_of_even_if_nobody_saw_it_held() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    holds.window("b2", "b1", false, clock.0);
    holds.ask("b2", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.give_back("b1", clock.0);
    assert!(holds.freed().is_empty(), "something is still asked for");
    holds.confirm(None, Some("b2"), None, How::Confirmed, clock.0);
    let mut freed = holds.freed();
    freed.sort();
    assert_eq!(freed, ["b1", "b2"]);
    assert!(holds.freed().is_empty());
}

#[test]
fn nobody_acts_while_a_person_has_a_page() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let act = holds.acts("b1", &who("a"), clock.0).unwrap();
    let now = clock.goes(3);
    // Of the agent that acts in it, whatever conversation opened the tab.
    holds.take("b1", "phone", &who("tab"), at("Cart"), now);
    let holder = holds.holder("b1").expect("theirs");
    assert_eq!(holder.kind, HolderKind::Person);
    assert_eq!(holder.viewer_id.as_deref(), Some("phone"));
    assert_eq!(holder.conversation, Some(Conversation::unnamed("a")));
    assert_eq!((holder.since, holder.request), (now.ms, None));
    for agent in [who("a"), who("b"), None] {
        let held = holds.acts("b1", &agent, clock.0).unwrap_err();
        assert_eq!((held.of, held.asked), (who("a"), None));
    }
    // Its act that was under way ends, and changes nothing.
    holds.acted("b1", act.turn, clock.0);
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));
    // Other pages are not concerned.
    assert_eq!(acts(&mut holds, "b2", &who("a"), clock.0), Ok(true));

    assert!(holds.give_back("b1", clock.goes(40)));
    assert!(!holds.give_back("b1", clock.0));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(acts(&mut holds, "b1", &who("a"), clock.0), Ok(true));
}

#[test]
fn a_page_is_taken_from_the_agent_that_was_in_it_that_asked_or_that_opened_it() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let of = |holds: &Holds, tab: &str| holds.held(tab).expect("held").of;
    holds.take("b1", "phone", &who("tab"), Place::default(), clock.0);
    assert_eq!(of(&holds, "b1"), who("tab"));
    holds.take("b2", "phone", &None, Place::default(), clock.0);
    assert_eq!(of(&holds, "b2"), None);
    holds.ask("b3", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.take("b3", "phone", &who("tab"), Place::default(), clock.0);
    assert_eq!(of(&holds, "b3"), who("a"));
}

#[test]
fn a_page_comes_back_by_itself_once_the_person_is_gone() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &who("a"), Place::default(), clock.0);
    let id = holds.held("b1").unwrap().id;
    // Shown for a while, by any screen.
    holds.pass(&on_screen("b1"), clock.goes(170));
    // Then they fetch a code in another app.
    holds.pass(&nobody(), clock.goes(170));
    holds.pass(&on_screen("b1"), clock.goes(5));
    holds.pass(&nobody(), clock.goes(179));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));
    holds.pass(&nobody(), clock.goes(1));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(holds.ended(&id).unwrap().how, How::Left);
}

#[test]
fn a_page_comes_back_by_itself_once_the_person_does_nothing_with_it() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &who("a"), Place::default(), clock.0);
    let id = holds.held("b1").unwrap().id;
    let shown = on_screen("b1");
    for deed in [Deed::Touched, Deed::Typed, Deed::Scrolled, Deed::Other] {
        holds.pass(&shown, clock.goes(599));
        holds.did("b1", deed, clock.0);
    }
    // A screen that turned, on a table.
    holds.did("b1", Deed::Automatic, clock.goes(599));
    holds.pass(&shown, clock.0);
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));
    holds.pass(&shown, clock.goes(1));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(holds.ended(&id).unwrap().how, How::Left);
}

#[test]
fn taken_again_on_another_screen_it_is_the_same_time() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &who("a"), at("In"), clock.0);
    let before = holds.held("b1").unwrap();
    holds.take("b1", "desk", &who("x"), at("Out"), clock.goes(100));
    assert_eq!(holds.held("b1").unwrap(), before);
    let holder = holds.holder("b1").unwrap();
    assert_eq!(holder.viewer_id.as_deref(), Some("desk"));
    // Any screen gives it back.
    assert!(holds.give_back("b1", clock.goes(1)));
    let ended = holds.ended(&before.id).unwrap();
    assert_eq!((ended.how, &ended.was), (How::GivenBack, &at("In")));
    assert_eq!(ended.until - ended.since, 101_000);
}

#[test]
fn what_was_asked_for_outlives_the_calls_that_wait_for_it() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let _ = holds.acts("b1", &who("a"), clock.0);
    let since = clock.0.ms;
    let ask = |holds: &mut Holds, now| {
        holds.ask(
            "b1",
            &who("a"),
            "Sign in to acme admin",
            "I'm in",
            at("In"),
            now,
        )
    };
    let (id, new) = ask(&mut holds, clock.0);
    assert!(new);
    holds.waits("b1", &who("a"), Some(&id));
    // However long the call waits.
    holds.pass(&nobody(), clock.goes(3_000));
    holds.waited("b1", &who("a"), Some(&id), clock.0);
    let holder = holds.holder("b1").expect("asked");
    assert_eq!((holder.kind, holder.since), (HolderKind::Asked, since));
    let asked = holder.request.unwrap();
    assert_eq!(asked.handoff_id, id);
    assert_eq!(asked.instructions, "Sign in to acme admin");
    assert_eq!(asked.confirm_label, "I'm in");
    assert!(holds.acts("b1", &who("a"), clock.0).is_err());
    // Asked again nine minutes later it is the same, and lives on.
    assert_eq!(ask(&mut holds, clock.goes(540)), (id.clone(), false));
    holds.waits("b1", &who("a"), Some(&id));
    holds.waited("b1", &who("a"), Some(&id), clock.goes(25));
    holds.pass(&nobody(), clock.goes(599));
    assert!(holds.is_open(&id));
    holds.untold();
    holds.pass(&nobody(), clock.goes(1));
    assert!(!holds.is_open(&id));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(ends(&mut holds), [(id.clone(), How::Expired)]);
    assert_eq!(holds.ended(&id).unwrap().how, How::Expired);
}

#[test]
fn a_request_stays_while_the_person_is_at_it() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.did("b1", Deed::Typed, clock.goes(590));
    holds.pass(&on_screen("b1"), clock.goes(599));
    assert!(holds.is_open(&id));
    holds.pass(&on_screen("b1"), clock.goes(1));
    assert!(!holds.is_open(&id));
}

#[test]
fn a_person_who_says_it_is_done_gives_the_page_back() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.take("b1", "phone", &None, at("In"), clock.goes(5));
    // Both: the button of the request is there, and the page is theirs.
    let holder = holds.holder("b1").unwrap();
    assert_eq!(holder.kind, HolderKind::Person);
    assert_eq!(holder.request.unwrap().handoff_id, id);
    // An agent that was told in the chat ends its request alone.
    let (other, _) = holds.ask("b1", &who("b"), "Pay", "Done", at("In"), clock.0);
    let done = holds.confirm(Some(&other), None, Some(&None), How::Confirmed, clock.0);
    assert_eq!(done.as_ref(), Some(&other));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));

    let done = holds.confirm(None, Some("b1"), None, How::Confirmed, clock.goes(5));
    assert_eq!(done.as_ref(), Some(&id));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(holds.ended(&id).unwrap().how, How::Confirmed);
    for nothing in [Some(id.as_str()), Some("h0"), None] {
        let done = holds.confirm(nothing, Some("b1"), None, How::Confirmed, clock.0);
        assert_eq!(done, None);
    }
    assert_eq!(
        holds.confirm(None, None, None, How::Confirmed, clock.0),
        None
    );
}

#[test]
fn a_page_given_back_while_somebody_waits_is_still_asked_for() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.take("b1", "phone", &None, at("In"), clock.goes(5));
    assert!(holds.give_back("b1", clock.goes(5)));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Asked));
}

#[test]
fn what_is_pressed_is_a_persons_own_until_a_moment_after_the_page_goes_back() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    assert!(!holds.is_a_persons("b1", clock.0));
    assert_eq!(acts(&mut holds, "b1", &who("a"), clock.0), Ok(true));
    assert!(!holds.is_a_persons("b1", clock.0), "the agent's");
    holds.take("b1", "phone", &None, at("Cart"), clock.goes(1));
    assert!(holds.is_a_persons("b1", clock.goes(5)));
    assert!(!holds.is_a_persons("b2", clock.0));
    holds.give_back("b1", clock.0);
    // The agent goes on at once, and the last press is still on its way.
    assert_eq!(acts(&mut holds, "b1", &who("a"), clock.0), Ok(true));
    assert!(holds.is_a_persons("b1", clock.goes(1)));
    assert!(!holds.is_a_persons("b1", clock.goes(1)));
    // Asked for something there, whether they took the page or not.
    holds.ask("b1", &who("a"), "Type your PIN", "Done", at("Pay"), clock.0);
    assert!(holds.is_a_persons("b1", clock.goes(60)));
}

#[test]
fn an_agent_that_asks_for_something_else_takes_back_what_it_no_longer_waits_for() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let now = clock.0;
    let ask = |holds: &mut Holds, agent: &str, what| {
        holds.ask("b1", &who(agent), what, "Done", at("In"), now).0
    };
    let first = ask(&mut holds, "a", "Sign in");
    let theirs = ask(&mut holds, "b", "Pay");
    let second = ask(&mut holds, "a", "Type the code");
    assert_eq!(ends(&mut holds), [(first.clone(), How::Replaced)]);
    assert_eq!(holds.ended(&first).unwrap().how, How::Replaced);
    // Two calls of one agent that wait at once both have their request.
    holds.waits("b1", &who("a"), Some(&second));
    let third = ask(&mut holds, "a", "Solve the captcha");
    let open: Vec<String> = holds
        .requests("b1")
        .into_iter()
        .map(|(asked, _)| asked.handoff_id)
        .collect();
    assert_eq!(open, [theirs.clone(), second.clone(), third]);
    assert_eq!(holds.own_request("b1", &who("a")), Some(second));
    assert_eq!(holds.own_request("b1", &who("b")), Some(theirs));
    assert_eq!(holds.own_request("b2", &who("b")), None);
}

#[test]
fn a_window_of_a_page_that_a_person_has_is_theirs() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.window("b2", "b1", false, clock.0);
    holds.take("b2", "phone", &None, Place::default(), clock.0);
    for tab in ["b1", "b2"] {
        assert_eq!(kind(&holds, tab), Some(HolderKind::Person));
        assert!(holds.acts(tab, &who("a"), clock.0).is_err());
    }
    // Watched and used in one of them, neither comes back.
    for _ in 0..3 {
        holds.did("b2", Deed::Typed, clock.goes(300));
        holds.pass(&on_screen("b2"), clock.0);
    }
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));
    // The window closes as the site is done, and the request is still there.
    holds.gone("b2", clock.0);
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));
    assert!(holds.is_open(&id));
    holds.confirm(Some(&id), None, None, How::Confirmed, clock.0);
    assert_eq!(holds.holder("b1"), None);
}

#[test]
fn a_window_outlives_the_page_that_a_person_took() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &who("a"), Place::default(), clock.0);
    holds.window("b2", "b1", false, clock.0);
    let id = holds.held("b2").unwrap().id;
    holds.gone("b1", clock.0);
    assert_eq!(kind(&holds, "b2"), Some(HolderKind::Person));
    holds.gone("b2", clock.0);
    assert_eq!(holds.ended(&id).unwrap().how, How::Closed);
    assert!(holds.is_idle());
}

#[test]
fn a_window_that_an_agents_act_opened_is_that_agents() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let _ = holds.acts("b1", &who("a"), clock.0);
    holds.window("b2", "b1", true, clock.0);
    holds.window("b3", "b1", false, clock.0);
    holds.window("b4", "b0", true, clock.0);
    let holder = holds.holder("b2").unwrap();
    assert_eq!(holder.conversation, Some(Conversation::unnamed("a")));
    assert_eq!((holds.holder("b3"), holds.holder("b4")), (None, None));
    // Taken later, each is taken by itself.
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    assert_eq!(kind(&holds, "b2"), Some(HolderKind::Agent));
}

#[test]
fn a_tab_that_closes_ends_what_was_asked_for_on_it() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.untold();
    holds.gone("b1", clock.0);
    holds.gone("b1", clock.0);
    assert_eq!(ends(&mut holds), [(id.clone(), How::Closed)]);
    assert_eq!(holds.ended(&id).unwrap().how, How::Closed);
    assert!(holds.is_idle());
}

#[test]
fn observers_hear_of_requests_in_order() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    for what in ["Sign in", "Type the code"] {
        holds.ask("b1", &who("a"), what, "Done", at("In"), clock.0);
    }
    holds.confirm(None, Some("b1"), None, How::InPage, clock.0);
    let heard: Vec<&str> = holds
        .untold()
        .iter()
        .map(|untold| match untold {
            Untold::Asked { .. } => "asked",
            Untold::Ended(Ended { how, .. }) if *how == How::Replaced => "replaced",
            Untold::Ended(_) => "ended",
            Untold::Free(_) => "free",
        })
        .collect();
    assert_eq!(heard, ["asked", "replaced", "asked", "ended", "free"]);
    assert!(holds.untold().is_empty());
}

#[test]
fn each_agent_is_told_once_what_the_person_did() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let (a, b) = (who("a"), who("b"));
    holds.did("b1", Deed::Touched, clock.0);
    // Who never saw the page has nothing old to act on.
    assert_eq!(holds.news("b1", &a), Deeds::default());
    for deed in [Deed::Touched, Deed::Touched, Deed::Typed, Deed::Other] {
        holds.did("b1", deed, clock.0);
    }
    let did = Deeds {
        touched: 2,
        typed: 1,
        ..Deeds::default()
    };
    assert_eq!(holds.news("b1", &b), Deeds::default());
    assert_eq!(holds.news("b1", &a), did);
    assert_eq!(holds.news("b1", &a), Deeds::default());
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    holds.did("b1", Deed::Went, clock.0);
    holds.give_back("b1", clock.0);
    let did = Deeds {
        went: 1,
        had: 1,
        ..Deeds::default()
    };
    assert_eq!(holds.news("b1", &b), did);
    // The tab that an agent opens holds nothing it does not know of.
    holds.opened("b2", &a, clock.0);
    holds.did("b2", Deed::Touched, clock.0);
    assert_eq!(holds.news("b2", &a).touched, 1);
}

#[test]
fn a_worker_that_starts_again_keeps_agents_out_and_counts_anew() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let (asked, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.waits("b1", &who("a"), Some(&asked));
    holds.window("b2", "b1", false, clock.0);
    holds.take("b2", "phone", &None, Place::default(), clock.goes(60));
    let taken = holds.held("b2").unwrap();
    let _ = holds.acts("b3", &who("a"), clock.0);
    assert!(holds.kept("b3").is_none());
    let on_disk = ["b1", "b2"].map(|tab| {
        let kept = serde_json::to_value(holds.kept(tab).expect(tab)).unwrap();
        (tab, kept)
    });

    let mut holds = Holds::default();
    for (tab, kept) in on_disk {
        holds.restore(tab, serde_json::from_value(kept).unwrap());
    }
    assert_eq!(holds.held("b1"), Some(taken.clone()));
    assert_eq!(holds.held("b2"), Some(taken.clone()));
    assert!(holds.is_open(&asked));
    // An id is never given twice.
    let now = clock.goes(1);
    let (new, _) = holds.ask("b4", &who("a"), "Sign in", "Done", at("In"), now);
    assert!(new != asked && new != taken.id);
    // No screen shows it and no call waits for it: it ends as ever.
    let mut clock = Clock::new();
    holds.pass(&nobody(), clock.goes(181));
    assert_eq!(kind(&holds, "b2"), Some(HolderKind::Asked));
    holds.pass(&nobody(), clock.goes(600));
    // Whoever asked is still to hear, and nothing else is left.
    holds.hears("b1", &who("a"));
    assert!(holds.is_idle());
}

#[test]
fn a_tab_whose_time_is_over_stays_while_a_person_has_it_and_two_minutes_more() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let two = Some(Duration::from_secs(120));
    assert_eq!(holds.stays("b1", clock.0), Some(Duration::ZERO));
    // An agent that has it does not keep it.
    let _ = holds.acts("b1", &who("a"), clock.0);
    assert_eq!(holds.stays("b1", clock.0), Some(Duration::ZERO));
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    assert_eq!(holds.stays("b1", clock.goes(60)), None);
    // Something is still asked for there.
    holds.give_back("b1", clock.0);
    assert_eq!(holds.stays("b1", clock.goes(60)), None);
    holds.confirm(Some(&id), None, None, How::Confirmed, clock.0);
    assert_eq!(holds.stays("b1", clock.0), two);
    let half = Some(Duration::from_secs(60));
    assert_eq!(holds.stays("b1", clock.goes(60)), half);
    assert_eq!(holds.stays("b1", clock.goes(3600)), Some(Duration::ZERO));
}

#[test]
fn the_clock_goes_on_with_that_of_the_machine() {
    let (start, on) = (Now::read(), since_boot());
    assert!(!on.is_zero());
    std::thread::sleep(Duration::from_millis(20));
    let went = Now::read().at - start.at;
    assert!(went >= Duration::from_millis(20) && since_boot() > on);
}

#[test]
fn a_change_of_what_is_kept_is_seen() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let mut last = holds.rev();
    let mut changed = |holds: &Holds| std::mem::replace(&mut last, holds.rev()) != holds.rev();
    let _ = holds.acts("b1", &who("a"), clock.0);
    holds.did("b1", Deed::Touched, clock.0);
    assert!(!changed(&holds));
    let (id, _) = holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    assert!(changed(&holds));
    holds.waits("b1", &who("a"), Some(&id));
    assert!(!changed(&holds));
    holds.window("b2", "b1", false, clock.0);
    assert!(changed(&holds));
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    assert!(changed(&holds));
    holds.give_back("b1", clock.0);
    assert!(changed(&holds));
    holds.confirm(Some(&id), None, Some(&None), How::Confirmed, clock.0);
    assert!(changed(&holds));
}

#[test]
fn what_is_over_is_remembered_for_an_hour_and_not_without_end() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let mut ids = Vec::new();
    for _ in 0..MAX_ENDED + 1 {
        holds.take("b1", "phone", &None, Place::default(), clock.0);
        ids.push(holds.held("b1").unwrap().id);
        holds.give_back("b1", clock.0);
    }
    assert!(holds.ended(&ids[0]).is_none());
    assert!(holds.ended(&ids[1]).is_some());
    clock.goes(3_601);
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    holds.give_back("b1", clock.0);
    assert_eq!(holds.ended.len(), 1);
}

/// Who is to hear of the holds that ended since this was last asked, and of which
/// page. All of them, as if no call of theirs waited.
fn hear(holds: &mut Holds) -> Vec<(u64, Vec<Free>)> {
    let untold = holds.untold().into_iter();
    let over = untold.filter_map(|untold| match untold {
        Untold::Free(hold) => Some(hold),
        _ => None,
    });
    let over: Vec<u64> = over.collect();
    let ready = over
        .into_iter()
        .map(|hold| (hold, holds.owed(hold).unwrap_or_default()));
    ready.collect()
}

fn free(conversation: &str, tab: &str, how: How) -> Free {
    Free {
        conversation: conversation.to_string(),
        tab: tab.to_string(),
        how,
    }
}

/// An agent acts, and its act is not done.
fn is_stopped(holds: &mut Holds, tab: &str, agent: &str, now: Now) {
    let held = holds.acts(tab, &who(agent), now).unwrap_err();
    holds.stops(tab, &who(agent), &held.id, now);
}

#[test]
fn an_agent_that_a_person_stopped_hears_once_that_the_page_is_free() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let take = |holds: &mut Holds, now| holds.take("b1", "phone", &None, at("In"), now);
    // Who had the page and called for nothing meanwhile is not written to.
    holds.acts("b1", &who("a"), clock.0).unwrap();
    take(&mut holds, clock.0);
    holds.give_back("b1", clock.0);
    assert!(hear(&mut holds).is_empty() && holds.is_idle());

    for (ends, how) in [
        (0, How::GivenBack),
        // Three minutes after the last screen that showed it, and ten after the
        // last touch.
        (180, How::Left),
        (600, How::Left),
    ] {
        take(&mut holds, clock.0);
        for _ in 0..2 {
            is_stopped(&mut holds, "b1", "a", clock.0);
        }
        let shown = if ends == 600 {
            on_screen("b1")
        } else {
            nobody()
        };
        holds.pass(&shown, clock.0);
        assert!(hear(&mut holds).is_empty());
        if ends == 0 {
            holds.give_back("b1", clock.0);
        }
        holds.pass(&shown, clock.goes(ends));
        let heard = hear(&mut holds);
        let free = free("a", "b1", how);
        assert_eq!(heard.len(), 1, "{how:?}");
        assert_eq!(heard[0].1, std::slice::from_ref(&free));
        assert!(!holds.is_idle());
        assert!(holds.tells(heard[0].0, &free, "a"));
        assert!(!holds.tells(heard[0].0, &free, "a"), "twice");
        assert!(holds.owed(heard[0].0).is_none() && holds.is_idle());
    }
    // One that names no conversation can't be written to.
    take(&mut holds, clock.0);
    let held = holds.acts("b1", &None, clock.0).unwrap_err();
    holds.stops("b1", &None, &held.id, clock.0);
    holds.give_back("b1", clock.0);
    assert!(hear(&mut holds).is_empty());
}

#[test]
fn an_agent_that_asked_hears_how_it_went_if_a_person_ever_came() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let ask = |holds: &mut Holds, agent: &str, what: &str, now| {
        let asked = holds.ask("b1", &who(agent), what, "Done", at("In"), now);
        asked.0
    };
    let hears = |holds: &mut Holds| -> Vec<Free> {
        let heard = hear(holds);
        let all = heard.iter().flat_map(|(hold, all)| {
            let told = all
                .iter()
                .filter(|free| holds.tells(*hold, free, &free.conversation));
            told.cloned().collect::<Vec<_>>()
        });
        all.collect()
    };
    ask(&mut holds, "a", "Sign in", clock.0);
    holds.confirm(None, Some("b1"), None, How::Confirmed, clock.0);
    assert_eq!(hears(&mut holds), [free("a", "b1", How::Confirmed)]);
    // It would ask again, each time.
    ask(&mut holds, "a", "Sign in", clock.0);
    holds.did("b1", Deed::Automatic, clock.0);
    holds.pass(&nobody(), clock.goes(600));
    assert!(!holds.is_held("b1") && holds.owed.iter().all(|owed| owed.settled));
    assert!(hears(&mut holds).is_empty());
    // They came to it, and went without a word.
    ask(&mut holds, "a", "Sign in", clock.0);
    holds.did("b1", Deed::Touched, clock.0);
    holds.pass(&nobody(), clock.goes(600));
    assert_eq!(hears(&mut holds), [free("a", "b1", How::Left)]);
    // Each hears of its own request, and of that alone, once it is all over.
    ask(&mut holds, "a", "Sign in", clock.0);
    let theirs = ask(&mut holds, "b", "Pay", clock.0);
    is_stopped(&mut holds, "b1", "c", clock.0);
    holds.confirm(Some(&theirs), None, None, How::InPage, clock.0);
    assert!(hears(&mut holds).is_empty());
    holds.pass(&nobody(), clock.goes(600));
    let all = [
        free("a", "b1", How::GivenBack),
        free("b", "b1", How::Confirmed),
        free("c", "b1", How::GivenBack),
    ];
    assert_eq!(hears(&mut holds), all);
    // Something else that it asked for instead is not done.
    let first = ask(&mut holds, "a", "Sign in", clock.0);
    ask(&mut holds, "b", "Pay", clock.0);
    holds.confirm(Some(&first), None, None, How::Confirmed, clock.0);
    ask(&mut holds, "a", "Type the code", clock.0);
    holds.pass(&nobody(), clock.goes(600));
    assert!(!hears(&mut holds).contains(&free("a", "b1", How::Confirmed)));
}

#[test]
fn whoever_said_that_it_is_done_is_not_told_so() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let ask = |holds: &mut Holds| {
        holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    };
    let confirm = |holds: &mut Holds, by: &str| {
        let by = who(by);
        holds.confirm(None, Some("b1"), Some(&by), How::Confirmed, clock.0);
    };
    ask(&mut holds);
    confirm(&mut holds, "a");
    assert!(hear(&mut holds).is_empty());
    // The conversation of a sub-agent, for it.
    let done = free("a", "b1", How::Confirmed);
    for (to, is_told) in [("chat", false), ("a", true)] {
        ask(&mut holds);
        confirm(&mut holds, "chat");
        let heard = hear(&mut holds);
        assert_eq!(heard[0].1, std::slice::from_ref(&done));
        assert_eq!(holds.tells(heard[0].0, &done, to), is_told, "{to}");
    }
    // The person has the page all the same, and that is news once it is over.
    ask(&mut holds);
    holds.take("b1", "phone", &None, at("In"), clock.0);
    confirm(&mut holds, "a");
    assert!(hear(&mut holds).is_empty());
    holds.give_back("b1", clock.0);
    assert_eq!(hear(&mut holds)[0].1, [free("a", "b1", How::GivenBack)]);
}

#[test]
fn nobody_is_told_what_it_hears_by_itself_or_what_is_not_so_any_more() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let given = free("a", "b1", How::GivenBack);
    let over = |holds: &mut Holds, now| {
        holds.take("b1", "phone", &None, at("In"), now);
        is_stopped(holds, "b1", "a", now);
        holds.give_back("b1", now);
        let heard = hear(holds);
        assert_eq!(heard[0].1, [free("a", "b1", How::GivenBack)]);
        heard[0].0
    };
    // It called for something there, or another agent has the page.
    let hold = over(&mut holds, clock.0);
    holds.news("b1", &who("b"));
    holds.news("b2", &who("a"));
    assert!(holds.owed(hold).is_some());
    holds.news("b1", &who("a"));
    assert!(holds.owed(hold).is_none() && !holds.tells(hold, &given, "a"));
    let hold = over(&mut holds, clock.0);
    holds.acts("b1", &who("b"), clock.0).unwrap();
    assert!(holds.owed(hold).is_none());
    // The conversation of a sub-agent looked at the page.
    let hold = over(&mut holds, clock.0);
    holds.news("b1", &who("chat"));
    assert!(!holds.tells(hold, &given, "chat") && holds.owed(hold).is_none());
    // It is closed, or this was long ago.
    let hold = over(&mut holds, clock.0);
    holds.gone("b1", clock.0);
    assert!(holds.owed(hold).is_none());
    let hold = over(&mut holds, clock.0);
    holds.pass(&nobody(), clock.goes(599));
    assert!(holds.owed(hold).is_some());
    holds.pass(&nobody(), clock.goes(1));
    assert!(holds.owed(hold).is_none());

    // A call of its own waits: it hears by that, or by nothing.
    holds.take("b1", "phone", &None, at("In"), clock.0);
    is_stopped(&mut holds, "b1", "a", clock.0);
    holds.waits("b1", &who("a"), None);
    holds.give_back("b1", clock.0);
    let hold = hear(&mut holds)[0].0;
    assert_eq!(holds.owed(hold), Some(Vec::new()));
    assert!(!holds.tells(hold, &given, "a"), "not yet");
    holds.waited("b1", &who("a"), None, clock.0);
    assert_eq!(holds.owed(hold), Some(vec![given]));
    holds.hears("b1", &who("a"));
    assert!(holds.owed(hold).is_none());
}

#[test]
fn a_person_who_comes_back_takes_along_who_has_not_heard() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let take = |holds: &mut Holds, now| holds.take("b1", "phone", &None, at("In"), now);
    holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.confirm(None, Some("b1"), None, How::Confirmed, clock.0);
    let first = hear(&mut holds)[0].0;
    take(&mut holds, clock.0);
    assert!(holds.owed(first).is_none());
    is_stopped(&mut holds, "b1", "a", clock.0);
    holds.give_back("b1", clock.0);
    let heard = hear(&mut holds);
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].1, [free("a", "b1", How::Confirmed)]);
    // Nobody came to what another agent asked for then: that is no news of it.
    holds.ask("b1", &who("b"), "Pay", "Done", at("In"), clock.0);
    holds.pass(&nobody(), clock.goes(599));
    holds.did("b1", Deed::Automatic, clock.0);
    holds.pass(&nobody(), clock.goes(1));
    let heard = hear(&mut holds);
    assert_eq!(heard[0].1, [free("a", "b1", How::Confirmed)]);
    // It has called for something there by the time that they come back.
    holds.news("b1", &who("a"));
    take(&mut holds, clock.0);
    holds.give_back("b1", clock.0);
    assert!(hear(&mut holds).is_empty());
}

#[test]
fn a_conversation_hears_once_of_all_pages_of_a_hold() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &None, at("In"), clock.0);
    for tab in ["b2", "b3"] {
        holds.window(tab, "b1", false, clock.0);
    }
    for tab in ["b1", "b2", "b3"] {
        is_stopped(&mut holds, tab, "a", clock.0);
    }
    is_stopped(&mut holds, "b3", "b", clock.0);
    // The page that it was stopped at first is closed.
    holds.gone("b1", clock.0);
    assert!(hear(&mut holds).is_empty());
    holds.give_back("b2", clock.0);
    let heard = hear(&mut holds);
    let all = [
        free("a", "b2", How::GivenBack),
        free("b", "b3", How::GivenBack),
    ];
    assert_eq!((heard.len(), &heard[0].1[..]), (1, &all[..]));
}

#[test]
fn a_refusal_that_was_written_as_the_hold_ended_is_told_of_too() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    let kept = |holds: &mut Holds, now| holds.acts("b1", &who("a"), now).unwrap_err().id;
    holds.take("b1", "phone", &None, at("In"), clock.0);
    let id = kept(&mut holds, clock.0);
    holds.give_back("b1", clock.0);
    assert!(hear(&mut holds).is_empty());
    holds.stops("b1", &who("a"), &id, clock.0);
    assert_eq!(hear(&mut holds)[0].1, [free("a", "b1", How::GivenBack)]);
    holds.hears("b1", &who("a"));
    // Nobody came, or nothing is known of it.
    holds.ask("b1", &None, "Pay", "Done", at("In"), clock.0);
    let id = kept(&mut holds, clock.0);
    holds.pass(&nobody(), clock.goes(600));
    holds.stops("b1", &who("a"), &id, clock.0);
    holds.stops("b1", &who("a"), "h9", clock.0);
    assert!(hear(&mut holds).is_empty());
}

// Prevents: an agent that hears late that it was refused is sent to a page where
// another one is at work by then.
#[test]
fn a_late_refusal_is_not_told_of_once_another_agent_acts_there() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    holds.take("b1", "phone", &None, at("In"), clock.0);
    let held = holds.acts("b1", &who("a"), clock.0).unwrap_err();
    holds.give_back("b1", clock.0);
    let begun = holds.acts("b1", &who("b"), clock.0).unwrap();
    holds.acted("b1", begun.turn, clock.0);
    holds.stops("b1", &who("a"), &held.id, clock.0);
    assert!(hear(&mut holds).is_empty());
}

// Prevents: of two calls that one hold stopped, the one whose answer takes longer
// is told of on its own.
#[test]
fn a_conversation_hears_once_of_a_hold_however_late_its_refusals_are_written() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let takes = |holds: &mut Holds| {
        holds.take("b1", "phone", &None, at("In"), clock.0);
        holds.acts("b1", &who("a"), clock.0).unwrap_err().id
    };
    let late = |holds: &mut Holds, tab: &str, agent: &str, id: &str| {
        holds.stops(tab, &who(agent), id, clock.0);
        hear(holds)
    };
    let id = takes(&mut holds);
    holds.window("b2", "b1", false, clock.0);
    holds.stops("b1", &who("a"), &id, clock.0);
    holds.give_back("b1", clock.0);
    // The first is still to be told, by whoever tells it already.
    let heard = hear(&mut holds);
    let all = [free("a", "b1", How::GivenBack)];
    assert_eq!((heard.len(), &heard[0].1[..]), (1, &all[..]));
    let hold = heard[0].0;
    assert!(late(&mut holds, "b1", "a", &id).is_empty());
    assert_eq!(holds.owed(hold).unwrap(), all);
    // Another one that it stopped is told along with it.
    assert!(late(&mut holds, "b2", "b", &id).is_empty());
    assert_eq!(holds.owed(hold).unwrap().len(), 2);
    // Told, and for each of its pages.
    assert!(holds.tells(hold, &all[0], "a"));
    for tab in ["b1", "b2"] {
        assert!(late(&mut holds, tab, "a", &id).is_empty(), "{tab}");
    }
    assert!(holds.tells(hold, &free("b", "b2", How::GivenBack), "b"));
    assert!(holds.owed(hold).is_none() && holds.is_idle());

    // One that heard by another call of its own.
    let id = takes(&mut holds);
    holds.stops("b1", &who("a"), &id, clock.0);
    holds.give_back("b1", clock.0);
    assert_eq!(hear(&mut holds).len(), 1);
    holds.hears("b1", &who("a"));
    assert!(late(&mut holds, "b1", "a", &id).is_empty());
    // And one that said itself that it is done.
    holds.ask("b1", &who("b"), "Sign in", "Done", at("In"), clock.0);
    let id = holds.acts("b1", &who("a"), clock.0).unwrap_err().id;
    holds.confirm(Some(&id), None, Some(&who("a")), How::Confirmed, clock.0);
    let (hold, others) = hear(&mut holds).remove(0);
    assert_eq!(others, [free("b", "b1", How::Confirmed)]);
    assert!(late(&mut holds, "b1", "a", &id).is_empty());
    assert_eq!(holds.owed(hold).unwrap(), others);
}

// Prevents: a conversation with two sub-agents that were stopped gets a message for
// each.
#[test]
fn a_conversation_hears_once_of_a_hold_for_itself_and_all_its_sub_agents() {
    let (mut holds, clock) = (Holds::default(), Clock::new());
    let ends = |holds: &mut Holds| {
        holds.take("b1", "phone", &None, at("In"), clock.0);
        for agent in ["sub_1", "sub_2", "chat", "other"] {
            is_stopped(holds, "b1", agent, clock.0);
        }
        holds.give_back("b1", clock.0);
        hear(holds).remove(0)
    };
    // Again for the next hold.
    for _ in 0..2 {
        let (hold, all) = ends(&mut holds);
        let told = all.iter().map(|free| {
            let to = match free.conversation.as_str() {
                "other" => "other",
                _ => "chat",
            };
            holds.tells(hold, free, to)
        });
        assert_eq!(told.collect::<Vec<_>>(), [true, false, false, true]);
        assert!(holds.owed(hold).is_none());
    }
}

#[test]
fn who_waits_to_hear_is_known_after_a_start_of_the_worker_and_told_once() {
    let (mut holds, mut clock) = (Holds::default(), Clock::new());
    holds.ask("b1", &who("a"), "Sign in", "Done", at("In"), clock.0);
    holds.did("b1", Deed::Touched, clock.0);
    is_stopped(&mut holds, "b1", "b", clock.0);
    let starts = |holds: &Holds| {
        let kept = serde_json::to_string(&holds.kept("b1")).unwrap();
        let mut again = Holds::default();
        if let Some(kept) = serde_json::from_str(&kept).unwrap() {
            again.restore("b1", kept);
        }
        again
    };
    // The clocks of a hold that was kept begin as it is read.
    let mut again = starts(&holds);
    again.pass(&nobody(), clock.goes(610));
    let heard = hear(&mut again);
    let all = [free("a", "b1", How::Left), free("b", "b1", How::Left)];
    assert_eq!(heard[0].1, all);
    // From here on nothing on the disk says so.
    let mut again = starts(&again);
    again.pass(&nobody(), clock.goes(610));
    assert!(again.is_idle() && hear(&mut again).is_empty());
    // What a worker of before kept has nobody who is to hear.
    let before = r#"{"key":3,"taken":{"id":"h1-1","tab":"b1","viewer_id":"phone","since":1,"was":{"url":"","title":""}}}"#;
    let mut holds = Holds::default();
    holds.restore("b1", serde_json::from_str(before).unwrap());
    assert!(holds.give_back("b1", clock.0) && hear(&mut holds).is_empty());
}
