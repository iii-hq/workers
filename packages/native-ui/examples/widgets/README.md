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
| `machine` | S M L XL | `metrics` many (max S 1, M 2, L 4, XL 6), `window` one, `layout` one (`tiles` or `chart`, `sizes` L XL), `threshold` number 50–100 (`when` layout is `chart`) | Stats with `chart="backdrop"` that fill the widget, two to a row (three at XL). With `layout` `chart` at L or XL: a CPU and GPU area chart with the threshold line, and the Stats (values only) under it at L, beside it at XL. At S and M the form hides `layout`, and `threshold` with it |
| `inbox` | S M L | `kinds` many, `working` toggle, `search` text | At S the count; at M and L a List with `fit` of the asks that match. Badge = the count, tone `attention` when there are any; a tap opens `root` |
| `projects` | S M L XL | `projects` from `widgets::projects` (multi), `order` one, `done` toggle | 1, 2 or 3 projects with their Steps (compact below XL); no choice = all three |

`widgets::projects` answers `{ "options": [{ "value": "native-ui", "label":
"Native UI" }, { "value": "system", "label": "System worker" }, { "value":
"billing", "label": "Billing v2" }] }` in the host's fake engine.

## testTags

| Tag | What |
|---|---|
| `machine` | The Machine Widget root; subtitle `workstation · <window>` |
| `machine-stats` | The Column of Stat rows (`tiles`, and every size below L): as many Stats as the size allows, two to a row, three at XL; each row takes its share of the height |
| `machine-chart` | With `layout` `chart`: at L a Column (the Chart, then `machine-chart-stats`), at XL a Row (the same, side by side) |
| `machine-chart-stats` | The Stats beside the Chart, values only: one Row of two at L, a Column of rows of two at XL |
| `inbox` | The Needs you Widget root; subtitle `Chat`, or `Chat · 2 working` with `working` on |
| `inbox-list` | The List with `fit` (M, L) |
| `projects` | The Projects Widget root; badge `<n> active` |
