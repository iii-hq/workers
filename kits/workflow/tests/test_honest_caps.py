import json
from pathlib import Path
import re
import unittest


KIT = Path(__file__).resolve().parents[1]


def agent(name):
    return (KIT / f"agents/{name}.md").read_text()


def filled(literal):
    """A literal of the kit with its slots filled: a quoted slot becomes a string, a bare one a number."""
    return json.loads(re.sub(r"<[^<>]*>", "7", re.sub(r'"<[^"<>]*>"', '"wf-kan-7"', literal)))


class HonestCapsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.core = agent("workflow")
        cls.annex = agent("workflow-run")
        cls.authoring = agent("workflow-authoring")

    def test_the_default_requests_carry_no_new_key(self):
        # The soft ceiling stays as 0.2.5 wrote it. A goal-wide hard budget was built and taken out before release: in 5 of
        # 8 paid sessions the agent went on past its stop, so no prompt names the worker's keys for it.
        for text in (self.annex, self.authoring):
            self.assertIn('passes the ceiling `"max_total_tokens":<L, at least 1>` when budget_tokens is set', text)
            self.assertIn("never `max_cost_usd`: a node whose model has no price fails under it", text)
        for path in (KIT / "agents").glob("*.md"):
            for key in ("strict_limits", '"objective":', '"max_parallel":', "workflow::objective::raise"):
                self.assertNotIn(key, path.read_text(), f"{path.name}: {key}")

    # Gap 5: a cap says what it cut. The verifier family is frozen by the split test, so the node's task says it.

    def test_caps_say_what_they_cut(self):
        more = "If there are more, the last reason says more: N, N their number or unknown."
        patterns = agent("workflow-patterns")
        self.assertIn(f"New items: at most 5. {more}", patterns)
        self.assertIn(f"New items: at most <max_items − items created>. {more}", self.annex)
        self.assertIn("<, <n> not voted><, <n> more not listed>` (n: the critic's `more:` reason)", patterns)
        self.assertIn("`refuted: <title>: <reason>`, `undecided: <title>` or `not voted: <title>`", patterns)
        self.assertIn("<kept> of <found> findings kept<, <n> more not listed>` (n: the critic's `more:` reason)", self.annex)
        self.assertIn("A card with more than five inputs ends its reasons with KEY: more: N, N their number or unknown.",
                      self.annex)
        self.assertIn("- `more: <n>` changes nothing: the card's comment ends `, <n> more inputs not listed`.", self.annex)
        sources = "Add to checks: sources: N of M, the sources you opened of those the result cites."
        self.assertEqual((self.authoring.count(sources), self.annex.count(sources),
                          agent("workflow-list").count(sources)), (3, 1, 1))
        self.assertIn("each call or command and what it printed, at most five, `note:` lines left out, then its "
                      "`sources:` line;", self.annex)
        self.assertIn("each opened with its item, then one `sources: N of M` line, N and M summed over theirs.",
                      agent("workflow-list"))

    # Gap 8 and the cost: a ticket sent back, the redo table, an unknown cost.

    def test_a_ticket_sent_back_loses_its_outcome_label(self):
        replan = self.annex.split("**Replan** (a changed design or a dropped item)", 1)[1].split("\n", 1)[0]
        self.assertIn("A `done` item the change touches goes back to `todo` with `\"remove_labels\":O,\"pills\":[]` in its "
                      "update: a ticket sent back loses its outcome label in the same write.", replan)

    def test_the_synthesis_redoes_only_what_a_finding_names(self):
        synth = agent("workflow-synth")
        redo = synth.split("**Redo**", 1)[1]
        # No count of redos: the person's rounds and a verdict that must shrink end it.
        self.assertIn(" when the first table's last row holds, rounds are left, no user stop, block or budget stop came and, "
                      "after a redo, the verdict has fewer `reasons` than the one before it.", redo)
        self.assertNotIn("once per goal", redo)
        self.assertIn("**Redo**, only under synthesize=checked (the person asked for the check), when", synth)
        self.assertIn("Under synthesize=on, where the check was your own choice, start nothing: after its `Synthesis:` "
                      "line, Finish's `## Result` lists each reason as `- Would redo <the row's What runs again; the first "
                      "row: the synthesis>: <the reason>`.", redo)
        # A copied template keeps `<run>-synth`, which returns the first run: the redo names its own key.
        self.assertIn("its run labelled `synth-<k>` (key `<run>-synth-<k>`), k = 2, 3, … per redo.", redo)
        self.assertIn("settle the `Synthesize:` ticket by the first table,", redo)
        # Both cases sort the reasons, so the sort is not inside the checked-only paragraph.
        self.assertNotIn("Sort", redo)
        self.assertIn("\n\nSort the verdict's `reasons`:\n\n| What a reason finds |", synth)
        for row in ("| wording or an omission of the report | nothing after the run: its loop is that redo | none |",
                    "| an item's claim with no source, or one its source contradicts | that item, then the synthesis | "
                    '`kanban::ticket::update {"id":"<KEY>","status":"todo","remove_labels":O,"pills":[],"actor":"workflow",'
                    '"compact":true}`; its next `Retry:` line is that reason |',
                    "| a requirement of the goal no item worked | a new item, then the synthesis | create it as Step D "
                    "creates a new item |",
                    "| a goal the person changed | the items it touches, then the synthesis | Replan |"):
            self.assertIn(row, synth.split("Sort the verdict's `reasons`:", 1)[1].split("**Redo**", 1)[0])
        self.assertIn("run Step B for round N+1 with those tickets alone", redo)

    def test_every_row_of_the_synthesis_labels_has_its_whole_call(self):
        synth = agent("workflow-synth")
        call = ('{"id":"<S>","status":"<the row\'s lane>","remove_labels":O,"add_labels":["<the row\'s label>"],'
                '"pills":<pills>,"actor":"workflow","compact":true}')
        self.assertIn(f"The ticket settles with `kanban::ticket::update {call}`, pills "
                      '`[{"icon":"circle-help","text":"unverified"}]` with `unverified`, else `[]`, and its terminal '
                      "comment holds the claim's `result`, the whole report. Take the first row that holds:", synth)
        self.assertEqual(set(filled(call.replace(":O,", ':"O",'))),
                         {"id", "status", "remove_labels", "add_labels", "pills", "actor", "compact"})
        # Every row names a lane and a label for the call's two slots.
        rows = re.findall(r"^\| [^|]+ \| `(backlog|done)`, `(failed|verified|unverified)`", synth, re.M)
        self.assertEqual(rows, [("backlog", "failed"), ("done", "verified"), ("done", "unverified")])

    def test_the_lanes_rule_names_the_synthesis_exception(self):
        lanes = next(line for line in self.annex.splitlines() if line.startswith("- Lanes of run items:"))
        self.assertIn("`done` = verified (the `Synthesize:` ticket: lane and labels as Step G writes them);", lanes)

    def test_an_unknown_cost_says_budget_usd_was_not_applied(self):
        cost = next(line for line in self.annex.splitlines() if line.startswith("- Cost C = "))
        self.assertIn("When it is null, write `cost unknown`, with budget_usd set the report says `budget_usd was not "
                      "applied: cost unknown`", cost)

    # What a person reads.

    def test_readme_and_changelog_say_what_changed(self):
        readme = (KIT / "README.md").read_text()
        self.assertNotIn("strict", readme.replace("restricted", ""))
        section = (KIT / "CHANGELOG.md").read_text().split("\n## 0.2.6\n", 1)[1].split("\n## 0.2.5\n", 1)[0]
        self.assertNotIn("strict_limits", section)
        for bullet in ("- **Caps say what they cut.**",
                       "- **A ticket sent back loses its outcome label.**",
                       "- **`budget_usd` with an unknown cost says so.**"):
            self.assertIn(bullet, section)
        self.assertNotIn("every request is the same as before", section)
        self.assertIn("The critic, check and card-check tasks each gain one sentence for it.", section)
        self.assertIn("It does so on its own only under `synthesize=checked`; when the agent added the check itself, the "
                      "report lists each problem with what would have to run again, and nothing more starts.", section)
        self.assertIn("and the ticket's comment keeps that line;", section)
        self.assertIn("Under `synthesize=checked` the agent then redoes only what those reasons name", readme)
        self.assertIn("when the agent added the check on its own, the report lists each problem with what would have to "
                      "be redone, and nothing more runs.", readme)
        self.assertNotRegex(section, r"\b(MOT|KAN)-\d")


if __name__ == "__main__":
    unittest.main()
