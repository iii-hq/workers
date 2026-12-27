/** What the pages show: a pull request of Acme's shop, a delivery of Norte's warehouse, the e-mails that gave up. All invented. */
import {
  type ChartSeries,
  type GridColumn,
  type HostFile,
  type Hue,
  type MarkdownImages,
  type PictureRegion,
  regionAround,
  type VideoMark,
} from '@iii-dev/native-ui'

/** A file of ../files, served by `catalog6::file`. With `key` the app keeps it. */
export const file = (path: string, key?: string): HostFile => ({
  fn: 'catalog6::file',
  payload: { path },
  ...(key ? { key } : {}),
})

/** The pictures of the checkout, 390 by 844 at two pixels a point. */
export const PHONE = 390 / 844
export const PICTURES = [
  { path: 'cart-before.png', label: 'Before: an error page' },
  { path: 'cart-after.png', label: 'After: it tries again' },
  { path: 'cart-stock.png', label: 'After: the stock is back' },
  { path: 'cart-payment.png', label: 'After: on to the payment' },
]
export const MARKS: VideoMark[] = [
  { at: 2.5, label: 'The warehouse is off', tone: 'warning' },
  { at: 10, label: 'It answers again', tone: 'success' },
  { at: 11.5, label: 'The payment' },
]

/** Places on the screen of the warehouse. */
export const CONFIRM = { x: 0.094, y: 0.531 }
export const COUNTED = { x: 0.582, y: 0.372 }
export const PLACES: { id: string; label: string; region: PictureRegion | null }[] = [
  { id: 'whole', label: 'All of it', region: null },
  { id: 'button', label: 'The button', region: regionAround(CONFIRM.x, CONFIRM.y, 0.24, 0.2) },
  { id: 'field', label: 'The field', region: regionAround(COUNTED.x, COUNTED.y, 0.3, 0.25) },
  { id: 'corner', label: 'The corner', region: [0.9, 0.9, 0.1, 0.1] },
  { id: 'strip', label: 'A strip', region: [0, 0.06, 1, 0.1] },
  { id: 'tiny', label: 'A tiny one', region: regionAround(COUNTED.x, COUNTED.y, 0.01) },
  { id: 'past', label: 'Past the edge', region: [0.8, 0.8, 0.6, 0.6] },
  { id: 'outside', label: 'Outside', region: [1.2, 0, 0.5, 0.5] },
]

export const ARTICLE = `When \`warehouse-api\` is slow the checkout used to stop. Now it **says what is happening** and keeps the address.

## While it waits

![The checkout on a computer, with a line that says it tries again](shots/cart-wide.webp)

Before and after, on a phone:

![Before: an error page](shots/cart-before.png) ![After: the address is kept](shots/cart-after.png)

| | Before | After |
|---|---|---|
| The page | ![An error page](shots/cart-before.png) | ![The address](shots/cart-after.png) |
| Lost | 28 orders | none |

- The stock is back: ![the note](shots/cart-stock.png) and the person goes on.
- The recording: ![The recording, 14 seconds](https://acme.test/recordings/checkout.mp4)

[![The run, with its artifacts](shots/cart-payment.png)](https://acme.test/runs/9f2c1ab)

Still coming: ![A picture on its way](shots/later.png)

Not sent: ![a picture nobody sent](shots/nobody.png). Gone: ![a picture that is gone](shots/missing.png).
`
export const ARTICLE_IMAGES: MarkdownImages = {
  'shots/cart-wide.webp': { file: file('cart-wide.webp', 'wide-1'), w: 1280, h: 620 },
  'shots/cart-before.png': { file: file('cart-before.png', 'before-1'), w: 390, h: 844 },
  'shots/cart-after.png': { file: file('cart-after.png', 'after-1'), w: 390, h: 844, alt: 'After: the address stays' },
  'shots/cart-stock.png': { file: file('cart-stock.png', 'stock-1'), w: 390, h: 844 },
  'https://acme.test/recordings/checkout.mp4': { file: file('cart-after.png', 'after-1'), w: 390, h: 844, play: true },
  'shots/cart-payment.png': { file: file('cart-payment.png', 'payment-1'), w: 390, h: 844 },
  'shots/later.png': { w: 640, h: 360 },
  'shots/missing.png': { file: file('missing.png'), w: 640, h: 360 },
}

/** Two memories somebody corrected, as they were and as they are. */
export const MEMORIES: { id: string; before: string; after: string }[] = [
  { id: 'hour', before: 'warehouse-api is slow at noon.', after: 'warehouse-api is slow around noon on Fridays.' },
  {
    id: 'texts',
    before: 'Mira writes the texts of the site. Do not rewrite them.',
    after: 'Mira and Ana write the texts of the site. Ask before you rewrite them.',
  },
  { id: 'price', before: 'Prices are stored as decimals.', after: 'Prices are stored in cents, never as decimals.' },
]

export interface Letter {
  id: string
  sent: number
  to: string
  template: 'receipt' | 'shipped' | 'password-reset'
  order: number | null
}
export const TEMPLATE_HUES: Record<Letter['template'], Hue> = {
  receipt: 'blue',
  shipped: 'teal',
  'password-reset': 'amber',
}
const PEOPLE = [
  'lia@moreira',
  'rui@tavares',
  'davi@rocha',
  'noa@pires',
  'compras@casa-lume',
  'iara@duarte',
  'teo@alves',
  'ana@prado',
]
/** The 41 e-mails that gave up, from 13:11 on, a minute or so apart. */
export const letters = (now: number): Letter[] =>
  Array.from({ length: 41 }, (_, i) => {
    const template = i < 25 ? 'receipt' : i < 35 ? 'shipped' : 'password-reset'
    return {
      id: `m${i + 1}`,
      sent: now - 75 * 60_000 + i * 47_000,
      to: `${PEOPLE[i % PEOPLE.length]}.example`,
      template,
      order: template === 'password-reset' ? null : 4776 + i,
    }
  })
export const LETTER_COLUMNS: GridColumn<Letter>[] = [
  { id: 'sent', title: 'sent', type: 'time', width: 120 },
  { id: 'to', title: 'to', width: 240 },
  {
    id: 'template',
    title: 'template',
    type: 'choice',
    options: Object.entries(TEMPLATE_HUES).map(([value, hue]) => ({ value, hue })),
  },
  { id: 'order', title: 'order', type: 'number', decimals: 0, empty: 'none' },
]

/** How loud each fifth of a second is: me, then the agent; the last ones it has not said yet. */
const loud = (i: number, from: number, to: number) => (i >= from && i < to ? 4 + ((i * 7) % 11) : 0)
const bars = (count: number, start: number, from: number, to: number) =>
  Array.from({ length: count }, (_, i) => loud(i + start, from, to))
export const TALK: ChartSeries = [bars(40, 0, 0, 12), bars(40, 0, 18, 80)]
export const TALK_AHEAD: ChartSeries = [bars(20, 40, 0, 0), bars(20, 40, 18, 58)]
