#!/usr/bin/env python3
"""Every server there is, behind one socket on this machine.

gh sends all it asks, whatever the host, to the socket that `http_unix_socket`
of its configuration names. So the real gh runs to the end of a command here,
what it would send to any host is seen, and nothing leaves the machine.

Each server answers like a GitHub that has whatever it is asked for: a GraphQL
query gets a value for each field it names, made from the field's name, and
all that has a name is called x. A gh that stops at its first request says
nothing about its second.

usage: every-server.py <directory>, which gets the socket and `asked`, one
line of JSON for each request, written before it is answered.
"""
import io
import json
import os
import re
import sys
import zipfile
from http.server import BaseHTTPRequestHandler
from socketserver import ThreadingUnixStreamServer

AT = "2026-01-02T03:04:05Z"
SHA = "0123456789abcdef0123456789abcdef01234567"
# An HTML report with a picture in it.
PAGE = "<img src='data:image/png;base64,iVBORw0KGgo='>"
GIST = "aa5a315d61ae9438b18d"
# By its number: a closed one can be opened again, and only a merged one
# reverted.
STATES = {2: "CLOSED", 3: "MERGED"}
DRAFT = 4
VALUES = {
    "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "viewerPermission": "ADMIN",
    "conclusion": "SUCCESS", "status": "COMPLETED", "hasIssuesEnabled": True,
    "oid": SHA, "headRefOid": SHA, "baseRefOid": SHA, "number": 1, "databaseId": 1, "line": 1, "originalLine": 1, "additions": 1, "deletions": 1,
    "changedFiles": 1, "size": 1, "diskUsage": 1, "url": "https://ghe.example/x/pull/1", "viewerDidAuthor": True,
}
LISTS = {"nodes", "edges", "fields", "enumValues", "inputFields", "issueTemplates",
         "pullRequestTemplates", "reactionGroups"}


def scalar(name):
    if name in VALUES:
        return VALUES[name]
    if name.endswith("Count"):
        return 1
    if name.endswith("At") or name == "dueOn":
        return AT
    if name.endswith("Allowed") or name.startswith("viewerCan"):
        return True
    return False if re.match("(is|has|includes|viewerDid)[A-Z]", name) else "x"


class Query:
    """GraphQL as gh writes it, read just far enough to answer it."""

    def __init__(self, text, variables):
        self.words = re.findall(r'\.\.\.|"[^"]*"|\w+|[^\s,\w]', text)
        number = variables.get("number") or variables.get("pr_number")
        self.state = STATES.get(number, "OPEN")
        self.draft = number == DRAFT
        self.fragments, asked = {}, []
        while self.words:
            word = self.words.pop(0)
            if word == "fragment":
                name, _, on = self.words.pop(0), self.words.pop(0), self.words.pop(0)
                self.words.pop(0)
                self.fragments[name] = on, self.selection()
            elif word == "(":
                self.arguments()
            elif word == "{":
                asked = self.selection()
        self.data = self.object(asked)

    def took(self, *words):
        return bool(self.words) and self.words[0] in words and self.words.pop(0)

    def selection(self):
        """The fields up to the brace that closes them."""
        fields = []
        while not self.took("}"):
            name = key = self.words.pop(0)
            on = args = own = None
            if name == "...":
                if self.took("on"):
                    on = self.words.pop(0)
                elif self.words[0] not in "{@":
                    on = own = self.words.pop(0)
            elif self.took(":"):
                name = self.words.pop(0)
            while mark := self.took("(", "@"):
                if mark == "(":
                    args = self.arguments()
                else:
                    self.words.pop(0)
            if self.took("{"):
                own = self.selection()
            fields.append((key, name, on, args or "", own))
        return fields

    def arguments(self):
        """All between the parentheses, as text."""
        out, depth = [], 1
        while depth:
            word = self.words.pop(0)
            depth += (word in "([{") - (word in ")]}")
            out.append(word)
        return " ".join(out)

    def object(self, fields, none=False, kind="User"):
        """One of what the query asks for; of several kinds, the first."""
        out = {}
        kind = next((f[2] for f in fields if f[2] and not isinstance(f[4], str)), kind)
        for key, name, on, args, own in fields:
            if name == "...":
                on, own = self.fragments[own] if isinstance(own, str) else (on, own)
                merge(out, self.object(own, kind=on or kind))
            elif name == "__typename":
                out[key] = kind
            elif own is None:
                own = {"state": self.state, "isDraft": self.draft}
                merge(out, {key: own.get(name) if name in own else scalar(name)})
            elif name in LISTS:
                merge(out, {key: [] if none else [self.object(own)]})
            else:
                # The pull requests of a branch: one that is there already is
                # not opened again.
                merge(out, {key: self.object(own, none="headRefName" in args)})
        return out


def merge(into, other):
    for key, value in other.items():
        if isinstance(value, dict) and isinstance(into.get(key), dict):
            merge(into[key], value)
        elif isinstance(value, list) and into.get(key) and value:
            merge(into[key][0], value[0])
        elif key != "__typename" or key not in into:
            into[key] = value


def logs():
    """What a job printed, as GitHub packs it."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as packed:
        packed.writestr("x/1_x.txt", f"{AT} x\n")
    return out.getvalue()


def gists(host, method, path):
    """A gist, its revisions and comments, in GitHub's shapes."""
    user = {"login": "x", "avatar_url": f"https://{host}/x.png"}
    gist = {
        "id": GIST, "description": "x", "public": False, "comments": 1,
        "html_url": f"https://{host}/x/{GIST}", "git_pull_url": f"https://{host}/{GIST}.git",
        "created_at": AT, "updated_at": AT, "owner": user, "truncated": False,
        "history": [], "forks": [],
        "files": {"x.txt": {
            "filename": "x.txt", "type": "text/plain", "language": "Text", "size": 1,
            "raw_url": f"https://{host}/x/{GIST}/raw/x.txt",
            "truncated": False, "encoding": "utf-8", "content": "x",
        }},
    }
    comment = {"id": 1, "body": "x", "user": user, "created_at": AT, "updated_at": AT,
               "author_association": "OWNER"}
    last = path.rsplit("/", 1)[-1]
    if last == "commits":
        return [{"version": SHA, "committed_at": AT, "user": user,
                 "change_status": {"total": 1, "additions": 1, "deletions": 0}}]
    if last == "comments":
        return [comment] if method == "GET" else comment
    if "/comments/" in path:
        return comment
    if path == "/gists" and method == "GET":
        # A list's files carry no content, encoding or truncation.
        listed = {k: v for k, v in gist.items() if k not in ("history", "forks")}
        listed["files"] = {
            name: {k: v for k, v in f.items() if k not in ("content", "encoding", "truncated")}
            for name, f in gist["files"].items()
        }
        return [listed]
    return gist


def rest(host, method, path):
    """What the REST side answers: one object that has all gh reads of any."""
    path = path.split("?")[0].removeprefix("/api/v3")
    if path == "/gists" or path.startswith("/gists/"):
        return gists(host, method, path)
    one = {
        "id": 1, "number": 1, "name": "x", "path": ".github/workflows/x.yml", "state": "active",
        "url": "https://ghe.example/x", "html_url": "https://ghe.example/x", "login": "x",
        "tag_name": "x", "upload_url": "https://ghe.example/x", "assets": [], "steps": [],
        "workflow_id": 1, "status": "completed", "conclusion": "success", "event": "push",
        "head_branch": "x", "head_sha": "x", "run_attempt": 1, "run_number": 1,
        "created_at": AT, "updated_at": AT, "published_at": AT, "run_started_at": AT,
        "started_at": AT, "completed_at": AT, "jobs_url": f"https://{host}{path}/jobs",
        "installed_version": "3.20.0", "default_branch": "main",
        "repository": {"name": "shop", "full_name": "acme/shop"},
        "head": {"ref": "feat/x", "sha": SHA}, "base": {"ref": "x", "sha": SHA},
        "filename": "x", "type": "embedded_html", "body": PAGE,
        "repository_url": "https://ghe.example/api/v3/repos/acme/shop",
    }
    last = path.rsplit("/", 1)[-1]
    if last == "stacks":
        if method == "GET":
            return []
        return {"number": 7, "base": "main", "pull_requests": [{"number": 4}, {"number": 1}]}
    if last == "pulls" or path.endswith("/pulls/1"):
        below = last == "pulls"
        one.update(number=4 if below else 1, state="open",
                   head={"ref": "x" if below else "feat/x", "sha": SHA, "repo": one["repository"]},
                   base={"ref": "main" if below else "x", "sha": SHA, "repo": {"default_branch": "main"}})
        return [one] if below else one
    if re.search(r"/pulls/\d+/files$", path):
        return [one]
    if re.search(r"/artifacts/\d+$", path):
        return {"artifact": one, "versions": []}
    if last in ("jobs", "workflows"):
        return {"total_count": 1, last: [one]}
    if last == "runs":
        return {"total_count": 1, "workflow_runs": [one]}
    if path.startswith("/search/"):
        return {"total_count": 1, "incomplete_results": False, "items": [one]}
    return [one] if last in ("releases", "artifacts") and method == "GET" else one


class Server(BaseHTTPRequestHandler):
    def body(self):
        if self.headers.get("Transfer-Encoding") != "chunked":
            return self.rfile.read(int(self.headers.get("Content-Length") or 0))
        out = b""
        while size := int(self.rfile.readline(), 16):
            out += self.rfile.read(size)
            self.rfile.readline()
        return out

    def answer(self):
        body = self.body().decode()
        host, writes = self.headers["Host"], self.command not in ("GET", "HEAD")
        graphql = json.loads(body) if self.path.endswith("/graphql") else {}
        query = graphql.get("query")
        if query:
            writes = bool(re.search(r"^\s*mutation\b", query, re.M))
        asked = {
            "host": host,
            "writes": writes,
            "sent": f"{self.path} {body}",
            "token": self.headers.get("Authorization") is not None,
        }
        with open(LOG, "a", encoding="utf-8") as log:
            log.write(json.dumps(asked) + "\n")
        if self.command == "DELETE" and re.search(r"/gists/[0-9a-f]+(/comments/\d+)?$", self.path):
            # GitHub deletes a gist, or a comment on one, with an empty 204.
            self.send_response(204)
            self.end_headers()
            return
        if ".diff" in self.headers.get("Accept", ""):
            out = b"diff --git a/a b/a\n"
        elif self.path.endswith("/logs"):
            out = logs()
        elif query:
            out = json.dumps({"data": Query(query, graphql.get("variables") or {}).data}).encode()
        else:
            out = json.dumps(rest(host, self.command, self.path)).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json" if out[:1] in b"[{" else "text/plain")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer

    def address_string(self):
        return "gh"

    def log_message(self, *_):
        pass


LOG = os.path.join(sys.argv[1], "asked")
with ThreadingUnixStreamServer(os.path.join(sys.argv[1], "socket"), Server) as server:
    server.daemon_threads = True
    server.serve_forever()
