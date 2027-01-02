# slack, in iii

The `slack` worker written in the iii language: the same functions, settings, stored keys and messages as the Rust worker in
the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .
```

## What differs

- The `slack::*` functions take the arguments that the Rust worker describes, and refuse others. There, any other argument went
  on to Slack. `slack::call` takes every method with every argument.
- The answers of Slack are typed as JSON, and not as `ok` with more fields beside it.
- `POST /slack/events` and `POST /slack/interactions` are observed all the time. While the settings do not ask for them, they
  answer 404. In the Rust worker the routes come and go.
- Settings count within a second: a WebSocket for other settings closes then.
- Slack's machines are named in `SLACK_HOSTS`. A proxy of the environment must be in it too, or in `SLACK_PLAIN_HOSTS` when it
  speaks without TLS. The stand-in for Slack on this machine takes `SLACK_ALLOW_LOOPBACK_API=1` and its port in
  `SLACK_PLAIN_HOSTS`.
- The WebSocket goes through the proxy of the environment, as every other call does.

## What is not there

- `--config <file>`, which seeds the settings, and `--manifest`.
- A `${NAME}` in the settings that the engine can not fill in from its own environment. The Rust worker then looks into its own.
  A field that is left blank is read from the worker's environment, as there.
- A test against a stand-in for Slack. The tests here are of the rules alone.
