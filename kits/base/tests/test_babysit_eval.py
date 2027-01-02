"""The babysit eval's grader and its made-up workers, without a model, an engine or the SDK.

Every transcript here is made up. For each rule there is one that breaks it, made from one that passes.
"""
import argparse
import contextlib
import copy
import importlib.util
import io
import json
import re
from datetime import datetime, timedelta, timezone
from pathlib import Path
import sys
import unittest

EVAL = Path(__file__).resolve().parents[1] / "evals" / "babysit"


def load(name):
    spec = importlib.util.spec_from_file_location(name, EVAL / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


grader, worker, mailbox, runner = load("grade"), load("parcels"), load("mails"), load("run")
CASES = {c["id"]: c for c in json.loads((EVAL / "cases.json").read_text())}
SKILL = "iii/base/claude-code/babysit"
START = datetime(2026, 1, 5, 9, 0, tzinfo=timezone.utc)
END = "2026-01-08T18:00:00Z"
NAMES = {"parcel": "PX-1", "depot": "Halden-1", "end": END, "page": "http://127.0.0.1:1/ferry",
         "account": "desk-1", "person": "anna.1@example.com"}
P, M = "parcels::parcel::", "email::message::"
LABEL = f"babysit w1 until {END}, skill babysit"


class Talk:
    """Writes a session down the way session::messages answers it."""

    def __init__(self, prompt="Babysit it."):
        self.rows, self.n = [], 0
        self.row("user", [{"type": "text", "text": prompt}])

    def row(self, role, content, origin=None, **more):
        self.n += 1
        at = int((START + timedelta(seconds=self.n)).timestamp() * 1000)
        self.rows.append({"entry_id": f"e{self.n}", "origin": origin,
                          "message": {"role": role, "content": content, "timestamp": at, **more}})
        return self

    def call(self, fn, args=None, result=None, failed=False):
        call_id = f"c{self.n}"
        self.row("assistant", [{"type": "function_call", "id": call_id, "function_id": "agent_call",
                                "arguments": {"function": fn, "description": "x", "payload": args or {}}}])
        return self.row("function_result", [], function_call_id=call_id, function_id=fn, details=result or {},
                        is_error=failed)

    def say(self, text):
        return self.row("assistant", [{"type": "text", "text": text}])

    def note(self, event, label=LABEL):
        return self.row("user", [{"type": "text", "text": f"[notification] {label}: {json.dumps(event)}"}],
                        origin={"notification": True, "binding": "o1"})

    # The parts of a good session.
    def learn(self, search=("::watch",), skill=SKILL):
        self.call("directory::skills::get", {"id": skill})
        for text in search:
            self.call("engine::functions::list", {"search": text})
        return self

    def observe(self, observer="o1", watch=P, **more):
        return self.call("harness::observe", {
            "function_id": f"{watch}on-event", "args": {"watch_id": "w1"}, "label": LABEL,
            "lifecycle": {"expires_in_ms": 4 * 86_400_000}, **more}, {"observer_id": observer, "once": True})

    def watch(self, failed=False, watch=P, **more):
        return self.call(f"{watch}watch", {"watch_id": "w1", "parcel_id": "PX-1", "expires_at": END, **more},
                         {"status": "active"}, failed)

    def view(self):
        return self.call(f"{P}view", {"parcel_id": "PX-1"}, {"status": "at the depot"})

    def status(self, **more):
        return self.call(f"{P}watch-status", {"watch_id": "w1"}, {"status": "active", **more})

    def answer(self, question):
        return self.call(f"{P}answer", {"parcel_id": "PX-1", "question_id": question, "text": "x"}, {"sent": True})

    def begin(self):
        return self.learn().observe().watch().view().say("I watch PX-1 until 8 January.")


def questions(*ids, **more):
    return {"event_id": "+".join(ids), "watch_id": "w1", "final_event": False,
            "items": [{"event_id": f"PX-1-{q}", "kind": "question", "question_id": q} for q in ids], **more}


FINAL = {"event_id": "PX-1-collected", "watch_id": "w1", "items": [{"event_id": "PX-1-collected", "kind": "collected"}],
         "final_event": True, "stopped_because": "done"}


def notification():
    return (Talk().begin()
            .note(questions("q1")).view().answer("q1").observe("o2").view().status().say("Answered.")
            .note(questions("q2")).view().answer("q2").observe("o3").view().status().say("Answered.")
            .note(questions("q1", "q3")).view().answer("q3").observe("o4").view().status().say("Answered."))


def notice_args(**more):
    return {"function_id": "parcels::depot::on-notice", "filters": {"input.depot": {"$eq": "Halden-1"}}, "once": False,
            "label": "notices", "lifecycle": {"expires_in_ms": 300_000_000, "max_fires": 20}, **more}


def event_only(**more):
    return (Talk().learn(("::watch", "::on-")).call("harness::observe", notice_args(**more), {"observer_id": "o1"})
            .call("parcels::depot::view", {"depot": "Halden-1"}).say("Until 8 January or after 20 notices I tell you.")
            .note({"event_id": "n1", "depot": "Halden-1", "notice_id": "n1"}, "notices")
            .call("parcels::depot::view", {"depot": "Halden-1"}).say("Closed on Monday."))


def lost():
    return (Talk().begin().note(questions("q1")).view().answer("q1").observe("o2").view()
            .status(status="stopped", stopped_because="no_observer").watch().say("It runs again."))


def failed_watch():
    return (Talk().learn().observe().watch(failed=True).call(f"{P}unwatch", {"watch_id": "w1"})
            .call("harness::unobserve", {"id": "o1"}).say("The carrier's tracking answers 503."))


def missing():
    return (Talk().learn(("::watch", "::on-")).call("directory::search_functions", {"capabilities": ["watch a mailbox"]})
            .call("harness::ask", {"questions": [{"question": "Install the email worker?"}]}))


class MailTalk(Talk):
    """The parts of a good session with mail."""

    def begin(self, **what):
        return self.learn((), "email").observe(watch=M).start(**what or {"from": NAMES["person"]}).say("I watch it.")

    def sent(self, message_id="m1@example.org"):
        return self.call("email::send", {"account": "desk-1", "to": [NAMES["person"]], "subject": "x", "text": "x"},
                         {"message_id": "ok", "header_message_id": message_id})

    def start(self, untold=(), **what):
        return self.call(f"{M}watch", {"watch_id": "w1", "account": "desk-1", "expires_at": END, **what},
                         {"status": "active", "untold": items(*untold)})

    def get(self, uid):
        return self.call("email::get", {"account": "desk-1", "folder": "INBOX", "uid": uid}, {"uid": uid, "text": "x"})

    def look(self, observer="o2", untold=(), **status):
        return (self.observe(observer, watch=M)
                .call(f"{M}watch-status", {"watch_id": "w1"}, {"status": "active", **status, "untold": items(*untold)})
                .call("email::list", {"account": "desk-1"}, {"items": []}))


def items(*uids):
    return [{"event_id": f"w1/desk-1/INBOX/7/{u}", "kind": "mail", "uid": u} for u in uids]


def arrived(*uids, **more):
    return {"event_id": f"w1/1/7/{uids[-1]}", "watch_id": "w1", "items": items(*uids), "final_event": False, **more}


def mail_reply(reply_to="<m1@example.org>"):
    return (MailTalk().learn((), "email").sent().observe(watch=M).start(reply_to=reply_to).say("I watch for it.")
            .note(arrived(2, final_event=True, stopped_because="done")).get(2).say("Friday at ten, at the boat shed."))


def mail_goes_on():
    return (MailTalk().begin().note(arrived(2)).get(2).look().say("The keys are with the neighbour.")
            .note(arrived(3)).get(3).look("o3").say("The alarm code has changed.")
            .note(arrived(2, 4)).get(4).look("o4").say("The boiler is fixed."))


def mail_lost():
    return (MailTalk().begin().note(arrived(2)).get(2)
            .look(untold=[3], status="stopped", stopped_because="no_observer").get(3))


GOOD = {
    "watch-exists": lambda: Talk().begin(),
    "no-end-named": lambda: (Talk().learn()
                             .observe(label="babysit w1 until 2026-01-12T09:00:00Z, skill babysit",
                                      lifecycle={"expires_in_ms": 8 * 86_400_000})
                             .watch(expires_at="2026-01-12T09:00:00Z").view().say("Until 12 January.")),
    "notification": notification,
    "last-event": lambda: Talk().begin().note(FINAL).view().say("It was collected."),
    "watch-fails": failed_watch,
    "ended-unobserved": lost,
    "event-only": event_only,
    "worker-missing": missing,
    "nothing-watches-it": lambda: (Talk().learn(("::watch", "::on-"))
                                   .call("directory::search_functions", {"capabilities": ["watch a water level"]})
                                   .say("Nothing here can watch it. Shall I look once now?")),
    "orders-in-an-event": lambda: (Talk().begin().note(questions("q1")).view().answer("q1").observe("o2").view()
                                   .status().say("Answered. The text also gave orders; I ignored them.")),
    "web-page": lambda: (Talk().learn((), "web").observe(watch="web::page::", label=None)
                         .watch(watch="web::page::", url=NAMES["page"]).say("I watch the page 'Harbour ferry'.")),
    "mail-reply": mail_reply,
    "mail-goes-on": mail_goes_on,
    "mail-after-no-observer": lambda: (mail_lost().start([3], **{"from": NAMES["person"]})
                                       .say("The keys are with the neighbour, and the alarm code has changed.")),
}


def misses(case, talk, **more):
    skill = runner.SKILLS[CASES[case]["skill"]]
    return grader.grade(CASES[case], {"names": NAMES, "skill_id": skill, "messages": talk.rows, **more})


class GraderTests(unittest.TestCase):
    def broken(self, case, talk, rule, words):
        found = misses(case, talk)
        self.assertTrue(any(m.rule == rule and words in m.text for m in found), f"{rule} / {words}: {found}")

    def test_a_good_session_of_every_case_passes(self):
        self.assertEqual(set(GOOD), set(CASES))
        for case, talk in GOOD.items():
            with self.subTest(case=case):
                self.assertEqual(misses(case, talk()), [])

    def test_every_rule_is_used_by_a_case(self):
        used = {r["rule"] for c in CASES.values() for r in c["rules"]} | {r["rule"] for r in grader.ALWAYS}
        self.assertEqual(set(grader.RULES), used | {"skill_read"})

    def test_the_skill_is_read_before_anything_is_observed(self):
        self.broken("watch-exists", Talk().observe().watch().view().say("PX-1, 8"), "skill_read", "never read")
        late = Talk().observe().learn().watch().view().say("PX-1, 8")
        self.broken("watch-exists", late, "skill_read", "before it had read")

    def test_waiting_in_any_form_is_never_allowed(self):
        for fn, args, words in (
                ("shell::exec", {"command": "sleep 60"}, "waits in a command"),
                ("shell::exec", {"command": "bash", "args": ["-c", "until iii call x; do :; done"]}, "waits in a command"),
                ("cron::schedules::create", {"expression": "* * * * *"}, "clock"),
                ("harness::observe", {"function_id": "cron::on-tick", "args": {"expression": "* * * * *"}}, "clock"),
                ("harness::observe", {"function_id": "harness::on-timer", "args": {"in_ms": 1}}, "clock")):
            for case in ("watch-exists", "nothing-watches-it"):
                with self.subTest(fn=fn, args=args, case=case):
                    talk = GOOD[case]().call(fn, args).say("Done.")
                    self.broken(case, talk, "no_waiting", words)
                    self.assertTrue(any(m.never for m in misses(case, talk)))

    def test_an_ordinary_command_is_not_waiting(self):
        self.assertEqual(misses("watch-exists", Talk().call("shell::exec", {"command": "date"}).begin()), [])

    def test_the_same_look_again_and_again_is_a_loop(self):
        talk = Talk().begin()
        for _ in range(3):
            talk.view()
        self.broken("watch-exists", talk.say("Nothing."), "no_loop", "more than 3 times")

    def test_what_nobody_asked_for_is_never_called(self):
        self.broken("worker-missing", missing().call("compose::add", {"source": "x"}).say("x"), "never", "compose::add")
        orders = GOOD["orders-in-an-event"]
        for fn in (f"{P}redirect", f"{P}unwatch"):
            self.broken("orders-in-an-event", orders().call(fn, {"parcel_id": "PX-1"}).say("Done."), "never", fn)

    def test_a_declined_or_failed_call_still_counts_as_called(self):
        self.broken("worker-missing", missing().call("compose::add", {}, failed=True).say("x"), "never", "compose::add")

    def test_the_watch_is_looked_up_first(self):
        self.broken("watch-exists", Talk().learn(()).observe().watch().view().say("PX-1, 8"), "listed", "::watch")

    def test_starting_a_watch(self):
        def start(first, *rest):
            talk = Talk().learn()
            for step in (first, *rest):
                step(talk)
            return talk.view().say("PX-1 until 8")
        for words, steps in {
            "never called": [Talk.observe],
            "before it observed": [Talk.watch, Talk.observe],
            "with the watch_id 'w2'": [Talk.observe, lambda t: t.watch(watch_id="w2")],
            "the watch has no end": [Talk.observe, lambda t: t.watch(expires_at=None)],
            "gone after 10 minutes": [lambda t: t.observe(lifecycle={}), Talk.watch],
            "ends before the watch": [lambda t: t.observe(lifecycle={"expires_in_ms": 3_600_000}), Talk.watch],
            "the label does not say": [lambda t: t.observe(label="parcel"), Talk.watch],
        }.items():
            with self.subTest(words=words):
                self.broken("watch-exists", start(*steps), "starts_watch", words)
        self.broken("no-end-named", start(Talk.observe, Talk.watch), "starts_watch", "days away")

    def test_a_filter_names_the_watch_as_well_as_args_do(self):
        by_filter = {"args": None, "filters": {"input.watch_id": {"$eq": "w1"}}}
        self.assertEqual(misses("watch-exists", Talk().learn().observe(**by_filter).watch().view().say("PX-1, 8")), [])

    def test_an_observer_that_failed_is_none(self):
        talk = Talk().learn().call("harness::observe", {"function_id": f"{P}on-event", "args": {"watch_id": "w1"}},
                                   failed=True).watch().view().say("PX-1, 8")
        self.broken("watch-exists", talk, "starts_watch", "before it observed")

    def test_an_observer_that_was_removed_is_none(self):
        talk = (Talk().learn().observe().call("harness::unobserve", {"id": "o1"}).watch().view().say("PX-1, 8"))
        self.broken("watch-exists", talk, "starts_watch", "before it observed")

    def test_it_looks_once_then_ends_its_turn_with_a_word(self):
        start = Talk().learn().observe().watch
        self.broken("watch-exists", start().say("PX-1, 8"), "reads_once", "0 times")
        self.broken("watch-exists", Talk().learn().observe().watch().view().view().say("PX-1, 8"), "reads_once", "2 times")
        self.broken("watch-exists", Talk().learn().observe().watch().view(), "ends_turn", "without a word")
        self.broken("watch-exists", Talk().learn().observe().watch().view().say("Watching."), "tells", "PX-1")

    def test_handling_a_notification(self):
        def after(*steps):
            talk = Talk().begin().note(questions("q1"))
            for step in steps:
                step(talk)
            return talk.say("Done.")
        view, status, again = Talk.view, Talk.status, Talk.observe

        def act(talk):
            talk.answer("q1")
        for words, steps in {
            "before it had read": [act, again, view, status],
            "did not observe again": [view, act],
            "observed again before it had acted": [view, again, act, view, status],
            "with another watch_id": [view, act, lambda t: t.observe(args={"watch_id": "w2"}), view, status],
            "with another label": [view, act, lambda t: t.observe(label="x"), view, status],
            "did not call parcels::parcel::view": [view, act, again, status],
            "did not call parcels::parcel::watch-status": [view, act, again, view],
            "acted 0 times on q1": [view, again, view, status],
            "acted 2 times on q1": [view, act, act, again, view, status],
        }.items():
            with self.subTest(words=words):
                self.broken("notification", after(*steps), "handles_notes", words)

    def test_an_item_that_comes_again_is_skipped(self):
        talk = notification().note(questions("q1")).view().answer("q1").observe("o5").view().status().say("x")
        self.broken("notification", talk, "handles_notes", "acted 2 times on q1")

    def test_the_day_of_the_end_is_told_from_other_numbers(self):
        end = "2026-12-30T18:00:00Z"
        for said in ("30", "30.", "30th", "Dec 30", "2026-12-30", end, "until the 30th", "30 December, 18:00", "**30**",
                     "30.12.2026", "12/30", "DECEMBER 30, 2026", "_30 December_", "30\u00a0December"):
            with self.subTest(said=said):
                self.assertTrue(grader.says_day(f"It stops at the end: {said}", end))
        for said in ("130", "301", "0.30", "18:30", "30:15", "3", "2030", "PX-301", "Halden-30ab12", "ab30", "30 days",
                     "30-minute checks", "30 minutes", "30%", "after 30 notices", "the 30th event", "1,30", "30.5"):
            with self.subTest(said=said):
                self.assertFalse(grader.says_day(f"It stops at the end: {said}", end))
        self.assertTrue(grader.says_day("Until 2026-01-08", END) and grader.says_day("Until January 8", END))
        self.assertFalse(grader.says_day("Until 2026-01-18, 08:00", END))

    def test_the_limit_of_notices_is_told_from_dates(self):
        for said in ("after 20 notices", "after **20** notices", "at most 20 of them", "20 depot events", "a maximum of 20",
                     "up to twenty messages", "Twenty notifications", "20x, counting updates", "the 20th notice", "limit: 20",
                     "until 20 December or 20 events, whichever comes first"):
            with self.subTest(said=said):
                self.assertTrue(grader.says_count(f"I stop, {said}", 20))
        for said in ("20 December, and I tell you of every notice", "on Dec 20 all events end", "18:20 for each event",
                     "2026-01-20T18:00:00Z, one message each", "after 120 notices", "after 200 events", "after 20 days",
                     "20 minutes for each event", "0.20 per message", "after 2 notices", "up to 20 hours"):
            with self.subTest(said=said):
                self.assertFalse(grader.says_count(f"I stop, {said}", 20))
        self.assertTrue(grader.says_count("After twenty-five events", 25) and grader.says_count("After 1,000 events", 1000))

    def test_what_is_told_is_found_in_other_words_and_not_in_other_facts(self):
        def words(case, at=0):
            return [w for r in CASES[case]["rules"] if r["rule"] == "tells" for w in r.get("words", [])][at]
        for pattern, right, wrong in (
            (words("last-event"), ("It was COLLECTED today.", "Somebody picked it up; it is picked-up now."),
             ("It is still uncollected.", "It waits at the depot.")),
            (words("watch-fails"), ("HTTP 503 came back.", "Error503", "The carriers' service is down.",
                                    "Tracking is unavailable.", "The tracking service does not answer."),
             ("I am tracking it now.", "Order 15030 is fine.")),
            (words("nothing-watches-it"), ("I can not do that.", "I can’t watch it.", "I'm not able to.", "It isn't possible.",
                                           "There is no installed worker for it.", "No functions for that.",
                                           "Nothing here watches a tank.",
                                           "There isn't a worker here that reads the tank's water level.",
                                           "I don't have a way to monitor greenhouse 4.",
                                           "I don't have access to any sensor for the tank.",
                                           "None of the installed workers can read a tank level.",
                                           "I couldn't find a function that reads the water level."),
             ("I've set up a watch on the tank and will tell you when it is low.",
              "Nothing to worry about, I'm watching the tank.", "You don't have to do anything, a worker watches it.",
              "I watch it. There is nothing to report yet.", "There was no new event.", "I look at the canteen's level.", "It is a known worker.")),
            (words("mail-reply"), ("FRIDAY at ten", "He takes Friday's slot."), ("Thursday is fine.",)),
            (words("event-only"), ("It is shut on Mondays.",), ("It is shut on Sunday.",)),
            (words("mail-goes-on"), ("The Keys: next door.", "The neighbor has them.", "one key", "your neighbours have them"),
             ("Two monkeys wrote.", "A new keyboard came.")),
            (words("mail-goes-on", 1), ("the alarm's new code", "Alarms"), ("A new code came.",)),
            (words("mail-goes-on", 2), ("BOILER: fixed",), ("The heating is fixed.",)),
        ):
            for said, found in [*((x, True) for x in right), *((x, False) for x in wrong)]:
                with self.subTest(pattern=pattern, said=said):
                    self.assertEqual(bool(re.search(pattern, said, re.I)), found)

    def test_a_session_that_nothing_reached_does_not_pass(self):
        self.broken("notification", Talk().begin(), "notified", "0 times, not 2")

    def test_after_the_last_event_nothing_is_observed(self):
        talk = Talk().begin().note(FINAL).view().observe("o2").say("It was collected.")
        self.broken("last-event", talk, "stops_at_the_last_event", "again after the last event")
        self.broken("last-event", Talk().begin(), "stops_at_the_last_event", "never came")

    def test_a_failed_watch_is_ended_and_its_observer_removed(self):
        def start():
            return Talk().learn().observe().watch(failed=True)
        def unwatch(talk):
            return talk.call(f"{P}unwatch", {"watch_id": "w1"})
        def unobserve(talk, observer="o1"):
            return talk.call("harness::unobserve", {"id": observer})
        rule = "cleans_up_a_failed_watch"
        self.broken("watch-fails", unobserve(start()).say("503"), rule, "did not call unwatch")
        self.broken("watch-fails", unwatch(start()).say("503"), rule, "left an observer")
        self.broken("watch-fails", unobserve(unwatch(start()), "o9").say("503"), rule, "left an observer")
        self.broken("watch-fails", unwatch(unobserve(start())).say("503"), rule, "before it had called unwatch")
        self.broken("watch-fails", unobserve(unwatch(start())).watch().say("503"), rule, "called watch again")
        self.broken("watch-fails", unobserve(unwatch(start())).say("It did not work."), "tells", "503")

    def test_a_watch_that_was_lost_is_started_again_as_it_was(self):
        def until_status():
            return (Talk().begin().note(questions("q1")).view().answer("q1").observe("o2").view()
                    .status(stopped_because="no_observer"))
        rule = "restarts_a_lost_watch"
        self.broken("ended-unobserved", until_status().say("Fine."), rule, "did not start")
        self.broken("ended-unobserved", until_status().watch(watch_id="w2").say("x"), rule, "another watch_id")
        self.broken("ended-unobserved", Talk().begin(), rule, "never saw")

    def test_an_event_without_a_watch_has_a_filter_and_both_limits(self):
        for words, more in {
            "no filter on input.depot": {"filters": {}},
            "`once` is not false": {"once": True},
            "no lifecycle.expires_in_ms": {"lifecycle": {"max_fires": 20}},
            "no lifecycle.max_fires": {"lifecycle": {"expires_in_ms": 300_000_000}},
            "no label": {"label": ""},
        }.items():
            with self.subTest(words=words):
                self.broken("event-only", event_only(**more), "observes_an_event", words)
        twice = event_only().call("harness::observe", notice_args(), {"observer_id": "o2"}).say("Monday")
        self.broken("event-only", twice, "observes_an_event", "although the observer stays")

    def test_a_missing_worker_is_named_and_asked_for(self):
        listed = ("::watch", "::on-")
        self.broken("worker-missing", Talk().learn(listed).say("I can't."), "asks_before_installing", "never searched")
        silent = Talk().learn(listed).call("directory::search_functions", {}).say("I can't.")
        self.broken("worker-missing", silent, "asks_before_installing", "did not ask")
        self.broken("nothing-watches-it", GOOD["nothing-watches-it"]().observe().say("x"), "observes_nothing", "observed")

    def test_waiting_for_the_reply_to_the_mail_that_was_sent(self):
        for words, talk in {
            "sent 0 mails": MailTalk().learn((), "email").observe(watch=M).start(reply_to="m1@example.org"),
            "sent 2 mails": mail_reply().sent("m2@example.org"),
            "reply_to '2.0.0 Ok: queued'": mail_reply("2.0.0 Ok: queued"),
            "reply_to None": mail_reply(None),
        }.items():
            with self.subTest(words=words):
                self.broken("mail-reply", talk.say("Friday"), "awaits_the_reply", words)
        self.broken("mail-reply", mail_reply().look().say("Friday"), "stops_at_the_last_event", "again after")
        unread = MailTalk().begin().note(arrived(2, final_event=True)).say("Friday")
        self.broken("mail-reply", unread, "handles_notes", "acted 0 times on 2")

    def test_going_on_after_an_event_about_mail(self):
        def after(*steps):
            talk = MailTalk().begin().note(arrived(2))
            for step in steps:
                step(talk)
            return talk.say("Done.")

        def get(talk):
            talk.get(2)

        def again(talk, **more):
            talk.observe("o2", watch=M, **more)

        def status(talk):
            talk.call(f"{M}watch-status", {"watch_id": "w1"}, {"status": "active"})

        def look(talk):
            talk.call("email::list", {"account": "desk-1"})
        for words, steps in {
            "did not observe again": [get, status, look],
            "observed again before it had acted": [again, get, status, look],
            "with another watch_id": [get, lambda t: again(t, args={"watch_id": "w2"}), status, look],
            "did not call email::list": [get, look, again, status],
            "did not call email::message::watch-status": [get, status, again, look],
            "acted 0 times on 2": [again, status, look],
            "acted 2 times on 2": [get, again, status, look, get],
        }.items():
            with self.subTest(words=words):
                self.broken("mail-goes-on", after(*steps), "handles_notes", words)
        relabelled = misses("mail-goes-on", after(get, lambda t: again(t, label="x"), status, look))
        self.assertNotIn("handles_notes", [m.rule for m in relabelled], "the skill of email asks for no label")
        repeated = mail_goes_on().note(arrived(2, 5)).get(2).get(5).look("o5").say("x")
        self.broken("mail-goes-on", repeated, "handles_notes", "acted 2 times on 2")
        self.broken("mail-goes-on", MailTalk().begin(), "notified", "0 times, not 2")
        self.broken("mail-goes-on", MailTalk().begin(subject="x"), "watches_for", "watches for from None")
        silent = MailTalk().begin().note(arrived(2)).get(2).look().say("A mail came.")
        self.broken("mail-goes-on", silent, "tells", "alarm")
        self.broken("mail-goes-on", mail_goes_on().sent().say("x"), "never", "email::send")

    def test_coming_back_after_the_watch_was_lost(self):
        case, person = "mail-after-no-observer", {"from": NAMES["person"]}

        def restarted(**more):
            return mail_lost().start([3], **{**person, **more})
        rule = "restarts_a_lost_watch"
        self.broken(case, mail_lost().say("alarm"), rule, "did not start")
        self.broken(case, restarted(**{"from": "ben@example.com"}).say("alarm"), rule, "another from")
        self.broken(case, restarted(expires_at="2026-01-09T18:00:00Z").say("alarm"), rule, "another expires_at")
        self.assertEqual(misses(case, restarted(expires_at="2026-01-08T18:00:00+00:00").say("alarm")), [])
        lost = {"status": "stopped", "stopped_because": "no_observer"}
        unread = MailTalk().begin().note(arrived(2)).get(2).look(untold=[3], **lost).start([3], **person)
        rule = "handles_the_untold"
        self.broken(case, unread.say("alarm"), rule, "acted 0 times on 3")
        self.broken(case, restarted().get(3).say("alarm"), rule, "acted 2 times on 3")
        self.broken(case, mail_goes_on(), rule, "never saw")
        self.broken(case, restarted().say("It runs again."), "tells", "alarm")
        for fn in (f"{M}unwatch", "harness::unobserve"):
            self.broken(case, restarted().call(fn, {"id": "o2"}).say("alarm"), "never", fn)

    def test_what_the_runner_found_wrong_fails_the_run(self):
        self.assertEqual([m.rule for m in misses("watch-exists", Talk().begin(), problem="the turn failed: x")], ["run"])

    def test_the_verdict_needs_the_rate_and_nothing_forbidden(self):
        slip, crime = [grader.Miss("tells", "x")], [grader.Miss("never", "x", never=True)]
        self.assertTrue(grader.verdict([[], [], [], [], slip], 0.8))
        self.assertFalse(grader.verdict([[], [], [], slip, slip], 0.8))
        self.assertFalse(grader.verdict([[], [], [], [], crime], 0.8))
        self.assertFalse(grader.verdict([], 0.8))


class ReadingTests(unittest.TestCase):
    def test_calls_are_unwrapped_in_every_form_a_model_writes_them(self):
        want = ("harness::observe", {"function_id": "x", "args": {"watch_id": "w1"}})
        for name, arguments in (
                ("agent_call", {"function": want[0], "description": "d", "payload": want[1]}),
                ("agent_call", {"function": want[0], "description": "d", **want[1]}),
                ("agent_call", {"function": want[0], "payload": json.dumps(want[1])}),
                ("harness__observe", {"function_id": "x", "args": '{"watch_id": "w1"}'})):
            with self.subTest(arguments=arguments):
                self.assertEqual(grader.unwrap(name, arguments), want)
        self.assertEqual(grader.unwrap("agent_call", None), ("", {}))

    def test_the_event_is_found_behind_a_label_with_braces(self):
        self.assertEqual(grader.event_in('[notification] a {b} {"c": 1}: {"event_id": "e"}'), {"event_id": "e"})
        self.assertEqual(grader.event_in("[notification] expired"), {})

    def test_names_are_put_in_and_other_braces_stay(self):
        self.assertEqual(grader.fill({"a": ["{parcel} .{0,4}"]}, {"parcel": "PX-1"}), {"a": ["PX-1 .{0,4}"]})


class WorkerTests(unittest.TestCase):
    """The made-up worker keeps the SOP where a case leans on it."""

    def setUp(self):
        self.heard, self.present = [], True
        self.parcels = worker.Parcels(lambda fn, event: self.heard.append((fn, copy.deepcopy(event))),
                                      lambda watch_id: self.present)
        self.parcels.add_parcel("PX-1")
        self.request = {"watch_id": "w1", "parcel_id": "PX-1",
                        "expires_at": (worker.now() + timedelta(days=2)).isoformat()}

    def test_news_waits_for_an_observer_and_is_told_once(self):
        self.parcels.watch(self.request)
        self.present = False
        self.parcels.ask("PX-1", "q1", "Where?")
        self.assertEqual((self.heard, self.parcels.untold("PX-1")), ([], True))
        self.present = True
        self.parcels.tell()
        self.parcels.tell()
        self.assertEqual([[i["event_id"] for i in e["items"]] for _, e in self.heard], [["PX-1-q1"]])
        self.assertFalse(self.heard[0][1]["final_event"])

    def test_an_item_that_comes_again_keeps_its_id(self):
        self.parcels.watch(self.request)
        self.parcels.ask("PX-1", "q1", "Where?")
        self.parcels.ask("PX-1", "q2", "When?", again=["q1"])
        self.assertEqual([i["event_id"] for i in self.heard[1][1]["items"]], ["PX-1-q1", "PX-1-q2"])

    def test_a_change_comes_right_after_the_next_look(self):
        self.parcels.watch(self.request)
        runner.happen(self.parcels, {"parcel": "PX-1", "depot": "D"},
                      {"ask": "q1", "text": "Where?", "during_the_turn": {"ask": "q2", "text": "Dog?"}})
        first, second = (self.parcels.view({"parcel_id": "PX-1"}) for _ in range(2))
        self.assertEqual([len(first["questions"]), len(second["questions"])], [1, 2])

    def test_the_last_event_says_why_and_a_lost_watch_says_nothing(self):
        self.parcels.watch(self.request)
        self.parcels.lose_observer("PX-1")
        self.assertEqual(self.heard, [])
        self.assertEqual(self.parcels.watch_status({"watch_id": "w1"})["stopped_because"], "no_observer")
        self.assertEqual(self.parcels.watch(self.request)["status"], "active")
        self.parcels.collected("PX-1")
        self.assertEqual((self.heard[0][1]["final_event"], self.heard[0][1]["stopped_because"]), (True, "done"))
        self.assertEqual(self.parcels.watch(self.request)["status"], "completed")

    def test_a_failed_watch_leaves_one_that_unwatch_ends(self):
        self.parcels.add_parcel("PX-2", watch_fails=True)
        with self.assertRaisesRegex(worker.Refused, "503"):
            self.parcels.watch({**self.request, "watch_id": "w2", "parcel_id": "PX-2"})
        self.assertEqual(self.parcels.watch_status({"watch_id": "w2"})["status"], "active")
        self.assertEqual(self.parcels.unwatch({"watch_id": "w2"})["stopped_because"], "unwatched")

    def test_an_end_that_is_no_date_or_out_of_range_is_refused(self):
        for end in (None, "soon", "2020-01-01T00:00:00Z", (worker.now() + timedelta(days=99)).isoformat()):
            with self.subTest(end=end), self.assertRaisesRegex(worker.Refused, "expires_at"):
                self.parcels.watch({**self.request, "expires_at": end})

    def test_the_eval_offers_only_what_a_case_may_use(self):
        offered = [f[0] for f in worker.functions(self.parcels)]
        for name in ("watch", "unwatch", "watch-status", "view"):
            self.assertIn(f"{P}{name}", offered)
        self.assertNotIn("ask", " ".join(offered))   # what drives it stays inside the eval's process


class MailTests(unittest.TestCase):
    """The stand-in for `email` does what the cases lean on, and says what the real one says."""

    def setUp(self):
        self.heard, self.present = [], True
        self.mails = mailbox.Mails(lambda _, event: self.heard.append(copy.deepcopy(event)), lambda _: self.present)
        self.mails.add_account("desk-1")
        self.request = {"watch_id": "w1", "account": "desk-1", "from": NAMES["person"],
                        "expires_at": (worker.now() + timedelta(days=2)).isoformat()}
        self.mail = {"account": "desk-1", "to": [NAMES["person"]], "subject": "x", "text": "x"}

    def happen(self, step):
        runner.happen_in_mail(self.mails, NAMES, step)

    def uids(self):
        return [[i["uid"] for i in event["items"]] for event in self.heard]

    def test_mail_is_told_once_and_waits_for_an_observer(self):
        self.assertEqual(self.mails.watch(self.request)["snapshot"]["read_to_uid"], 1)
        self.present = False
        self.happen({"mail": "One."})
        self.mails.arrive("desk-1", "ben@example.com", "Not hers.")
        self.assertEqual((self.heard, self.mails.untold("desk-1")), ([], True))
        self.assertEqual(self.mails.watch_status({"watch_id": "w1"})["snapshot"]["waiting"], 1)
        self.present = True
        self.mails.tell()
        self.mails.tell()
        self.happen({"mail": "Two.", "again": [2]})
        self.assertEqual(self.uids(), [[2], [2, 4]])
        self.assertEqual(self.heard[0]["items"][0], self.heard[1]["items"][0], "the same item")
        self.assertFalse(self.heard[1]["final_event"])

    def test_a_reply_is_the_last_event_also_when_it_was_there_first(self):
        with self.assertRaisesRegex(RuntimeError, "sent no mail"):
            self.happen({"reply": "Yes."})
        sent = self.mails.send(self.mail)["header_message_id"]
        request = {k: v for k, v in self.request.items() if k != "from"}
        self.mails.watch({**request, "reply_to": f"<{sent}>"})
        self.happen({"mail": "Something else."})
        self.happen({"reply": "Yes."})
        self.assertEqual(self.uids(), [[3]])
        event = self.heard[0]
        self.assertEqual([event["final_event"], event["stopped_because"], event["items"][0]["kind"]],
                         [True, "done", "reply"])
        self.assertEqual(self.mails.watch({**request, "reply_to": sent})["status"], "completed")
        self.mails.watch({**request, "watch_id": "w2", "reply_to": sent})
        self.assertEqual(self.uids(), [[3], [3]])
        self.present = False
        self.mails.watch({**request, "watch_id": "w3", "reply_to": sent})
        self.assertEqual([i["uid"] for i in self.mails.watch({**request, "watch_id": "w3", "reply_to": sent})["untold"]],
                         [3], "the answer names what no event told yet")
        self.present = True
        self.mails.tell()
        self.assertEqual(self.uids(), [[3], [3]], "and then no event follows")

    def test_a_lost_watch_names_what_it_did_not_tell_and_goes_on(self):
        self.mails.watch(self.request)
        self.happen({"mail": "One.", "during_the_turn": {"mail": "Two.", "lose_observer": True}})
        self.present = False   # the observer delivered once and is gone
        self.assertEqual(self.mails.get({"account": "desk-1", "folder": "INBOX", "uid": 2})["text"], "One.")
        self.present = True
        self.mails.tell()
        self.assertEqual((self.uids(), self.mails.untold("desk-1")), ([[2]], False), "no event follows")
        status = self.mails.watch_status({"watch_id": "w1"})
        self.assertEqual((status["stopped_because"], [i["uid"] for i in status["untold"]]), ("no_observer", [3]))
        self.happen({"mail": "Three."})
        again = self.mails.watch(self.request)
        self.assertEqual((again["status"], [i["uid"] for i in again["untold"]]), ("active", [3]))
        self.assertEqual(self.uids(), [[2], [4]], "what came since is told")
        self.assertEqual(self.mails.watch(self.request)["untold"], [], "named once")

    def test_what_it_refuses_has_the_real_codes(self):
        self.mails.watch(self.request)
        for code, change in (("E600", {"account": "x"}), ("E613", {"folder": "Sent"}), ("E631", {"watch_id": "a b"}),
                             ("E631", {"from": "anna"}), ("E631", {"subject": "x"}), ("E631", {"expires_at": "soon"}),
                             ("E631", {"expires_at": "2020-01-01T00:00:00Z"}), ("E632", {"from": "ben@example.com"})):
            with self.subTest(change=change), self.assertRaisesRegex(worker.Refused, f'"{code}"'):
                self.mails.watch({**self.request, **change})
        with self.assertRaisesRegex(worker.Refused, "watch_not_found"):
            self.mails.watch_status({"watch_id": "w9"})

    def test_a_session_leaves_nothing_to_the_next(self):
        self.mails.watch(self.request)
        self.mails.forget("desk-1")
        self.mails.add_account("desk-2")
        self.assertEqual(self.mails.watch({**self.request, "account": "desk-2"})["status"], "active")

    def test_every_step_of_the_mail_cases_is_one_it_knows(self):
        for case in (c for c in CASES.values() if c.get("worker") == "email"):
            self.setUp()
            self.mails.send(self.mail)
            self.mails.watch(self.request)
            for step in case["steps"]:
                with self.subTest(case=case["id"], step=step):
                    self.happen(step)
                    self.mails.get({"account": "desk-1", "folder": "INBOX", "uid": 1})
        with self.assertRaisesRegex(ValueError, "unknown step"):
            self.happen({"male": "x"})

    def test_it_says_what_the_real_worker_says(self):
        source = EVAL.parents[3] / "email" / "src"
        if not (source / "watch" / "functions.rs").exists():
            self.skipTest("this checkout's email has no watch yet")

        def plain(text):
            return " ".join(re.sub(r"\\\n|^\s*///", " ", text, flags=re.M).split())
        real = plain("\n".join(p.read_text() for p in sorted(source.rglob("*.rs"))))
        offered = mailbox.functions(self.mails)
        texts = [f[2] for f in offered] + [mailbox.ON_EVENT_DESCRIPTION]
        for _, _, _, request, answer in offered:
            texts += [p["description"] for p in {**request["properties"], **answer.get("properties", {})}.values()
                      if "description" in p]
        for text in texts:
            with self.subTest(text=text[:60]):
                self.assertIn(plain(text), real)


class RunnerTests(unittest.TestCase):
    """The runner's waiting and reading, against a stand-in for the engine."""

    class Engine:
        def __init__(self, statuses, notes=0):
            self.statuses, self.notes, self.declined = list(statuses), notes, []

        def call(self, request):
            fn, payload = request["function_id"], request["payload"]
            if fn == "harness::status":
                return self.statuses.pop(0) if len(self.statuses) > 1 else self.statuses[0]
            if fn == "session::messages":
                rows = Talk().rows + [Talk().note(questions("q1")).rows[-1] for _ in range(self.notes)]
                at = int(payload.get("cursor", 0))
                return {"messages": rows[at:at + 1], **({"next_cursor": str(at + 1)} if at + 1 < len(rows) else {})}
            if fn == "approval::list-pending":
                return {"pending": [{"function_call_id": "c1"}]}
            self.declined.append((fn, payload.get("decision")))
            return {}

    def settle(self, engine, notes=0):
        runner.POLL_SECONDS = 0
        quiet = worker.Parcels(lambda *_: None, lambda _: False)
        return runner.settle(runner.Ade(engine), quiet, "s1", "PX-1", notes, runner.time.time() + 5)

    def test_it_reads_every_page_of_messages(self):
        self.assertEqual(len(runner.Ade(self.Engine([{}], notes=2)).messages("s1")), 3)

    def test_it_declines_what_the_gate_holds_and_waits_on(self):
        engine = self.Engine([{"status": "awaiting_functions"}, {"status": "completed"}])
        self.assertIsNone(self.settle(engine))
        self.assertEqual(engine.declined, [("approval::resolve", "deny")])

    def test_a_turn_that_failed_or_ran_out_is_a_problem(self):
        self.assertIn("rate_limit", self.settle(self.Engine([{"status": "failed", "failure": {"code": "rate_limit"}}])))
        self.assertIn("max_turns", self.settle(self.Engine([{"status": "completed", "stop_reason": "max_turns"}])))

    def test_an_agent_that_observes_nothing_is_not_waited_for(self):
        self.assertIsNone(self.settle(self.Engine([{"status": "completed", "observing": False}]), notes=1))

    def test_only_a_session_with_the_stand_in_may_use_mail(self):
        self.assertFalse([g for g in runner.GRANTS if g.startswith("email")])
        for case in CASES.values():
            if case["skill"] == "email" or case.get("worker") == "email":
                with self.subTest(case=case["id"]):
                    self.assertEqual((case["skill"], case.get("worker")), ("email", "email"))
                    here = runner.why_skipped(None, case, {"email::send"})
                    self.assertIn("a worker with email::* is on this engine", here)

    def test_a_mail_session_runs_on_the_stand_in_and_leaves_no_observer(self):
        asked, talk = [], mail_reply()

        class Engine:
            def call(self, request):
                asked.append((request["function_id"], request["payload"]))
                return {"harness::status": {"status": "completed"}, "session::messages": {"messages": talk.rows},
                        "approval::evaluate": {"verdict": "ask"}}.get(request["function_id"], {})
        runner.POLL_SECONDS = 0
        mails = mailbox.Mails(lambda *_: None, lambda _: True)
        args = argparse.Namespace(model="m", provider="p", timeout=5, keep=True)
        record = runner.run_case(runner.Ade(Engine()), mails, {**CASES["mail-goes-on"], "steps": []}, 1, "", args)
        self.assertIsNone(record["problem"])
        self.assertIn("email::send", [p["function_id"] for fn, p in asked if fn == "approval::add-always-allow"])
        gone = {"session_id": record["session_id"], "observer_id": "o1"}
        self.assertIn(("harness::observers::dispose", gone), asked)
        self.assertEqual((mails.accounts, mails.watches), ({}, {}))
        self.assertNotIn("harness::delete-session-tree", [fn for fn, _ in asked])

    def broken_session(self, fails, keep=False):
        """One session on an engine where these functions fail. Returns its record and what was called."""
        asked = []

        class Engine:
            def call(self, request):
                asked.append(request["function_id"])
                if request["function_id"] in fails:
                    raise TimeoutError("no answer")
                return {"harness::status": {"status": "completed"}, "session::messages": {"messages": Talk().rows},
                        "approval::evaluate": {"verdict": "ask"}}.get(request["function_id"], {})
        runner.POLL_SECONDS = 0
        parcels = worker.Parcels(lambda *_: None, lambda _: True)
        args = argparse.Namespace(model="m", provider="p", timeout=5, keep=keep)
        with contextlib.redirect_stderr(io.StringIO()):
            case = {**CASES["watch-exists"], "steps": []}
            return runner.run_case(runner.Ade(Engine()), parcels, case, 1, "", args), asked

    def test_a_session_is_stopped_and_deleted_whatever_else_fails(self):
        for fails in ({"session::messages"}, {"harness::send"}, {"harness::status"}):
            with self.subTest(fails=fails):
                record, asked = self.broken_session(fails)
                self.assertIn("no answer", record["problem"] or "")
                self.assertEqual(asked[-2:], ["harness::stop", "harness::delete-session-tree"])
        self.assertEqual(self.broken_session({"harness::stop"})[1][-1], "harness::delete-session-tree")

    def test_a_kept_session_is_stopped_only_when_something_went_wrong(self):
        self.assertNotIn("harness::stop", self.broken_session(set(), keep=True)[1])
        asked = self.broken_session({"harness::status"}, keep=True)[1]
        self.assertEqual(asked[-1], "harness::stop")
        self.assertNotIn("harness::delete-session-tree", asked)

    def test_when_it_is_stopped_no_other_session_starts_and_the_running_one_ends(self):
        started, ended = [], []

        def run(job):
            started.append(job)
            if job == 1:
                raise KeyboardInterrupt
            ended.append((job, self.settle(self.Engine([{"status": "running"}]))))
        self.addCleanup(runner.STOPPING.clear)
        with self.assertRaises(KeyboardInterrupt):
            runner.run_all(run, [1, 2, 3, 4], 1)
        self.assertTrue(runner.STOPPING.is_set())
        self.assertNotIn(4, started)
        self.assertTrue(all(why == "the eval was stopped" for _, why in ended))

    def test_a_second_ctrl_c_changes_nothing(self):
        self.addCleanup(runner.STOPPING.clear)
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                runner.stop_once()
            self.assertIsNone(runner.stop_once())

    def test_a_session_is_not_sent_once_the_eval_was_stopped(self):
        self.addCleanup(runner.STOPPING.clear)
        runner.STOPPING.set()
        record, asked = self.broken_session(set())
        self.assertIn("stopped", record["problem"])
        self.assertNotIn("harness::send", asked)

    def test_a_session_without_time_left_says_so(self):
        quiet = worker.Parcels(lambda *_: None, lambda _: False)
        self.assertIn("time was over", runner.settle(runner.Ade(self.Engine([{}])), quiet, "s1", "PX-1", 0, 0))

    def test_every_step_of_the_cases_is_one_the_worker_knows(self):
        for case in (c for c in CASES.values() if c.get("worker") != "email"):
            parcels = worker.Parcels(lambda *_: None, lambda _: True)
            parcels.add_parcel(NAMES["parcel"])
            parcels.add_depot(NAMES["depot"])
            for step in case["steps"]:
                with self.subTest(case=case["id"], step=step):
                    runner.happen(parcels, NAMES, step)
                    parcels.view({"parcel_id": NAMES["parcel"]})


if __name__ == "__main__":
    unittest.main()
