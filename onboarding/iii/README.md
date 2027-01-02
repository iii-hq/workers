# onboarding, in iii

The guided tour of the console, written in the iii language. It has the same functions, the same tours, and the same progress in the
scope `learn-iii` of the state worker. `build.sh` puts the page that `../ui` builds into `dist/`, and from there into the program.

## What differs

- The page and its styles are in the program. `III_LEARN_III_UI_DIR` and `III_LEARN_III_UI_WATCH`, which read them from a folder and
  load them again when they change, are not there. `iiic` builds the worker again instead.
- `learn-iii::progress::get` answers only with its own fields. The original also passes on what others wrote beside them.
- A wrong type of an argument is refused before the function runs. The original makes a text of an `email` that is none.
- `learn-iii::steps::complete` counts the 4,000 of an event in signs as iii counts them, not in UTF-16 units.
- `III_LEARN_III_SIGNUP_URL` is also the only place outside that this worker may connect to. The port is written in it when it is a
  usual one too: `https://example.com:443/subscribe`.

## What is not there yet

- Nothing of the functions is missing. The signup was never run against a server, and the worker never in a console.
