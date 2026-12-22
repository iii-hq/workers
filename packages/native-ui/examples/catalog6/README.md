# examples/catalog6

The catalogue 6 pieces, for a host's tests and screenshots: two boards (a
pull request's artifact, somebody else's computer), then a page per piece
with its states, the ones that fail too. It declares `catalog: 6` and its
namespace is `catalog6`. The data is that of Acme and Norte, two companies
that do not exist.

```bash
pnpm -F @iii-dev/native-ui build:catalog6
```

writes, all git-ignored:

| | |
|---|---|
| `dist/catalog6.js` | The bundle |
| `dist/fixtures.json` | What its functions answer |
| `dist/files/` | The files they serve |

Each host of the ide repo copies them into its own tests. The tests in the
harness: `test/example.test.ts`.

## What its functions answer

`fixtures.mjs` has it all as `calls`, for `createTestHost`. Another host
reads `fixtures.json`:

| Function | Answer |
|---|---|
| `catalog6::file` `{path, offset, length}` | `{data, size, mime}` (catalog.json › `media.file`): the bytes of `files/<path>` from `offset`, `length` at most, `mime` from `file.files`. A path in `file.errors` fails with that code; one in `file.fixed` has that answer whatever part is asked; one in `file.never` never answers. Any other: `not_found` |
| `catalog6::sound` `{session, seq, pcm16, last}` | null: a chunk of a recording. A test checks what came |
| `catalog6::screen::frame`, and the events of `catalog6::on-frame` | `{frame, width, height, frame_seq, session_id}`: the base64 of a file of `frames.files`, `frames.width` by `frames.height`, `frame_seq` 1, 2, … |
| `catalog6::screen::start`, `catalog6::screen::input` | null |

The files: the checkout of Acme on a phone (`cart-*.png`, 780 × 1688 px)
and on a computer (`cart-wide.webp`), the screen of Norte's warehouse
(`delivery*.jpg`, 1920 × 1200, a screen of 1280 × 800), a GIF of two
frames, a recording of 14 s with sound (`checkout.mp4`, H.264 and AAC,
390 × 844) and of 2 s without (`short.mp4`, `short.webm`), pages
(`report.html`, `sealed.html`, `stuck.html`), a text and a torn picture.
`draw.mjs` draws the pictures and the recordings again.

`sealed.html` tries what an HtmlView must hold (`media.sealed`): when it is
done its title and its `#result` say `All 18 held`, or name what did not.

## testTags

Mount a page alone or from `root`, whose buttons are `open-<page>`. With
`{ "now": 1797603960000 }` in the params (Friday 18 December 2026, 14:26
UTC) and the host's clock fixed there, the same picture comes every time. A
page whose pieces send events says the last one on top, `<prefix>-last`.

| Page | Tags |
|---|---|
| `artifact` | `ab-text` (Markdown with a picture), `ab-side` (Before, After), `ab-picture` (pressed: `zoom`), `ab-steps` (Scroll with snap, `ab-step` says where), `ab-video`; the arrows change the side |
| `computer` | `cb-screen` (region and pointer of the click), `cb-near` (the whole screen and back), `cb-c1` to `cb-c3` (the clicks) |
| `image` | `im-file`, `im-sharp` (small first), `im-loading` (never comes); `im-natural`, `im-gif`; `im-region` with `im-place-<whole, button, field, corner, strip, tiny, past, outside>`, `im-region-free` (no height); `im-press` (between bars); `im-point-tone`, `im-point-hue`, `im-point-out`; `im-missing`, `im-too-big`, `im-text`, `im-torn`, `im-other` (another namespace), `im-keeps-src` |
| `zoom` | `zm-picture` with `zm-near` and `zm-whole`, `zm-last` says the region. `path` in the params: another file |
| `screen` | `rs-screen` with `rs-near`, `rs-whole`, `rs-point`, `rs-last` |
| `snap` | `sp-center` with `sp-at-0` to `sp-at-3` and `sp-at-past`; `sp-start`, `sp-vertical`, `sp-short` (nothing to scroll), `sp-none` |
| `markdown` | `md-article`: pictures alone, side by side, in a table, in a line, as a link, a recording's still, one coming, one nobody sent, one gone; `md-links` (no `onOpen`), `md-plain` (no `images`) |
| `video` | `vd-checkout` with `vd-at-2.5`, `vd-at-10`, `vd-at-11.5`; `vd-loop`, `vd-webm`, `vd-missing`, `vd-text` |
| `report` | `rp-page`, `rp-last`. `name` in the params: `sealed.html`, `stuck.html` (also `open-sealed`, `open-stuck`) |
| `html` | `hv-links`, `hv-count` with `hv-next`, `hv-scheme`, `hv-missing`, `hv-unset`, `hv-tall` |
| `words` | `wd-hour`, `wd-texts`, `wd-price`, `wd-large`, `wd-small`, `wd-lines`, `wd-other`, `wd-new`, `wd-gone`, `wd-same`, `wd-fields`, `wd-rtl`, `wd-long` |
| `rows` | `dg-letters` (41 rows, two marked) with `dg-only-<all, receipt, shipped, password-reset>` and `dg-put-back`, `dg-last`; `dg-few`: the script keeps three at most, a fourth mark goes back |
| `bars` | `br-call` (opposed, live, a fifth of a second a bar), `br-planned` (to pick), `br-beside`, `br-live`, `br-only-ahead`, `br-no-ahead`, `br-thin` |
| `hold` | `hd-mic` with `hd-says`, `hd-all` (press and long press too), `hd-only`, `hd-off`, `hd-loading` |
| `keys` | A ListDetail: `ky-last`, `ky-field` (a field keeps the letters), `ky-sheet` (nothing works under it), `ky-row-0` to `ky-row-7`, `ky-detail`. The list has j, k, enter, mod+enter, shift+a, shift+mod+arrowdown, `/` and one that is wrong; the detail a, j, mod+arrowleft |
| `chat` | `ch-start`, `ch-open` (`demo-session`), `ch-gone`, `ch-empty` (invalid) |
| `mic` | `mc-wave`, `mc-wave-hue`; `mc-hold`, `mc-start`, `mc-short` (3 s at most), `mc-later` (says where it goes after 1.5 s), `mc-stop` |
| `feed` | `fd-list`: 30 items with `fd-picture` (its `zoom` is ignored there) and `fd-words` |

The widget `last-click` (M, L): `wg-picture`, `wg-last`, `wg-talk` (records
for 10 s), `wg-open` (opens the app at `zoom`).
