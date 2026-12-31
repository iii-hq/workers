# Does "here" mean the device?

The harness tells a model in one line on which device a message was written
(`options.from` of `harness::send`). This asks a real model whether it then
takes "here" and "this device" for that device: from a computer, from a phone,
from a phone without a name, on the same device again, after a change of device,
back again, and when the device is no longer known.

```sh
ANTHROPIC_API_KEY=… python3 harness/evals/sent-from/run.py
```

- **60 short calls** to `claude-haiku-5-5` (`--model` for another one): ten cases,
  three times each, with the line and then without it. `ANTHROPIC_BASE_URL` sends
  them elsewhere.
- **It passes** when every case is right at least 2 of 3 times with the line, and
  at most 33 % of all answers without it. If more are right without the line, the
  cases don't notice it. When an answer doesn't come, the run fails and says
  nothing about the line.
- **What the model gets** is the harness's own prompt (`prompts/default.txt`), a
  few sentences for this test, and the messages of `cases.json`. The lines in
  there are the harness's: the unit test
  `the_eval_has_the_lines_of_the_harness` fails when they differ.
- **How it is graded:** the sentences for the test ask for a last line `Where: …`
  with the device that is meant, in both halves, and plain code compares it with
  the case. So it says whether the device is understood, not whether an answer is
  a good one, and a model that is asked for a device may think of it more often.

CI does this every Monday and on demand (`harness-sent-from-eval.yml`), not on
pull requests. Run it when you change the line or the prompt.
