"""Checks of the iii/app-skills kit: its manifest, its skill files, and the skills' own command blocks.

The blocks run as an agent would paste them (only the variable lines at their top filled in), under bash and, when
it is installed, zsh, against tests/fake_iii.py standing in for the `iii` CLI and an engine.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


KIT = Path(__file__).resolve().parents[1]
SKILLS = KIT / "skills" / "claude-code"   # one Claude Code skill per folder (SHARED-SKILLS §1)
SKILL_NAMES = ["iii-storage"]
SHELLS = [shell for shell in ("bash", "zsh") if shutil.which(shell)]
HAVE_TOOLS = all(shutil.which(tool) for tool in ("jq", "curl", "git"))

FIND = "Find the engine that runs the storage worker."
PACK = "Pack a folder into one archive."
LIST = "List the buckets."
UPLOAD = "Upload files to the iii engine's storage."
RELINK = "A new link for a file already in the bucket."


def frontmatter(text):
    """The `---` block's `key: value` lines (the skills keep them on one line each)."""
    head = text.split("\n---\n", 1)[0]
    assert head.startswith("---\n"), "no frontmatter"
    return dict(line.split(": ", 1) for line in head[4:].splitlines())


def blocks(skill):
    """The skill's ```bash blocks by their first line (`# <title>`), without the `# `."""
    text = (SKILLS / skill / "SKILL.md").read_text()
    found = {}
    for body in re.findall(r"```bash\n(.*?)```", text, re.S):
        title = body.split("\n", 1)[0]
        assert title.startswith("# "), f"a bash block of {skill} does not start with a `# <title>` line"
        found[title[2:]] = body
    return found


def quote(value):
    """A value in single quotes, as the skill asks (a ' inside is written '\\'')."""
    return "'" + value.replace("'", "'\\''") + "'"


def fill(body, files=None, **values):
    """The block with its top variable lines set, as the skill tells the agent to do."""
    lines = body.split("\n")
    for i, line in enumerate(lines):
        for var, value in values.items():
            if line.startswith(f"{var}="):
                lines[i] = f"{var}={quote(value)}"
        if files is not None and line.startswith("set -- "):
            lines[i] = "set -- " + " ".join(quote(f) for f in files)
    return "\n".join(lines)


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.manifest = (KIT / "iii.kit.yaml").read_text()

    def field(self, name):
        match = re.search(rf"^{name}: (.*)$", self.manifest, re.M)
        self.assertIsNotNone(match, f"no {name}")
        return match.group(1).strip().strip('"')

    def test_identity_and_engine_floor(self):
        self.assertEqual(self.field("iii"), "v1")
        self.assertEqual(self.field("name"), "iii/app-skills")
        self.assertRegex(self.field("version"), r"^\d+\.\d+\.\d+$")
        self.assertEqual(self.field("iii_engine_version"), ">=0.26.0")
        self.assertLessEqual(len(self.field("description")), 1024)

    def test_installs_no_worker(self):
        # Installing the kit must never add a worker to anyone's compose file.
        self.assertEqual(self.field("workers"), "{}")

    def test_changelog_has_the_version(self):
        first = re.search(r"^## (\S+)", (KIT / "CHANGELOG.md").read_text(), re.M)
        self.assertEqual(first.group(1), self.field("version"))


class SkillFileTests(unittest.TestCase):
    def test_the_skills_are_claude_code_skill_folders(self):
        # What iii-directory checks before it installs a folder as a Claude Code skill (SHARED-SKILLS §1).
        self.assertEqual(sorted(p.name for p in SKILLS.iterdir()), sorted(SKILL_NAMES))
        for skill in SKILL_NAMES:
            with self.subTest(skill=skill):
                folder = SKILLS / skill
                self.assertTrue(folder.is_dir())
                self.assertRegex(skill, r"^[a-z0-9]+(-[a-z0-9]+)*$")
                self.assertLessEqual(len(skill), 64)
                self.assertNotRegex(skill, r"anthropic|claude")
                meta = frontmatter((folder / "SKILL.md").read_text())
                self.assertEqual(meta.get("name"), skill)
                self.assertTrue(20 < len(meta.get("description", "")) <= 1024)
                self.assertIn(f"[`{skill}`](skills/claude-code/{skill}/SKILL.md)", (KIT / "README.md").read_text())

    def test_skills_holds_only_the_skill_folders_markdown(self):
        # Kits publish Markdown only, and a file outside a skill folder would be an iii-only skill with a warning.
        files = [p.relative_to(KIT / "skills") for p in (KIT / "skills").rglob("*") if p.is_file()]
        self.assertTrue(files)
        for path in files:
            with self.subTest(path=str(path)):
                self.assertEqual(path.suffix, ".md")
                self.assertEqual(path.parts[0], "claude-code")
                self.assertIn(path.parts[1], SKILL_NAMES)
                self.assertGreater(len(path.parts), 2)

    def test_storage_description_triggers_on_handing_over_a_file(self):
        description = frontmatter((SKILLS / "iii-storage" / "SKILL.md").read_text())["description"]
        for word in ("send", "share", "upload", "hand over", "iii://storage/", "iii app", "terminal", "chat"):
            self.assertIn(word, description)

    def test_every_block_parses_in_bash_and_zsh(self):
        for skill in SKILL_NAMES:
            for title, body in blocks(skill).items():
                for shell in SHELLS:
                    with self.subTest(skill=skill, block=title, shell=shell):
                        check = subprocess.run([shell, "-n"], input=body, text=True, capture_output=True)
                        self.assertEqual(check.returncode, 0, check.stderr)

    def test_case_arms_open_with_a_parenthesis(self):
        # macOS bash 3.2 ends a $( ) at a case arm's bare `)`; `(pattern)` works in every bash and zsh.
        for skill in SKILL_NAMES:
            for title, body in blocks(skill).items():
                with self.subTest(skill=skill, block=title):
                    arms = re.findall(r"\bcase\b[^\n]*?\bin\s+(\S+)", body) + re.findall(r";;\s+(\S+)", body)
                    self.assertEqual([arm for arm in arms if arm != "esac" and not arm.startswith("(")], [])

    def test_discovery_is_the_same_in_every_skill(self):
        # Every skill finds the engine the same way; only the function it probes (NEED) differs.
        found = [re.sub(r"^NEED=.*$", "NEED=", body, flags=re.M)
                 for skill in SKILL_NAMES for title, body in blocks(skill).items()
                 if title.startswith("Find the engine that runs the ")]
        self.assertEqual(len(found), len(SKILL_NAMES))
        self.assertEqual(len({re.sub(r"^# .*\n", "", body) for body in found}), 1)


class AgnosticTests(unittest.TestCase):
    """Nothing in what the kit ships may belong to one machine, person or setup (decision D3)."""

    # Home folders, and Portuguese words a copied personal setup would bring along. Addresses and ports are checked
    # by pattern below (only 127.0.0.1 and iii's default port).
    FORBIDDEN = ["/home/", "/users/", "c:\\users", "arquivo", "pasta", "destino", "projeto", "geral", "chave",
                 "envio", "enviar", "conferência", "você", "não"]

    def shipped(self):
        return [KIT / "iii.kit.yaml", KIT / "README.md", KIT / "CHANGELOG.md", *sorted((KIT / "skills").rglob("*.md"))]

    def test_no_environment_specific_words(self):
        for path in self.shipped():
            text = path.read_text().lower()
            with self.subTest(file=path.name):
                self.assertEqual([word for word in self.FORBIDDEN if word in text], [])
                self.assertEqual(re.findall(r"[ãõ]", text), [])

    def test_only_the_loopback_and_the_default_port(self):
        for path in self.shipped():
            text = path.read_text()
            with self.subTest(file=path.name):
                self.assertEqual({ip for ip in re.findall(r"\b\d{1,3}(?:\.\d{1,3}){3}\b", text)} - {"127.0.0.1"}, set())
                self.assertEqual(set(re.findall(r"(?:127\.0\.0\.1|localhost):(\d+)", text)) - {"49134"}, set())


@unittest.skipUnless(HAVE_TOOLS, "needs jq, curl and git")
class FakeEngineCase(unittest.TestCase):
    """Runs a skill block under each shell with tests/fake_iii.py as `iii`, answering as iii 0.26 does."""

    STYLE = "0.26"
    WARN = False

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="app-skills-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "iii").symlink_to(Path(__file__).resolve().parent / "fake_iii.py")
        self.env = {**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
                    "FAKE_III": str(self.tmp / "scenario.json"), "HOME": str(self.tmp)}
        for var in [v for v in self.env if v.startswith("III_") or v.startswith("GIT_")]:
            del self.env[var]
        self.store = self.tmp / "store"
        self.work = self.tmp / "work"
        self.work.mkdir()

    SKILL = "iii-storage"

    def scenario(self, engines, ps=(), size_delta=0, **extra):
        (self.tmp / "scenario.json").write_text(json.dumps(
            {"engines": engines, "ps": list(ps), "store": str(self.store), "size_delta": size_delta,
             "style": self.STYLE, "warn": self.WARN, **extra}))
        (self.tmp / "scenario.json.calls").unlink(missing_ok=True)

    def calls(self):
        path = self.tmp / "scenario.json.calls"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def run_block(self, shell, title, cwd=None, files=None, **values):
        body = fill(blocks(self.SKILL)[title], files, **values)
        proc = subprocess.run([shell, "-c", body], cwd=cwd or self.work, env=self.env, text=True,
                              capture_output=True, timeout=120)
        return proc.returncode, proc.stdout + proc.stderr


def engine(pid, port, compose=None):
    process = {"pid": pid, "ppid": 1, "kind": "engine", "orphan": False, "started_at": 1, "command": "iii"}
    if port is not None:   # iii ps leaves `ports` out when it knows none
        process["ports"] = port if isinstance(port, list) else [port]
    if compose:
        process["compose_file"] = compose
    return process


STORAGE = {"storage": {"buckets": [{"name": "demo-files", "provider": "local", "bucket": "demo-files",
                                    "direct_downloads": True, "uses_secrets": False}]}}


class DiscoveryTests(FakeEngineCase):
    def find(self, cwd=None):
        results = set()
        for shell in SHELLS:
            code, out = self.run_block(shell, FIND, cwd=cwd)
            self.assertEqual(code, 0, out)
            results.add(out)
        self.assertEqual(len(results), 1, f"the shells disagree: {results}")
        return results.pop()

    def test_the_default_port_wins_when_storage_answers_there(self):
        self.scenario({"49134": STORAGE, "49200": STORAGE}, [engine(10, 49134), engine(11, 49200)])
        self.assertEqual(self.find(), "engine: ws://127.0.0.1:49134 (the default port)\n")
        self.assertEqual([c for c in self.calls() if c[0] == "ps"], [])

    def test_without_the_default_port_iii_ps_finds_the_one_engine_with_storage(self):
        self.scenario({"49200": STORAGE, "49201": {}}, [engine(10, 49200), engine(11, 49201)])
        self.assertEqual(self.find(), "engine: ws://127.0.0.1:49200 (compose: -)\n")

    def test_an_engine_on_the_default_port_without_storage_is_passed_over(self):
        self.scenario({"49134": {}, "49200": STORAGE}, [engine(10, 49134), engine(11, 49200)])
        self.assertEqual(self.find(), "engine: ws://127.0.0.1:49200 (compose: -)\n")

    def test_an_engine_with_two_ports_counts_once(self):
        self.scenario({"49200": STORAGE, "49201": STORAGE}, [engine(10, [49200, 49201])])
        self.assertEqual(self.find(), "engine: ws://127.0.0.1:49200 (compose: -)\n")

    def test_two_engines_with_storage_are_listed_for_the_user(self):
        compose = str(self.tmp / "other/worker-compose.yaml")
        self.scenario({"49200": STORAGE, "49201": STORAGE, "49202": {}},
                      [engine(10, 49200), engine(11, 49201, compose), engine(12, 49202)])
        self.assertEqual(self.find(), "ask: more than one engine could be the one; ask the user which to use:\n"
                                      "  ws://127.0.0.1:49200  compose: -  (answers storage::listBuckets)\n"
                                      f"  ws://127.0.0.1:49201  compose: {compose}  (answers storage::listBuckets)\n")

    def test_the_compose_project_that_holds_the_folder_wins(self):
        project = self.tmp / "project"
        (project / "src/deep").mkdir(parents=True)
        compose = str(project.resolve() / "worker-compose.yaml")
        self.scenario({"49200": STORAGE, "49201": STORAGE},
                      [engine(10, 49200), engine(11, 49201, compose)])
        self.assertEqual(self.find(cwd=project / "src/deep"),
                         f"engine: ws://127.0.0.1:49201 (the compose project of this folder: {compose})\n")
        # A sibling folder whose name starts the same is not inside the project.
        (self.tmp / "project-b").mkdir()
        self.assertTrue(self.find(cwd=self.tmp / "project-b").startswith("ask: "))

    def test_two_compose_projects_holding_the_folder_are_asked_about(self):
        outer = self.tmp / "outer"
        (outer / "inner").mkdir(parents=True)
        self.scenario({"49200": STORAGE, "49201": STORAGE},
                      [engine(10, 49200, str(outer.resolve() / "worker-compose.yaml")),
                       engine(11, 49201, str(outer.resolve() / "inner/worker-compose.yaml"))])
        self.assertTrue(self.find(cwd=outer / "inner").startswith("ask: "))

    def test_no_engine_with_storage(self):
        self.scenario({"49200": {}}, [engine(10, 49200)])
        self.assertEqual(self.find(), "none: no engine on this machine answers storage::listBuckets\n")
        self.scenario({}, [])
        self.assertEqual(self.find(), "none: no engine on this machine answers storage::listBuckets\n")

    def test_an_engine_that_does_not_answer_is_asked_about_not_dropped(self):
        # 49201 is listed by iii ps but does not answer in time (busy, starting): never choose 49200 silently.
        self.scenario({"49200": STORAGE}, [engine(10, 49200), engine(11, 49201)])
        self.assertEqual(self.find(), "ask: more than one engine could be the one; ask the user which to use:\n"
                                      "  ws://127.0.0.1:49200  compose: -  (answers storage::listBuckets)\n"
                                      "  ws://127.0.0.1:49201  compose: -  (did not answer: Timed out waiting for the "
                                      "engine (no response within the timeout). Is the engine running at the given "
                                      "address and port?)\n")

    def test_a_listed_engine_on_the_default_port_that_does_not_answer_is_asked_about(self):
        self.scenario({"49200": STORAGE}, [engine(10, 49134), engine(11, 49200)])
        out = self.find()
        self.assertTrue(out.startswith("ask: "), out)
        self.assertIn("  ws://127.0.0.1:49134  compose: -  (did not answer: Timed out", out)

    def test_an_engine_without_ports_is_listed_not_hidden(self):
        # iii ps leaves `ports` out of an engine whose port it does not know; that must not stop the list.
        self.scenario({"49200": STORAGE, "49202": STORAGE},
                      [engine(10, 49200), engine(11, None), engine(12, 49202)])
        out = self.find()
        self.assertTrue(out.startswith("ask: "), out)
        self.assertIn("  ws://127.0.0.1:49200  compose: -  (answers storage::listBuckets)\n", out)
        self.assertIn("  ws://127.0.0.1:49202  compose: -  (answers storage::listBuckets)\n", out)
        self.assertIn("  engine pid 11  compose: -  (did not answer: its port is unknown)\n", out)

    def test_iii_ps_failing_is_an_error_not_none(self):
        self.scenario({"49200": STORAGE}, ps_error="error: unrecognized subcommand 'ps'")
        self.assertEqual(self.find(), "error: could not list the engines on this machine (iii ps --json): "
                                      "error: unrecognized subcommand 'ps'\n")
        self.scenario({"49200": STORAGE}, ps_raw="not json")
        self.assertEqual(self.find(), "error: could not list the engines on this machine (iii ps --json): not json\n")

    def test_every_call_names_its_engine(self):
        self.scenario({"49200": STORAGE}, [engine(10, 49200)])
        self.find()
        triggers = [c for c in self.calls() if c[0] == "trigger"]
        self.assertTrue(triggers)
        self.assertTrue(all("--engine" in c for c in triggers))


class BucketListTests(FakeEngineCase):
    def test_lists_names_providers_and_usability(self):
        buckets = [{"name": "a", "provider": "local", "direct_downloads": True},
                   {"name": "b", "provider": "gcs", "direct_downloads": False},
                   {"name": "c", "provider": "r2", "direct_downloads": True, "error": "secret not found",
                    "error_stage": "secrets"}]
        self.scenario({"49200": {"storage": {"buckets": buckets}}})
        for shell in SHELLS:
            code, out = self.run_block(shell, LIST, ENGINE="ws://127.0.0.1:49200")
            self.assertEqual((code, out), (0, "a\tlocal\tok\nb\tgcs\tno signed links\n"
                                              "c\tr2\tunavailable: secret not found\n"))

    def test_says_none_when_there_is_no_bucket(self):
        self.scenario({"49200": {"storage": {"buckets": []}}})
        for shell in SHELLS:
            self.assertEqual(self.run_block(shell, LIST, ENGINE="ws://127.0.0.1:49200"),
                             (0, "none: the storage worker has no bucket\n"))

    def test_says_why_when_the_engine_has_no_storage(self):
        self.scenario({"49200": {}})
        for shell in SHELLS:
            self.assertEqual(self.run_block(shell, LIST, ENGINE="ws://127.0.0.1:49200"),
                             (0, "error: Function storage::listBuckets not found in namespace default.\n"))
            code, out = self.run_block(shell, LIST, ENGINE="ws://127.0.0.1:49201")
            self.assertEqual(code, 0)
            self.assertEqual((code, out), (0, "error: Timed out waiting for the engine (no response within the timeout). "
                                              "Is the engine running at the given address and port?\n"))


class UploadTests(FakeEngineCase):
    ENGINE = "ws://127.0.0.1:49200"

    def setUp(self):
        super().setUp()
        self.scenario({"49200": STORAGE})

    def upload(self, shell, files, cwd=None, **values):
        values = {"ENGINE": self.ENGINE, "BUCKET": "demo-files", **values}
        return self.run_block(shell, UPLOAD, cwd=cwd, files=files, **values)

    def keys(self):
        root = self.store / "demo-files"
        return sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file()) if root.exists() else []

    def repo_with_worktree(self):
        main = self.tmp / "Demo App"
        subprocess.run(["git", "init", "-q", str(main)], check=True, env=self.env)
        subprocess.run(["git", "-C", str(main), "-c", "user.name=t", "-c", "user.email=t@example.com",
                        "commit", "-q", "--allow-empty", "-m", "init"], check=True, env=self.env)
        tree = self.tmp / "demo-feature"
        subprocess.run(["git", "-C", str(main), "worktree", "add", "-q", str(tree)], check=True, env=self.env)
        return tree

    def test_key_from_the_main_checkout_and_a_clean_name_then_links(self):
        tree = self.repo_with_worktree()
        (tree / "Résumé draft (v2).txt").write_text("hello\n")
        for shell in SHELLS:
            with self.subTest(shell=shell):
                shutil.rmtree(self.store, True)
                code, out = self.upload(shell, ["Résumé draft (v2).txt"], cwd=tree)
                self.assertEqual(code, 0, out)
                key = re.search(r"^key: (.*)$", out, re.M).group(1)
                self.assertRegex(key, r"^demo-app/\d{4}-\d{2}-\d{2}/Resume-draft-v2\.txt$")
                self.assertEqual(self.keys(), [key])
                self.assertIn("uploaded: Résumé draft (v2).txt (6 bytes, size checked in the bucket)\n", out)
                self.assertIn("signed link, valid until 2026-01-02 03:04 UTC:\nfile://", out)
                self.assertIn(f"iii app link:\niii://storage/demo-files/{key}\n", out)

    def test_never_overwrites_and_numbers_before_the_extension(self):
        for name in ("shot.png", "README"):
            (self.work / name).write_bytes(b"x" * 7)
        self.archive("bundle.tar.gz", {"a.txt": "x"})   # a real archive: the upload looks inside it
        for shell in SHELLS:
            with self.subTest(shell=shell):
                shutil.rmtree(self.store, True)
                for _ in range(3):
                    code, out = self.upload(shell, ["shot.png", "bundle.tar.gz", "README"], FOLDER="drop")
                    self.assertEqual(code, 0, out)
                self.assertEqual(self.keys(), sorted(["drop/README", "drop/README-2", "drop/README-3",
                                                      "drop/bundle.tar.gz", "drop/bundle-2.tar.gz",
                                                      "drop/bundle-3.tar.gz", "drop/shot.png", "drop/shot-2.png",
                                                      "drop/shot-3.png"]))

    def test_folder_the_user_asked_for_is_cleaned(self):
        (self.work / "a.txt").write_text("a\n")
        for shell in SHELLS:
            shutil.rmtree(self.store, True)
            code, out = self.upload(shell, ["a.txt"], FOLDER="/Design reviews//Q3 (final)/../")
            self.assertEqual(code, 0, out)
            self.assertIn("key: Design-reviews/Q3-final/a.txt\n", out)

    def test_outside_a_repository_the_project_is_files(self):
        (self.work / "a.txt").write_text("a\n")
        for shell in SHELLS:
            code, out = self.upload(shell, ["a.txt"])
            self.assertEqual(code, 0, out)
            self.assertRegex(out, r"key: files/\d{4}-\d{2}-\d{2}/a(-\d)?\.txt\n")

    def test_secret_files_are_refused_and_nothing_is_uploaded(self):
        (self.work / "ok.txt").write_text("fine\n")
        for name in (".env", ".env.production", "server.pem", "TLS.KEY", "id_ed25519", "id_rsa.pub", ".npmrc",
                     "credentials.json", "prod.dump"):
            (self.work / name).write_text("x\n")
            for shell in SHELLS:
                with self.subTest(name=name, shell=shell):
                    code, out = self.upload(shell, ["ok.txt", name])
                    self.assertEqual((code, out), (1, f"refused: {name} looks like a secret file; nothing was uploaded\n"))
        self.assertEqual(self.keys(), [])

    def test_key_shaped_text_is_refused_with_line_numbers_only(self):
        shapes = {"aws.txt": "id = AKIAIOSFODNN7EXAMPLE",
                  "pem.txt": "-----BEGIN OPENSSH PRIVATE KEY-----",
                  "gh.txt": "token: ghp_" + "a1" * 18,
                  "slack.txt": "xoxb-1234567890-abcdef",
                  "sk.md": 'key = "sk-' + "Ab1" * 10 + '"'}
        for name, secret in shapes.items():
            (self.work / name).write_text(f"line one\n{secret}\n")
            for shell in SHELLS:
                with self.subTest(name=name, shell=shell):
                    code, out = self.upload(shell, [name])
                    self.assertEqual((code, out), (1, f"refused: {name} has what looks like a key or token on "
                                                      "line(s) 2; nothing was uploaded\n"))
                    self.assertNotIn(secret, out)
        self.assertEqual(self.keys(), [])

    def test_kebab_case_and_binary_files_are_not_mistaken_for_secrets(self):
        (self.work / "notes.md").write_text("The disk-usage-report-for-the-quarter and task-0123456789abcdefghij.\n")
        (self.work / "blob.bin").write_bytes(b"\x00\x01AKIAIOSFODNN7EXAMPLE\x00")
        for shell in SHELLS:
            code, out = self.upload(shell, ["notes.md", "blob.bin"], FOLDER=shell)
            self.assertEqual(code, 0, out)

    def test_a_name_that_starts_with_a_dash_is_checked_and_keeps_its_name(self):
        (self.work / "-leak.txt").write_text("aws = AKIAABCDEFGHIJKLMNOP\n")
        (self.work / "-notes.txt").write_text("plain\n")
        for shell in SHELLS:
            with self.subTest(shell=shell):
                self.assertEqual(self.upload(shell, ["-leak.txt"]),
                                 (1, "refused: ./-leak.txt has what looks like a key or token on line(s) 1; "
                                     "nothing was uploaded\n"))
                code, out = self.upload(shell, ["-notes.txt"], FOLDER=shell)
                self.assertEqual(code, 0, out)
                self.assertIn(f"key: {shell}/notes.txt\n", out)
        self.assertEqual(self.keys(), sorted(f"{shell}/notes.txt" for shell in SHELLS))

    def archive(self, name, files, fmt="gztar"):
        src = self.tmp / ("src-" + name)
        for rel, data in files.items():
            (src / rel).parent.mkdir(parents=True, exist_ok=True)
            (src / rel).write_bytes(data if isinstance(data, bytes) else data.encode())
        base = str(self.work / name.split(".")[0])
        return Path(shutil.make_archive(base, fmt, src)).name

    def test_a_file_named_like_an_archive_that_is_not_one_stops(self):
        (self.work / "fake.tar.gz").write_bytes(b"x" * 7)
        for shell in SHELLS:
            self.assertEqual(self.upload(shell, ["fake.tar.gz"]),
                             (1, "stopped: could not list the files inside fake.tar.gz\n"))

    def test_an_archive_is_checked_member_by_member(self):
        key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk=\n"
        cases = {
            "names.tar.gz": ({"readme.txt": "hi", "ssh/id_rsa": key}, "gztar",
                             "refused: names.tar.gz holds secret files (ssh/id_rsa); nothing was uploaded\n"),
            "content.tar.gz": ({"readme.txt": "hi", "img.bin": b"\x00\x01\x02", "notes/keys.txt": key}, "gztar",
                               "refused: a file inside content.tar.gz has what looks like a key or token; nothing was "
                               "uploaded\n"),
            "plain.tar": ({"conf/.env": "A=1"}, "tar",
                          "refused: plain.tar holds secret files (conf/.env); nothing was uploaded\n"),
        }
        if shutil.which("unzip"):
            cases["bundle.zip"] = ({"a/credentials.json": "{}"}, "zip",
                                   "refused: bundle.zip holds secret files (a/credentials.json); nothing was uploaded\n")
        for name, (files, fmt, expected) in cases.items():
            made = self.archive(name, files, fmt)
            self.assertEqual(made, name)
            for shell in SHELLS:
                with self.subTest(name=name, shell=shell):
                    self.assertEqual(self.upload(shell, [name]), (1, expected))
        self.assertEqual(self.keys(), [])
        made = self.archive("clean.tar.gz", {"readme.txt": "hi", "img.bin": b"\x00\x01"})
        for shell in SHELLS:
            code, out = self.upload(shell, [made], FOLDER=shell)
            self.assertEqual(code, 0, out)

    def test_the_upload_never_hangs_on_a_stalled_link_and_has_no_total_cap(self):
        upload = blocks("iii-storage")[UPLOAD]
        self.assertIn("--connect-timeout 30 --speed-limit 1 --speed-time 120 -X PUT", upload)
        self.assertNotIn("--max-time", upload.split("-X PUT", 1)[1].split("\n", 2)[0])

    def test_a_short_upload_stops(self):
        self.scenario({"49200": STORAGE}, size_delta=-1)
        (self.work / "a.txt").write_text("hello\n")
        for shell in SHELLS:
            code, out = self.upload(shell, ["a.txt"], FOLDER=shell)
            self.assertEqual((code, out.splitlines()[-1]), (1, f"stopped: the upload of a.txt is incomplete: {shell}/a.txt "
                                                              "in demo-files holds 5 bytes, the file has 6. That key now "
                                                              "holds a broken copy: tell the user, and delete it only if "
                                                              "they say so"))
            self.assertEqual([c[1] for c in self.calls() if c[1] == "storage::deleteObject"], [])

    def test_folders_unfilled_placeholders_and_unknown_buckets_stop(self):
        (self.work / "dir").mkdir()
        (self.work / "a.txt").write_text("a\n")
        for shell in SHELLS:
            with self.subTest(shell=shell):
                self.assertEqual(self.upload(shell, ["dir"]),
                                 (1, "stopped: dir is not a file (pack a folder into one archive first)\n"))
                code, out = self.run_block(shell, UPLOAD, files=["a.txt"])
                self.assertEqual((code, out), (1, "stopped: fill in ENGINE, BUCKET and the files first\n"))
                code, out = self.upload(shell, ["a.txt"], BUCKET="nope")
                self.assertEqual(code, 1)
                self.assertIn('handler error: {"code":"UNKNOWN_BUCKET","bucket":"nope"}', out)
                self.assertNotIn("stacktrace", out)
                self.assertNotIn("request schema", out)
        self.assertEqual(self.keys(), [])

    def test_an_engine_that_does_not_answer_stops_with_the_reason(self):
        (self.work / "a.txt").write_text("a\n")
        for shell in SHELLS:
            code, out = self.upload(shell, ["a.txt"], ENGINE="ws://127.0.0.1:49201", FOLDER="x")
            self.assertEqual((code, out), (1, "stopped: could not check x/a.txt: Timed out waiting for the engine "
                                              "(no response within the timeout). Is the engine running at the given "
                                              "address and port?\n"))
        self.assertEqual(self.keys(), [])

    def test_a_public_base_url_is_only_printed_when_given(self):
        (self.work / "a.txt").write_text("a\n")
        for shell in SHELLS:
            code, out = self.upload(shell, ["a.txt"], FOLDER=shell)
            self.assertNotIn("public", out)
            code, out = self.upload(shell, ["a.txt"], FOLDER=shell, PUBLIC="http://127.0.0.1:9/")
            self.assertIn(f"public URL:\nhttp://127.0.0.1:9/{shell}/a-2.txt\nwarning: the public URL answered", out)

    def test_a_new_link_for_an_existing_key(self):
        (self.store / "demo-files/a b").mkdir(parents=True)
        (self.store / "demo-files/a b/c.").write_text("abc")
        for shell in SHELLS:
            code, out = self.run_block(shell, RELINK, ENGINE=self.ENGINE, BUCKET="demo-files", KEY="a b/c.")
            self.assertEqual(code, 0, out)
            self.assertTrue(out.startswith("key: a b/c. (3 bytes)\nsigned link, valid until 2026-01-02 03:04 UTC:\n"))
            self.assertTrue(out.endswith("iii app link:\niii://storage/demo-files/a%20b/c%2E\n"))
            code, out = self.run_block(shell, RELINK, ENGINE=self.ENGINE, BUCKET="demo-files", KEY="missing")
            self.assertEqual(code, 1)
            self.assertIn('handler error: {"code":"OBJECT_NOT_FOUND","bucket":"demo-files","key":"missing"}', out)
            self.assertNotIn("stacktrace", out)
            self.assertNotIn("request schema", out)


class PackTests(FakeEngineCase):
    def pack(self, shell, folder, name):
        return self.run_block(shell, PACK, FOLDER_TO_PACK=str(folder), NAME=name)

    def test_a_clean_folder_is_packed_without_git_and_the_shell_stays_put(self):
        folder = self.tmp / "My Report"
        (folder / ".git").mkdir(parents=True)
        (folder / ".git/config").write_text("[core]\n")
        (folder / "a.md").write_text("# A\n")
        (folder / "img").mkdir()
        (folder / "img/b.bin").write_bytes(b"\x00AKIAIOSFODNN7EXAMPLE\x00")
        for shell in SHELLS:
            with self.subTest(shell=shell):
                self.env["TMPDIR"] = str(self.tmp / f"t-{shell}")
                Path(self.env["TMPDIR"]).mkdir()
                body = fill(blocks("iii-storage")[PACK], FOLDER_TO_PACK=str(folder), NAME="report") + "\npwd\n"
                proc = subprocess.run([shell, "-c", body], cwd=self.work, env=self.env, text=True, capture_output=True)
                out = self.env["TMPDIR"] + "/report.tar.gz"
                self.assertEqual(proc.stdout.splitlines(), [f"archive: {out} (2 files)", str(self.work.resolve())],
                                 proc.stderr)
                listing = subprocess.run(["tar", "-tzf", out], capture_output=True, text=True).stdout
                self.assertNotIn(".git", listing)
                self.assertEqual(self.pack(shell, folder, "report"),
                                 (1, f"stopped: {out} exists; pick another NAME\n"))

    def test_secret_names_and_key_shaped_text_stop_the_pack(self):
        folder = self.tmp / "proj"
        (folder / "deploy").mkdir(parents=True)
        (folder / "a.md").write_text("ok\n")
        (folder / "deploy/id_ed25519").write_text("x\n")
        for shell in SHELLS:
            self.env["TMPDIR"] = str(self.tmp)
            self.assertEqual(self.pack(shell, folder, f"p-{shell}"),
                             (1, "refused: the folder holds secret files (deploy/id_ed25519); nothing was packed\n"))
        (folder / "deploy/id_ed25519").unlink()
        (folder / "deploy/notes.txt").write_text("token ghp_" + "a1" * 18 + "\n")
        for shell in SHELLS:
            self.assertEqual(self.pack(shell, folder, f"p-{shell}"),
                             (1, "refused: these files have what looks like a key or token: deploy/notes.txt; "
                                 "nothing was packed\n"))
        self.assertEqual(sorted(p.name for p in self.tmp.glob("p-*")), [])

    def test_a_plain_name_only(self):
        for shell in SHELLS:
            self.assertEqual(self.pack(shell, self.work, "../x"),
                             (1, "stopped: NAME is a plain name, like q3-report\n"))


class Iii027Mixin:
    """The same, answering as iii 0.27 does: errors on one compact line, and a `warning:` line on stderr before
    every answer (0.27 prints one when a function's request schema is late), which must not reach a JSON parse."""

    STYLE = "0.27"
    WARN = True


class DiscoveryTests027(Iii027Mixin, DiscoveryTests):
    pass


class BucketListTests027(Iii027Mixin, BucketListTests):
    pass


class UploadTests027(Iii027Mixin, UploadTests):
    pass


@unittest.skipUnless(shutil.which("jq"), "needs jq")
class LinkFormatTests(unittest.TestCase):
    def test_the_jq_link_matches_the_app_format(self):
        """Both copies of the link program against tests/storage-links-format.tsv (the app's D16 grammar)."""
        text = (SKILLS / "iii-storage" / "SKILL.md").read_text()
        programs = re.findall(r"jq -rn --arg b \"\$[^\"]+\" --arg k \"\$[^\"]+\" '(.*?)'", text, re.S)
        self.assertEqual(len(programs), 2)
        self.assertEqual(len({" ".join(program.split()) for program in programs}), 1)
        rows = [line.split("\t") for line in (Path(__file__).parent / "storage-links-format.tsv")
                .read_text(encoding="utf-8").splitlines() if line and not line.startswith("#")]
        self.assertGreater(len(rows), 10)
        for bucket, key, link in rows:
            key = key.replace("\\t", "\t")
            with self.subTest(key=key):
                got = subprocess.run(["jq", "-rn", "--arg", "b", bucket, "--arg", "k", key, programs[0]],
                                     capture_output=True, text=True, check=True).stdout
                self.assertEqual(got, link + "\n")


if __name__ == "__main__":
    unittest.main()
