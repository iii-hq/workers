# provider-openai-codex

## Seeing which programs run, and a sign-in in a terminal
What for: all of `accounts::*`, and renewing the sign-in of the Codex CLI. `shell::program::*` and `shell::pty::*` can run `codex`. What
keeps the renewal away is the last point: two that renew at once lose the sign-in for the user, so the original looks at every
process first. And it must not be killed between asking and writing, also when `shell` or this worker stops.
Needed:
- `codex login --device-auth` in a pseudo terminal: what it writes, as it comes; lines typed into it; its exit code; stop it with
  all that it started.
- Looking for `codex` in `PATH` and a few folders, and whether it may be run.
- The list of processes with the environment of each: an account that some Codex runs on is not removed.

Meanwhile: `only_the_cli_renews` in `src/accounts.iii` says `auth_expired`, and the functions are not there.

## A folder inside of a folder from the environment
What for: `$HOME/.codex` and `$HOME/.local/share/iii/codex-accounts`.

    resource Cli = folder(env "HOME", ".codex") read     // the second is the default, not a folder inside

Needed: `folder(env "HOME" at ".codex")`, and a resource that is not there when the variable is not set.
Meanwhile: the worker may read all of `HOME`, and looks at the variables itself to know whether the folder is meant.

## The failure of a call passes by who calls the helper (a fault, also in the shared files)
See `llm-router.md`. It hits every provider that copied `router.iii` of `provider-openai`: `declare()` and `reconcile()` let the
failure of `call(..)` through, so `declare() ?> { .., Err(e) => .. }` in `declare_and_list` never sees it. With the router not
there, the loop that should try again ends at its first try. Tested in the simulator:

    fn declare() throws Bad { call("router::provider::register", {}) }
    export fn go(): String = declare() ?> { Ok(_) => "ok", Err(_) => "caught" }   // the call fails: function_not_found

`resolve()` has the same: `access_for` means to answer with a last frame, and the call fails without one. `keep_token()` too, at its
fifth try.

Meanwhile, here: both catch it at the call and throw one of their own (`not_taken` in `src/router.iii`).

## The same as elsewhere
- The vocabularies of tiktoken, and pictures made smaller: see `provider-openai.md`.
- Names for a function that the worker's own text does not start with: `provider-openai-codex::ui-content` beside
  `functions: provider::openai-codex`.
