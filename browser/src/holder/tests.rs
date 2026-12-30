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
        Untold::Asked { .. } => None,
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
    holds.confirm(None, Some("b1"), true, How::Confirmed, clock.0);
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
    holds.confirm(None, Some("b2"), true, How::Confirmed, clock.0);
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
    holds.waits(&id);
    // However long the call waits.
    holds.pass(&nobody(), clock.goes(3_000));
    holds.waited(&id, clock.0);
    let holder = holds.holder("b1").expect("asked");
    assert_eq!((holder.kind, holder.since), (HolderKind::Asked, since));
    let asked = holder.request.unwrap();
    assert_eq!(asked.handoff_id, id);
    assert_eq!(asked.instructions, "Sign in to acme admin");
    assert_eq!(asked.confirm_label, "I'm in");
    assert!(holds.acts("b1", &who("a"), clock.0).is_err());
    // Asked again nine minutes later it is the same, and lives on.
    assert_eq!(ask(&mut holds, clock.goes(540)), (id.clone(), false));
    holds.waits(&id);
    holds.waited(&id, clock.goes(25));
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
    let done = holds.confirm(Some(&other), None, false, How::Confirmed, clock.0);
    assert_eq!(done.as_ref(), Some(&other));
    assert_eq!(kind(&holds, "b1"), Some(HolderKind::Person));

    let done = holds.confirm(None, Some("b1"), true, How::Confirmed, clock.goes(5));
    assert_eq!(done.as_ref(), Some(&id));
    assert_eq!(holds.holder("b1"), None);
    assert_eq!(holds.ended(&id).unwrap().how, How::Confirmed);
    for nothing in [Some(id.as_str()), Some("h0"), None] {
        let done = holds.confirm(nothing, Some("b1"), true, How::Confirmed, clock.0);
        assert_eq!(done, None);
    }
    assert_eq!(
        holds.confirm(None, None, true, How::Confirmed, clock.0),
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
    holds.waits(&second);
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
    holds.confirm(Some(&id), None, true, How::Confirmed, clock.0);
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
    holds.confirm(None, Some("b1"), true, How::InPage, clock.0);
    let heard: Vec<&str> = holds
        .untold()
        .iter()
        .map(|untold| match untold {
            Untold::Asked { .. } => "asked",
            Untold::Ended(Ended { how, .. }) if *how == How::Replaced => "replaced",
            Untold::Ended(_) => "ended",
        })
        .collect();
    assert_eq!(heard, ["asked", "replaced", "asked", "ended"]);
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
    holds.waits(&asked);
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
    holds.confirm(Some(&id), None, true, How::Confirmed, clock.0);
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
    holds.waits(&id);
    assert!(!changed(&holds));
    holds.window("b2", "b1", false, clock.0);
    assert!(changed(&holds));
    holds.take("b1", "phone", &None, Place::default(), clock.0);
    assert!(changed(&holds));
    holds.give_back("b1", clock.0);
    assert!(changed(&holds));
    holds.confirm(Some(&id), None, false, How::Confirmed, clock.0);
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
