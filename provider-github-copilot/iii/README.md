# provider-github-copilot in iii

The same functions, with the same fields, errors and limits, as the worker in Rust beside it. The GitHub sign-in, the
registration token and what the plan has are kept in `state` at the same places, so it can take its place.

`http.iii`, `chat.iii`, `salvage.iii`, `reading.iii`, `line.iii`, `rows.iii` and `counting.iii` are copies from
`provider-openai/iii/src`. Change them there. `router.iii` is its own, because nobody gives this provider a key.

`sh tests/run.sh` also runs the tests with a router and a `state` that are made up.

## What differs

- **The `device_code` of `login::start` is a name for GitHub's own code, which stays in the worker.** The one in Rust gives out
  the code itself, and registers `login::start` and `login::poll` so that nobody may observe them. That can not be said here yet,
  and whoever has the code can get the token. So a sign-in that was begun before the worker was started again is `expired`, and
  one from `login::start` has to be finished with this worker's `login::poll`.
- A reply of GitHub without a code is not quoted in the error, only the names of its fields are.
- `PROVIDER_GITHUB_COPILOT_HOSTS` can name the machines it may reach. Without it every one is allowed, as before.
- Redirects are not followed.
- It may read the whole folder `HOME`, for the sign-in of an editor, and writes nothing there.
- A stream that never sends an empty line is not stopped at 1 MiB.

## Not there yet

Nothing is missing. As before, it has no `count_tokens`.
