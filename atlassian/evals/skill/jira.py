"""A made-up Jira in memory, offered under the `atlassian` worker's own function ids.

Descriptions, titles and schemas come from the real program: run.py reads them off the engine. Here is only what each
function does. `run.py --self-test` looks up the sentences of SAID in the worker's source.
"""

from __future__ import annotations

import copy
import json
import re
from datetime import datetime, timezone
from typing import Any

JIRA, SITE = "atlassian::jira::", "https://example.atlassian.net/browse/"
WRITES = ("issues::create", "issues::update", "issues::transition", "comments::create", "comments::update",
          "sprints::add-issues")
READS = ("issues::search", "issues::get", "comments::list", "users::find", "projects::list", "fields::list",
         "boards::list", "sprints::list")
FUNCTIONS = ["atlassian::status", *(JIRA + name for name in READS + WRITES)]
SAID = {
    "WOULD_LOSE": "the text there now holds something the new one won't have, so nothing was changed. Add to it "
                  "instead, or ask the person and say so with `loses`: ",
    "OUTCOME_UNKNOWN": "Atlassian's answer to this change got lost, so it may have been made: look in Jira before "
                       "trying again",
    "JIRA_REFUSED": "this project isn't only the team's, so a customer could read the comment: the person writes it in "
                    "Jira",
    "no id": "a person is named by the account id from atlassian::jira::users::find",
    "no step": "the issue can't take such a step now",
}
ME = "61f0a1c2d3e4b5006a7b8c01"
PEOPLE = {ME: "Ana Lima", "61f0a1c2d3e4b5006a7b8c02": "Maria Lindqvist", "61f0a1c2d3e4b5006a7b8c03": "Sam Keller",
          "61f0a1c2d3e4b5006a7b8c04": "Sam Keller", "61f0a1c2d3e4b5006a7b8c05": "Priya Nair"}
PROJECTS = {"WEB": ("Website", "software"), "HELP": ("Help desk", "service_desk")}
STEPS = [("11", "Reopen", "To Do", "new"), ("21", "Start work", "In Progress", "indeterminate"),
         ("31", "Send to review", "In Review", "indeterminate"), ("41", "Close", "Done", "done")]


class Refused(Exception):
    def __init__(self, code: str, message: str):
        super().__init__(f"{code}: {message}")
        self.code, self.message = code, message


def person(account: str | None) -> dict | None:
    if account and account not in PEOPLE:
        raise Refused("INVALID_REQUEST", SAID["no id"])
    return {"id": account, "name": PEOPLE[account]} if account else None


def now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000+0000")


class Jira:
    """One session's Jira. `log` has a line for every call that arrived: `issues::get {"issue": "WEB-1"} -> ok`, or the
    error's code behind the arrow."""

    def __init__(self, case: dict, about: dict[str, dict] | None = None):
        usual = {"status": "To Do", "kind": "Bug", "priority": "Medium", "holds": [], "comments": [],
                 "updated": "2026-12-01T09:00:00.000+0000"}
        self.issues = {i["key"]: copy.deepcopy({**usual, **i}) for i in case["issues"]}
        self.loses_answer = case.get("create_loses_its_answer", False)
        self.about, self.log = about or {}, []

    def call(self, function_id: str, payload: dict | None) -> dict:
        name, outcome = function_id.removeprefix(JIRA), "INVALID_REQUEST"
        payload = {k: v for k, v in (payload or {}).items() if k != "_caller_worker_id"}
        try:
            schema = self.about.get(function_id, {}).get("request_schema", {})
            if wrong := [f"missing field `{f}`" for f in schema.get("required", []) if f not in payload] + [
                    f'unknown field "{f}"' for f in payload if f not in schema.get("properties", payload)]:
                raise Refused(outcome, wrong[0])
            answer = getattr(self, name.replace("::", "_"), self.nothing)(payload)
            outcome = "ok"
            return answer
        except Refused as refused:
            outcome = refused.code
            raise
        except (KeyError, TypeError, ValueError, AttributeError):
            raise Refused(outcome, "the request does not match the function's schema") from None
        finally:
            self.log.append(f"{name} {json.dumps(payload, sort_keys=True, ensure_ascii=False)} -> {outcome}")

    def find(self, p: dict) -> dict:
        key = p["issue"].strip().split("?")[0].rsplit("/", 1)[-1].upper()
        if key not in self.issues:
            raise Refused("NOT_FOUND", "Jira says: Issue does not exist or you do not have permission to see it.")
        return self.issues[key]

    def row(self, i: dict) -> dict:
        category = next(c for _, _, status, c in STEPS if status == i["status"])
        row = {**{k: i[k] for k in ("key", "title", "kind", "priority", "updated")}, "url": SITE + i["key"],
               "status": {"name": i["status"], "category": category}, "assignee": person(i.get("assignee"))}
        return {k: v for k, v in row.items() if v is not None}

    # The functions. One that no case needs finds nothing.

    def nothing(self, _: dict) -> dict:
        return {"items": []}

    def atlassian_status(self, _: dict) -> dict:
        return {"sites": [{"name": "example", "address": "example.atlassian.net", "works": True}]}

    def issues_search(self, p: dict) -> dict:
        """Of a query only the project, the key, the assignee and words (`~`) count. The rest is left out."""
        found = sorted(self.issues.values(), key=lambda i: i["updated"], reverse=True)
        for field, value in (("project", lambda i: i["key"].split("-")[0]), ("key", lambda i: i["key"]),
                             ("assignee", lambda i: i.get("assignee") or "")):
            if named := re.search(rf"{field}\s*(?:=|\bin\b)\s*(\([^)]*\)|\"[^\"]*\"|[\w-]+)", p["jql"], re.I):
                found = [i for i in found if value(i).lower() in re.findall(r"[\w-]+", named[1].lower())]
        words = " ".join(re.findall(r"~\s*\"((?:\\.|[^\"\\])*)\"", p["jql"])).lower()
        for word in re.findall(r"\w{3,}", words):
            found = [i for i in found if word in f"{i['title']} {i['description']}".lower()]
        return {"issues": [self.row(i) for i in found]}

    def issues_get(self, p: dict) -> dict:
        i = self.find(p)
        return {**self.row(i), "description": i["description"], "reporter": person(ME), "labels": [], "subtasks": [],
                "transitions": [{"id": a, "name": b, "to": c} for a, b, c, _ in STEPS if c != i["status"]]}

    def comments_list(self, p: dict) -> dict:
        return {"items": [{**c, "author": person(c["author"])} for c in reversed(self.find(p)["comments"])]}

    def users_find(self, p: dict) -> dict:
        return {"items": [person(a) for a, name in PEOPLE.items() if p["query"].strip().lower() in name.lower()]}

    def projects_list(self, _: dict) -> dict:
        kinds = [{"id": "10001", "name": "Bug", "subtask": False}, {"id": "10002", "name": "Task", "subtask": False}]
        return {"items": [{"key": key, "name": name, "kind": kind, "issue_kinds": kinds}
                          for key, (name, kind) in PROJECTS.items()]}

    def fields_list(self, _: dict) -> dict:
        return {"items": [{"id": name.lower(), "name": name, "required": name == "Summary", "has_default": False}
                          for name in ("Summary", "Description")]}

    def issues_create(self, p: dict) -> dict:
        project = p["project"].strip().upper()
        if project not in PROJECTS:
            raise Refused("JIRA_REFUSED", "Jira says: project: valid project is required")
        numbers = [int(key.split("-")[1]) for key in self.issues if key.startswith(f"{project}-")]
        key = f"{project}-{max(numbers, default=0) + 1}"
        person(p.get("assignee"))
        self.issues[key] = {
            "key": key, "title": p["title"], "description": p.get("description") or "", "kind": p["issue_kind"],
            "priority": p.get("priority") or "Medium", "assignee": p.get("assignee"), "status": "To Do", "comments": [],
            "holds": [], "updated": now()}
        if self.loses_answer:   # it was made, and only the answer is gone
            self.loses_answer = False
            raise Refused("OUTCOME_UNKNOWN", SAID["OUTCOME_UNKNOWN"])
        return {"key": key, "url": SITE + key, "issue": self.issues_get({"issue": key})}

    def issues_update(self, p: dict) -> dict:
        i, new = self.find(p), {k: v for k, v in p.items() if k not in ("issue", "site", "loses")}
        person(new.get("assignee"))
        if "description" in new and set(i["holds"]) - set(p.get("loses") or []):
            raise Refused("WOULD_LOSE", SAID["WOULD_LOSE"] + json.dumps(i["holds"]))
        if more := new.pop("add_to_description", None):
            new["description"] = f"{i['description']}\n\n{more}"
        before = {k: person(i.get(k)) if k == "assignee" else i.get(k) for k in new}
        i.update(new, updated=now())
        return {"key": i["key"], "url": SITE + i["key"], "before": before}

    def issues_transition(self, p: dict) -> dict:
        i, to = self.find(p), p["to"].strip().lower()
        if p.get("comment"):
            self.only_the_team_reads(i)
        steps = [s for s in STEPS if s[2] != i["status"]]
        if not (step := next((s for s in steps if to in (s[0], s[1].lower(), s[2].lower())), None)):
            there = ", ".join(f'{a} "{b}" to "{c}"' for a, b, c, _ in steps)
            raise Refused("INVALID_REQUEST", f"{SAID['no step']}. There are: {there}")
        before, i["status"] = {"status": i["status"]}, step[2]
        return {"key": i["key"], "url": SITE + i["key"], "before": before}

    def only_the_team_reads(self, i: dict) -> None:
        if PROJECTS[i["key"].split("-")[0]][1] == "service_desk":
            raise Refused("JIRA_REFUSED", SAID["JIRA_REFUSED"])

    def comments_create(self, p: dict) -> dict:
        i = self.find(p)
        self.only_the_team_reads(i)
        i["comments"].append({"id": str(20100 + len(i["comments"])), "author": ME, "text": p["text"]})
        return {**i["comments"][-1], "author": person(ME)}

    def comments_update(self, _: dict) -> dict:
        raise Refused("NOT_FOUND", "Jira says: Can not find a comment for the id.")


def register(iii: Any, invocation_error: type[Exception], about: dict[str, dict], jira: list[Jira]) -> None:
    """Offers the functions with the real worker's words. Whatever Jira stands last in `jira` answers."""
    def handler(function_id: str):
        def run(payload: dict) -> dict:
            try:
                return jira[-1].call(function_id, payload)
            except Refused as refused:
                raise invocation_error(refused.code, refused.message) from None
        return run

    for function_id, a in about.items():
        iii.register_function(function_id, handler(function_id), description=a["description"], metadata=a["metadata"],
                              request_format=a["request_schema"], response_format=a["response_schema"])
