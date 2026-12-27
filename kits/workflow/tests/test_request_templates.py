import copy
import json
from pathlib import Path
import re
import unittest


KIT = Path(__file__).resolve().parents[1]
# The workflow worker's tests drive these same requests (tests/orchestration.rs), so the kit's text and the worker
# cannot drift: what the kit tells a lead to send is what the worker was proven to run.
CRATE = KIT.parents[1] / "workflow"
FIXTURE = CRATE / "tests/fixtures/kit_requests.json"
CARD = ("One report that answers the goal from the done results: every claim cites its ticket as [KEY], disagreements "
        "are named, nothing no input supports. `evidence` holds one bare ticket key per ticket the report uses.")
GOAL = "Compare the latency of the two API clients"
ITEMS = [{"key": "KAN-8", "title": "Client A latency",
          "result": "Client A answers in 40 ms at p95; the benchmark log shows it."},
         {"key": "KAN-9", "title": "Client B latency",
          "result": "Refuted: client B does not answer under 50 ms; the benchmark shows 180 ms at p95."}]
SEARCH_GOAL = "API handlers that use a request field without validating it"
ANGLES = ["handlers", "middleware", "tests"]
FUNCTIONS = "coder::search, coder::read-file"
# Slots inside a JSON string take the text; the others take a JSON value. attempts = 2, so max_repeats is 1.
TEXT_SLOTS = {"<run>": "wf-kan-7-a1b2c3", "<goal, ≤60 chars>": GOAL, "<the goal, verbatim>": GOAL, "<R>": "KAN-7",
              "<S>": "KAN-10", "<work model>": "work-model", "<check model>": "check-model", "<deadline_min>": "30",
              "<verify_deadline_min>": "20", "<the Synthesize card>": json.dumps(CARD)[1:-1]}
VALUE_SLOTS = {"<the done items>": ITEMS, "<(deadline_min + 2) × 60000>": 1920000,
               "<(verify_deadline_min + 2) × 60000>": 1320000, "<attempts − 1>": 1}
# The search: three angles, no history, dry_rounds 2 and no max_rounds; `<n>` is filled per request below.
SEARCH_TEXT = {**TEXT_SLOTS, "<goal, ≤60 chars>": SEARCH_GOAL, "<the goal, verbatim>": SEARCH_GOAL,
               "<last 6 chars of your session id>": "a1b2c3", "<subject>": "api handlers", "<Functions>": FUNCTIONS}
SEARCH_VALUES = {"<K>": 3, "<known>": [], "<the angles>": ANGLES, "<dry passes>": 2, "<repeats>": 100,
                 "<(deadline_min + 2) × 60000>": 1920000, "<(verify_deadline_min + 2) × 60000>": 1320000}
# Each template, by the line that opens it, and the fixture entry it must equal.
SYNTH = {"With attempts of 2 or more:": "synth-checked", "With attempts=1 ": "synth-checked-one-attempt"}
DISCOVER = {"The search:": "discover", "**Judged**, ": "discover-judged"}
MERGE = "the same request with this merged in, its nodes added to `nodes` and its other keys set."
JUDGED = re.compile(r'JUDGED is VERDICT with `"(\w+)":(\{[^`]*\})` added to `properties` and `"\1"` added last to '
                    r'`required`\.')


class RequestTemplateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.synth = (KIT / "agents/workflow-synth.md").read_text()
        cls.discover = (KIT / "agents/workflow-discover.md").read_text()
        program = (KIT / "agents/workflow-run.md").read_text()
        cls.named = {"DL": json.loads(program.split("Lead deny list DL:", 1)[1].split("```json\n", 1)[1].split("\n", 1)[0]),
                     "WORK": json.loads(program.split("- WORK = `", 1)[1].split("`", 1)[0]),
                     "VERDICT": json.loads(program.split("- VERDICT = `", 1)[1].split("`", 1)[0])}

    def fixture(self):
        if not FIXTURE.exists():
            # Beside the workflow crate a missing fixture is a rename on the worker side: fail, so kit and worker never
            # drift unseen. Only a checkout of the kit alone skips.
            self.assertFalse(CRATE.is_dir(), f"{FIXTURE} is missing beside the workflow crate")
            self.skipTest(f"{FIXTURE} is not in this checkout: the kit is tested apart from the workflow worker")
        return json.loads(FIXTURE.read_text())

    def templates(self, text, openings):
        blocks = dict(re.findall(r"^([^\n]*)\n```json\n(.*?)\n```$", text, re.M | re.S))
        found = {}
        for opening, name in openings.items():
            matches = [block for line, block in blocks.items() if line.startswith(opening)]
            self.assertEqual(len(matches), 1, opening)
            found[name] = matches[0]
        self.assertEqual(len(blocks), len(openings), "every request of the file is tested")
        return found

    def fill(self, template, text_slots=TEXT_SLOTS, value_slots=VALUE_SLOTS, schemas=None):
        schemas = schemas or self.named
        for slot, text in text_slots.items():
            template = template.replace(slot, text)
        for slot, value in value_slots.items():
            template = template.replace(slot, json.dumps(value))
        template = template.replace('"deny":DL}', '"deny":' + json.dumps(self.named["DL"]) + "}")
        for name, schema in schemas.items():
            template = template.replace('"schema":' + name + ",", '"schema":' + json.dumps(schema) + ",")
        self.assertIsNone(re.search(r"<[^<>]*>|\bDL\b|\bWORK\b|\bVERDICT\b|\bJUDGED\b", template),
                          "a slot the table does not fill")
        return json.loads(template)

    def searches(self):
        """The two requests of workflow-discover, filled; the judged one is the session's second search."""
        templates = self.templates(self.discover, DISCOVER)
        plain = self.fill(templates["discover"].replace("<n>", "1"), SEARCH_TEXT, SEARCH_VALUES)
        judged = self.fill(templates["discover"].replace("<n>", "2"), SEARCH_TEXT, SEARCH_VALUES)
        # JUDGED and the judged request are built as the file's sentences say, word for word.
        match = JUDGED.search(self.discover)
        self.assertIsNotNone(match, "the JUDGED sentence")
        schema = copy.deepcopy(self.named["VERDICT"])
        schema["properties"][match[1]] = json.loads(match[2])
        schema["required"].append(match[1])
        self.assertIn(MERGE, self.discover)
        merged = self.fill(templates["discover-judged"], SEARCH_TEXT, SEARCH_VALUES, {"JUDGED": schema})
        judged["nodes"].update(merged.pop("nodes"))
        judged.update(merged)
        return {"discover": plain, "discover-judged": judged}

    def test_each_template_equals_its_fixture_request(self):
        fixture = self.fixture()
        # The tables above fill each slot with the fixture's own value.
        slots = fixture["slots"]
        self.assertEqual({key: slots[key] for key in ("<run>", "<goal>", "<R>", "<S>", "<work model>", "<check model>",
                                                      "<deadline_min>", "<verify_deadline_min>", "<the Synthesize card>",
                                                      "<search goal>", "<angles>", "<K>", "<Functions>")},
                         {"<run>": TEXT_SLOTS["<run>"], "<goal>": GOAL, "<R>": "KAN-7", "<S>": "KAN-10",
                          "<work model>": "work-model", "<check model>": "check-model", "<deadline_min>": 30,
                          "<verify_deadline_min>": 20, "<the Synthesize card>": CARD, "<search goal>": SEARCH_GOAL,
                          "<angles>": ANGLES, "<K>": 3, "<Functions>": FUNCTIONS})
        synth = self.templates(self.synth, SYNTH)
        searches = self.searches()
        self.assertEqual(set(synth) | set(searches), set(fixture["requests"]))
        for name, template in synth.items():
            request = fixture["requests"][name]
            self.assertEqual(request["input"]["items"], ITEMS, name)
            self.assertEqual(self.fill(template), request, name)
        for name, request in searches.items():
            self.assertEqual(request, fixture["requests"][name], name)

    def test_the_ticket_card_is_the_card_the_check_reads(self):
        # The card on the Synthesize ticket and the card in the reviewer's task are one text.
        self.assertIn("\n> " + CARD + "\n", self.synth)
        for template in self.templates(self.synth, SYNTH).values():
            self.assertEqual(template.count("<the Synthesize card>"), template.count('"profile":"workflow-verifier-synth"'))

    def test_every_profile_a_template_names_exists(self):
        for template in [*self.templates(self.synth, SYNTH).values(), *self.templates(self.discover, DISCOVER).values()]:
            for profile in re.findall(r'"profile":"([a-z0-9_-]+)"', template):
                head = (KIT / f"agents/{profile}.md").read_text().split("\n---\n", 1)[0].splitlines()
                self.assertIn("hidden: true", head, profile)


if __name__ == "__main__":
    unittest.main()
