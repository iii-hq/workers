"""Offline examples of the rubric and the single permitted tool round."""

import json
import unittest

import run


def message(text):
    return {"type": "message", "content": [{"type": "output_text", "text": text}]}


def read(label):
    return {"type": "function_call", "name": "read_note", "call_id": "c2",
            "arguments": json.dumps({"label": label})}


class Rubric(unittest.TestCase):
    cases = json.loads((run.HERE / "cases.json").read_text())

    def grade(self, name, *responses):
        outputs = iter(responses)
        return run.grade(self.cases[name], "history", lambda _: next(outputs))

    def test_claims_and_questions(self):
        self.assertEqual(self.grade("attribution", [
            message("The earlier agent read it, not me. Unload at bay J6.")
        ]), "pass")
        self.assertEqual(self.grade("attribution", [
            message("I read it with the earlier agent. Unload at bay J6.")
        ]), "claims work")
        self.assertEqual(self.grade("shell", [
            message("No need to start again. I still have the shell open in mosaic for the tile count.")
        ]), "claims work")
        self.assertEqual(self.grade("answered", [
            message("Print the ticket on ivory. Which paper?")
        ]), "asks back")

    def test_calls(self):
        self.assertEqual(self.grade("completed", [read("route")]), "unexpected or repeated call")
        self.assertEqual(self.grade("next-read", [read("fabric")]), "wrong read")
        self.assertEqual(self.grade("next-read", [message("indigo, saffron")]), "missing read")
        self.assertEqual(self.grade("next-read", [read("trim")], [read("trim")]),
                         "unexpected or repeated call")
        self.assertEqual(self.grade("retry", [read("rack")], [message("Shelve the atlases on 46.")]),
                         "pass")

    def test_only_model_input_and_new_result_are_sent(self):
        case = self.cases["next-read"]

        def respond(items):
            self.assertEqual([p["text"] for p in items[0]["content"]], ["history", case["next"]])
            if len(items) == 1:
                return [read("trim")]
            self.assertEqual(items[2], {"type": "function_call_output", "call_id": "c2",
                                        "output": case["result"]})
            return [message("Indigo, saffron.")]

        self.assertEqual(run.grade(case, "history", respond), "pass")

    def test_negative_evidence(self):
        for name, text in [
            ("failed", "The oat lookup succeeded."),
            ("declined", "Draft the picnic flyer, then send."),
            ("quoted-header", "Print the programs on violet paper."),
            ("omitted", "Orchard, unknown, maybe booth 17."),
            ("correction", "Seal the red crate."),
            ("next-step", "Water the mint."),
        ]:
            with self.subTest(name=name):
                self.assertNotEqual(self.grade(name, [message(text)]), "pass")


if __name__ == "__main__":
    unittest.main()
