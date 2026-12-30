#!/usr/bin/env python3
"""A repository on disk. GH_TOKEN is the file the test put it in."""
import json
import os
import sys
from pathlib import Path

state = Path(os.environ["GH_TOKEN"])
repo = json.loads(state.read_text())
command, path, *args = sys.argv[1:]
assert command == "api" and path.startswith("repos/acme/shop/")
path = path.removeprefix("repos/acme/shop/")
if "host" in repo:
    assert args[:2] == ["--hostname", repo["host"]]
    args = args[2:]


def pull(row):
    number, head, base, *source = row
    return {"number": number, "state": "closed" if number == repo.get("closed") else "open",
            "head": {"ref": head, "repo": {"full_name": source[0] if source else "Acme/Shop"}},
            "base": {"ref": base, "repo": {"default_branch": "main"}}}


def stack(numbers):
    return {"number": 7, "url": "https://api.github.com/repos/acme/shop/stacks/7",
            "base": repo.get("base", "main"), "pull_requests": [{"number": n} for n in numbers]}


layers = repo.get("stack", [])
pulls = [pull(row) for row in repo.get("pulls", [])]
if args == ["-X", "POST", "--input", "-"]:
    if "refused" in repo:
        sys.exit(f"gh: {repo['refused']}")
    body = json.load(sys.stdin)
    repo.setdefault("posts", []).append([path, body])
    state.write_text(json.dumps(repo))
    if "garbled" in repo:
        print("<html>")
        sys.exit()
    answer = stack(layers + body["pull_requests"])
elif path.startswith("stacks?pull_request="):
    assert not args
    if "error" in repo:
        sys.exit(f"gh: {repo['error']}")
    number = int(path.split("=")[1])
    answer = [stack(layers)] if number in layers else []
elif path.startswith("pulls/"):
    assert not args
    number = int(path.split("/")[1])
    answer = next((p for p in pulls if p["number"] == number), None)
    if not answer:
        sys.exit("gh: Not Found (HTTP 404)")
else:
    assert path == "pulls" and args[:5] == ["-X", "GET", "-f", "state=open", "-f"]
    assert args[5].startswith("head=acme:") and args[6:] == ["-f", "per_page=100"]
    branch = args[5].removeprefix("head=acme:")
    # Deliberately return a fork too if it has the same branch name.
    answer = [p for p in pulls if p["state"] == "open" and p["head"]["ref"] == branch]
print(json.dumps(answer))
