# examples/catalog8

The catalogue 8 pieces, for a host's tests and screenshots: the pages a
kanban of projects has, then a page per piece with its states, the long, the
empty and the hostile ones too. It declares `catalog: 8` and its namespace is
`catalog8`. The data is that of five projects that do not exist: Webhooks v2,
Billing migration, Mobile onboarding, Search v2 and Docs site.

```bash
pnpm -F @iii-dev/native-ui build:catalog8
```

writes, both git-ignored:

| | |
|---|---|
| `dist/catalog8.js` | The bundle |
| `dist/fixtures.json` | `{ now, answers }`: the moment the pages are about, and what its functions answer |

Each host of the app copies them into its own tests. The tests in the
harness: `test/example.test.ts`.

## The same picture every time

Every date on a page counts from its `now`. Mount a page (or `root`, which
hands it on) with `{ now }` in its params, epoch ms, and fix the host's own
clock at the same moment: the line of now in a Timeline is the host's. The
widgets have it as a parameter, `now`; 0 is the script's clock.

`fixtures.json` › `now` is Tuesday, December 15, 2026, 14:26 UTC, the day of
the boards. Every Timeline has `zone: "Etc/UTC"`.

## What its functions answer

`fixtures.mjs` has it all as `calls`, for `createTestHost`:

| Function | Answer |
|---|---|
| `catalog8::paces` `{}` | What Webhooks v2 comes to with 1 agent, with 2, … with 6: `[{agents, lands, ahead, low, high}]`, `lands` in days from today, the others the numbers of a Chart's `ahead` and `cone`. Until it answers the pages have no way ahead |
| `catalog8::answer` `{ticket, answer}` | null: the person answered a question |

## testTags

`root` has a button for each page, `open-<page>`. A page whose pieces send
events says the last one on top, `<prefix>-last`; its chips are
`<prefix>-<name>`.

The pages of the boards:

| Page | Tags |
|---|---|
| `pulse` | `pulse`: a Tiles with two layouts, the second from 1000. `you` (the first question; `ask-<ticket>`, `answer-7`, `answer-30`, `answer-90`), `project-<id>` with `ring-<id>`, `work`, `news`, `week` with `pulse-heat` |
| `project` | `project`: a Tiles. `project-ring` with its milestones outside, `say` (the sentence that counts), `landing` (the Chart that follows it), `progress`, `weeks`, `ms-<id>` with `blocks-<id>` and `road-<id>`, `land`, `project-you`, `project-work`, `project-news` |
| `timeline` | `timeline`: a track per project, a span per milestone; a tap picks one. `tl-last` |
| `project-time` | `project-time`: a Tiles. `milestones`: a track per milestone, its span a block for each ticket and a line from a question to who else waits for it; a tap picks a block, which says itself in `picked-ticket` |
| `next` | `spine-done`, `spine`, `spine-working`, `next-<id>` |
| `ticket` | `ticket-ring` (inside: what done means; outside: the plan), `plan`, `ms-<id>` |
| `board` | `board`: Lanes with a mark each, the done one folded. A tap on a strip opens it; `bd-fold` (Done alone), `bd-fold-all` |

The pieces:

| Page | Tags |
|---|---|
| `ring` | `rg-ring`, picked and changed by `rg-more`, `rg-less`, `rg-steps`, `rg-milestones`, `rg-none`, `rg-clear`; `rg-184`. Each project at 96 (`rg-<id>` is its caption); `rg-z24` to `rg-z112`: what goes away as it gets smaller. The captions of `rg-nothing`, `rg-empty`, `rg-all`, `rg-one` (1 of 400), `rg-inside` (`arcs` null), `rg-single`, `rg-waits` (an arc with a tone). `rg-24`, `rg-30` (24 drawn), `rg-dots` (arcs with no length), `rg-long` (the number shrinks), `rg-low` and `rg-narrow` (the shorter side) |
| `road` | `rd-road`: `rd-sooner`, `rd-later` move the day it lands. `rd-early`, `rd-same`, `rd-past`, `rd-over`, `rd-ahead`, `rd-no-due`, `rd-no-lands`, `rd-start`: its states; `rd-bare` (no words), `rd-narrow` |
| `tiles` | `tiles`, as wide as `ti-width` says: `ti-phone` (361), `ti-tablet` (720), `ti-computer` (960), `ti-tall` (a height to share), `ti-turn` (the names turned around), `ti-less`, `ti-all`; `tile-a` to `tile-g` |
| `tiles-odd` | `to-none` (no layouts), `to-names` (names nobody has, one twice, one hidden, one left out), `to-tight` (fixed widths past the node's), `to-many` (64) |
| `spine` | `sq-marks`: every mark, one of them gone after `sq-less`; `sq-answer-7`, `sq-answer-30`. `sq-long`, `sq-wide` |
| `blocks` | `bk-square`, `bk-line`, `bk-tile`: every state, a tap picks. `bk-<hue>`, `bk-6` to `bk-64` (`side`), `bk-many` (44, more than a row), `bk-past` (80: 64 are drawn), `bk-200`, `bk-cut`, `bk-wide` |
| `meter` | `mt-states`, `mt-thin`, `mt-legend`, `mt-tone`; `pn-<size>`, `pn-three`, `pn-done`, `pn-waiting` |
| `spans` | `sp-time`, a track for each thing a span can be: late and then early, three at once, a block each, the same question twice, many people, past both ends, no end yet, with marks, words that are too long, nothing. `sp-dense`, `sp-months`, `sp-narrow` (361), `sp-later`, `sp-sooner`. `sp-last` is `select <track> <span> <block>` |
| `chart` | `ct-line` (`ahead`, `cone`, two `marks`, `endLabels`; `ct-sooner` and `ct-later` move the second mark), `ct-area` (a null ahead, `ticks`), `ct-bars`, `ct-crowd` (values that don't fit), `ct-touch` |
| `heat` | `ht-ink`, `ht-hue`, `ht-low` (a height), `ht-narrow` (the last weeks), `ht-ten`, `ht-large`, `ht-empty` |
| `sentence` | `sn-one` (`agents`, 1 to 6), `sn-two` (`agents`, `hours` and the gap `day`), `sn-still` (nobody listens: no signs) |
| `lanes` | `ln-lanes`: five, three of them strips; a tap on one opens it. No count, a long one, a long title, a lane without a mark |
| `feed` | `fd-list`: 40 rows with `fd-ring`, `fd-pin`, `fd-blocks`, `fd-road`, `fd-meter`. A tap on a row finishes it |
| `many` | `mn-time`: 70 tracks (64 are drawn), one with 14 things at once (12 lines) |

The widgets: `far` (S, M, L; `far-<id>`), `lands` (M, L: `lands-spine`; XL:
`lands-time`), `milestone` (S, M; `milestone-blocks`, `milestone-road`) and
`done` (M; `done-heat`).
