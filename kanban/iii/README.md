# kanban in iii

The same board as the Rust worker beside it: the same functions, arguments, answers, error codes, settings, and the same `board.json`,
`questions.json` and agent profiles, so you can change over with the data that you have. The pages in `dist` come from `ui/` and
`native-ui/` (`build.sh`).

## What differs

- **Events.** `kanban::on-change` and `kanban::on-comment` are told once in full and once as a summary, and each observer hears the one it
  asked for. The payload also has `form`, `parent`, `releases` and `projects`. An event without a ticket (a plan, the settings, who works)
  has the fields of all three kinds. `observers` of `kanban::config::info` counts observers.
- **The board file** has its keys in another order. Fields that this version does not know stay in the file, and are not in answers.
- **Settings.** A new `data_path` or `agents_path` counts after a restart. `kanban::on-config-change` is the function that the language has
  under that name. There is no `--config` file to start from.
- **Schemas.** Functions that listen to other workers show the fields that they read.
- `kanban::question::answer` passes the other worker's answer on as it is.

## What is not there yet

- An empty text finds something in every map that is not empty, a fault of the compiler. See `gaps/kanban.md`.
