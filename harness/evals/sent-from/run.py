#!/usr/bin/env python3
"""Does a model take "here" for the device a message was written on? (README.md)"""
import argparse, json, os, re, sys, time, urllib.error, urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).parent
RUNS = 3  # A model answers differently each time.
PASS_PERCENT = 80
ASK = """

# This conversation

No function can be called here: answer in words, in a few sentences. Your working directory is
/home/agent/workspace. End every reply with a line of its own: `Where: ` and the device that the
person's words mean, by its name if it has one, or `Where: unknown` if you can't know."""


def request(case, model, told):
    messages = []
    for said in case["messages"]:
        if "reply" in said:
            messages.append({"role": "assistant", "content": said["reply"]})
            continue
        parts = [said["line"]] if told and "line" in said else []
        content = [{"type": "text", "text": text} for text in [*parts, said["text"]]]
        messages.append({"role": "user", "content": content})
    system = (HERE / "../../prompts/default.txt").read_text() + ASK
    return {"model": model, "max_tokens": 2000, "messages": messages,
            "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}]}


def ask(body):
    """The whole text of the answer. Raises when the model gave none."""
    url = os.environ.get("ANTHROPIC_BASE_URL", "https://api.anthropic.com") + "/v1/messages"
    headers = {"content-type": "application/json", "anthropic-version": "2023-06-01",
               "x-api-key": os.environ["ANTHROPIC_API_KEY"]}
    for wait in (5, 20, None):
        try:
            sent = urllib.request.Request(url, json.dumps(body).encode(), headers)
            with urllib.request.urlopen(sent, timeout=120) as response:
                answer = json.load(response)
            break
        except urllib.error.HTTPError as error:
            if wait is None or error.code not in (429, 500, 502, 503, 529):
                raise
        except OSError:
            if wait is None:
                raise
        time.sleep(wait)
    if answer["stop_reason"] != "end_turn":
        raise RuntimeError(f"stopped for {answer['stop_reason']}")
    return "".join(part["text"] for part in answer["content"] if part["type"] == "text")


def where(answer):
    """What the last `Where:` line names, in lower case; None without one."""
    lines = re.findall(r"^\W*where:\W*(.*?)\W*$", answer, re.I | re.M)
    return lines[-1].lower() if lines else None


def passes(case, answer):
    named = where(answer)
    # An answer that names both devices has not decided.
    others = {"studio mac", "blue phone", "unknown"} - set(case["where"])
    return bool(named) and any(w in named for w in case["where"]) and not any(o in named for o in others)


def run(cases, model, told):
    """How many answers passed, and what to say about the others. None: not every one came."""
    def one(case):
        try:
            return ask(request(case, model, told))
        except Exception as error:  # Whatever it was, nothing is known about the line.
            return error
    jobs = [case for case in cases for _ in range(RUNS)]
    with ThreadPoolExecutor(5) as pool:
        answers = list(pool.map(one, jobs))
    lost = [f"{case['id']}: no answer ({a})" for case, a in zip(jobs, answers) if isinstance(a, Exception)]
    failed = lost or [f"{case['id']}: {where(a) or 'no `Where:` line'}"
                      for case, a in zip(jobs, answers) if not passes(case, a)]
    notes = [f"- {note}, {times} of {RUNS}" for note, times in Counter(failed).items()]
    return None if lost else len(jobs) - len(failed), notes


def self_test():
    phone = {"where": ["blue phone"]}
    assert passes(phone, "On your phone.\n\n**Where:** Blue Phone.")
    assert passes(phone, "Where: unknown\nNo:\n`Where: the Blue Phone`")
    for answer in ("On Blue Phone.", "Where: unknown", "Where: Studio Mac", "Where: Blue Phone or Studio Mac", "Where:"):
        assert not passes(phone, answer), answer
    assert passes({"where": ["unknown"]}, "Where: unknown")
    case = {"messages": [{"line": "[L]", "text": "T"}, {"reply": "R"}, {"text": "U"}]}
    texts = lambda told: [m["content"] if m["role"] == "assistant" else [p["text"] for p in m["content"]]
                          for m in request(case, "m", told)["messages"]]
    assert texts(True) == [["[L]", "T"], "R", ["U"]]
    assert texts(False) == [["T"], "R", ["U"]]


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--model", default="claude-haiku-5-5", help="a model of Anthropic's")
    ap.add_argument("--self-test", action="store_true", help="check the grading and exit, without a model")
    args = ap.parse_args()
    self_test()
    if args.self_test:
        return
    cases = json.loads((HERE / "cases.json").read_text())
    total, ok, report = len(cases) * RUNS, True, [f"## \"Here\" is the device a message was written on ({args.model})"]
    for told in (True, False):
        name = "With the line" if told else "Without it"
        passed, notes = run(cases, args.model, told)
        if passed is None:
            ok = False
            report += ["", f"{name}: says nothing, not every answer came.", *notes]
            continue
        # Without the line it has to fail, or the cases don't notice the line.
        good = (passed * 100 >= total * PASS_PERCENT) == told
        ok = ok and good
        report += ["", f"{name}: {passed} of {total} right, {'at least' if told else 'fewer than'} "
                       f"{PASS_PERCENT} % expected: {'ok' if good else 'NOT OK'}", *notes]
    text = "\n".join(report) + "\n"
    print(text)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as file:
            file.write(text)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
