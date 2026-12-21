# examples/catalog5

The catalogue 5 pieces, for a host's tests and screenshots: two boards with
a card per piece (time, data), then a page per piece with its states, the
long and the empty ones too. It declares `catalog: 5`, calls no engine
function (a host loads it with a fake engine), and its namespace is
`catalog5`. The data is that of Acme, a company that does not exist.

```bash
pnpm -F @iii-dev/native-ui build:catalog5   # → examples/catalog5/dist/catalog5.js (git-ignored)
```

Each host of the ide repo copies the file into its own tests. Its tests in
the harness: `test/example.test.ts`.

## The same picture every time

Every page is about one moment: the `now` (epoch ms) in its params, else
`Date.now()` when it opens. Mount `root` with `{ "now": 1797603960000 }`
(Friday 18 December 2026, 14:26 UTC), the host's clock fixed there and
`env.timeZone` `UTC`, and the buttons pass it on to every page. Schedules
are in UTC; `tl-tokyo` is the one that isn't. A page can be mounted alone,
too: `time`, with the same params.

A page whose pieces send events says the last one in a line on top,
`<prefix>-last`.

## testTags

### Root

| Tag | What |
|---|---|
| `open-time`, `open-data` | The two boards |
| `open-countdown`, `open-timeline`, `open-dial`, `open-heatgrid`, `open-sentence`, `open-picker`, `open-slider` | Time, a page each |
| `open-value`, `open-diff`, `open-grid`, `open-treemap`, `open-flow` | Data, a page each |
| `open-chart`, `open-stat`, `open-rows`, `open-meter` | What catalogue 5 added to older pieces |
| `open-feed` | The pieces inside a List template |

### `time` and `data`: the boards

A card per piece, two by two in a wide window, none of them wired to
anything.

| Tag | What |
|---|---|
| `tb-ring`, `tb-digits`, `tb-text` | Countdowns to the same moment, 3 min 12 s away |
| `tb-timeline`, `tb-dial`, `tb-chart`, `tb-heatgrid`, `tb-sentence`, `tb-picker`, `tb-slider` | One of each; the Chart has a tone per bar, the Sentence its first gap active |
| `tb-before`, `tb-now`, `tb-after` | A ListRow with its time, the Divider of now, a ListRow |
| `db-value`, `db-diff`, `db-diff-block`, `db-dense`, `db-treemap`, `db-flow`, `db-chart`, `db-meter` | One of each; the ValueView is editable, the Chart opposed, the Meter selected |
| `db-stat`, `db-switch`, `db-share` | A Stat with a Switch and, under it, a Slider |
| `db-orders`, `db-runs`, `db-yesterday`, `db-older` | ListRows: selected, open, and its two at depth 1 |

### `countdown`

| Tag | What |
|---|---|
| `cd-last` | `ended n`, how many `end`s came |
| `cd-ring`, `cd-ring-small`, `cd-ring-no-from` | Rings of 160, 48 and 72; the last has no `from` |
| `cd-digits`, `cd-digits-hours`, `cd-digits-days`, `cd-digits-zero` | 03:12, 1:02:33, 3d 4h, and one already past (zero; it sends no `end`) |
| `cd-text-seconds`, `cd-text-minutes`, `cd-text-hours`, `cd-text-days` | In words |
| `cd-bar` | `kind="bar"`, 6 of 10 minutes gone |
| `cd-ends` | Ends 5 s after `now`: `cd-last` becomes `ended 1` |
| `cd-none` | `until` null: nothing drawn, no space taken |

### `timeline`

| Tag | What |
|---|---|
| `tl-last` | `<track> <mark>` of the last tap (`null` off a mark) |
| `tl-day` | Today: a band with two failures, marks past and to come, one missed, one running, a lane with only a note, a label that doesn't fit, a highlight; a tap selects the lane |
| `tl-aligned` | `labelWidth` 96, with a bar Chart lined up under its hours |
| `tl-week` | Seven days |
| `tl-tokyo` | Three hours, the axis in Asia/Tokyo |
| `tl-dense` | `dense`, across midnight |
| `tl-limit` | 70 lanes (64 drawn, then how many more) in a height of 220 |
| `tl-empty`, `tl-no-span` | No lanes; no `from` and `to` |

### `dial`

| Tag | What |
|---|---|
| `dl-last` | `mark <id>`, or `let go at HH:mm` |
| `dl-today`, `dl-minute` | Today's marks with a hand to turn, and the minute it is on |
| `dl-clock`, `dl-other-day`, `dl-empty` | The clock's hand; a hand at 08:15 nobody turns, with no now; no hand and no marks |
| `dl-crowd` | Six marks at 09:00 and one at 09:10, one failed, one missed |

### `heatgrid`

| Tag | What |
|---|---|
| `hg-last` | `<row> <HH:00>` of the last cell |
| `hg-week` | Seven days by 24 hours, with `details`, dots, two in warning (`Tomorrow 03:00` is selected), the hours gone by dim |
| `hg-level` | Levels 0 to 1 in teal |
| `hg-kinds` | One to five dots, the tones, five levels; column 0 is empty |
| `hg-empty`, `hg-no-rows` | No cells; no rows |
| `hg-limit` | 30 × 40, past the limit of cells |

### `sentence`

| Tag | What |
|---|---|
| `sn-last` | What the three gaps say |
| `sn-schedule` | Gaps `days`, `time`, `place`; a tap opens its editor and another closes it |
| `sn-choice-<text>` | The chips of `days` (`day`, `weekday`, `Monday`, `first of the month`) or of `place` (`São Paulo`, `Lisbon`, `Tokyo`) |
| `sn-time` | The TimePicker of `time` |
| `sn-long` | Four gaps, one empty, punctuation after three of them, names that wrap |
| `sn-read`, `sn-empty` | Nobody listens; no parts |

### `picker`

| Tag | What |
|---|---|
| `tp-last` | The three values |
| `tp-time` | `time`, every 5 minutes |
| `tp-date` | `date`, from 2026-12-18 to 2027-01-31 |
| `tp-moment` | `datetime`, nothing chosen yet |
| `tp-off` | Disabled |

### `slider`

| Tag | What |
|---|---|
| `sl-last` | `version <index>, share <what was let go on>` |
| `sl-history` | Seven versions, a mark and a step each, the version's name as label |
| `sl-share` | Its label follows the finger, `sl-last` only the end |
| `sl-free` | −1 to 1, no step, a mark in the middle |
| `sl-read`, `sl-off`, `sl-no-range` | Nobody listens; disabled; `min` equal to `max` |

### `value`

| Tag | What |
|---|---|
| `vv-last` | The last edit, `items[0].qty = 4` |
| `vv-read` | An order with `hints` (a choice, times, decimals), `customer` open |
| `vv-edit`, `vv-edit-diff`, `vv-discard` | The same, editable against its `base`; its Diff; back to the base |
| `vv-base` | A field changed, one added, one removed |
| `vv-dense` | `dense` |
| `vv-text`, `vv-number`, `vv-toggle`, `vv-null`, `vv-object`, `vv-list`, `vv-unset` | A value that is one scalar, null, an empty object, an empty list, not set |
| `vv-long` | A text of 12 lines, a list of 250, a long key with a long text, six levels open |

### `diff`

| Tag | What |
|---|---|
| `df-inline`, `df-block` | Five changes: the first three and how many more; all, as a block |
| `df-path` | Only what is in `customer` |
| `df-created`, `df-deleted`, `df-same` | No before; no after; equal |
| `df-list-out`, `df-list-in` | An item taken out of the middle; one added at the end |
| `df-type`, `df-null`, `df-long` | 25 to "25"; null to a number; two long texts |

### `grid`

| Tag | What |
|---|---|
| `dg-orders` | DataGrid of 500 orders, 60 at a time (more at the end), ten columns: a choice with a `split`, a number with `bars`, a time, yes or no, a text with a `text`, a list, an object, nulls. Titles sort, parts filter, a tap selects a row |
| `dg-filter` | Only in a compact window: a Meter that filters by status |
| `dg-count` | The footer: `60 of 500 loaded, none picked` |
| `dg-none`, `dg-empty` | The page's action: no rows, then the rows again; the empty slot |

### `treemap` and `flow`

| Tag | What |
|---|---|
| `tm-last` | `<inside or all> <selected or none>` |
| `tm-scopes`, `tm-back` | Seven scopes, one with nothing in it (no tile); opening one shows 24 keys; back to all |
| `tm-many` | 240 items, most too small for a label, past the limit |
| `tm-one`, `tm-empty` | One item; none |
| `fl-last`, `fl-clear` | The node picked; picks none |
| `fl-state` | Three columns with titles, a node picked, one with no links |
| `fl-two` | Two columns, names that don't fit, a ribbon of 1 beside one of 900 |
| `fl-no-links`, `fl-empty` | Nodes with no links; nothing |

### `chart`, `stat`, `rows`, `meter`

| Tag | What |
|---|---|
| `ch-last` | `run <index>: <seconds> s`, or `live <index>` |
| `ch-runs` | 24 bars, five in warning, one in danger and selected |
| `ch-opposed` | Written above, deleted and expired below, with a legend |
| `ch-live`, `ch-write` | A bar per 10 s that moves on by itself; five more in the last one |
| `ch-live-opposed` | Both at once, a tone per series |
| `ch-empty` | All zeros |
| `st-last` | What was pressed |
| `st-flag`, `st-switch`, `st-slider`, `st-share` | A Stat to press, with a Switch that turns its Slider off, and the share |
| `st-control-only`, `st-more` | Only a `control`, a Button |
| `st-footer-chart`, `st-meter` | A backdrop chart and a Meter in the `footer` |
| `rw-last` | The row pressed |
| `rw-sync`, `rw-plain`, `rw-now`, `rw-backup`, `rw-clean` | Rows with their times around the Divider of now; `rw-plain` has no hue; two in warning |
| `rw-orders`, `rw-console-runs`, `rw-yesterday`, `rw-older`, `rw-sessions` | A tree: `rw-console-runs` opens and closes |
| `mt-last` | The part picked, `pending 38 of 214`, or `all 214` |
| `mt-status`, `mt-thin`, `mt-read` | To tap, with a legend; one part in a thousand; one selected and nobody listening |

### `feed`

| Tag | What |
|---|---|
| `fd-list` | List of 40 changes (keys 40 to 1), each a Card |
| `fd-card`, `fd-row`, `fd-diff`, `fd-expires` | In each: a ListRow with its time and hue; a Diff (a key created every fifth, deleted every fifth); a Countdown to when a session expires, which takes the item off |
| `fd-add` | A new change on top (key 41, 42, …) |
