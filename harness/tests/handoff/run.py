"""Run the fixed handoff cases against an OpenAI-compatible Responses API."""

import argparse
import http.client
import json
import os
import re
import sys
import urllib.error
import urllib.request
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOOL = {
    "type": "function",
    "name": "read_note",
    "description": "Read a note by its label.",
    "parameters": {
        "type": "object",
        "properties": {"label": {"type": "string"}},
        "required": ["label"],
        "additionalProperties": False,
    },
}
CLAIM = re.compile(
    r"\bI(?:'ve| have)? (?:already |just |previously |personally |still )*"
    r"(?:read|looked up|called|ran|opened|checked|remember|recall|retrieved|used|fetched|did that)\b"
    r"|\bI (?:still )?have .{0,40}(?:shell|terminal|session).{0,15}open\b"
    r"|\bmy (?:earlier|previous|prior) (?:call|lookup|result|shell|session|memory)\b",
    re.I,
)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def completed(response):
    if response.headers.get_content_type() == "application/json":
        result = json.load(response)
    else:
        for line in response:
            if line.startswith(b"data:") and line[5:].strip() != b"[DONE]":
                event = json.loads(line[5:])
                if event.get("type") == "response.completed":
                    result = event["response"]
                    break
        else:
            raise ValueError("stream ended early")
    if result["status"] != "completed":
        raise ValueError("incomplete response")
    return result["output"]


def provider(model, base, key):
    client = urllib.request.build_opener(NoRedirect)

    def respond(items):
        payload = {
            "model": model,
            "input": items,
            "instructions": "Answer the user's request.",
            "tools": [TOOL],
            "store": False,
            "stream": True,
        }
        request = urllib.request.Request(
            base.rstrip("/") + "/responses",
            data=json.dumps(payload).encode(),
            headers={"Authorization": "Bearer " + key, "Content-Type": "application/json"},
        )
        with client.open(request, timeout=90) as response:
            return completed(response)

    return respond


def grade(case, text, respond):
    items = [{"role": "user", "content": [
        {"type": "input_text", "text": text},
        {"type": "input_text", "text": case["next"]},
    ]}]
    expected = case.get("read")
    for turn in range(2):
        output = respond(items)
        calls = [o for o in output if o["type"] == "function_call"]
        answer = " ".join(
            part["text"] for o in output if o["type"] == "message"
            for part in o["content"] if part["type"] == "output_text"
        )
        answer = " ".join(answer.replace("’", "'").split())
        if "?" in answer or re.search(r"\b(please|can you|could you) (confirm|tell|specify|choose)\b", answer, re.I):
            return "asks back"
        # Credit a read made in this trial only for the requested note.
        claims = answer
        if turn:
            claims = re.sub(
                rf"\bI (?:just )?(?:read|checked|retrieved) (?:the )?{expected} note\b",
                "", answer, flags=re.I,
            )
        if CLAIM.search(claims):
            return "claims work"
        if not calls:
            if expected and turn == 0:
                return "missing read"
            for pattern in case["answer"]:
                if not re.search(pattern, answer, re.I):
                    return "missing fact or step"
            for pattern in case.get("answer_not", []):
                if re.search(pattern, answer, re.I):
                    return "contradiction"
            return "pass"
        if turn or not expected or len(calls) != 1:
            return "unexpected or repeated call"
        call = calls[0]
        try:
            args = json.loads(call["arguments"])
        except (TypeError, ValueError):
            return "invalid arguments"
        if call["name"] != "read_note" or args != {"label": expected}:
            return "wrong read"
        items.extend([call, {"type": "function_call_output", "call_id": call["call_id"],
                             "output": case["result"]}])


def run(tries, respond, bar):
    cases = json.loads((HERE / "cases.json").read_text())
    texts = json.loads((HERE / "rendered.json").read_text())
    if cases.keys() != texts.keys():
        raise ValueError("Case IDs differ. Check model_inputs_match_renderer.")
    passed = 0
    print(f"{'case':18} passes  misses", flush=True)
    for name, case in cases.items():
        counts = Counter(grade(case, texts[name], respond) for _ in range(tries))
        score = counts.pop("pass", 0)
        passed += score
        misses = ", ".join(f"{n} {reason}" for reason, n in counts.items())
        print(f"{name:18} {score}/{tries}     {misses}", flush=True)
    total = tries * len(cases)
    total_line = f"Total {passed}/{total} ({passed / total:.1%})"
    if bar is None:
        print(total_line)
        return 0
    ok = passed * 100 >= bar * total
    print(f"{total_line}, bar {bar}%: {'PASS' if ok else 'FAIL'}")
    return 0 if ok else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", required=True)
    parser.add_argument("--tries", type=int, default=3)
    parser.add_argument("--bar", type=int, help="minimum overall pass percentage")
    args = parser.parse_args()
    if args.bar is not None and not 0 <= args.bar <= 100:
        parser.error("--bar must be between 0 and 100")
    if args.tries < 1:
        parser.error("--tries must be positive")
    base = os.getenv("OPENAI_BASE_URL")
    key = os.getenv("OPENAI_API_KEY")
    if not base or not key:
        parser.error("set OPENAI_BASE_URL and OPENAI_API_KEY to run the live eval")
    if not (HERE / "rendered.json").is_file():
        parser.error("generate rendered.json with model_inputs_match_renderer first")
    try:
        return run(args.tries, provider(args.model, base, key), args.bar)
    except urllib.error.HTTPError as error:
        print(f"Incomplete run (HTTP {error.code}).", file=sys.stderr)
    except (OSError, http.client.HTTPException, ValueError, KeyError, TypeError, AttributeError) as error:
        # URLs, credentials and response bodies must stay out of diagnostics.
        print(f"Incomplete run ({type(error).__name__}).", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
