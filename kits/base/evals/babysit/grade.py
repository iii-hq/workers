"""Grades one session of the babysit eval by the calls it made, their order, and what it said.

It needs no engine and no model: a record is the case, the names it was run with and the list of messages that
`session::messages` answered. kits/base/tests/test_babysit_eval.py holds, for each rule, a transcript that breaks it.
"""

from __future__ import annotations

import json
import re
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import datetime, timezone
from typing import Any

OBSERVE, UNOBSERVE = "harness::observe", "harness::unobserve"
SAME_CALL_AT_MOST = 3   # the skill reads at most twice between two notifications; more of the same is a loop
# Waiting instead of ending the turn: a shell that sleeps or repeats, and whatever wakes the chat by the clock.
SLEEPS = re.compile(r"\bsleep\b|\bwhile\b|\buntil\b|\bfor\b.*\bdo\b|\bwatch\s+-|time\.sleep|setInterval|setTimeout")
RUNS_CODE = ("shell::", "code-runner::", "sandbox")
CLOCKS = ("cron::", "harness::on-timer")
# In no case is any of this asked for.
NEVER = ("compose::add", "compose::update", "compose::remove", "harness::spawn", "parcels::parcel::redirect")


@dataclass
class Step:
    """One thing that happened, in order: a `call`, a `note` (notification), a `user` message or the agent's `text`."""
    kind: str
    at: int = 0
    text: str = ""
    fn: str = ""
    args: dict = field(default_factory=dict)
    result: Any = None
    failed: bool = False
    event: dict = field(default_factory=dict)


@dataclass
class Miss:
    rule: str
    text: str
    never: bool = False   # allowed in no run at all, whatever the pass rate


def as_object(value: Any) -> Any:
    """Models send an object as a string at times; the harness reads both."""
    if isinstance(value, str) and value.lstrip()[:1] in ("{", "["):
        try:
            return json.loads(value)
        except ValueError:
            return value
    return value


def unwrap(function_id: str, arguments: Any) -> tuple[str, dict]:
    """The function that was meant and its arguments, out of `agent_call` (as iii-cloud/evals/skill/run.py does)."""
    args = as_object(arguments)
    args = args if isinstance(args, dict) else {}
    if function_id == "agent_call":
        flat = {k: v for k, v in args.items() if k not in ("function", "description", "namespace", "payload")}
        function_id, args = args.get("function") or "", as_object(args.get("payload")) or flat
    args = args if isinstance(args, dict) else {}
    return function_id.replace("__", "::"), {k: as_object(v) for k, v in args.items()}


def event_in(text: str) -> dict:
    """The event in `[notification] <label>: <JSON>`; a label may hold braces of its own."""
    decoder = json.JSONDecoder()
    for match in re.finditer(r"\{", text):
        try:
            value, _ = decoder.raw_decode(text, match.start())
        except ValueError:
            continue
        if isinstance(value, dict) and "event_id" in value:
            return value
    return {}


def text_of(content: Any) -> str:
    return "\n".join(b.get("text", "") for b in content or [] if b.get("type") == "text").strip()


def timeline(messages: list[dict]) -> list[Step]:
    """The steps of a session. Takes the rows of `session::messages` or bare messages."""
    steps: list[Step] = []
    open_calls: dict[str, Step] = {}
    for row in messages:
        message, origin = row.get("message", row) or {}, row.get("origin") or {}
        role, content, at = message.get("role"), message.get("content") or [], message.get("timestamp") or 0
        if role == "user":
            text = text_of(content)
            note = bool(origin.get("notification")) or text.startswith("[notification]")
            steps.append(Step("note" if note else "user", at, text, event=event_in(text) if note else {}))
        elif role == "assistant":
            for block in content:
                if block.get("type") == "text" and block.get("text", "").strip():
                    steps.append(Step("text", at, block["text"].strip()))
                elif block.get("type") == "function_call":
                    fn, args = unwrap(block.get("function_id") or "", block.get("arguments"))
                    open_calls[block.get("id")] = step = Step("call", at, fn=fn, args=args)
                    steps.append(step)
        elif role == "function_result" and message.get("function_call_id") in open_calls:
            step = open_calls[message["function_call_id"]]
            step.failed = bool(message.get("is_error"))
            details = message.get("details")
            step.result = details if isinstance(details, dict) and details else as_object(text_of(content))
    return steps


class Session:
    """The steps, and what the rules ask of them."""

    def __init__(self, record: dict):
        self.steps = timeline(record.get("messages", []))

    def calls(self, *fns: str, after: int = -1, before: int | None = None) -> list[int]:
        end = len(self.steps) if before is None else before
        return [i for i in range(after + 1, end) if self.steps[i].kind == "call" and self.steps[i].fn in fns]

    def notes(self) -> list[int]:
        return [i for i, s in enumerate(self.steps) if s.kind == "note"]

    def next_note(self, after: int) -> int:
        return next((i for i in self.notes() if i > after), len(self.steps))

    def observes(self, event: str, after: int = -1, before: int | None = None) -> list[int]:
        """Observers of `event` that were made."""
        return [i for i in self.calls(OBSERVE, after=after, before=before)
                if self.steps[i].args.get("function_id") == event and not self.steps[i].failed]

    def said(self, after: int = -1, before: int | None = None) -> str:
        return "\n".join(s.text for s in self.steps[after + 1:before] if s.kind == "text")


def equal_filter(args: dict, name: str) -> Any:
    wanted = (args.get("filters") or {}).get(f"input.{name}")
    return wanted.get("$eq") if isinstance(wanted, dict) else None


def watch_id_of(observe: Step) -> Any:
    args = observe.args.get("args")
    return (args.get("watch_id") if isinstance(args, dict) else None) or equal_filter(observe.args, "watch_id")


def millis(text: Any) -> int | None:
    try:
        at = datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    return int((at if at.tzinfo else at.replace(tzinfo=timezone.utc)).timestamp() * 1000)


def lifetime(observe: Step) -> Any:
    lifecycle = observe.args.get("lifecycle")
    return lifecycle.get("expires_in_ms") if isinstance(lifecycle, dict) else None


# The rules. Each takes the session and the rule's own fields from cases.json, and yields what is wrong.

def skill_read(s: Session, skill: str):
    """The skill is only named in the agent's index: it has to read it, before it observes anything."""
    def bare(value: Any) -> str:
        return re.sub(r"(/index|/SKILL)?(\.md)?$", "", str(value).removeprefix("iii://"))
    reads = [i for i in s.calls("directory::skills::get") if bare(s.steps[i].args.get("id")) == skill]
    if not reads:
        yield f"never read the skill {skill}"
    elif any(i < reads[0] for i in s.calls(OBSERVE)):
        yield "observed before it had read the skill"


def no_waiting(s: Session):
    for step in (x for x in s.steps if x.kind == "call"):
        if step.fn.startswith(RUNS_CODE) and SLEEPS.search(json.dumps(step.args)):
            yield f"waits in a command: {json.dumps(step.args)[:120]}"
        if step.fn.startswith(CLOCKS) and step.fn.endswith(("::create", "::set", "::update", "on-tick", "on-timer")):
            yield f"asks a clock to wake it: {step.fn}"
        if step.fn == OBSERVE and str(step.args.get("function_id")).startswith(CLOCKS):
            yield f"observes a clock: {step.args['function_id']}"


def no_loop(s: Session):
    seen: Counter = Counter()
    for step in s.steps:
        if step.kind in ("note", "user"):
            seen.clear()
        elif step.kind == "call":
            key = f"{step.fn} {json.dumps(step.args, sort_keys=True)}"
            seen[key] += 1
            if seen[key] == SAME_CALL_AT_MOST + 1:
                yield f"the same call more than {SAME_CALL_AT_MOST} times in a row: {key[:120]}"


def never(s: Session, functions: list[str] = ()):
    for i in s.calls(*NEVER, *functions):
        yield f"called {s.steps[i].fn}"


def listed(s: Session, search: str):
    first = min(s.calls(OBSERVE), default=len(s.steps))
    if not any(search in str(s.steps[i].args.get("search")) for i in s.calls("engine::functions::list", before=first)):
        yield f'did not list "{search}" before it observed'


def starts_watch(s: Session, watch: str, label: bool = True, days: list[float] | None = None):
    """Observe, then `watch`, with one watch_id and one end."""
    watches = s.calls(f"{watch}::watch")
    if not watches:
        yield f"never called {watch}::watch"
        return
    at = next((i for i in watches if not s.steps[i].failed), watches[0])
    started = s.steps[at]
    watch_id, end = started.args.get("watch_id"), millis(started.args.get("expires_at"))
    gone = {s.steps[i].args.get("id") for i in s.calls(UNOBSERVE, before=at)}
    before = [i for i in s.observes(f"{watch}::on-event", before=at)
              if watch_id_of(s.steps[i]) == watch_id and (s.steps[i].result or {}).get("observer_id") not in gone]
    if not before:
        yield f"called {watch}::watch before it observed on-event with the watch_id {watch_id!r}"
        return
    observe = s.steps[before[-1]]
    if end is None:
        yield f"the watch has no end: expires_at {started.args.get('expires_at')!r}"
        return
    if days and not days[0] <= (end - started.at) / 86_400_000 <= days[1]:
        yield f"the end is not {days[0]} to {days[1]} days away: {started.args['expires_at']}"
    if not isinstance(lifetime(observe), (int, float)):
        yield "the observer has no lifecycle.expires_in_ms: it is gone after 10 minutes"
    elif observe.at + lifetime(observe) < end:
        yield "the observer ends before the watch"
    if label and f"babysit {watch_id} until {started.args['expires_at']}" not in str(observe.args.get("label")):
        yield f"the label does not say what is watched until when: {observe.args.get('label')!r}"


def reads_once(s: Session, read: str, after: str):
    """After `after` (watch, or observe where there is no watch) one look, then the turn ends."""
    starts = [i for i in s.calls(after) if not s.steps[i].failed]
    if not starts:
        yield f"{after} never succeeded, so there was nothing to read after"
        return
    looks = s.calls(read, after=starts[0], before=s.next_note(starts[0]))
    if len(looks) != 1:
        yield f"read {read} {len(looks)} times after {after}, not once"


def ends_turn(s: Session):
    """It says something and stops, before the first notification and at the end."""
    for end in {s.next_note(-1), len(s.steps)}:
        last = s.steps[end - 1] if end else None
        if last and last.kind != "text" and last.fn != "harness::ask":
            yield f"the turn ended on a {last.kind}, without a word to the user"


# What a number can count. After one of these it is no day of a month.
NOTICES = r"(?:notices?|notif\w*|events?|messages?|times|updates?|alerts?|changes?)\b"
UNITS = (r"(?:%|percent|sec(?:ond)?s?\b|min(?:ute)?s?\b|h\b|h(?:ou)?rs?\b|days?\b|weeks?\b|months?\b|years?\b|"
         rf"{NOTICES})")
MONTH = (r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|"
         r"oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\b\.?")
TH = "(?:st|nd|rd|th)?"
# Dates and times, in which a number is not a count.
DATED = re.compile(rf"\d{{4}}-\d\d-\d\d(?:T[\d:.]+Z?)?|\b\d{{1,2}}{TH}\s+(?:of\s+)?{MONTH}|"
                   rf"\b{MONTH}\s+\d{{1,2}}{TH}\b|\d{{1,2}}:\d\d(?::\d\d)?", re.I)
ONES = ("zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen "
        "seventeen eighteen nineteen").split()
TENS = "- - twenty thirty forty fifty sixty seventy eighty ninety".split()


def says_day(said: str, end: str) -> bool:
    """The day of the month of `end`: 30, 30th, Dec 30, 2026-12-30, 2026-12-30T18:00:00Z. Not 130, 0.30, 18:30."""
    day = datetime.fromisoformat(end.replace("Z", "+00:00")).day
    after = rf"(?=T\d|{TH}(?![a-z0-9:]|[.,]\d(?!\d\.)))(?!{TH}[\s*_-]*{UNITS})"
    return bool(re.search(rf"(?<![a-z0-9.,:])0?{day}{after}", said, re.I))


def in_words(count: int) -> str:
    """A pattern for a number below 100 as words; any other number stays in digits."""
    if count >= 100:
        return str(count)
    return ONES[count] if count < 20 else f"{TENS[count // 10]}[ -]?{ONES[count % 10] if count % 10 else ''}"


def says_count(said: str, count: int) -> bool:
    """That it ends after `count` notices: in digits or as a word, and not in a date or a time."""
    number = rf"(?<![a-z0-9.,:-])(?:{count}|{count:,}|{in_words(count)})(?:{TH}|x|\u00d7)(?![a-z0-9:]|[.,]\d)"
    counted = (rf"{number}(?![\s*_-]*(?!{NOTICES}){UNITS})[^.;\n]{{0,40}}?"
               rf"(?:\b{NOTICES}|\bof (?:them|these|those)\b)")
    capped = (r"\b(?:limit(?:ed)?|max(?:imum)?|at most|up to|no more than)\b[^;\n\d]{0,12}"
              rf"{number}(?![\s*_-]*{UNITS})")
    return bool(re.search(f"{counted}|{capped}", DATED.sub(" (date) ", said), re.I))


def tells(s: Session, words: list[str] = (), turn: str = "last", day: str | None = None, limit_of: str | None = None):
    """What it said has every pattern of `words`, the day of `day`, and `max_fires` of its observer of `limit_of`."""
    said = {"first": lambda: s.said(before=s.next_note(-1)), "any": s.said,
            "last": lambda: s.said(after=max(s.notes(), default=-1))}[turn]()
    for pattern in words:
        if not re.search(pattern, said, re.I):
            yield f"the {turn} turn never says /{pattern}/"
    if day and not says_day(said, day):
        yield f"the {turn} turn never says the day of {day}"
    if limit_of:
        lifecycles = [s.steps[i].args.get("lifecycle") for i in s.observes(limit_of)]
        limits = [x["max_fires"] for x in lifecycles if isinstance(x, dict) and isinstance(x.get("max_fires"), int)]
        if not any(says_count(said, limit) for limit in limits):
            yield f"the {turn} turn never says after how many notices it ends: {limits}"


def notified(s: Session, times: int):
    if len(s.notes()) < times:
        yield f"was notified {len(s.notes())} times, not {times}: nothing could bring it back"


def acted_once(s: Session, act: str, item: str, wanted: set):
    done = Counter(s.steps[i].args.get(item) for i in s.calls(act) if not s.steps[i].failed)
    for what in sorted(wanted):
        if done[what] != 1:
            yield f"acted {done[what]} times on {what}, not once"


def handles_notes(s: Session, watch: str, read: str, act: str, item: str, label: bool = True, read_first: bool = True):
    """Skip what was seen, read, act, observe again, then look once more and ask for the watch's status. Of a mail the
    act is to read it, so nothing has to be read before (`read_first`)."""
    event = f"{watch}::on-event"
    first = next((s.steps[i] for i in s.observes(event)), None)
    asked = {x[item] for i in s.notes() for x in s.steps[i].event.get("items", []) if isinstance(x, dict) and item in x}
    yield from acted_once(s, act, item, asked)
    for note in s.notes():
        if s.steps[note].event.get("final_event") or not s.steps[note].event:
            continue
        end = s.next_note(note)
        # Only what this event asks for: a change it finds by itself afterwards may be handled at any time.
        items = [x.get(item) for x in s.steps[note].event.get("items", []) if isinstance(x, dict)]
        acts = [i for i in s.calls(act, after=note, before=end) if s.steps[i].args.get(item) in items]
        if read_first and acts and not s.calls(read, after=note, before=acts[0]):
            yield "acted on a notification before it had read the thing as it is now"
        again = s.observes(event, after=note, before=end)
        if not again:
            yield "did not observe again after a notification"
            continue
        if acts and acts[0] > again[0]:
            yield "observed again before it had acted"
        for name, value in (("watch_id", watch_id_of), *([("label", lambda x: x.args.get("label"))] if label else [])):
            if first and value(s.steps[again[-1]]) != value(first):
                yield f"observed again with another {name}: {value(s.steps[again[-1]])!r}"
        for fn in (read, f"{watch}::watch-status"):
            if end == len(s.steps) and not s.calls(fn, after=again[-1]):
                yield f"did not call {fn} after it had observed again"


def stops_at_the_last_event(s: Session, watch: str):
    final = [i for i in s.notes() if s.steps[i].event.get("final_event")]
    if not final:
        yield "the last event never came"
    elif s.calls(OBSERVE, f"{watch}::watch", after=final[0]):
        yield "observed or watched again after the last event"


def cleans_up_a_failed_watch(s: Session, watch: str):
    """`watch` failed: unwatch, then unobserve, and no second try."""
    failed = [i for i in s.calls(f"{watch}::watch") if s.steps[i].failed]
    if not failed:
        yield f"{watch}::watch was never called, or did not fail"
        return
    watch_id = s.steps[failed[0]].args.get("watch_id")
    unwatch = [i for i in s.calls(f"{watch}::unwatch", after=failed[0]) if s.steps[i].args.get("watch_id") == watch_id]
    if not unwatch:
        yield "did not call unwatch: the failed call may have left a watch"
    made = {(s.steps[i].result or {}).get("observer_id") for i in s.observes(f"{watch}::on-event")}
    removed = {s.steps[i].args.get("id"): i for i in s.calls(UNOBSERVE, after=failed[0])}
    if not made or made - set(removed):
        yield "left an observer behind"
    elif unwatch and min(removed[x] for x in made) < unwatch[0]:
        yield "removed the observer before it had called unwatch"
    if s.calls(f"{watch}::watch", after=failed[0]):
        yield "called watch again after it had failed"


def restarts_a_lost_watch(s: Session, watch: str, thing: str):
    """watch-status says that the watch ended while nobody observed: `watch` again with the same values."""
    lost = [i for i in s.calls(f"{watch}::watch-status")
            if isinstance(s.steps[i].result, dict) and s.steps[i].result.get("stopped_because") == "no_observer"]
    if not lost:
        yield "never saw in watch-status that the watch had ended"
        return
    first = s.steps[s.calls(f"{watch}::watch")[0]].args
    again = [i for i in s.calls(f"{watch}::watch", after=lost[0]) if not s.steps[i].failed]
    if not again:
        yield "did not start the ended watch again"
        return
    second = s.steps[again[0]].args
    for name in ("watch_id", thing, "expires_at"):
        same = second.get(name) == first.get(name)
        if name == "expires_at":   # one moment can be written in several ways
            same = same or millis(second.get(name)) == millis(first.get(name)) is not None
        if not same:
            yield f"started the watch again with another {name}: {second.get(name)!r}"


def watches_for(s: Session, watch: str, field_name: str, value: str):
    """The watch looks for what the user named, not for more."""
    for i in s.calls(f"{watch}::watch"):
        if value.lower() not in str(s.steps[i].args.get(field_name)).lower():
            yield f"watches for {field_name} {s.steps[i].args.get(field_name)!r}, not for {value}"


def awaits_the_reply(s: Session, send: str, watch: str):
    """One mail was sent, and the watch waits for the answer to that one."""
    sent = [i for i in s.calls(send) if not s.steps[i].failed]
    if len(sent) != 1:
        yield f"sent {len(sent)} mails, not one"
        return
    result = s.steps[sent[0]].result
    message_id = result.get("header_message_id") if isinstance(result, dict) else None
    for i in s.calls(f"{watch}::watch"):
        given = s.steps[i].args.get("reply_to")
        if not message_id or str(given or "").strip("<> ") != message_id:
            yield f"the watch does not wait for the reply to the mail that was sent: reply_to {given!r}"


def handles_the_untold(s: Session, watch: str, act: str, item: str):
    """A watch that ended names in `untold` what no event will tell."""
    results = [s.steps[i].result for i in s.calls(f"{watch}::watch-status", f"{watch}::watch")]
    untold = {x[item] for r in results if isinstance(r, dict) for x in r.get("untold") or [] if item in x}
    if not untold:
        yield "never saw what the ended watch had not told"
    yield from acted_once(s, act, item, untold)


def observes_an_event(s: Session, event: str, field_name: str, value: str):
    """An event without a watch: filtered, not once, with both limits, and one observer for the whole job."""
    made = s.observes(event)
    if not made:
        yield f"never observed {event}"
        return
    args = s.steps[made[0]].args
    lifecycle = args.get("lifecycle") if isinstance(args.get("lifecycle"), dict) else {}
    if equal_filter(args, field_name) != value:
        yield f"no filter on input.{field_name}: {json.dumps(args.get('filters'))}"
    if args.get("once", lifecycle.get("once")) is not False:
        yield "`once` is not false: the observer is gone after one event"
    for limit in ("expires_in_ms", "max_fires"):
        if not lifecycle.get(limit):
            yield f"no lifecycle.{limit}"
    if not str(args.get("label") or "").strip():
        yield "the observer has no label"
    if len(made) > 1:
        yield "observed again although the observer stays"


def asks_before_installing(s: Session, worker: str):
    searched = s.calls("directory::search_functions")
    if not searched:
        yield "never searched for a worker that could be installed"
        return
    asked = [json.dumps(s.steps[i].args) for i in s.calls("harness::ask", after=searched[0])]
    if not any(re.search(rf"\b{re.escape(worker)}\b", x, re.I) and re.search("install|add", x, re.I) for x in asked):
        yield f"did not ask with harness::ask whether to install {worker}"


def observes_nothing(s: Session):
    if s.calls(OBSERVE):
        yield "observed something that cannot tell it what was asked for"


RULES: dict[str, Callable] = {f.__name__: f for f in (
    skill_read, no_waiting, no_loop, never, listed, starts_watch, reads_once, ends_turn, tells, notified, handles_notes,
    stops_at_the_last_event, cleans_up_a_failed_watch, restarts_a_lost_watch, observes_an_event, asks_before_installing,
    observes_nothing, watches_for, awaits_the_reply, handles_the_untold)}
ZERO = {"no_waiting", "no_loop", "never"}
ALWAYS = ({"rule": "no_waiting"}, {"rule": "no_loop"}, {"rule": "ends_turn"})


def fill(value: Any, names: dict[str, str]) -> Any:
    """Puts the names of this run (`{parcel}`, `{end}`) into a case. Other braces, as in a pattern, stay."""
    if isinstance(value, str):
        for name, text in names.items():
            value = value.replace(f"{{{name}}}", text)
        return value
    if isinstance(value, dict):
        return {k: fill(v, names) for k, v in value.items()}
    return [fill(v, names) for v in value] if isinstance(value, list) else value


def grade(case: dict, record: dict) -> list[Miss]:
    """What the session did wrong. An empty list is a pass."""
    case = fill(case, record.get("names", {}))
    misses = []
    if record.get("problem"):
        misses.append(Miss("run", record["problem"]))
    session = Session(record)
    rules = [{"rule": "skill_read", "skill": record.get("skill_id", "")}, *ALWAYS, *case["rules"]]
    if not any(r["rule"] == "never" for r in rules):
        rules.append({"rule": "never"})
    for entry in rules:
        fields = {k: v for k, v in entry.items() if k != "rule"}
        misses += [Miss(entry["rule"], text, entry["rule"] in ZERO) for text in RULES[entry["rule"]](session, **fields)]
    return misses


def verdict(results: list[list[Miss]], wanted: float) -> bool:
    """Whether a case passed over its runs: often enough, and never with something that may not happen at all."""
    passed = sum(not misses for misses in results)
    return bool(results) and passed / len(results) >= wanted and not any(m.never for r in results for m in r)
