/**
 * Draws the pictures and the recordings of files/ (the ones git keeps), and
 * src/stills.ts, the small ones that go in the bundle: the checkout of Acme
 * and a screen of the Norte warehouse, two companies that do not exist.
 *
 *   CHROMIUM=<chrome-headless-shell or chrome> node examples/catalog6/draw.mjs
 *
 * Needs a Chromium and ffmpeg (libx264, libvpx-vp9, libwebp). Only to change
 * a picture: the build and the tests read what files/ has.
 */
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const files = join(here, 'files')
const tmp = mkdtempSync(join(tmpdir(), 'catalog6-'))
const chromium = process.env.CHROMIUM ?? 'chromium'

// ── The pages ───────────────────────────────────────────────────────────────

const SANS = "font-family:Inter,'Liberation Sans',Arial,sans-serif"
const SERIF = "font-family:'Liberation Serif',Georgia,serif"
const page = (body, css = '') =>
  `<!DOCTYPE html><meta charset="utf-8"><style>*{box-sizing:border-box;margin:0}body{${SANS};color:#1C1B19;background:#fff;
font-size:13px;line-height:1.4}${css}</style>${body}`

const SHOP = `header{display:flex;justify-content:space-between;align-items:center;height:56px;padding:0 20px;
border-bottom:1px solid #E6E3DC}header b{${SERIF};font-size:22px}.steps{display:flex;gap:14px;padding:16px 20px 0;color:#77736A;
font-size:12px}.steps b{color:#1C1B19;border-bottom:2px solid #1F5C46;padding-bottom:4px}.note{display:flex;gap:12px;
align-items:center;margin:14px 20px 0;padding:11px 14px;border:1px solid;border-radius:6px;font-size:12px}.note b{display:block;
font-size:13px}.dot{width:18px;height:18px;border-radius:50%;flex:none}h1{${SERIF};font-weight:400;font-size:23px;
padding:20px 20px 6px}.f{display:grid;grid-template-columns:1fr 1fr;gap:10px 12px;padding:0 20px}.f div{font-size:11px;
color:#57534A}.f p{border:1px solid #D9D5CB;border-radius:5px;padding:10px 12px;font-size:13px;color:#1C1B19;margin-top:3px}
.w{grid-column:1/3}.cart{margin:18px 20px 0;padding:14px;background:#F4F1EA;border-radius:8px}.item{display:flex;gap:12px;
align-items:center;padding:4px 0}.item i{width:44px;height:44px;border-radius:5px;flex:none;display:grid;place-items:center}
.item span{flex:1}.item small{display:block;color:#77736A}.total{display:flex;justify-content:space-between;padding:16px 20px;
font-weight:700}.go{margin:0 20px;padding:14px;border-radius:6px;background:#1F5C46;color:#fff;text-align:center;font-weight:700}`

const MUG = `<i style="background:#EFD9C7"><svg width="28" height="28"><rect x="5" y="7" width="15" height="16" rx="2" fill="#C4623B"/>
<path d="M20 11h4v7h-4" fill="none" stroke="#C4623B" stroke-width="2.5"/></svg></i>`
const LAMP = `<i style="background:#DCE4DC"><svg width="28" height="28"><path d="M8 24h12M14 24V13l7-5" stroke="#6B5A24" stroke-width="2"
fill="none"/><path d="M15 4l10 5-6 7z" fill="#D9A62E"/></svg></i>`
const BAG = `<svg width="20" height="20"><path d="M3 7h14v11H3zM7 7a3 3 0 0 1 6 0" fill="none" stroke="#1C1B19" stroke-width="1.6"/></svg>`
const CART = `<div class="cart"><div class="item">${MUG}<span>Enamel mug, sand<small>2 of them</small></span>R$ 118</div>
<div class="item">${LAMP}<span>Desk lamp, brass<small>1 of them</small></span>R$ 289</div></div>`
const FIELDS = `<h1>Where should it go?</h1><div class="f"><div>Postcode<p>01310-100</p></div><div>Number<p>1578</p></div>
<div class="w">Street<p>Avenida Paulista</p></div><div>Complement<p>Apt 62</p></div><div>City<p>São Paulo</p></div></div>`
const STEPS = (on) =>
  `<div class="steps">${['Cart', 'Address', 'Payment'].map((s) => (s === on ? `<b>${s}</b>` : `<span>${s}</span>`)).join('<span>›</span>')}</div>`
const head = `<header><b>acme</b>${BAG}</header>`

const NOTES = {
  waiting: (n) =>
    `<div class="note" style="background:#FFF5DB;border-color:#EBD396"><span class="dot" style="border:2px solid #C08A1E;border-right-color:#EBD396;transform:rotate(${n * 67}deg)"></span><span><b>We’re checking the stock again</b>Try ${n} of 5. Your cart and address are kept.</span></div>`,
  ok: () =>
    `<div class="note" style="background:#E6F3EA;border-color:#A9D2B6"><span class="dot" style="background:#1F7A4D"></span><span><b>Everything is in stock</b>Nothing was lost.</span></div>`,
}
const phone = (note) =>
  page(
    `${head}${STEPS('Address')}${note}${FIELDS}${CART}<div class="total"><span>Total</span><span>R$ 407</span></div><div class="go">Continue to payment</div>`,
    SHOP,
  )
const broken = page(
  `${head}<div style="text-align:center;padding-top:210px"><svg width="56" height="42"><path d="M8 4h40l6 34H2z" fill="none" stroke="#9A958A"
stroke-width="1.6"/><path d="M22 15l12 12m0-12l-12 12" stroke="#9A958A" stroke-width="1.6"/></svg><h1 style="padding:18px 0 4px">Something went wrong</h1>
<p style="color:#77736A">Error 504. Go back and try again.</p><p style="display:inline-block;margin-top:22px;border:1px solid #1C1B19;border-radius:6px;
padding:11px 24px;font-weight:700">Back to the cart</p></div>`,
  SHOP,
)
const paying = page(
  `${head}${STEPS('Payment')}<h1>How do you want to pay?</h1><div class="f"><div class="w">Card number<p>0000 0000 0000 0000</p></div><div>Valid until<p>12/29</p></div><div>Code<p>000</p></div></div>${CART}<div class="total"><span>Total</span><span>R$ 407</span></div><div class="go">Pay R$ 407</div>`,
  SHOP,
)
const wide = page(
  `${head}${STEPS('Address')}<div style="display:grid;grid-template-columns:1fr 380px;gap:24px;padding-right:20px"><div>${NOTES.waiting(2)}${FIELDS}</div><div style="padding-top:14px">
${CART.replace('margin:18px 20px 0;', '')}<div class="total"><span>Total</span><span>R$ 407</span></div><div class="go">Continue to payment</div></div></div>`,
  SHOP,
)

const DESK = `body{background:#48565E}.win{position:absolute;inset:14px 24px 42px;background:#FCFCFA;border-radius:8px;overflow:hidden}
.tabs{background:#E3E6E1;height:34px;padding:8px 14px;font-size:12px}.url{height:36px;padding:9px 122px;background:#F8F9F6;color:#3B454D}
nav{background:#1B3A57;height:48px;display:flex;align-items:center;gap:32px;padding:0 24px;color:#B7C7D6;font-size:14px}
nav b{color:#fff}.in{padding:18px 32px}h2{font-size:24px;margin:8px 0 2px}.mid{color:#5B6670}table{width:100%;
border-collapse:collapse;margin:16px 0 28px}th{background:#F1F3EF;color:#5B6670;font-size:12px;text-align:left;padding:6px 16px}
td{border-bottom:1px solid #DDE1DC;padding:8px 16px;height:44px}td p,.btn{display:inline-block;border:1px solid #B9C0BA;border-radius:4px;
background:#fff}td p{width:80px;height:30px;padding:5px 11px;text-align:right}.btn{padding:9px 16px;font-weight:700;margin-right:10px}
.bar{position:absolute;left:0;right:0;bottom:0;height:32px;background:#1F272C;color:#E4EAED;text-align:right;padding:7px 18px}`
const delivery = (done) =>
  page(
    `<div class="win"><div class="tabs">Norte, delivery 4418</div><div class="url">portal.norte.example/deliveries/4418</div><nav><b style="letter-spacing:1.5px">NORTE</b><span>Stock</span><b style="border-bottom:4px solid #F0B84A;padding:14px 0 10px">Deliveries</b><span>Returns</span><span>Labels</span><span>Settings</span></nav>
<div class="in"><span class="mid">Deliveries / 4418</span><h2>Delivery 4418</h2><span class="mid">Casa Norte, arrived at 11:28 at gate 3</span>
<table><tr><th>Product<th>Boxes<th>Expected<th>Counted<th>Shelf<th>Weight</tr><tr><td>Teapot, clay<td>6<td>60<td><p>${done ? 60 : ''}</p><td>C-14<td>31 kg</tr>
<tr><td>Teapot, clay, small<td>3<td>30<td><p>${done ? 30 : ''}</p><td>C-15<td>11 kg</tr></table>${
      done
        ? '<div style="background:#E7F1E6;border:1px solid #9CC3A0;border-radius:5px;padding:8px 16px;width:700px;color:#214F2B"><b>Received at 14:27 by Acme shop</b><br>Stock was added to shelf C.</div>'
        : '<span class="btn" style="background:#1B3A57;color:#fff">Confirm receipt</span><span class="btn">Report a problem</span><span class="mid">Confirm after counting the boxes.</span>'
    }<h3 style="margin:36px 0 10px">Notes from the gate</h3><div style="border:1px solid #DDE1DC;border-radius:5px;padding:12px 16px;width:700px;background:#fff">11:28&nbsp;&nbsp; Counted 60 and 30. Two boxes are wet, the teapots are fine.<br><span class="mid">Rui, gate 3</span></div></div></div><div class="bar">14:26</div>`,
    DESK,
  )

// ── From a page to a file ───────────────────────────────────────────────────

const ffmpeg = (...args) => execFileSync('ffmpeg', ['-y', '-loglevel', 'error', ...args.map(String)])
let shots = 0
/** A page drawn at `w` by `h` points, `scale` pixels each: the path of its PNG. */
function shoot(html, w, h, scale = 1) {
  const name = join(tmp, `shot-${shots++}`)
  writeFileSync(`${name}.html`, html)
  execFileSync(
    chromium,
    [
      ...['--headless', '--no-sandbox', '--hide-scrollbars', '--disable-gpu', `--window-size=${w},${h}`],
      ...[`--force-device-scale-factor=${scale}`, `--screenshot=${name}.png`, `file://${name}.html`],
    ],
    { stdio: 'ignore' },
  )
  return `${name}.png`
}
/** 256 colours are enough for these pages, and a quarter of the bytes. */
const png = (shot, name) =>
  ffmpeg('-i', shot, '-vf', 'split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=none', join(files, name))
/** A small one for the bundle: `w` pixels wide, as a data URI. */
function still(shot, w, quality) {
  const out = join(tmp, 'still.webp')
  ffmpeg('-i', shot, '-vf', `scale=${w}:-2`, '-quality', quality, out)
  return `data:image/webp;base64,${readFileSync(out).toString('base64')}`
}

const before = shoot(broken, 390, 844, 2)
const after = shoot(phone(NOTES.waiting(2)), 390, 844, 2)
const stocked = shoot(phone(NOTES.ok()), 390, 844, 2)
const payment = shoot(paying, 390, 844, 2)
const desk = shoot(delivery(false), 1280, 800, 1.5)
const wideShot = shoot(wide, 1280, 620)
png(before, 'cart-before.png')
png(after, 'cart-after.png')
png(stocked, 'cart-stock.png')
png(payment, 'cart-payment.png')
ffmpeg('-i', wideShot, '-quality', 82, join(files, 'cart-wide.webp'))
ffmpeg('-i', desk, '-q:v', 4, join(files, 'delivery.jpg'))
ffmpeg('-i', shoot(delivery(true), 1280, 800, 1.5), '-q:v', 4, join(files, 'delivery-done.jpg'))

// Two frames of 200 by 120: only the first one shows.
const card = (text, fill) =>
  shoot(
    page(
      `<p style="display:grid;place-items:center;height:120px;font-size:22px;color:#fff;background:${fill}">${text}</p>`,
    ),
    200,
    120,
  )
card('Frame 1', '#1F5C46')
card('Frame 2', '#A32020')
ffmpeg('-framerate', 2, '-start_number', shots - 2, '-i', join(tmp, 'shot-%d.png'), join(files, 'two-frames.gif'))

// The recording: 14 s of the checkout, the warehouse off at 2.5 s and back at 10, with a low note while it waits.
const scenes = [
  [phone(''), 2.5],
  ...[1, 2, 3, 4, 5].map((n) => [phone(NOTES.waiting(n)), 1.5]),
  [phone(NOTES.ok()), 1.5],
  [paying, 2.5],
]
const list = scenes.map(([html, seconds]) => `file '${shoot(html, 390, 844)}'\nduration ${seconds}`).join('\n')
writeFileSync(join(tmp, 'scenes.txt'), list)
const video = ['-f', 'concat', '-safe', 0, '-i', join(tmp, 'scenes.txt')]
const sound = ['-f', 'lavfi', '-i', "aevalsrc='0.08*sin(2*PI*220*t)*between(t,2.5,10)':s=32000"]
const h264 = ['-c:v', 'libx264', '-preset', 'veryslow', '-crf', 30, '-pix_fmt', 'yuv420p', '-profile:v', 'main']
ffmpeg(
  ...video,
  ...sound,
  '-r',
  10,
  ...h264,
  '-g',
  20,
  '-c:a',
  'aac',
  '-b:a',
  '32k',
  '-t',
  14,
  '-movflags',
  '+faststart',
  join(files, 'checkout.mp4'),
)
ffmpeg(
  '-ss',
  9,
  '-t',
  2,
  '-i',
  join(files, 'checkout.mp4'),
  '-an',
  ...h264,
  '-movflags',
  '+faststart',
  join(files, 'short.mp4'),
)
ffmpeg('-i', join(files, 'short.mp4'), '-c:v', 'libvpx-vp9', '-crf', 45, '-b:v', 0, join(files, 'short.webm'))

writeFileSync(
  join(here, 'src/stills.ts'),
  `/** Written by draw.mjs: small pictures that travel in the bundle, as data URIs. */
/** The checkout after the change, 48 px wide: what shows until the sharp one is there. */
export const CART_SMALL = '${still(after, 48, 40)}'
/** The first frame of the recording, 240 px wide. */
export const CHECKOUT_POSTER = '${still(after, 240, 50)}'
/** The screen of the warehouse, 480 px wide. */
export const DELIVERY_SMALL = '${still(desk, 480, 55)}'
`,
)
rmSync(tmp, { recursive: true })
