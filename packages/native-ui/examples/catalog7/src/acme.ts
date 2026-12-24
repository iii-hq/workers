/** What the pages show: the checkout of Acme's shop, as screens at their places and the notes about them. All invented. */
import type { Board, BoardFile, CanvasLabel, CanvasPin, CanvasPlaying, HostFile } from '@iii-dev/native-ui'

/** A file of ../files, served by `catalog7::file`. With `key` the app keeps it. */
export const file = (path: string, key?: string): HostFile => ({
  fn: 'catalog7::file',
  payload: { path },
  ...(key ? { key } : {}),
})

/** A picture as its files have it: the full one and one at a third. `w`: the full one's width in px. */
export const picture = (name: string, w: number): BoardFile[] => [
  { w: Math.round(w / 3), ...file(`${name}-small.webp`, `${name}-small`) },
  { w, ...file(`${name}.webp`, name) },
]

/** The screens, by id: the picture's width in px, its size in units, its name. */
export const SCREENS = {
  cart: { px: 585, w: 390, h: 844, title: 'Cart' },
  addr: { px: 585, w: 390, h: 844, title: 'Address' },
  pay: { px: 585, w: 390, h: 844, title: 'Payment' },
  done: { px: 585, w: 390, h: 844, title: 'Thank you' },
  slow: { px: 390, w: 390, h: 844, title: 'Stock is slow' },
  kept: { px: 390, w: 390, h: 844, title: 'Reserved' },
  fold: { px: 851, w: 851, h: 882, title: 'Address, unfolded' },
  wide: { px: 900, w: 1440, h: 900, title: 'Address, computer' },
} as const
export type ScreenId = keyof typeof SCREENS

export const screen = (id: ScreenId, x: number, y: number, more: Partial<Board> = {}): Board => {
  const { px, ...size } = SCREENS[id]
  return { id, x, y, ...size, files: picture(id, px), ...more }
}

/** The screens that play, and what a link of their page may name. */
export const PLAYS = ['cart', 'addr', 'pay', 'done', 'fold', 'wide']

export const CHECKOUT: Board[] = [
  screen('cart', 0, 0),
  screen('addr', 470, 0),
  screen('pay', 940, 0),
  screen('done', 1410, 0),
  screen('slow', 1960, 0),
  screen('kept', 2430, 0),
  screen('fold', 0, 1140),
  screen('wide', 931, 1140),
].map((b) => (PLAYS.includes(b.id) ? { ...b, playable: true } : b))

export const SECTIONS: CanvasLabel[] = [
  { id: 'way', x: 0, y: 0, text: 'The way through', detail: '4 screens' },
  { id: 'trouble', x: 1960, y: 0, text: 'When the warehouse is slow' },
  { id: 'bigger', x: 0, y: 1140, text: 'Bigger screens' },
]

/** The notes of a round, by where each is in it. */
export const NOTES: (CanvasPin & { words: string })[] = [
  {
    id: 'n1',
    board: 'addr',
    x: 0.5,
    y: 0.36,
    n: 1,
    state: 'done',
    words: 'Ask for the postcode only, and find the rest',
  },
  { id: 'n2', board: 'pay', x: 0.72, y: 0.3, n: 2, state: 'doing', words: 'Say what Pix saves' },
  { id: 'n3', board: 'pay', x: 0.5, y: 0.93, n: 3, state: 'waiting', words: 'The price on the button' },
  { id: 'n4', board: 'done', x: 0.4, y: 0.4, n: 4, state: 'draft', words: 'Larger words here' },
]

/** The page of a screen, to play in its place. */
export const playingOf = (board: string, page?: CanvasPlaying['page']): CanvasPlaying => ({
  board,
  src: file(`${board}.html`),
  ...(page ? { page } : {}),
})

/** The screen that a link of the page names (`kept.html`), or null. */
export const screenOf = (href: string): string | null => {
  const id = /^([a-z]+)\.html$/.exec(href)?.[1]
  return id !== undefined && id in SCREENS ? id : null
}

/** How many boards the big table has: names under groups of them, as a library of drawings. */
export const TABLE = 200
const NAMES = [
  'Checkout',
  'Courier map',
  'Board meeting',
  'First run',
  'Usage page',
  'Autumn launch',
  'Labels',
  'Invoices',
]
const IN_GROUP = 8
const PHONES: ScreenId[] = ['cart', 'addr', 'pay', 'done', 'slow', 'kept']

/** `TABLE` screens in groups of eight, five groups a row, each with its name under it. */
export function table(): { boards: Board[]; labels: CanvasLabel[] } {
  const boards: Board[] = []
  const labels: CanvasLabel[] = []
  for (let group = 0; group * IN_GROUP < TABLE; group++) {
    const [left, top] = [(group % 5) * 2100, Math.floor(group / 5) * 760]
    const count = Math.min(IN_GROUP, TABLE - group * IN_GROUP)
    labels.push({
      id: `g${group}`,
      x: left,
      y: top + 422,
      text: `${NAMES[group % NAMES.length]} ${Math.floor(group / NAMES.length) + 1}`,
      detail: `${count} screens`,
      place: 'below',
      minZoom: 0.04,
    })
    for (let i = 0; i < count; i++) {
      const id = PHONES[(group + i) % PHONES.length] ?? 'cart'
      boards.push({ ...screen(id, left + i * 240, top), id: `g${group}-${i}`, w: 195, h: 422, title: undefined })
    }
  }
  return { boards, labels }
}
