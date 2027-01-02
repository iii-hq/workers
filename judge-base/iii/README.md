# judge-base

What the judges share, as a worker that they call. It owns the types that the hub `judge` and each `judge-<provider>` speak, such
as `Evaluation` and `EvaluateReply`, and the others import them.

- `evaluate`: checks evaluations, sends each of them to the service of a judge, checks the answers, and counts what they used. All or none
- `models`: the models that the service lists
- `cancel`: ends a call by the `request_id` that its caller gave it
- `status`: whether a judge has a key, and what to do when it has none

- `decide`, `loaded`: the same two for a judge that runs its model in its own process
- `here`, `started`: how such a judge and this worker find each other, whoever starts first or is replaced

A judge says where its service is, in `Service`, and hands over what goes there for each evaluation. When the service speaks another
form, the judge has functions that read its answers, and names them in `read` and `read_models`. `renew` names one that gets
another key. So no judge has code for requests, retries, limits, redaction or error texts.

A judge with a model of its own has three functions, `load`, `run` and `release`. `run` gets evaluations whose JSON is text already,
in the spelling that the model was trained on (`Words`), and gives what the model thinks of each option, by name. This worker
loads the model once for all who wait, keeps it while the hub selects the judge or somebody uses it, releases it after 10 idle
minutes, tries a failed load again after 30 s, sends one pass at a time, and makes the answers and their confidences. So such a
judge is its prompts and its model, and nothing else. Which judge it is, the engine says: `caller()`, and not an argument.

Only four requests of all judges are on their way at one time. `JUDGE_HOSTS` can name the machines that they may go to, and a cancelled one ends there at once.
A judge asks for its secret itself, since the secrets worker looks at who asks.

## Tests

    iiic test .
    cd tests/rust && III_ENGINE_WS_URL=ws://.. cargo test -- --include-ignored    # build the workers first, with `iiic build`

`tests/rust` runs the tests of the Rust judges, unchanged, against the ones in iii: 39 of 44, 1 of 2, 24 of 26, 1 of 2 and 3 of 3 pass.
The others:

- three ask with `18446744073709551615` ms, and one with such limits. A U64 in iii ends at 2^63, so the request is refused as one
  that does not fit its schema
- `token_overflow_cannot_wrap_accepted_usage`: a count of tokens above 4e15 is not taken over into the sums
- the two in `engine.rs` compare the text of the JSON: iii leaves out a counter that is not there where Rust writes `null`, and
  writes `1.0` as `1`. With these two evened out both pass
- `codex_403_..` wants the words of a failed sign-in, and here only its code goes over the engine
- `four_permits_are_shared_..` in `openai` needs one judge with two keys at a time, which the test crate cannot start. The same test
  for TypeSafe passes
