import json
from pathlib import Path
import re
import unittest


KIT = Path(__file__).resolve().parents[1]
LOAD = 'directory::agents::get {"id":"workflow-discover"}'


def agent(name):
    return (KIT / f"agents/{name}.md").read_text()


class DiscoverTests(unittest.TestCase):
    """The search repeated until it finds nothing new: one assert per rule of workflow-discover and its pointers."""

    @classmethod
    def setUpClass(cls):
        cls.discover = agent("workflow-discover")
        cls.authoring = agent("workflow-authoring")
        cls.annex = agent("workflow-run")

    def test_only_the_lean_path_loads_it_on_its_args_or_words(self):
        # One Shapes line in authoring, ending in the load; nothing else of the kit names the file to load.
        self.assertIn("\n**A search for things nobody has listed yet** (`discovery=until_dry`, or the person's "
                      "own words ask for every one, all of them, or to go on until nothing new turns up): "
                      f"`workflow-discover`, loaded before you write the request with `{LOAD}`, called directly.\n",
                      self.authoring)
        for path in (KIT / "agents").glob("*.md"):
            self.assertEqual(path.read_text().count(LOAD), path.name == "workflow-authoring.md", path.name)
        self.assertNotIn("discover", agent("workflow"))
        # D4: no other prompt carries the search's loop.
        for path in (KIT / "agents").glob("*.md"):
            if path.name != "workflow-discover.md":
                self.assertNotIn("quiet_passes", path.read_text(), path.name)
        self.assertIn("when the args carry `discovery=until_dry` or the person's own words ask for every one, all of "
                      "them, or to go on until nothing new turns up.", self.discover)

    def test_a_board_run_keeps_its_discover_ticket_to_one_pass(self):
        self.assertIn("round 1 is a single `Discover:` ticket of one pass; add 1 to max_rounds when it is set. A list the "
                      "scout produced is the plan's input, never a ticket. With `discovery=until_dry`, the report says "
                      "`discovery was not applied: the program's Discover ticket is one pass`.", self.annex)

    def test_an_empty_pass_found_nothing_and_no_finder_said_more_or_failed(self):
        self.assertIn("A pass is empty when that count is 0: nothing new, no finder that said more, no finder that failed. "
                      "The search ends after `<dry passes>` empty passes in a row, or at once when no finder of a pass answered "
                      "(`pass_failed`).", self.discover)
        self.assertIn("count the new items plus each finder that answered `more: true` or failed.", self.discover)
        self.assertIn("(the seed and each earlier pass, rejected items included), by id with case and spacing folded",
                      self.discover)

    def test_the_passes_come_from_the_person_or_the_workers_maximum(self):
        # D2: no ceiling of the kit's own. 100 is the worker's maximum and is called that, never a guard or a limit.
        self.assertIn("- `<repeats>`: max_rounds − 1, at least 1, when the person set max_rounds; else 100, the worker's "
                      "maximum. `<dry passes>`: dry_rounds (default 2), at most `<repeats>` + 1 (lowered: `dry after <dry "
                      "passes> empty passes (<dry_rounds> asked)`).", self.discover)
        self.assertNotRegex(self.discover, r"(?i)\bguard\b|limit of the kit")
        self.assertIn('"quiet_passes":<dry passes>,"max_repeats":<repeats>}', self.discover)
        # The timer is the authoring cap, not a number of this file: the passes are not known in advance.
        self.assertIn('The timer (After the start) takes `"in_ms":604800000`, its cap', self.discover)

    def test_the_request_is_exact_and_only_the_sessions_tolerate_a_failure(self):
        self.assertIn("**The request** is exact: the key lists and node rules of `workflow-authoring`'s The request do not "
                      "apply to it.", self.discover)
        self.assertIn("Only `find` and `judge` carry `on_error`: a failed function step fails the run, so `last_done` keeps "
                      "the last whole pass.", self.discover)
        self.assertEqual(self.discover.count('"on_error":"continue"'), 2)

    def test_the_finder_is_told_what_is_known_how_to_name_an_item_and_to_say_more(self):
        self.assertIn("An id names the thing found (`POST /users handler`), never what is wrong with it", self.discover)
        task = re.search(r'"task":"(Mode: work\. Search from the angle in fanout_item\.[^"]*)"', self.discover)[1]
        for part in ("fanout_item", "every item known so far: answer only items in neither",
                     "each id a few words that name it", "Answer more: true when you stopped before you had looked "
                     "everywhere."):
            self.assertIn(part, task)

    def test_the_findings_are_judged_only_when_the_person_asks(self):
        # D1: the check is optional; the honest label is not.
        self.assertIn("**Judged**, only when the person's own words ask to verify the findings:", self.discover)
        self.assertIn("Otherwise the report says the findings were not checked independently.", self.discover)
        self.assertIn("Not judged, or no `cover` result: `- **Coverage:** <the count of known> known, not checked "
                      "independently`.",
                      self.discover)

    def test_each_way_a_loop_ends_has_its_words_and_only_condition_is_dry(self):
        rows = dict(re.findall(r"^\| (`[a-z_]+`(?:, `[a-z_]+`)?) \| `([^`]+)` \|$", self.discover, re.M))
        self.assertEqual(rows, {"`condition`": "dry after <dry passes> empty passes",
                                "`max_repeats`": "not dry: pass limit",
                                "`node_cap`": "not dry: the run's size limit",
                                "`stall`": "not dry: stalled",
                                "`pass_failed`": "not dry: no finder answered in a pass, or a step failed",
                                "`run_ended`": "not dry: <the run's first node error, or stopped>"})
        # A cut search reads its history from the last whole pass.
        self.assertIn("always for `pass_failed` and `run_ended`, read it from the last whole pass: "
                      '`workflow::node-result {"run_id":"<run_id>","node_uid":"<last_done>"}` (`.result.value.known.value`',
                      self.discover)

    def test_the_report_says_how_it_ended_and_what_was_judged(self):
        self.assertIn("- `- **Search:** <passes> passes, <the table's words>; <the count of known> known`.", self.discover)
        self.assertIn("`- **Coverage:** <cover.value.expected> known, <expected minus the number of missing> judged: "
                      "<tally.value.pass> held, <tally.value.fail> rejected<, <the rest> unsure><; not judged: "
                      "<cover.value.missing>>`", self.discover)
        self.assertIn("as `rejected: <id>: <its first reason>`", self.discover)
        # A later continue rebuilds the list from the report's ids.
        self.assertIn("**The report** gives the known items, each as id, title and card, then:", self.discover)

    def test_a_search_that_was_not_dry_goes_on_only_on_a_typed_continue(self):
        # D5: nobody answers, so nothing more starts on its own; a new run is seeded with the known list.
        self.assertIn("Only on the person's typed `continue`: the same request again, `<n>` the next number and `<known>` "
                      "the known list read here (out of view: read again as above); its empty streak starts again. With nobody to answer, start nothing "
                      "more.", self.discover)
        self.assertIn('"input":{"known":<known>}', self.discover)

    def test_every_call_of_the_reading_is_written_whole(self):
        calls = re.findall(r"`((?:workflow::node-result|fp::pipe) (\{.*?\}))`", self.discover)
        self.assertEqual(len(calls), 5)
        for node in ("tally", "cover"):
            self.assertIn(f'`workflow::node-result {{"run_id":"<run_id>","node_uid":"{node}"}}`', self.discover)
        for call in calls:
            json.loads(re.sub(r'"<[^"<>]*>"', '"x"', call[1]))

    def test_readme_and_changelog_say_what_a_user_sees(self):
        readme = (KIT / "README.md").read_text()
        self.assertIn("| `discovery` | `once` | `until_dry` repeats a search the agent runs itself, with no ticket, until "
                      "`dry_rounds` passes in a row find nothing new;", readme)
        self.assertIn("| `dry_rounds` | 2 | with `discovery=until_dry`: the empty passes in a row that end the search |",
                      readme)
        for text in (readme, (KIT / "CHANGELOG.md").read_text()):
            self.assertIn("`max_rounds`, when you set it, caps the passes (`1` still allows two); with none set, the "
                          "workflow worker's own maximum of 100 repeats applies.", text)
        self.assertIn("A run of the program (`board=on`, `critic=on`, tickets) keeps its `Discover:` ticket to one pass",
                      readme)
        self.assertIn("`agents/workflow-discover.md` is not an agent either", readme)
        section = (KIT / "CHANGELOG.md").read_text().split("\n## 0.2.6\n", 1)[1].split("\n## 0.2.5\n", 1)[0]
        self.assertIn("- **A search can go on until it finds nothing new.**", section)
        self.assertIn("until `dry_rounds` passes in a row (2 by default) find nothing new.", section)
        self.assertIn("otherwise it says the findings were not checked independently.", section)
        self.assertNotRegex(section, r"\b(MOT|KAN)-\d")


if __name__ == "__main__":
    unittest.main()
