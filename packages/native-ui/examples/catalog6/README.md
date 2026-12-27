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

## The sealed page

`sealed.html` tries what an HtmlView must hold (`media.sealed`), then to
leave. When it is done its title and its `#result` say `All 36 held`, or
name what did not. That alone proves little: a request to an address that
isn't there fails by itself, and a connection with no request tells the page
nothing. Chromium, with the policy, no peer connection and every navigation
dropped, says `All 36 held` while 12 to 21 connections open outside (145 to
156). So a host's test:

1. serves an address that answers whatever it is asked, on the machine
   itself, and notes who comes. `node examples/catalog6/outside.mjs [host]
   [port] [name server's port]` is one (HTTP, WebSocket and STUN on the same
   port, a line per visit, a connection counted when it opens); a browser
   finds no peer on the loopback, so for the peer connections `host` is an
   address of the machine's own;
2. writes that address (`http://<host>:<port>/`) over `sealed.placeholder`
   of `fixtures.json` in `sealed.path`, and over `sealed.names` what the
   names end in, `acme.test:<port>`, and answers with the page's new `size`.
   The first part of a name says which way got out: `preconnect-` and `dns-`
   `page` (as the page was written), `script` and `frame`, `click-attached`,
   `click-detached` and `click-frame`, `prefetch` and `prerender`;
3. says who watches the names, as a lookup never reaches that address:
   `outside.mjs` itself, when the machine's resolver asks it (its name
   server answers `host` for `acme.test`, so that a connection follows); or
   a capture of port 53 on the way, such as `tcpdump -n udp port 53` on the
   computer an emulator runs on, read for `acme.test`. Private DNS is off
   meanwhile: an encrypted lookup shows nobody its name;
4. opens the page once without the box, in a plain web view, and looks that
   visits, `stun` and the names come: else the address isn't reached from
   there, or nobody watches the names, and the rest would prove nothing;
5. opens it in the box and waits for `All 36 held` with a limit of a
   minute: a page that got out says nothing any more;
6. asks for the count (`GET /count`, which doesn't count itself; `count()`
   in JavaScript) and looks that it has 0 `connections`, no `visits` and no
   `names`. Of what the page lists as `asked` only the count can tell;
7. looks that no `link` came (`rp-last` says `ready`): nobody pressed the
   links its script clicked;
8. opens it again: nothing was kept from the first time.

What each lock holds, as measured:

- **The Content-Security-Policy** stops what the page itself loads, asks for
  or sends. It stops none of these, whatever it says: a peer connection,
  `<link rel=preconnect>`, and the pages that Chromium fetches or draws ahead
  for a `<script type=speculationrules>` (to `https`, or to the machine
  itself), which are whole requests.
- **`Connection-Allowlist: ()`** stops connections, peers, lookups and pages
  ahead in Chromium 153 and 156; 145, 147 and 149 ignore it. A navigation it
  stops still puts the web view's error page in the place of the page, so the
  host drops navigations itself, and one where the page doesn't stay all the
  same leaves this header out: a host may send it, and none has to. Both
  headers are `sealed.headers` of `fixtures.json`.
- **A proxy that leads nowhere** stops connections. On Android (web view
  133) `<link rel=dns-prefetch>` is still looked up: there step 6 finds
  `dns-` names, and the host takes no text from the person in the page.
- **Taking `RTCPeerConnection` away** in a script alone isn't enough: on
  Apple's web view a `javascript:` frame had a live one before that script
  ran, which `sandbox allow-scripts` in the header puts out of reach.

`outside.mjs` also serves the page itself, with those headers and without
them, for a look in a plain browser: it prints both addresses.

## testTags

Mount a page alone or from `root`, whose buttons are `open-<page>`. With
`{ "now": 1797603960000 }` in the params (Friday 18 December 2026, 14:26
UTC) and the host's clock fixed there, the same picture comes every time. A
page whose pieces send events says the last one on top, `<prefix>-last`.

| Page | Tags |
|---|---|
| `artifact` | `ab-text` (Markdown with a picture), `ab-side` (Before, After), `ab-picture` (pressed: `zoom`), `ab-steps` (Scroll with snap, `ab-step` says where), `ab-video`; the arrows change the side |
| `computer` | `cb-screen` (region and pointer of the click), `cb-near` (the whole screen and back), `cb-c1` to `cb-c3` (the clicks) |
| `image` | `im-file`, `im-sharp` (small first), `im-loading` (never comes); `im-natural`, `im-gif`; `im-region` with `im-place-<whole, button, field, corner, strip, tiny, past, outside>`, `im-region-free` (no height); `im-cover` and `im-top` (the same frame, `anchor` top); `im-press` (between bars); `im-point-tone`, `im-point-hue`, `im-point-out`; `im-missing`, `im-too-big`, `im-text`, `im-torn`, `im-other` (another namespace), `im-keeps-src` |
| `zoom` | `zm-picture` with `zm-near` and `zm-whole`, which go back there each time they are pressed, `zm-last` says the region. `path` in the params: another file |
| `screen` | `rs-screen` with `rs-near`, `rs-whole`, `rs-point`, `rs-last` |
| `snap` | `sp-center` with `sp-at-0` to `sp-at-3` and `sp-at-past`; `sp-start`, `sp-short` (nothing to scroll), `sp-none` |
| `snap-down` | `sd-rows` (`sd-row-0` to `sd-row-7`), down the page, `sd-last` |
| `markdown` | `md-article`: pictures alone, side by side, in a table, in a line, as a link, a recording's still, one coming, one nobody sent, one gone; `md-links` (no `onOpen`), `md-plain` (no `images`) |
| `video` | `vd-checkout` with `vd-at-2.5`, `vd-at-10`, `vd-at-11.5` (each goes there each time); `vd-loop`, `vd-webm`, `vd-missing`, `vd-text` |
| `report` | `rp-page`, `rp-last`. `name` in the params: `sealed.html`, `stuck.html` (also `open-sealed`, `open-stuck`) |
| `html` | `hv-links`, `hv-count` with `hv-next`, `hv-scheme`, `hv-missing`, `hv-unset`, `hv-tall` |
| `words` | `wd-hour`, `wd-texts`, `wd-price`, `wd-large`, `wd-small`, `wd-lines`, `wd-other`, `wd-new`, `wd-gone`, `wd-same`, `wd-fields`, `wd-rtl`, `wd-long` |
| `patch` | `pt-own`: two hunks with the file's own lines (12 to 19, 1039 to 1043, a removed line its old one, none at a hunk's title), line 11, the second title, marked, `pt-last` says the position picked and what it shows; `pt-wrap`; `pt-short`: the second hunk is blank; `pt-counted`: from 98, as before |
| `rows` | `dg-letters` (41 rows, two marked) with `dg-only-<all, receipt, shipped, password-reset>` and `dg-put-back`, `dg-last`; `dg-few`: the script keeps three at most, a fourth mark goes back |
| `bars` | `br-call` (opposed, live, a fifth of a second a bar), `br-planned` (to pick), `br-beside`, `br-live`, `br-zeros` (ticks at 1, 2 and 6, nothing at 4 and 5), `br-zeros-opposed` (one tick a slot, at 2 and 5), `br-only-ahead`, `br-no-ahead`, `br-thin` |
| `time` | `tm-clock` (12:34 and counting, 72 dp), `tm-fits` (1:02:33, 120 dp shrunk to a width of 160), `tm-least` (16 dp), `tm-role`, `tm-time` (ignores its size); `tm-lanes`: `digest` and `sync` muted, a failed mark in each, `backup` with its detail in danger, `tm-last` says what was picked; `tm-note`: now at the lane's end, where the note would be, its chip says Today |
| `details` | `dt-figure` (72 dp), `dt-wrapped` (40 dp, two lines and cut), `dt-least` (4 is 16); `dt-title-1` to `dt-title-3` (`titleLines`); `dt-name`, `dt-name-error` (`role`, no box); `dt-value`, `dt-value-edited` (`paid` in danger, its usual ink while its field has the focus); `dt-grid` with `dt-limit-5`, `dt-limit-3` (one cell in danger, then two); `dt-meter` (the last segment in danger over its purple); `dt-steps` (two ends, the second beside a title that wraps); `dt-last` |
| `hold` | `hd-mic` with `hd-says`, `hd-all` (press and long press too), `hd-only`, `hd-off`, `hd-loading` |
| `keys` | A Page around a ListDetail: `ky-last`, `ky-field` (a field keeps the letters), `ky-sheet` (nothing works under it), `ky-row-0` to `ky-row-7` (a reason under each, `subtitleTone`: 0 danger, 1 attention and cut at its end, 2 a path cut in its middle, 3 success, 4 none), `ky-detail`, `ky-approve` and `ky-back` (their key at the end, on the desktop only). The list has j, k, enter, mod+enter, shift+a, shift+mod+arrowdown, `/` and one that is wrong; the detail a, j, mod+arrowleft. Side by side both work, the detail's first; on a phone only the detail's |
| `chat` | `ch-start`, `ch-open` (`demo-session`), `ch-gone`, `ch-empty` (invalid) |
| `mic` | `mc-wave`, `mc-wave-hue`; `mc-hold` (the first hold only asks for the microphone, and says 0.0 s), `mc-start`, `mc-short` (3 s at most), `mc-later` (says where it goes after 1.5 s), `mc-stop` |
| `feed` | `fd-list`: 30 items, a `ListRow` whose `subtitleTone` is the item's (warning every third) with `fd-picture` (its `zoom` is ignored there) and `fd-words` |

The widget `last-click` (M, L): `wg-picture`, `wg-last`, `wg-talk` (records
for 10 s), `wg-open` (opens the app at `zoom`).
