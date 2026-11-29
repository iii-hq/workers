# examples/widgets

Three Home widgets (catalogue 4, `widget.v1`) with fixed data and every
parameter kind, for a host's Home tests and screenshots. It declares
`catalog: 3` for its one page and calls no engine function. The Projects
widget's `from` parameter names `widgets::projects`, which the host calls
to fill the widget's form (its fake engine answers it). Its namespace is
`widgets`.

```bash
pnpm -F @iii-dev/native-ui build:widgets   # → examples/widgets/dist/widgets.js
                                           #   and dist/widgets.widgets.json (git-ignored)
```

The ide copies both files to its instrumented tests' assets
(`android/app/src/androidTest/assets/workerui/`, and the Apple UI tests'
fixtures). Its tests in the harness: `test/example.test.ts`.

## The widgets

| Id | Sizes | Parameters | What |
|---|---|---|---|
| `machine` | S M L XL | `metrics` many (max S 1, M 2, L 4, XL 6), `window` one, `threshold` number 50–100 | Stats two to a row: values only at S and M, with sparklines at L; at XL a CPU and GPU area chart with the threshold line, and the Stats beside it |
| `inbox` | S M L | `kinds` many, `working` toggle, `search` text | At S the count; at M and L a List with `fit` of the asks that match. Badge = the count, tone `attention` when there are any; a tap opens `root` |
| `projects` | S M L XL | `projects` from `widgets::projects` (multi), `order` one, `done` toggle | 1, 2 or 3 projects with their Steps (compact below XL); no choice = all three |

`widgets::projects` answers `{ "options": [{ "value": "native-ui", "label":
"Native UI" }, { "value": "system", "label": "System worker" }, { "value":
"billing", "label": "Billing v2" }] }` in the host's fake engine.

## testTags

| Tag | What |
|---|---|
| `machine` | The Machine Widget root; subtitle `workstation · <window>` |
| `machine-stats` | The Column of Stat rows (S, M, L): as many Stats as the size allows, two to a row |
| `machine-xl` | The XL Row: the Chart, then `machine-xl-stats` |
| `machine-xl-stats` | The XL Column of Stat rows, two to a row |
| `inbox` | The Needs you Widget root; subtitle `Chat`, or `Chat · 2 working` with `working` on |
| `inbox-list` | The List with `fit` (M, L) |
| `projects` | The Projects Widget root; badge `<n> active` |
