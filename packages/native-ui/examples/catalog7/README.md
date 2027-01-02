# examples/catalog7

The catalogue 7 pieces, for a host's tests and screenshots: a drawing of
eight screens as a worker's page has it, a table of two hundred, then a page
per piece with its states, the ones that fail too. It declares `catalog: 7`
and its namespace is `catalog7`. The data is that of Acme, a shop that does
not exist.

```bash
pnpm -F @iii-dev/native-ui build:catalog7
```

writes, all git-ignored:

| | |
|---|---|
| `dist/catalog7.js` | The bundle |
| `dist/fixtures.json` | What its functions answer |
| `dist/files/` | The files they serve |

Each host of the app copies them into its own tests. The tests in the
harness: `test/example.test.ts`.

## What its functions answer

`fixtures.mjs` has it all as `calls`, for `createTestHost`. Another host
reads `fixtures.json`, in the form of `examples/catalog6`'s:

| Function | Answer |
|---|---|
| `catalog7::file` `{path, offset, length}` | `{data, size, mime}` (catalog.json › `media.file`): the bytes of `files/<path>` from `offset`, `length` at most, `mime` from `file.files`. A path in `file.errors` fails with that code; one in `file.fixed` has that answer whatever part is asked; one in `file.never` never answers. Any other: `not_found` |
| `catalog7::draw` | null |

The files: the screens of a checkout (`cart`, `addr`, `pay`, `done`, `slow`,
`kept`, on a phone; `fold`, `wide`), each as `<name>.webp` and at a third of
its width as `<name>-small.webp`, two as they were before (`addr-before`,
`pay-before`), and one picture at 160, 320, 640 and 1280 px with that number
drawn on it (`width-<w>.webp`): what a screenshot shows is which file the
host took. `draw.mjs` makes the small ones and the numbered ones again.

## The page that plays

`files/checkout.html` is a checkout that works, in one file: it goes from the
cart to the end, takes a postcode, scrolls (the cart is taller than its
screen), shows the cart beside it from 700 wide on, and has a link to another
screen on the first and the last one (`kept.html`, `slow.html`). It is served
once for each screen it can begin at: `cart.html`, `addr.html`, `pay.html`,
`done.html`, and `fold.html` and `wide.html`, which begin at the address.

Its last line, its title, and the address of the link `Tell` at the end of
that line say what a host's test needs:

```
addr 851×882 · 818,868 · held
report?step=addr&w=851&h=882&ratio=1&x=818&y=868&on=tell&cx=818&cy=868&scrolled=0&typed=01310100&net=held
```

| | |
|---|---|
| `w`, `h`, `ratio` | `innerWidth`, `innerHeight`, `devicePixelRatio`: how it is laid out, whatever the scale |
| `x`, `y` | Where the last touch was, in the page's own px |
| `on`, `cx`, `cy` | What it was on (`next`, `use`, `to-pay`, `paying`, `kept`, `slow`, `again`, `tell`, a tag), and that thing's own middle |
| `scrolled`, `typed` | How far it is scrolled, and what the postcode's field has |
| `net` | `held`, or which of its five tries got out (`fetch`, `request`, `picture`, `socket`, `script`) |

So a test that can't read a web view presses the middle of `Tell`: the event
`link` brings all of it, that press too, and `x`, `y` within a px or two of
`cx`, `cy` say that touches land right under the scale. The page `playing`
shows it in `pl-last`, `size` in `sz-last`.

`net` alone proves little, as `shop.acme.test` is no address: what holds the
box is `examples/catalog6`'s `sealed.html`, which a host shows in a Canvas as
it does in an HtmlView (`path` in the params of `playing`, with that file
served).

## testTags

Mount a page alone or from `root`, whose buttons are `open-<page>`. A page
whose pieces send events says the last one on top, `<prefix>-last`; its
buttons are `<prefix>-<name>`, and each asks again every time it is pressed.

| Page | Tags |
|---|---|
| `checkout` | `cv-canvas`: 8 boards, 3 labels, 4 pins (one in each state, the done one smaller). A tap selects, the arrow in a title plays its board (`play`), the bar has `cv-play`, `cv-note` (`mode` point: the next tap leaves a pin, Escape goes back) and `cv-near` (a tap beside the board then moves nothing: the bar's room stays); `cv-all`, `cv-closer`, `cv-further`, `cv-late` (two boards), `cv-point`, `cv-stop`. `cv-last` says the last event, then where the surface is |
| `table` | `tb-canvas`: 200 boards in 25 groups, a name under each from 4 % on. A tap selects a group: one outline. `tb-all`, `tb-first`, `tb-final` |
| `playing` | `pl-canvas`: a page plays from the start. In the params: `board` (`cart`, `addr`, `pay`, `done`, `fold`, `wide`), `page` (`{ w, h }`), `path` (another file: `missing.html`, `never.html`). `pl-play`, `pl-stop`, `pl-narrow` and `pl-twice` (the same page laid out at 320 and at 780), `pl-near`, `pl-larger`, `pl-smaller`, `pl-all`. A pin under the page is not drawn, one beside it is; a tap beside it stops it |
| `view` | `vw-canvas` with `vw-all`, `vw-all-tight` (no pad), `vw-one`, `vw-two`, `vw-gone` (waits), `vw-part` (its `region` is that part), `vw-far` (held: 48 dp of the boards stay), `vw-larger`, `vw-smaller`, `vw-none` (null), `vw-inset` (132 dp at the bottom and 40 at the end, or none) |
| `states` | `st-canvas`: `cart` ready, `addr` planned, `pay` drawing over its picture, `done` drawing over nothing (quiet lines, the edge in the ink), `slow` dim, `kept` with no files; `missing`, `never`, `big` (a picture that fails, that never comes, that is too big); `round` and `square` (`radius`, both selected: one outline, over their titles), `low` (cut at its bottom), `narrow` (no title under 64 dp), `under` and `over`; two that have no place. `st-arrive`: `pay` is ready with another picture, which uncovers from the top, and back |
| `pins` | `pn-canvas`: on `cart` the four states, `active`, no number; on `done` hues and numbers of two and three digits, one in the corner, one held to it; on `addr` two that overlap (the nearest is opened); on `slow` a dim one; one of a board that isn't there |
| `labels` | `lb-canvas`: over the titles with a detail, over a board with none, under with a second line, with a dot, cut before the next one, only from 50 % on |
| `widths` | `wt-canvas`: which of four files is drawn, at `wt-quarter`, `wt-board`, `wt-largest` |
| `changes` | `ch-canvas` with `ch-row`, `ch-square`, `ch-less` (two go, one comes), `ch-cursor` (on `cart`, on `pay`, on a board that isn't there, none) |
| `still` | In a page that scrolls: `sl-canvas` (`mode` still, taps select), `sl-browse` (takes the drag), `sl-empty`, `sl-words` (a label alone), `sl-tall` (no height, no map) |
| `size` | `sz-page`: an HtmlView with `page`, `resize`, `cover`, and `fold` at 851. `sz-phone`, `sz-unfolded`, `sz-computer`, `sz-tall` (no height), `sz-box` (`page` null). `path` in the params: another file |
| `sizes` | `ss-phone`, `ss-wide`, `ss-least` (100 is 240), `ss-cover` (its page never comes), `ss-missing` (neither does) |
| `compare` | `cp-wipe` with `cp-start`, `cp-middle`, `cp-end`; `cp-side`, `cp-hold`, `cp-cover`, `cp-shapes`; `cp-region`, a part from the start, with `cp-part`, `cp-near`, `cp-whole` (null): the frame takes the part's shape at once, the pictures move in 300 ms, the line stays; `cp-only`, `cp-gone`, `cp-never` |
| `book` | `bk-compare` (`fold`): the hinge is its line while `env.posture` is book. `bk-last` says the posture and the hinge |
| `blocks` | `bl-tile`, `bl-line`, `bl-past`, `bl-steps` with `bl-next`, `bl-hues`, `bl-low`, `bl-wide`, `bl-narrow` and `bl-many` (`+N`), `bl-none` |
| `pin` | `pi-draft`, `pi-waiting`, `pi-doing`, `pi-done`, `pi-none`, `pi-hundred`, `pi-too-many` (1000: no number); `pi-n1` to `pi-n4`, rows of notes |
| `feed` | `fd-list`: 30 rows with `fd-pin`, `fd-blocks`, `fd-compare` (the after alone) and `fd-canvas` (its label alone) |
| `cards` | `cd-0`, `cd-1`: a Blocks in a Card that is pressed |
| `out` | `ot-image`, `ot-html`, `ot-drawn` (after a call), `ot-twice` (the second wins), `ot-share`, `ot-save`; `ot-missing`, `ot-big`, `ot-torn`, `ot-kind`, `ot-never` (Cancel after 1 s). `ot-last` says `ok` or the code |

The widgets: `round` (S, M; `wr-says`, `wr-blocks`) and `canvas` (M, L;
`wc-compare` draws the after alone and `wc-canvas` its label, whatever they
are given; `wc-image`, `wc-copy` is `forbidden`, `wc-open`).
