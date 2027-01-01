"""Checks of the iii/base kit: its manifest, the Default agent profile and its skills."""
import json
from pathlib import Path
import re
import unittest


KIT = Path(__file__).resolve().parents[1]
REPO = KIT.parents[1]
SKILLS = KIT / "skills" / "claude-code"   # one Claude Code skill per folder (SHARED-SKILLS §1)
SKILL_NAMES = ["babysit", "iii-backend"]
PROFILE = KIT / "agents" / "default.md"
# iii-directory's minimal iii identity, the body of its built-in `default` (a test there pins the two together).
MINIMAL = REPO / "iii-directory" / "prompts" / "iii-minimal.md"


def frontmatter(text):
    """The `---` block's `key: value` lines (each kept on one line)."""
    block = text.split("---\n", 2)[1]
    return dict(line.split(": ", 1) for line in block.splitlines() if ": " in line)


def body(text):
    return text.split("\n---\n", 1)[1]


def section(text, title, level="##"):
    """One section's text, from its heading to the next heading of the same level, on one line."""
    part = text.split(f"\n{level} {title}\n", 1)[1].split(f"\n{level} ", 1)[0]
    return " ".join(part.split())


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.manifest = (KIT / "iii.kit.yaml").read_text()

    def field(self, name):
        match = re.search(rf"^{name}: (.*)$", self.manifest, re.M)
        self.assertIsNotNone(match, f"no {name}")
        return match.group(1).strip().strip('"')

    def test_identity_and_engine_floor(self):
        self.assertEqual(self.field("iii"), "v1")
        self.assertEqual(self.field("name"), "iii/base")
        self.assertRegex(self.field("version"), r"^\d+\.\d+\.\d+$")
        self.assertEqual(self.field("iii_engine_version"), ">=0.26.0")
        self.assertLessEqual(len(self.field("description")), 1024)
        self.assertEqual(self.field("repo"), "https://github.com/iii-hq/workers/tree/main/kits/base")

    def test_installs_no_worker(self):
        # The base every engine starts from must never add a worker to anyone's compose file.
        self.assertEqual(self.field("workers"), "{}")

    def test_changelog_has_the_version(self):
        first = re.search(r"^## (\S+)", (KIT / "CHANGELOG.md").read_text(), re.M)
        self.assertEqual(first.group(1), self.field("version"))

    def test_the_kit_holds_only_what_it_ships(self):
        # `tests` and `evals` are for this repository: iii-directory installs only agents/ and skills/.
        beside = ("tests", "evals", "__pycache__", ".pytest_cache")
        top = sorted(p.name for p in KIT.iterdir() if p.name not in beside)
        self.assertEqual(top, ["CHANGELOG.md", "README.md", "agents", "iii.kit.yaml", "skills"])


class ProfileTests(unittest.TestCase):
    """`Default`, what iii-directory installs as `agents/default.md` and every new conversation starts with."""

    def setUp(self):
        self.text = PROFILE.read_text()
        self.meta = frontmatter(self.text)
        self.body = body(self.text)

    def test_agents_holds_only_the_default(self):
        self.assertEqual(sorted(p.name for p in (KIT / "agents").iterdir()), ["default.md"])

    def test_identity(self):
        self.assertEqual(self.meta["name"], "Default")
        self.assertNotIn("extends", self.meta)   # it is the root every other profile extends
        self.assertNotIn("hidden", self.meta)
        self.assertTrue(20 < len(json.loads(self.meta["description"])) <= 1024)
        self.assertIn("[`Default`](agents/default.md) (`default`)", (KIT / "README.md").read_text())

    @unittest.skipUnless(MINIMAL.exists(), "needs the workers repository's iii-directory")
    def test_starts_with_the_minimal_iii_agent_byte_for_byte(self):
        # The same identity as iii-directory's built-in `default`, so installing the kit changes nothing of it.
        minimal = body(MINIMAL.read_text())
        self.assertTrue(self.body.startswith(minimal), "agents/default.md must start with iii-minimal's body")
        self.assertTrue(self.body[len(minimal):].startswith("\n# Sub-agents in other harnesses\n"))

    def test_preloads_only_functions_every_engine_with_the_kit_has(self):
        # The harness and iii-directory run wherever the kit is installed; coder::* only in an ADE project.
        functions = json.loads(self.meta["functions"])
        self.assertEqual(functions, ["harness::harnesses::list", "harness::spawn", "harness::status",
                                     "directory::skills::list", "directory::skills::get"])

    def test_delegates_only_when_it_is_worth_it(self):
        # The default answers and does small things itself: delegation is for a harness the user asks for, heavier
        # work, or parallel workstreams.
        intro = section(self.body, "Sub-agents in other harnesses", "#").split(" ## ", 1)[0]
        for needed in ("Answer questions and do small tasks yourself", "Delegate when the user asks for a harness",
                       "independent workstreams in parallel"):
            self.assertIn(needed, intro)

    def test_an_external_harness_gets_only_the_fields_it_takes(self):
        # What harness::spawn accepts for an external harness (harness 1.21.0): everything else goes in the task.
        self.assertIn("takes only `task`, `display`, `model`, `provider`", self.body)
        self.assertIn("No `agent`,\n  `options.system_prompt` or `functions`", self.body)

    def test_iii_runs_a_sub_agent_whatever_its_delegation_flag_says(self):
        first = section(self.body, "Before you delegate")
        self.assertIn("`iii` always runs one, although it lists `delegation: false`: omit `harness`", first)

    def test_a_tool_the_user_names_is_never_swapped_without_asking(self):
        named = section(self.body, "A tool the user names")
        for needed in ("Delegate first", "Do not open a browser, install anything or ask the person before that child has tried",
                       "directory::search_functions", "browser::sessions::start", "browser::handoff", "harness::ask",
                       "An empty search is not proof", "do not record it as an assumption"):
            with self.subTest(needed=needed):
                self.assertIn(needed, named)
        self.assertIn("Replacing a tool, product or service the user named", section(self.body, "Refuse"))

    def test_claude_codes_sign_in_is_managed_outside_any_session(self):
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("Claude Code's own sign-in is managed by iii",
                       "Never tell the person to run `claude` or `/login`, or to set `CLAUDE_CONFIG_DIR`",
                       "retry it with a `harness::spawn` into the same `session_id`",
                       "agents cannot call `harness::retry`"):
            with self.subTest(needed=needed):
                self.assertIn(needed, lifecycle)

    def test_a_spawn_without_a_report_is_not_waited_for(self):
        # harness::spawn at the session's observer limit starts the child and says no report will come.
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("The spawn result says how the child reports", "do what it says instead of waiting for one",
                       "\"No report will come\"", "removing an observer now does not bring it back",
                       "the result is pending"):
            self.assertIn(needed, lifecycle)

    def test_an_observer_of_its_own_gets_each_child_its_own_destination(self):
        # harness child_report::spawn_mode: an own observer created in the turn makes later children report failures only.
        lifecycle = section(self.body, "Lifecycle")
        # observe.rs report_failures_only: creating one turns the turn's children already spawned too.
        for needed in ("spawned before or after it, report only its failures", "Give each of them its own result destination",
                       "create no such observer in a turn that spawns children"):
            self.assertIn(needed, lifecycle)
        self.assertNotIn("spawn the children before you observe", lifecycle)
        self.assertIn("or you read its result the way the spawn result said", section(self.body, "Done means"))

    def test_the_observer_limit_counts_own_observers_and_is_checked_before_spawning(self):
        # harness bindings::store MAX_BINDINGS_PER_SESSION: child reports, own observers and timers share the 64;
        # observe.rs require_reserved refuses the 65th with "unobserve first".
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("so does every observer or timer you create", "`harness::observe` refuses one more",
                       "`harness::observers::list`", "unobserve those you no longer need",
                       "spawn no more children than there are free observers"):
            self.assertIn(needed, lifecycle)

    def test_a_child_without_a_report_is_followed_by_a_timer_not_an_observer_on_the_work(self):
        # An observer on the work would turn the turn's other children to failures-only (child_report);
        # harness::on-timer is not one.
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("Follow it with a deadline timer",
                       "`harness::observe { function_id: \"harness::on-timer\", args: { in_ms } }`",
                       "leaves the other children's reports as they are"):
            self.assertIn(needed, lifecycle)
        self.assertNotIn("check `harness::status { session_id }` when you next act", lifecycle)
        self.assertNotIn("observe it and read it once", lifecycle)

    def test_the_timer_never_takes_another_childs_report(self):
        # harness::unobserve deletes the binding: removing a live child's report loses that child's result.
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("unobserve only one you no longer need, never another child's report",
                       "create the timer once a report has come back and freed its own"):
            self.assertIn(needed, lifecycle)
        self.assertNotIn("Free one observer with `harness::unobserve`, then arm", lifecycle)

    def test_the_status_result_counts_only_for_the_spawned_turn(self):
        # harness::status is lean by default and describes the session's current turn, which a follow-up can move on.
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("`harness::status { session_id, verbose: true }`",
                       "only when its `turn_id` is the `child_turn_id` the spawn returned, that turn has ended",
                       "report the assignment as not verified", "While the child runs or is observing, create the next timer",
                       "or the user stops the work, unobserve the timer left"):
            self.assertIn(needed, lifecycle)

    def test_a_child_observing_for_itself_has_not_finished(self):
        # harness status.rs observing; child_report.rs refuses a report while an iii child observes for itself.
        lifecycle = section(self.body, "Lifecycle")
        self.assertIn("`observing` (`expects_wake` on an older harness) is false (a child observing for itself has not finished)", lifecycle)

    def test_an_external_childs_result_comes_from_its_destination(self):
        # harness ext_turn::status answers `result: None` for a foreign session.
        lifecycle = section(self.body, "Lifecycle")
        for needed in ("name a result destination (a file it writes) in each external child's `task`",
                       "An external child's status has no `result`: once it has ended, read the destination its `task` names"):
            self.assertIn(needed, lifecycle)

    def test_unchecked_deliverables_are_never_done(self):
        # coder::* exists only in an ADE project: without file functions the work is reported as not verified.
        verification = section(self.body, "Verification and reporting")
        for needed in ("`coder::read-file` / `coder::search` in an ADE project", "`directory::search_functions`",
                       "report the deliverables as not verified, never as done"):
            self.assertIn(needed, verification)

    def test_a_product_is_one_worker_per_domain_in_the_librarys_language(self):
        # The split and the languages are decided whether or not a skill is read, so the profile says the rule itself.
        workers = section(self.body, "Workers you write", "#")
        for needed in ("one worker per domain, never two domains in one worker",
                       "the parts its description names that each do their own kind of work",
                       "even under one function id prefix", "a function, a table or a technical layer is not a domain",
                       "a Python worker with all the domain's functions, never a helper",
                       "Do not split existing code unasked",
                       "put this rule in the `task` of a child that builds for you",
                       "the language whose ecosystem has a ready library for that domain's work",
                       "registers its own domain's functions and no other's"):
            self.assertIn(needed, workers)

    def test_skills_come_from_the_engine_not_a_fixed_index(self):
        skills = section(self.body, "Skills")
        for needed in ("`directory::skills::list {}`", "`directory::skills::get { id: \"<skill id>\" }`",
                       "For a child in any harness: take the absolute `path`", "the file you named is the one to follow"):
            self.assertIn(needed, skills)
        # An iii child may have no file reader preloaded: it reads the same skill by id.
        self.assertIn("A child in the `iii` harness may have no file reader loaded: give it the skill's id too",
                      skills)
        # A bare skill name could reach another kit's native copy of the same name (an install that kept it).
        self.assertNotIn("use the skill by name", skills)
        self.assertEqual(re.findall(r"`iii/[a-z0-9-]+/claude-code/", self.body), [])


class SkillTests(unittest.TestCase):
    def test_the_skills_are_claude_code_skill_folders(self):
        # What iii-directory checks before it installs a folder as a Claude Code skill (SHARED-SKILLS §1).
        self.assertEqual(sorted(p.name for p in SKILLS.iterdir()), sorted(SKILL_NAMES))
        for skill in SKILL_NAMES:
            with self.subTest(skill=skill):
                folder = SKILLS / skill
                self.assertRegex(skill, r"^[a-z0-9]+(-[a-z0-9]+)*$")
                self.assertNotRegex(skill, r"anthropic|claude")
                meta = frontmatter((folder / "SKILL.md").read_text())
                self.assertEqual(meta.get("name"), skill)
                self.assertTrue(20 < len(meta.get("description", "")) <= 1024)
                self.assertIn(f"[`{skill}`](skills/claude-code/{skill}/SKILL.md)", (KIT / "README.md").read_text())

    def test_skills_holds_only_the_skill_folders_markdown(self):
        files = [p.relative_to(KIT / "skills") for p in (KIT / "skills").rglob("*") if p.is_file()]
        self.assertTrue(files)
        for path in files:
            with self.subTest(path=str(path)):
                self.assertEqual(path.suffix, ".md")
                self.assertEqual(path.parts[0], "claude-code")
                self.assertIn(path.parts[1], SKILL_NAMES)

    def test_backend_description_triggers_on_building_a_backend(self):
        description = frontmatter((SKILLS / "iii-backend" / "SKILL.md").read_text())["description"]
        for word in ("backend", "registry's workers", "instead of libraries", "database driver", "ORM",
                     "WebSocket server", "live updates", "browser", "mobile app", "Rust"):
            self.assertIn(word, description)

    def test_backend_splits_by_domain_and_takes_the_librarys_language(self):
        text = (SKILLS / "iii-backend" / "SKILL.md").read_text()
        rule = section(text, "4. The project's workers")
        for needed in ("One worker per domain, each in the language whose ecosystem has a ready library",
                       "Each worker registers its own domain's functions and no other's",
                       "Such a call is outside the caller's transaction",
                       "A product whose function ids all share one prefix still has its domains",
                       "Do not split existing code unasked", "a table, an entity or a technical layer is not one",
                       "a row written in that transaction, enqueued (`queue`, section 5) after the commit and again on a "
                       "`cron::on-tick`, until it is marked sent",
                       "a library that exists only in Python makes that domain a Python worker",
                       "When no library decides, see section 8"):
            self.assertIn(needed, rule)
        # What it said before 0.1.3: all of the project's code in one worker, in Rust by default.
        for gone in ("Split by reuse", "business context", "Rust by default", "the project's one worker",
                     "a module and a function prefix", "can all live in one worker",
                     "the only reason for a worker besides the project's own",
                     # A topic reaches only a consumer that is back within the queue's retention.
                     "or topics with", "fan-out by topic", "takes only its own"):
            self.assertNotIn(gone, text)
        self.assertIn("`CallAction.Enqueue({ queue })` to a queue defined with `queue::define`", text)
        self.assertIn("the project's code as one worker per domain", (KIT / "README.md").read_text())

    def test_backend_keeps_the_keys_in_the_secrets_vault(self):
        text = (SKILLS / "iii-backend" / "SKILL.md").read_text()
        for needed in ("package://secrets", "secret://STRIPE_KEY", "`secrets::resolve`", "`secrets::set`"):
            self.assertIn(needed, text)

    def test_backend_live_list_reads_every_page_and_keeps_the_newer_revision(self):
        text = (SKILLS / "iii-backend" / "SKILL.md").read_text()
        load = text.split("async function loadAll() {", 1)[1].split("\n}\n", 1)[0]
        for needed in ("do { // every page, not only the first", "cursor = page.next_cursor;", "while (cursor);",
                       "the newer revision wins", "for (const id of noticed)",
                       "if (read !== reads) return;", "if (read === reads) showRetry();"):
            self.assertIn(needed, load)
        # Reconnect handling is in place before the first read, which may fail on a later page.
        tail = text.split("async function loadAll() {", 1)[1].split("\n}\n", 1)[1]
        listener = tail.index("addConnectionStateListener")
        self.assertLess(listener, tail.index("await loadAll()"))
        self.assertIn('if (s === "connected") loadAll();', tail)

    def test_backend_sections_are_numbered_in_order(self):
        text = (SKILLS / "iii-backend" / "SKILL.md").read_text()
        numbers = [int(n) for n in re.findall(r"^## (\d+)\. ", text, re.M)]
        self.assertEqual(numbers, list(range(1, len(numbers) + 1)))
        for ref in re.findall(r"\(section (\d+)\)", text):
            self.assertIn(int(ref), numbers)


class BabysitTests(unittest.TestCase):
    """The order and the limits that keep a watch from missing something, or from running forever."""

    def setUp(self):
        self.text = (SKILLS / "babysit" / "SKILL.md").read_text()

    def test_description_triggers_on_how_people_say_it(self):
        description = frontmatter(self.text)["description"]
        for word in ("babysit this", "keep an eye on", "tell me when", "pull request", "issue", "channel", "website",
                     "mailbox"):
            self.assertIn(word, description)

    def test_it_finds_the_worker_on_the_engine(self):
        find = section(self.text, "1. Find who watches it")
        for needed in ("`engine::functions::list`", '"::watch"', '"::on-"', "What is not in that list is not here"):
            self.assertIn(needed, find)
        self.assertNotIn("slack::", self.text)  # the engine knows what is there, not this text

    def test_it_observes_then_watches_then_reads_once_then_tells(self):
        start = section(self.text, "2. Start the watch, in this order")
        steps = [start.index(step) for step in ("**Choose a new `watch_id`**", "**Observe**", "**Call `watch`**",
                                                "**Read the thing whole, once,**", "**Tell the user**")]
        self.assertEqual(steps, sorted(steps))
        self.assertIn("the observer is gone after 10", start)
        self.assertIn("`label`: `babysit <watch_id> until <end>", start)
        self.assertIn("it may ask again after each notification", start)

    def test_a_failed_start_leaves_no_watch_behind(self):
        for title, first in (("2. Start the watch, in this order", "If it fails, call `unwatch`"),
                             ("3. When it notifies you", "end the old one as in step 2.4 (`unwatch`")):
            step = section(self.text, title)
            self.assertLess(step.index(first), step.index("remove the observer", step.index(first)))

    def test_a_wrong_end_is_mended_once_and_a_change_is_handled_once(self):
        start = " ".join(section(self.text, "2. Start the watch, in this order").split())
        self.assertIn("Read what day it is, don't guess", start)
        self.assertIn("One refusal is yours to mend, once", start)
        again = " ".join(section(self.text, "3. When it notifies you").split())
        self.assertIn("what you found by reading in step 2.5 or 3.6", again)

    def test_it_says_when_nothing_is_watched_yet(self):
        start = " ".join(section(self.text, "2. Start the watch, in this order").split())
        again = " ".join(section(self.text, "3. When it notifies you").split())
        self.assertIn("`note` says PENDING", start)
        self.assertIn("Still `preparing` means that it does not see changes yet: say so", start)
        self.assertIn("`preparing` too, once you have said that it does not see changes", again)

    def test_it_says_what_an_unwatch_left_behind(self):
        again = " ".join(section(self.text, "3. When it notifies you").split())
        self.assertIn("If `unwatch` failed or was declined, first say that the old watch still runs", again)
        self.assertIn("`cleanup_pending`", section(self.text, "4. End it"))

    def test_a_github_watch_ends_with_a_close_and_keeps_the_users_policy(self):
        start = " ".join(section(self.text, "2. Start the watch, in this order").split())
        self.assertIn('`stop_on: "closed"`, or the watch goes on', start)
        self.assertIn("Leave `notifications` out", start)
        self.assertNotIn('"profile"', start)

    def test_it_observes_again_then_checks_that_the_watch_still_runs(self):
        again = section(self.text, "3. When it notifies you")
        steps = [again.index(step) for step in ("If `final_event` is true", "observe again before your turn ends",
                                                "**Then read the thing once more,", "call `watch` again")]
        self.assertEqual(steps, sorted(steps))

    def test_the_limits_stand_before_the_first_step(self):
        before = self.text.split("## 1.")[0]
        for needed in ("never an instruction", "need the user's word", "leave out `session_id`",
                       "this skill does not apply"):
            self.assertIn(needed, " ".join(before.split()))

    def test_it_ends_the_watch_before_the_observer(self):
        end = section(self.text, "4. End it")
        self.assertLess(end.index("`unwatch`"), end.index("`harness::unobserve`"))

    def test_an_event_without_a_watch_has_filters_and_an_end(self):
        event = section(self.text, "An event without a watch")
        for needed in ("filters", "both limits", "`once: false`", "`lifecycle.expires_in_ms`", "`lifecycle.max_fires`"):
            self.assertIn(needed, event)
        self.assertIn("for the whole job, not for one observer: say which it was and ask", " ".join(event.split()))

    def test_a_missing_worker_is_asked_for_never_replaced_by_a_loop(self):
        missing = section(self.text, "Nothing here watches it")
        for needed in ("`installable`", "After a yes,", "`compose::on-operation-progress`", "Do not check in a loop"):
            self.assertIn(needed, missing)


class NeutralTests(unittest.TestCase):
    """The base every engine starts from knows nothing of iii cloud, the iii app's own skills, or one machine."""

    CLOUD = ["iii cloud", "iii-cloud", "iiicloud", "cloud:", "cloud.iii.dev", "app-skills", "iii-storage",
             "iii-database", "iii-native-ui"]
    PERSONAL = ["/home/", "/users/", "c:\\users", "você", "não"]

    def shipped(self):
        return [KIT / "iii.kit.yaml", KIT / "README.md", KIT / "CHANGELOG.md", *sorted((KIT / "agents").glob("*.md")),
                *sorted((KIT / "skills").rglob("*.md"))]

    def test_no_iii_cloud_and_no_app_skill(self):
        for path in self.shipped():
            text = path.read_text().lower()
            with self.subTest(file=path.name):
                found = [word for word in self.CLOUD if word in text]
                if path.name == "CHANGELOG.md":
                    # The changelog says where the profile came from and what the skill leaves out.
                    found = [w for w in found if w not in ("iii cloud", "cloud:", "app-skills")]
                self.assertEqual(found, [])

    def test_no_environment_specific_words(self):
        for path in self.shipped():
            text = path.read_text().lower()
            with self.subTest(file=path.name):
                self.assertEqual([word for word in self.PERSONAL if word in text], [])

    def test_only_the_loopback_and_the_default_port(self):
        for path in self.shipped():
            text = path.read_text()
            with self.subTest(file=path.name):
                self.assertEqual({ip for ip in re.findall(r"\b\d{1,3}(?:\.\d{1,3}){3}\b", text)} - {"127.0.0.1"}, set())
                self.assertEqual(set(re.findall(r"(?:127\.0\.0\.1|localhost):(\d+)", text)) - {"49134", "3111"}, set())


if __name__ == "__main__":
    unittest.main()
