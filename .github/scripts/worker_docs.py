#!/usr/bin/env python3
"""How a worker's skill doc and README depart from this repo's guidelines.

``<worker>/skills/SKILL.md`` is held to DOCUMENTATION_GUIDELINES.md and
``<worker>/README.md`` to worker-readme.md. Many workers predate those rules,
so ``validate_worker.py`` prints each departure as a ``::warning::`` and never
fails on one.

``SKILL.md``: YAML front matter with ``name`` (the worker name) and a
non-empty ``description``; ``# <worker>`` as the first heading and the only
``#`` one; exactly the sections When to Use, Boundaries, Functions, then
optionally Observing events (the guideline wants it when the worker hosts event
functions, which this module cannot see); no JSON block other than an observe
example (one with ``"function_id"``); under 120 lines.

``README.md``: ``# <worker>`` as the first heading (it may sit in an HTML
banner); Install first, then a quickstart (any name), then Configuration later
(a table of contents may come first); an ``iii call compose::add
worker=<worker>`` command under Install; no link that leaves the worker folder,
since the registry page 404s on it.

The Markdown reading is deliberately approximate: ATX headings at the start of
a line, fenced code blocks, inline links, reference definitions and HTML
``href``/``src``. Indented code blocks, HTML comments and setext headings are
read as prose.

Standard library only at import time; PyYAML is imported when front matter
is read.
"""

from __future__ import annotations

import pathlib
import posixpath
import re

SKILL_SECTIONS = ["When to Use", "Boundaries", "Functions"]
SKILL_EVENTS_SECTION = "Observing events"
SKILL_MAX_LINES = 120
JSON_FENCES = frozenset({"json", "jsonc", "json5"})
README_INSTALL_SECTION = "Install"
README_CONFIGURATION_SECTION = "Configuration"
README_CONTENTS_SECTION = "Table of contents"
FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
HEADING_RE = re.compile(r"^ {0,3}(#{1,6})(?=\s|$)")
INLINE_CODE_RE = re.compile(r"`[^`\n]*`")
LINK_TARGET_RE = re.compile(
    r"\]\(\s*<?([^)\s>]+)"  # [text](target), ![alt](target)
    r"|^ {0,3}\[(?!\^)[^\]]+\]:\s*<?([^\s>]+)"  # [label]: target, not a [^footnote]
    r"|\b(?:href|src)\s*=\s*[\"']([^\"']+)[\"']",  # <a href>, <img src>
    re.MULTILINE,
)
URL_SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")

# A line and the fenced code block it belongs to: (block number, info string), or None outside one.
MarkdownLine = tuple[str, tuple[int, str] | None]


def _markdown_lines(text: str) -> list[MarkdownLine]:
    """Each line, with the fenced code block it belongs to (its fences included)."""
    lines: list[MarkdownLine] = []
    fence: str | None = None
    block: tuple[int, str] | None = None
    blocks = 0
    for line in text.splitlines():
        match = FENCE_RE.match(line)
        if fence is None:
            # A backtick fence's info string has no backticks (CommonMark).
            if match and not (match.group(1)[0] == "`" and "`" in match.group(2)):
                fence, block, blocks = match.group(1), (blocks, match.group(2).strip()), blocks + 1
            lines.append((line, block))
            continue
        lines.append((line, block))
        closing = match and match.group(1)[0] == fence[0] and len(match.group(1)) >= len(fence)
        if closing and not match.group(2).strip():
            fence = block = None
    return lines


def _heading(line: str) -> tuple[int, str] | None:
    """An ATX heading's level and text, without closing `#`s; None for any other line."""
    match = HEADING_RE.match(line)
    if not match:
        return None
    text = line[match.end() :].rstrip()
    without_hashes = text.rstrip("#")
    if without_hashes and without_hashes[-1].isspace():
        text = without_hashes
    return len(match.group(1)), text.strip()


def _sections(lines: list[MarkdownLine]) -> list[tuple[str, list[str]]]:
    """Each `## ` section in order, repeats included, with the lines under it."""
    sections: list[tuple[str, list[str]]] = []
    for line, block in lines:
        heading = _heading(line) if block is None else None
        if heading and heading[0] == 2:
            sections.append((heading[1], []))
        elif sections:
            sections[-1][1].append(line)
    return sections


def _title(lines: list[MarkdownLine]) -> str:
    """The first heading outside code blocks, as `# text`; a title may sit in an HTML banner."""
    for line, block in lines:
        heading = _heading(line) if block is None else None
        if heading:
            return f"{'#' * heading[0]} {heading[1]}"
    return ""


def _front_matter(text: str) -> tuple[dict | None, str, str | None]:
    """The YAML front matter as a mapping, the body after it, and why the front matter is unusable."""
    import yaml  # imported lazily, as in _lib

    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return None, text, "must open with YAML front matter (---) declaring name and description"
    for end in range(1, len(lines)):
        if lines[end].rstrip() != "---":
            continue
        body = "\n".join(lines[end + 1 :])
        try:
            meta = yaml.safe_load("\n".join(lines[1:end]))
        except (yaml.YAMLError, ValueError) as error:
            reason = str(error).splitlines()[0] if str(error) else type(error).__name__
            return None, body, f"front matter is not valid YAML: {reason}"
        if not isinstance(meta, dict):
            return None, body, "front matter must be a mapping declaring name and description"
        return meta, body, None
    return None, text, "front matter is not closed with ---"


def _is_json_payload(info: str, content: list[str]) -> bool:
    """A JSON code block other than an observe example (which carries `function_id`)."""
    language = info.split()[0].lower() if info.split() else ""
    return language in JSON_FENCES and not any('"function_id"' in line for line in content)


def skill_doc_warnings(worker: str, skill: pathlib.Path) -> list[str]:
    """Return how `<worker>/skills/SKILL.md` departs from DOCUMENTATION_GUIDELINES.md."""
    label = f"{worker}/skills/SKILL.md"
    try:
        text = skill.read_text(encoding="utf-8-sig")
    except (OSError, UnicodeDecodeError) as error:
        return [f"{label} could not be read: {error}"]
    warnings = []
    meta, body, problem = _front_matter(text)
    if problem:
        warnings.append(f"{label} {problem}")
    if meta is not None:
        name = meta.get("name")
        if name is None:
            warnings.append(f"{label} front matter must declare name: {worker}")
        elif name != worker:
            warnings.append(f"{label} front matter name={name!r} must match the worker name {worker!r}")
        description = meta.get("description")
        if not isinstance(description, str) or not description.strip():
            warnings.append(f"{label} front matter must declare a non-empty description")
    lines = _markdown_lines(body)
    if _title(lines) != f"# {worker}":
        warnings.append(f"{label} first heading must be '# {worker}', got {_title(lines)!r}")
    extra = [f"# {h[1]}" for line, block in lines if block is None and (h := _heading(line)) and h[0] == 1]
    if extra:
        # The title is `# <worker>` when the doc has one, else its first `#` heading.
        extra.remove(f"# {worker}" if f"# {worker}" in extra else extra[0])
    if extra:
        warnings.append(
            f"{label} has `#` headings besides the title: {extra}; the guideline leaves out "
            "# Inputs, # Outputs, # Worked example and # Related, and puts the rest under the ## sections"
        )
    headings = [heading for heading, _ in _sections(lines)]
    if headings not in (SKILL_SECTIONS, [*SKILL_SECTIONS, SKILL_EVENTS_SECTION]):
        warnings.append(
            f"{label} sections are {headings}; the guideline is ## When to Use, ## Boundaries, "
            "## Functions, then ## Observing events only when the worker hosts event functions"
        )
    blocks: dict[tuple[int, str], list[str]] = {}
    for line, block in lines:
        if block is not None:
            blocks.setdefault(block, []).append(line)
    if any(_is_json_payload(info, content) for (_, info), content in blocks.items()):
        warnings.append(
            f"{label} has a JSON block that is not an observe example; schemas and event payloads "
            "belong to `get function info`, not the skill doc"
        )
    line_count = len(text.splitlines())
    if line_count >= SKILL_MAX_LINES:
        warnings.append(f"{label} is {line_count} lines; the guideline aims for under {SKILL_MAX_LINES}")
    return warnings


def _leaves_folder(target: str) -> bool:
    """Whether a link target, read from the worker folder, points outside it."""
    if URL_SCHEME_RE.match(target) or target.startswith(("#", "//")):
        return False
    path = target.split("#", 1)[0].split("?", 1)[0]
    if not path:
        return False
    normalized = posixpath.normpath(path)
    return path.startswith("/") or normalized == ".." or normalized.startswith("../")


def _adds_worker(tokens: list[str], worker: str) -> bool:
    """Whether a command line runs `iii call [flags] compose::add ... worker=<worker>[@<range>]`."""
    # Keep separate commands on the same line from supplying each other's arguments.
    # The default sandbox adapter documents Compose's alias for the configured adapter.
    names = {worker}
    if worker == "sandbox-libkrun":
        names.add("iii-sandbox")
    previous = ""
    called = adding = False
    for token in tokens:
        if token in {"&&", "||", "|", ";"}:
            called = adding = False
        elif previous == "iii" and token == "call":
            called, adding = True, False
        elif called and token == "compose::add":
            adding = True
        elif adding and token.startswith("worker="):
            name = token.removeprefix("worker=").partition("@")[0]
            if name in names:
                return True
        previous = token
    return False


def readme_warnings(worker: str, readme: pathlib.Path) -> list[str]:
    """Return how `<worker>/README.md` departs from worker-readme.md."""
    label = f"{worker}/README.md"
    try:
        text = readme.read_text(encoding="utf-8-sig")
    except (OSError, UnicodeDecodeError) as error:
        return [f"{label} could not be read: {error}"]
    warnings = []
    lines = _markdown_lines(text)
    if _title(lines) != f"# {worker}":
        warnings.append(f"{label} first heading must be '# {worker}', got {_title(lines)!r}")
    sections = [(heading, body) for heading, body in _sections(lines) if heading != README_CONTENTS_SECTION]
    headings = [heading for heading, _ in sections]
    # Other sections may sit between the quickstart and Configuration, or follow it.
    if (
        len(headings) < 3
        or headings[0] != README_INSTALL_SECTION
        or headings[1] in (README_INSTALL_SECTION, README_CONFIGURATION_SECTION)
        or README_CONFIGURATION_SECTION not in headings[2:]
    ):
        warnings.append(
            f"{label} sections are {headings}; the guideline is ## Install, then ## Quickstart "
            "(or a more specific name), then ## Configuration"
        )
    install = [body for heading, body in sections if heading == README_INSTALL_SECTION]
    # A command may continue over several lines with a trailing backslash, or sit in inline code.
    commands = "\n".join(line for body in install for line in body).replace("\\\n", " ").splitlines()
    if install and not any(_adds_worker(command.replace("`", " ").split(), worker) for command in commands):
        warnings.append(f"{label} ## Install must show `iii call compose::add worker={worker}`")
    prose = "\n".join(INLINE_CODE_RE.sub("", line) for line, block in lines if block is None)
    targets = [next(group for group in match.groups() if group) for match in LINK_TARGET_RE.finditer(prose)]
    leaving = list(dict.fromkeys(target for target in targets if _leaves_folder(target)))
    if leaving:
        warnings.append(
            f"{label} links that leave the worker folder 404 on the registry page: "
            f"{', '.join(leaving)}; link to https://github.com/iii-hq/workers/... instead"
        )
    return warnings


def doc_warnings(worker: str, worker_dir: pathlib.Path) -> list[str]:
    """Return the skill doc and README warnings for one worker folder."""
    warnings = []
    readme = worker_dir / "README.md"
    if readme.is_file() and readme.stat().st_size:
        warnings.extend(readme_warnings(worker, readme))
    skill = worker_dir / "skills" / "SKILL.md"
    if skill.is_file():
        warnings.extend(skill_doc_warnings(worker, skill))
    return warnings
