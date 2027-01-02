# home, in iii

The Home worker written in iii: the board and its operations, undo, presence, the chat of Home, `home::look`, the catalog of
widgets, and the pages that are kept in State.

The function ids, the error codes and texts, and what is kept in State are those of the original, so the two can take turns on the
same engine.

## What differs

- The schema of an argument or answer with a shape of its own (`ops`, `device`, the board's views) says "any JSON". The
  descriptions say the shape. What is refused, and with which words, is the same.
- What an error carries besides its text (`earlier`, `last`, `problem`, `worker`) comes as the error's details. The original put
  it as JSON in the error's `stacktrace`.
- The worker looks for something to do four times a second. The original was woken.
- `widgets.json` and `skill.md` are copies of `../src/widgets.json` and `../skills/SKILL.md`. Copy them again when those change.
- `ops.json` holds some of the cases of `../tests/fixtures/ops.json`. All 155 of them passed when this was written.

## What is not there

- The permissions file is that of the original, `../iii-permissions.yaml`, and is not built in here.
- The tests of undo, of a board that cannot be read and of temporary views are not in this folder: a test cannot answer for
  `home::state::get`, a function that exists only once State has been told to make it.
