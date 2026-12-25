/**
 * The canvas worker in memory: Acme's canvases, and every function the app
 * calls over them, with the shapes of ../tests/golden/schemas. The tests run
 * it under the test host; a script can draw it in a browser too.
 */

export type Json = Record<string, unknown>

/** What a call is refused with. */
export class Refused extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

export const SECOND = 1000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR
export const SAO_PAULO = 'America/Sao_Paulo'
const AHEAD = -3 * HOUR
/** Friday 18 December 2026, 14:32 in São Paulo. */
export const NOW = Date.UTC(2026, 11, 18, 17, 32)
/** A time of the days before it, on São Paulo's clock. */
export const at = (daysAgo: number, hour: number, minute = 0): number =>
  Date.UTC(2026, 11, 18, hour, minute) - AHEAD - daysAgo * DAY

export interface Board {
  id: string
  title: string
  x: number
  y: number
  w: number
  h: number
  /** Its picture, one of the demo's; null: only planned. */
  img: string | null
  state?: 'drawing'
  kind?: 'still'
  section?: string
  links?: { href: string; board: string }[]
  trouble?: string
}
export type Scene = Board[]

export interface Note {
  id: string
  n: number
  state: string
  board?: string
  x?: number
  y?: number
  words: string
  answer?: string
  question?: string
  reply_to?: string
  by?: string
}

export interface Round {
  round: number
  kind: 'notes' | 'asked' | 'conversation' | 'brought'
  status: 'sent' | 'drawing' | 'done' | 'stopped'
  title: string
  about?: string
  summary?: string
  notes: Note[]
  steps?: { board: string; state: string }[]
  created_at: number
  done_at?: number
  stuck?: boolean
  busySince?: number
  dropped?: boolean
  /** Dropped, and never here: it came so. */
  cameWithout?: boolean
  before: Scene
  after: Scene | null
}

export interface Canvas {
  id: string
  title: string
  project?: string
  tags: string[]
  agent?: { session_id: string; harness: string; harness_name: string; title: string }
  updated: number
  created: number
  archived?: boolean
  scene: Scene
  sections: { id: string; title: string }[]
  drafts: Note[]
  rounds: Round[]
  /** The last round the person saw. */
  seen: number
  /** What was settled, a line each. */
  agreed?: string[]
}

/** An open conversation. */
export interface Talk {
  session_id: string
  title: string
  harness: string
  busy: boolean
  updated_at: number
}
export interface Harness {
  id: string
  name: string
  trouble?: string
  accounts?: { id: string; name: string; default: boolean }[]
}

export interface World {
  canvases: Canvas[]
  /** Functions that fail, and how. */
  broken: Record<string, { code: string; message: string }>
  /** The functions whose next call is done, and whose answer doesn't come back. */
  lost: Set<string>
  noPictures?: Json
  unreadable?: Json[]
  /** Why nothing can be written to the engine's disk. */
  disk?: string
  /** Rounds whose files are broken, by their numbers: they are only named. */
  brokenRounds?: number[]
  /** What each request that has an id was answered. */
  answered?: Map<string, unknown>
  /** Nobody hears the notes, and why. */
  deaf?: string
  talks: Talk[]
  harnesses: Harness[]
  /** The browser that makes the pictures. */
  browser: { state: 'ready' | 'installing' | 'missing' | 'off'; progress?: number; why?: string }
  /** A picture's bytes, and a page's. */
  bytes: (img: string, page: boolean) => Uint8Array | Promise<Uint8Array>
}

// ── Acme's canvases ─────────────────────────────────────────────────────────

const SIZES: Record<string, [w: number, h: number]> = {
  'co-fold': [851, 882],
  'co-wide': [1440, 900],
  'cr-fold': [851, 882],
  au: [600, 800],
  'au-wide': [1200, 628],
  lb: [600, 600],
  tc: [1200, 800],
  iv: [794, 1123],
  'us-wide': [1440, 900],
  dk: [1280, 720],
}
const sizeOf = (img: string): [number, number] => SIZES[img] ?? SIZES[img.split('-')[0]] ?? [390, 844]

/** Between two screens, and over a row: names stand there, at the size they are read at. */
const BETWEEN = 120
const OVER = 300

/** Rows of `picture:title`, laid as the worker lays them. */
function rows(...lines: string[][]): Scene {
  let y = 0
  return lines.flatMap((line) => {
    let x = 0
    let tallest = 0
    const placed = line.map((said, i): Board => {
      const [img, title] = said.split(':')
      const [w, h] = sizeOf(img)
      const board = { id: `${img}-${i}-${y}`, title, x, y, w, h, img }
      x += w + BETWEEN
      tallest = Math.max(tallest, h)
      return board
    })
    y += tallest + OVER
    return placed
  })
}

const claude = (title: string) => ({
  session_id: `s-${title.toLowerCase().replace(/\W+/g, '-')}`,
  harness: 'claude-code',
  harness_name: 'Claude Code',
  title,
})

const board = (id: string, title: string, x: number, y: number, img: string, more: Partial<Board> = {}): Board => {
  const [w, h] = sizeOf(img)
  return { id, title, x, y, w, h, img, ...more }
}

const CART = board('cart', 'Cart', 0, 0, 'co-cart', {
  section: 'way',
  links: [{ href: 'address.html', board: 'addr' }],
})
const ADDRESS = (img: string) =>
  board('addr', 'Address', 510, 0, img, { section: 'way', links: [{ href: 'payment.html', board: 'pay' }] })
const PAYMENT = (img: string) =>
  board('pay', 'Payment', 1020, 0, img, { section: 'way', links: [{ href: 'done.html', board: 'done' }] })
const THANKS = board('done', 'Thank you', 1530, 0, 'co-done', { section: 'way' })
const LATE = board('late', 'Stock is slow', 2160, 0, 'st-1', { section: 'slow', kind: 'still' })
const KEPT = board('kept', 'Reserved', 2670, 0, 'st-2', { section: 'slow', kind: 'still' })
const FOLD = board('fold', 'Address, fold', 0, 1144, 'co-fold', { section: 'big' })
const WIDE = board('wide', 'Address, computer', 971, 1144, 'co-wide', { section: 'big' })

const FIRST: Scene = [CART, ADDRESS('co-addr1'), PAYMENT('co-pay1'), THANKS]
const SLOW: Scene = [...FIRST, LATE, KEPT]
const BIGGER: Scene = [...SLOW, FOLD, WIDE]
const POSTCODE: Scene = [CART, ADDRESS('co-addr'), PAYMENT('co-pay'), THANKS, LATE, KEPT, FOLD, WIDE]

const asked = (round: number, title: string, about: string, when: number, before: Scene, after: Scene): Round => ({
  round,
  kind: 'asked',
  status: 'done',
  title,
  about,
  notes: [],
  created_at: when - 12 * MINUTE,
  done_at: when,
  before,
  after,
})

const NOTES: Note[] = [
  {
    id: 'n1',
    n: 1,
    state: 'draft',
    board: 'addr',
    x: 0.5,
    y: 0.3,
    words: 'Ask only the postcode. The street comes from it.',
    answer: 'The street comes from the postcode now. Seven fields became three.',
  },
  {
    id: 'n2',
    n: 2,
    state: 'draft',
    board: 'pay',
    x: 0.3,
    y: 0.36,
    words: 'Show the Pix price here, not at the end.',
    answer: 'Pix comes first, with its own price.',
  },
  {
    id: 'n3',
    n: 3,
    state: 'draft',
    board: 'pay',
    x: 0.72,
    y: 0.52,
    words: 'The coupon can be smaller.',
    answer: 'It is a link under the two ways to pay.',
  },
]
const noted = (state: string, answered = 3): Note[] =>
  NOTES.map((note, i) => {
    const { answer, ...rest } = note
    return i < answered && state !== 'draft' ? { ...rest, answer, state: 'done' } : { ...rest, state }
  })

/** `born`: the first round draws the second of four. `drawn`: it is done, and not seen. `draft`: two notes are written. `sent`: three are being drawn. `waiting`: nobody read them yet. `done`: they are answered, and not seen. */
export type Stage = 'born' | 'drawn' | 'calm' | 'draft' | 'waiting' | 'sent' | 'done'

/** The canvas on its first day. */
function young(stage: 'born' | 'drawn'): Canvas {
  const states = ['done', 'drawing', 'waiting', 'waiting']
  const later: Partial<Board>[] = [{}, { img: null, state: 'drawing' }, { img: null }, { img: null }]
  const first = asked(
    1,
    'First drawing',
    'Draw the checkout in one page, from the cart to the thank you.',
    NOW,
    [],
    FIRST,
  )
  return {
    ...checkout('calm'),
    created: NOW,
    updated: NOW,
    scene: stage === 'born' ? FIRST.map((b, i) => ({ ...b, ...later[i] })) : FIRST,
    rounds: [
      stage === 'born'
        ? {
            ...first,
            status: 'drawing',
            done_at: undefined,
            after: null,
            steps: FIRST.map((b, i) => ({ board: b.id, state: states[i] })),
          }
        : first,
    ],
    seen: 0,
    agreed: [],
  }
}

export function checkout(stage: Stage = 'draft'): Canvas {
  if (stage === 'born' || stage === 'drawn') return young(stage)
  const rounds = [
    asked(
      1,
      'First drawing',
      'Draw the checkout in one page, from the cart to the thank you.',
      at(4, 10, 2),
      [],
      FIRST,
    ),
    asked(2, 'Slow stock', 'What does it say when the warehouse takes long?', at(3, 16, 40), FIRST, SLOW),
    asked(3, 'Bigger screens', 'Show me the address on a fold and on a computer.', at(1, 9, 15), SLOW, BIGGER),
  ]
  const fourth = (more: Partial<Round>): Round => ({
    round: 4,
    kind: 'notes',
    status: 'done',
    title: 'Round 4',
    notes: [],
    created_at: at(0, 14, 20),
    before: BIGGER,
    after: null,
    ...more,
  })
  const at4: Partial<Record<Stage, Round>> = {
    waiting: fourth({ status: 'sent', notes: noted('waiting', 0) }),
    sent: fourth({
      status: 'drawing',
      notes: noted('waiting', 1).map((n) => (n.id === 'n2' ? { ...n, state: 'doing' } : n)),
      steps: [
        { board: 'addr', state: 'done' },
        { board: 'pay', state: 'drawing' },
      ],
    }),
    done: fourth({ notes: noted('done'), done_at: at(0, 14, 31), after: POSTCODE }),
  }
  const now = at4[stage]
  const scenes: Partial<Record<Stage, Scene>> = {
    sent: BIGGER.map((b) =>
      b.id === 'addr' ? ADDRESS('co-addr') : b.id === 'pay' ? { ...b, state: 'drawing' as const } : b,
    ),
    done: POSTCODE,
  }
  return {
    id: 'checkout',
    title: 'Checkout, one page',
    project: 'acme/shop',
    tags: ['checkout', 'web'],
    agent: claude('Checkout redesign'),
    updated: stage === 'done' ? at(0, 14, 31) : at(0, 14, 12),
    created: at(4, 10, 2),
    scene: scenes[stage] ?? BIGGER,
    sections: [
      { id: 'way', title: 'The way through' },
      { id: 'slow', title: 'When the warehouse is slow' },
      { id: 'big', title: 'Bigger screens' },
    ],
    drafts: stage === 'draft' ? noted('draft').slice(0, 2) : [],
    rounds: now ? [...rounds, now] : rounds,
    seen: 3,
    agreed: [
      'One green, #1C5B43, only on what moves forward.',
      'Prices in Newsreader, everything else in Instrument Sans.',
      'No screen asks what the postcode already says.',
    ],
  }
}

function plain(
  id: string,
  title: string,
  project: string | undefined,
  tags: string[],
  agent: string,
  updated: number,
  scene: Scene,
): Canvas {
  const drawn = scene.map((b) => ({ ...b }))
  return {
    id,
    title,
    ...(project ? { project } : {}),
    tags,
    agent: claude(agent),
    updated,
    created: updated - DAY,
    scene: drawn,
    sections: [],
    drafts: [],
    rounds: [asked(1, 'First drawing', `Draw ${title.toLowerCase()}.`, updated, [], drawn)],
    seen: 1,
  }
}

/** The fourth of six is being drawn. */
function courier(): Canvas {
  const [map, stops] = rows(['cr-map:Map', 'cr-map:Stops'])
  const x = 1020
  const scene: Scene = [
    map,
    stops,
    board('open', 'Map, unfolded', x, 0, 'cr-fold'),
    board('stops-open', 'Stops, unfolded', x + 971, 0, 'cr-fold', { state: 'drawing' }),
    board('arrived', 'Arrived', x + 1942, 0, 'cr-map', { img: null }),
    board('rate', 'How was it', x + 2452, 0, 'cr-map', { img: null }),
  ]
  const states = ['done', 'done', 'done', 'drawing', 'waiting', 'waiting']
  const canvas = plain(
    'courier',
    'Courier map',
    'acme/mobile',
    ['mobile', 'fold'],
    'Courier on a fold',
    at(0, 14, 30),
    scene,
  )
  canvas.rounds = [
    {
      round: 1,
      kind: 'asked',
      status: 'drawing',
      title: 'First drawing',
      about: 'Draw the courier’s map, on a phone and on a fold.',
      notes: [],
      steps: scene.map((b, i) => ({ board: b.id, state: states[i] })),
      created_at: at(0, 14, 21),
      before: [],
      after: null,
    },
  ]
  canvas.seen = 0
  return canvas
}

/** Older ones, more than a month: their names, by project, and the pictures they borrow. */
const OLDER: [project: string, pictures: string[], titles: string[]][] = [
  [
    'acme/shop',
    ['co-cart', 'st-1', 'gf-1', 'tr-list', 'co-done'],
    [
      'Returns in two taps',
      'Wish list',
      'Sizes and fit',
      'Shop on a TV',
      'Search with no results',
      'Order by message',
      'Pick up in store',
      'Reviews',
      'Sign in with a code',
      'Black Friday',
    ],
  ],
  [
    'acme/mobile',
    ['fr-1', 'fr-2', 'fr-3', 'cr-map'],
    [
      'Notifications',
      'Settings',
      'Dark icons',
      'Tablet home',
      'Offline orders',
      'Scan a box',
      'Rate the courier',
      'Profile',
      'Empty states',
    ],
  ],
  [
    'Brand',
    ['au-1', 'lb-1', 'au-2', 'lb-2'],
    ['Tote bags', 'Summer posters', 'Shop window', 'Stickers', 'Wrapping paper', 'Letterhead'],
  ],
  [
    'acme/billing',
    ['iv-1', 'iv-2', 'us-phone'],
    ['Receipts', 'Plans', 'Cancel a plan', 'Tax notes', 'Card declined', 'Team seats'],
  ],
  ['Sent to you', ['dk-1', 'dk-2'], ['Hiring plan', 'Warehouse tour']],
  ['acme/site', ['co-wide', 'us-wide', 'tc-1'], ['Landing page', 'Jobs', 'Press kit']],
]

export function acme(stage: Stage = 'done'): Canvas[] {
  const newer = [
    courier(),
    checkout(stage),
    plain(
      'deck',
      'Board meeting',
      'Sent to you',
      ['slides'],
      'Year in numbers',
      at(0, 13, 30),
      rows(['dk-1:A year of shipping', 'dk-2:Late orders'], ['dk-3:Two people', 'dk-4:Growth']),
    ),
    plain(
      'track',
      'Where is my order',
      'acme/shop',
      ['mobile', 'orders'],
      'Order tracking',
      at(0, 11, 40),
      rows(['tr-map:Map', 'tr-list:On the way', 'tr-door:At the door']),
    ),
    plain(
      'first',
      'First run',
      'acme/mobile',
      ['onboarding', 'mobile'],
      'First run, bolder',
      at(0, 9, 18),
      rows(['fr-1:Hello', 'fr-2:When', 'fr-3:All set']),
    ),
    plain(
      'usage',
      'Usage page',
      'acme/billing',
      ['web'],
      'Usage page',
      at(0, 8, 2),
      rows(['us-phone:Usage', 'us-wide:Usage, computer']),
    ),
    plain(
      'autumn',
      'Autumn launch',
      'Brand',
      ['campaign', 'print'],
      'Autumn posters',
      at(1, 17, 5),
      rows(['au-1:Poster 1', 'au-2:Poster 2', 'au-3:Poster 3'], ['au-wide:Banner']),
    ),
    plain(
      'gift',
      'Gift cards',
      'acme/shop',
      ['campaign'],
      'Gift cards',
      at(2, 15, 12),
      rows(['gf-1:Gift card', 'gf-2:It arrived']),
    ),
    plain(
      'late',
      'Stock is slow',
      'acme/shop',
      ['errors', 'checkout'],
      'Fix the stock sync',
      at(3, 10, 30),
      rows(['st-1:Checking the stock', 'st-2:Reserved']),
    ),
    plain(
      'invoice',
      'Invoices 2027',
      'acme/billing',
      ['print'],
      'Invoices 2027',
      at(4, 18, 20),
      rows(['iv-1:First invoice', 'iv-2:Paid invoice']),
    ),
    plain('labels', 'Box labels', 'Brand', ['print'], 'Autumn posters', at(14, 12, 0), rows(['lb-1:Up', 'lb-2:Egg'])),
    plain('type', 'Type and colour', 'Brand', ['brand book'], 'Brand book', at(20, 16, 0), rows(['tc-1:The sheet'])),
  ]
  let days = 34
  const older = OLDER.flatMap(([project, pictures, titles]) =>
    titles.map((title, i) => {
      const many = 2 + ((i * 7 + title.length) % 3)
      const line = Array.from({ length: many }, (_, k) => `${pictures[(i + k) % pictures.length]}:Screen ${k + 1}`)
      const id = title.toLowerCase().replace(/\W+/g, '-')
      return plain(id, title, project, [], title, at((days += 3), 11, 0), rows(line))
    }),
  )
  return [...newer, ...older.sort((a, b) => b.updated - a.updated)]
}

export const world = (more: Partial<World> = {}): World => ({
  canvases: acme(),
  broken: {},
  lost: new Set(),
  talks: [
    { ...claude('Fix the stock sync'), busy: true, updated_at: at(0, 14, 31) },
    { ...claude('Checkout redesign'), busy: false, updated_at: at(0, 14, 12) },
    { ...claude('Brand book'), busy: false, updated_at: at(4, 9, 40) },
  ].map(({ harness_name: _, ...talk }) => talk),
  harnesses: [
    {
      id: 'claude-code',
      name: 'Claude Code',
      accounts: [
        { id: 'personal', name: 'Personal', default: false },
        { id: 'studio', name: 'Studio', default: true },
      ],
    },
    { id: 'codex', name: 'Codex', accounts: [{ id: 'client', name: 'Client', default: true }] },
  ],
  browser: { state: 'ready' },
  bytes: (img, page) => new TextEncoder().encode(page ? `<!doctype html><p>${img}` : `RIFF ${img}`),
  ...more,
})

/** One canvas alone. */
export const only = (canvas: Canvas, more: Partial<World> = {}): World => world({ canvases: [canvas], ...more })

const placedAt = (section: string, id: string, title: string, img: string, x: number, y: number, w = 390, h = 844) =>
  board(id, title, x, y, img, { w, h, section })

/** A canvas as an agent laid it out: a line for each moment, a phone beside a computer, and every screen changed in its third round. */
export function repair(stage: 'draft' | 'done' = 'draft', seen = stage === 'done' ? 2 : 3): Canvas {
  const lines = [
    ['booked', 'Booked', 'Booked'],
    ['with-us', 'While you have the bike', 'Where is my bike'],
    ['ready', 'Ready to collect', 'Ready'],
    ['moved', 'When the day moves', 'The day moved'],
    ['unsure', 'When nobody can say the day yet', 'Not sure what it needs'],
  ]
  const scene: Scene = [
    placedAt('booking', 'repair-phone', 'What does it need', 'co-cart', 0, 0),
    placedAt('booking', 'day-phone', 'The day', 'co-pay', 510, 0),
    placedAt('booking', 'details-phone', 'Your details', 'co-addr', 1020, 0),
    placedAt('booking', 'book-computer', 'Booking, all in one page', 'co-wide', 1530, 0, 1440, 900),
    ...lines.flatMap(([id, , title], i) => [
      placedAt(id, `${id}-phone`, title, 'co-done', 0, 1200 * (i + 1)),
      placedAt(id, `${id}-computer`, title, 'co-wide', 510, 1200 * (i + 1), 1440, 900),
    ]),
  ]
  const before = scene.map((b) => ({ ...b, img: b.img === 'co-pay' ? 'co-addr' : 'co-pay' }))
  const canvas = plain('repair', 'Booking a repair', 'acme/bikes', ['web'], 'Bike repairs', at(0, 14, 10), scene)
  const note = (n: number, on: string, words: string, answer: string): Note => ({
    id: `r${n}`,
    n,
    state: 'done',
    board: on,
    x: 0.24,
    y: 0.27,
    words,
    answer,
  })
  const third: Round = {
    round: 3,
    kind: 'notes',
    status: 'done',
    title: 'Round 3',
    notes: [
      note(
        1,
        'day-phone',
        'We open on Sundays and close on Mondays.',
        'Every screen now opens Sundays and closes Mondays. Tell me if a holiday is different.',
      ),
      note(2, 'book-computer', 'Say the price before the day.', 'The price is on the first line now.'),
    ],
    created_at: at(0, 13, 50),
    done_at: at(0, 14, 10),
    before,
    after: scene,
  }
  return {
    ...canvas,
    sections: [{ id: 'booking', title: 'Booking' }, ...lines.map(([id, title]) => ({ id, title }))],
    rounds: [
      { ...canvas.rounds[0], after: before },
      asked(2, 'Bigger screens', 'Show me all of it on a computer.', at(0, 13, 20), before, before),
      third,
    ],
    seen,
  }
}

/** Two lines of a computer beside a tablet, in one section; its agent asks something. */
export function loans(seen = 0): Canvas {
  const scene: Scene = [
    placedAt('loans', 'loans-computer', 'Loans at the desk', 'us-wide', 0, 0, 1440, 900),
    placedAt('loans', 'loans-tablet', 'Checking books in', 'cr-fold', 1560, 0, 820, 1180),
    placedAt('loans', 'returned-computer', 'Two books returned', 'co-wide', 0, 1480, 1440, 900),
    placedAt('loans', 'nomatch-tablet', 'Title not found', 'cr-fold', 1560, 1480, 820, 1180),
  ]
  const canvas = plain('loans', 'Loans desk', 'acme/library', ['web'], 'Loans desk', at(0, 14, 5), scene)
  const asks: Note = {
    id: 'q1',
    n: 1,
    state: 'asked',
    board: 'nomatch-tablet',
    words: 'What happens when the title isn’t in the list?',
    answer: 'The desk can type it in by hand.',
    question: 'Should a title typed by hand go to the list for everybody, or only to this loan?',
  }
  return {
    ...canvas,
    sections: [{ id: 'loans', title: 'Loans' }],
    rounds: [
      ...canvas.rounds,
      { ...asked(2, 'Round 2', '', at(0, 14, 5), scene, scene), kind: 'notes', notes: [asks] },
    ],
    seen,
  }
}

/** 120 screens in ten rows, for a canvas that is large. */
export function large(boards = 120): Canvas {
  const line = Array.from({ length: 12 }, (_, i) => `${['co-cart', 'co-pay', 'fr-1', 'tr-map'][i % 4]}:Step ${i + 1}`)
  const scene = rows(...Array.from({ length: Math.ceil(boards / 12) }, () => line)).slice(0, boards)
  return plain('large', 'Every step of every flow', 'acme/shop', ['checkout'], 'Every flow', at(0, 10, 0), scene)
}

/** What can be read on the demo's screens. */
const WORDS: Record<string, string> = {
  'co-pay': 'How do you want to pay? Pix R$ 387, 5% less, confirmed in seconds. Card R$ 407. I have a coupon',
  'co-done': 'On its way by Tuesday. Order 48213. We sent the receipt to your e-mail. Paid with Pix. Follow the order',
  'co-addr': 'Where should it go? Postcode. Avenida Paulista. Number. Apartment. Continue to payment',
  'co-wide': 'Where should it go? Postcode. Avenida Paulista. Enamel mug, sand. Desk lamp, brass. Total',
  'co-cart': 'Your cart. Enamel mug, sand. Desk lamp, brass. Delivery, Tuesday. Total. Continue',
  'st-2': 'We’ll write when it’s yours. The warehouse is slow today. Your order is reserved',
  'gf-1': 'Give the choosing. R$ 200. It arrives by message, on the day you pick. Pay with Pix or card',
  'tr-list': 'On the way. Two mugs. Desk lamp. Wool blanket',
  'tr-map': '12 min. Rai is on Rua Augusta with your mugs. Leave it at the door',
  'iv-1': 'Invoice. To pay by Pix or bank slip: R$ 4,704.80. Order 48213',
}

// ── The functions ───────────────────────────────────────────────────────────

const picture = (canvas: string, b: Board, width: number) => ({
  w: width,
  fn: 'canvas::file',
  payload: { canvas_id: canvas, version: b.img, width },
  key: `${b.img}-${width}`,
})
const smallest = (b: Board): number => Math.max(320, Math.round(b.w / 4))
const pictures = (canvas: string, b: Board) =>
  b.img && !b.trouble && b.state !== 'drawing'
    ? [...new Set([smallest(b), 960, b.w * 2])].sort((a, c) => a - c).map((w) => picture(canvas, b, w))
    : []

type What = 'new' | 'changed' | 'gone' | 'moved'
const diff = (before: Scene, after: Scene): { board: string; what: What }[] => [
  ...after.flatMap((b): { board: string; what: What }[] => {
    const was = before.find((a) => a.id === b.id)
    if (!was) return b.img ? [{ board: b.id, what: 'new' }] : []
    return was.img === b.img ? [] : [{ board: b.id, what: 'changed' }]
  }),
  ...before.filter((a) => !after.some((b) => b.id === a.id)).map((a) => ({ board: a.id, what: 'gone' as const })),
]

const noteView = (of: Canvas, note: Note): Json => {
  const { answer, question, by, ...rest } = note
  // One that isn't sent, or that nobody read yet, answers what the agent asked.
  const later = [of.drafts, ...of.rounds.filter((r) => r.status === 'sent').map((r) => r.notes)].flat()
  if (rest.state === 'asked' && later.some((one) => one.reply_to === note.id)) rest.state = 'done'
  const on = of.scene.find((b) => b.id === note.board)
  return {
    ...rest,
    ...(on ? { board_title: on.title } : {}),
    by: { who: 'person', ...(by ? { name: by } : {}) },
    at: of.updated,
    ...(answer ? { answer: { text: answer, at: of.updated } } : {}),
    ...(question ? { question: { text: question, at: of.updated } } : {}),
  }
}

const roundHead = (r: Round): Json => {
  const changed = r.after ? diff(r.before, r.after) : []
  return {
    round: r.round,
    kind: r.kind,
    status: r.status,
    title: r.title,
    ...(r.about ? { about: r.about } : {}),
    ...(r.summary ? { summary: r.summary } : {}),
    notes: r.notes.length,
    answered: r.notes.filter((n) => n.answer || n.question).length,
    ...(r.steps ? { steps: r.steps } : {}),
    ...(changed.length ? { changed } : {}),
    changes: changed.length,
    created_at: r.created_at,
    ...(r.done_at ? { done_at: r.done_at } : {}),
    ...(r.stuck ? { stuck: true } : {}),
    ...(r.busySince ? { busy_since: r.busySince } : {}),
  }
}

const newsOf = (c: Canvas): Json | undefined => {
  const mine = c.rounds.filter((r) => r.status === 'done' && r.round > c.seen && r.kind !== 'brought')
  const last = mine[mine.length - 1]
  if (!last) return undefined
  const boards = new Set(mine.flatMap((r) => diff(r.before, r.after ?? []).map((d) => d.board)))
  const questions = mine.flatMap((r) => r.notes).filter((n) => n.state === 'asked').length
  return { rounds: mine.length, round: last.round, boards: boards.size, ...(questions ? { questions } : {}) }
}

const openOf = (c: Canvas): Round | undefined => c.rounds.find((r) => r.status === 'sent' || r.status === 'drawing')

const headOf = (c: Canvas): Json => ({
  canvas_id: c.id,
  title: c.title,
  ...(c.project ? { project: c.project } : {}),
  ...(c.tags.length ? { tags: c.tags } : {}),
  ...(c.agent ? { agent: c.agent } : {}),
  ...(c.archived ? { archived: true } : {}),
  created_at: c.created,
  updated_at: c.updated,
  folder: `/home/ana/.iii/canvas/${c.id}`,
})

const boardView = (c: Canvas, b: Board): Json => ({
  id: b.id,
  title: b.title,
  kind: b.kind ?? 'live',
  state: b.state ?? (b.img ? 'ready' : 'planned'),
  ...(b.section ? { section: b.section } : {}),
  x: b.x,
  y: b.y,
  w: b.w,
  h: b.h,
  ...(b.img ? { version: b.img, files: pictures(c.id, b) } : {}),
  ...(b.img && b.kind !== 'still' && !b.trouble
    ? { page: { fn: 'canvas::file', payload: { canvas_id: c.id, version: b.img }, key: `${b.img}-page` } }
    : {}),
  ...(b.links ? { links: b.links } : {}),
  ...(b.trouble ? { trouble: b.trouble } : {}),
})

const counts = (names: string[]): Json[] =>
  [...new Set(names)].sort().map((name) => ({ name, canvases: names.filter((n) => n === name).length }))

/** What `fn` answers to `payload` at `now`; it throws a `Refused`. */
export function answer(w: World, fn: string, payload: Json, now: number): unknown {
  const find = (id: unknown): Canvas => {
    const c = w.canvases.find((one) => one.id === id)
    if (!c) throw new Refused('not_found', `there is no canvas ${JSON.stringify(id)}`)
    return c
  }
  const clock = () => {
    const zone = payload.viewer_timezone
    if (zone === undefined) return {}
    if (zone !== SAO_PAULO) throw new Refused('INVALID_TIMEZONE', `'${zone}' is not an IANA timezone name`)
    return { clock: { timezone: zone, now, offsets: [{ from: 0, seconds: AHEAD / SECOND }] } }
  }
  const functions: Record<string, () => unknown> = {
    'canvas::list': () => {
      const all = w.canvases.filter(
        (c) =>
          !!c.archived === (payload.archived === true) &&
          (!payload.project || c.project === payload.project) &&
          (!payload.tag || c.tags.includes(String(payload.tag))),
      )
      const from = Number(payload.cursor ?? 0)
      const until = from + Number(payload.limit ?? 50)
      return {
        ...clock(),
        canvases: all.slice(from, until).map((c) => {
          const done = c.rounds.filter((r) => r.status === 'done')
          const open = openOf(c)
          const last = done[done.length - 1]
          const news = newsOf(c)
          return {
            ...headOf(c),
            board_count: c.scene.length,
            boards: c.scene.slice(0, Number(payload.boards ?? 12)).map((b) => {
              const { id, title, x, y, w, h } = b
              return {
                id,
                title,
                x,
                y,
                w,
                h,
                drawn: !!b.img && b.state !== 'drawing',
                files: pictures(c.id, b).slice(0, 1),
              }
            }),
            drafts: c.drafts.length,
            ...(w.disk ? { disk_trouble: w.disk } : {}),
            ...(open ? { open: roundHead(open) } : {}),
            ...(last ? { last: roundHead(last) } : {}),
            ...(news ? { news } : {}),
          }
        }),
        ...(until < all.length ? { cursor: String(until) } : {}),
        projects: counts(all.flatMap((c) => (c.project ? [c.project] : []))),
        tags: counts(all.flatMap((c) => c.tags)),
        total: all.length,
        archived: w.canvases.filter((c) => c.archived).length,
        ...(w.noPictures ? { no_pictures: w.noPictures } : {}),
        ...(w.unreadable ? { unreadable: w.unreadable } : {}),
      }
    },
    'canvas::get': () => {
      const c = find(payload.canvas_id)
      const of = payload.round === undefined ? null : c.rounds.find((r) => r.round === payload.round)
      if (of === undefined) throw new Refused('not_found', `there is no round ${payload.round}`)
      const scene = of ? (of.after ?? []) : c.scene
      const sections = c.sections.flatMap((s) => {
        const mine = scene.filter((b) => b.section === s.id)
        if (!mine.length) return []
        return [
          { ...s, x: Math.min(...mine.map((b) => b.x)), y: Math.min(...mine.map((b) => b.y)), boards: mine.length },
        ]
      })
      const view = (r: Round) => ({ round: roundHead(r), notes: r.notes.map((n) => noteView(c, n)) })
      const drawing = c.rounds.find((r) => r.status === 'drawing')
      const waiting = c.rounds.find((r) => r.status === 'sent')
      const news = newsOf(c)
      return {
        ...clock(),
        canvas: headOf(c),
        boards: scene.map((b) => boardView(c, b)),
        sections,
        notes: c.drafts.map((n) => noteView(c, n)),
        ...(drawing ? { drawing: view(drawing) } : {}),
        ...(waiting ? { waiting: view(waiting) } : {}),
        rounds: [...c.rounds]
          .reverse()
          .slice(0, 30)
          .filter((r) => !w.brokenRounds?.includes(r.round))
          .map(roundHead),
        more_rounds: c.rounds.length > 30,
        ...(of ? { shown: of.round } : {}),
        ...(news ? { news } : {}),
        agreed: c.agreed?.length ?? 0,
        ...(w.noPictures ? { no_pictures: w.noPictures } : {}),
        ...(w.disk ? { disk_trouble: w.disk } : {}),
      }
    },
    'canvas::rounds::list': () => {
      const c = find(payload.canvas_id)
      const all = [...c.rounds]
        .reverse()
        .filter((r) => payload.before === undefined || r.round < Number(payload.before))
      const limit = Number(payload.limit ?? 30)
      const isBroken = (r: Round) => !!w.brokenRounds?.includes(r.round)
      const some = all.slice(0, limit)
      const unreadable = some.filter(isBroken).map(({ round }) => ({
        round,
        file: `/home/ana/.iii/canvas/${c.id}/rounds/${round}.json`,
        why: 'expected value at line 1 column 1',
      }))
      return {
        rounds: some.filter((r) => !isBroken(r)).map(roundHead),
        more: all.length > limit,
        ...(unreadable.length ? { unreadable } : {}),
        ...(w.disk ? { disk_trouble: w.disk } : {}),
      }
    },
    'canvas::rounds::get': () => {
      const c = find(payload.canvas_id)
      const r = c.rounds.find((one) => one.round === payload.round)
      if (!r) throw new Refused('not_found', `there is no round ${payload.round}`)
      const after = r.after ?? c.scene
      const side = (b: Board | undefined) =>
        b?.img ? { version: b.img, w: b.w, h: b.h, files: r.dropped ? [] : pictures(c.id, b) } : undefined
      return {
        ...roundHead(r),
        items: r.notes.map((n) => noteView(c, n)),
        boards: diff(r.before, after).map(({ board: id, what }) => {
          const [was, is] = [r.before.find((b) => b.id === id), after.find((b) => b.id === id)]
          return { board: id, title: (is ?? was)?.title, what, before: side(was), after: side(is) }
        }),
        ...(r.dropped ? { dropped: true } : {}),
        ...(r.cameWithout ? { without_look: true } : {}),
      }
    },
    'canvas::rounds::bring-back': () => {
      const c = find(payload.canvas_id)
      const n = Number(payload.round)
      const r = c.rounds.find((one) => one.round === (n || 1))
      if (!r) throw new Refused('not_found', `there is no round ${n}`)
      if (r.dropped) throw new Refused('dropped', 'only what this version said is here, not how it looked')
      const then = n ? (r.after ?? []) : r.before
      const some = payload.boards as string[] | undefined
      const missing = some?.find((id) => !then.some((b) => b.id === id))
      if (missing) throw new Refused('not_found', `round ${n} has no screen "${missing}"`)
      const before = c.scene
      const after = some ? c.scene.map((b) => (some.includes(b.id) ? (then.find((t) => t.id === b.id) ?? b) : b)) : then
      const made: Round = {
        round: c.rounds.length + 1,
        kind: 'brought',
        status: 'done',
        title: n ? `Back to round ${n}` : 'Back to the start',
        notes: [],
        created_at: now,
        done_at: now,
        before,
        after,
      }
      c.rounds.push(made)
      c.scene = after
      c.updated = now
      return { round: roundHead(made) }
    },
    'canvas::notes::add': () => {
      const c = find(payload.canvas_id)
      const words = String(payload.words ?? '').trim()
      if (!words) throw new Refused('bad_request', 'a note needs words')
      if (words.length > 4000) throw new Refused('too_big', 'a note has at most 4000 letters')
      const asked = c.rounds.flatMap((r) => r.notes).find((n) => n.id === payload.reply_to)
      if (payload.reply_to && !asked?.question)
        throw new Refused(
          'bad_request',
          `the note ${payload.reply_to} asked nothing: write this one without \`reply_to\``,
        )
      const place = { board: payload.board, x: payload.x, y: payload.y, reply_to: payload.reply_to }
      const said = Object.fromEntries(Object.entries(place).filter(([, v]) => v !== undefined))
      const note: Note = { id: `new${now}-${c.drafts.length}`, n: c.drafts.length + 1, state: 'draft', words, ...said }
      c.drafts.push(note)
      return { note: noteView(c, note) }
    },
    'canvas::notes::edit': () => {
      const c = find(payload.canvas_id)
      const note = c.drafts.find((n) => n.id === payload.note)
      if (!note) throw new Refused('bad_request', 'this note was sent already')
      note.words = String(payload.words)
      return { note: noteView(c, note) }
    },
    'canvas::notes::remove': () => {
      const c = find(payload.canvas_id)
      c.drafts = c.drafts.filter((n) => n.id !== payload.note).map((n, i) => ({ ...n, n: i + 1 }))
      return { note: payload.note, left: c.drafts.length }
    },
    'canvas::notes::send': () => {
      const c = find(payload.canvas_id)
      const reach = w.deaf ? { reaches: false, why_not: w.deaf } : { reaches: true }
      if (payload.round !== undefined) {
        const r = c.rounds.find((one) => one.round === payload.round)
        return { round: payload.round, count: r?.notes.length ?? 0, next: false, ...reach }
      }
      const last = c.rounds[c.rounds.length - 1]
      if (!c.drafts.length && last?.status === 'sent' && now - last.created_at < MINUTE)
        return { round: last.round, count: last.notes.length, nothing_new: true, next: false, ...reach }
      if (!c.drafts.length) throw new Refused('bad_request', 'there are no notes to send')
      const drawing = c.rounds.some((r) => r.status === 'drawing')
      const made: Round = {
        round: c.rounds.length + 1,
        kind: 'notes',
        status: 'sent',
        title: `Round ${c.rounds.length + 1}`,
        notes: c.drafts.map((n) => ({ ...n, state: 'waiting' })),
        created_at: now,
        before: c.scene,
        after: null,
      }
      c.rounds.push(made)
      c.drafts = []
      return { round: made.round, count: made.notes.length, next: drawing, ...reach }
    },
    'canvas::update': () => {
      const c = find(payload.canvas_id)
      if (typeof payload.title === 'string') c.title = payload.title
      if (typeof payload.project === 'string') c.project = payload.project || undefined
      if (Array.isArray(payload.tags)) c.tags = payload.tags as string[]
      if (typeof payload.archived === 'boolean') c.archived = payload.archived
      if (typeof payload.seen_round === 'number') c.seen = Math.max(c.seen, payload.seen_round)
      return { canvas: headOf(c) }
    },
    'canvas::delete': () => {
      const c = find(payload.canvas_id)
      w.canvases = w.canvases.filter((c) => c.id !== payload.canvas_id)
      return { canvas_id: c.id, title: c.title }
    },
    'canvas::find': () => {
      const text = String(payload.text ?? '').toLowerCase()
      const from = payload.canvas_id ? [find(payload.canvas_id)] : w.canvases
      const canvases = from.flatMap((c) => {
        const boards = c.scene.flatMap((b) => {
          const words = WORDS[b.img ?? ''] ?? b.title
          if (c.updated < NOW - 30 * DAY || !words.toLowerCase().includes(text)) return []
          return [
            {
              board: b.id,
              title: b.title,
              w: b.w,
              h: b.h,
              excerpt: words.slice(0, 60),
              files: pictures(c.id, b).slice(0, 2),
            },
          ]
        })
        return boards.length
          ? [{ canvas_id: c.id, title: c.title, ...(c.project ? { project: c.project } : {}), boards }]
          : []
      })
      return { canvases, found: canvases.reduce((n, c) => n + c.boards.length, 0), more: false }
    },
    'canvas::agents': () => {
      const words = String(payload.text ?? '').toLowerCase()
      const talks = w.talks.filter((t) => t.title.toLowerCase().includes(words))
      const mine = payload.canvas_id ? find(payload.canvas_id).agent : undefined
      return {
        ...(mine ? { now: mine } : {}),
        conversations: talks.slice(0, 50),
        more: talks.length > 50,
        harnesses: w.harnesses,
      }
    },
    'canvas::hand': () => {
      const c = find(payload.canvas_id)
      const to = payload.to as { session_id?: string; harness?: string; account?: string }
      const talk = w.talks.find((t) => t.session_id === to.session_id)
      if (to.session_id && !talk) throw new Refused('not_found', 'there is no such conversation any more')
      const harness = w.harnesses.find((h) => h.id === (talk?.harness ?? to.harness))
      if (!harness || (!talk && harness.trouble)) throw new Refused('not_found', `there is no harness "${to.harness}"`)
      const made = talk ?? { session_id: `s-new-${w.talks.length}`, title: c.title, busy: false }
      if (!talk) w.talks.unshift({ ...made, harness: harness.id, updated_at: now })
      c.agent = { session_id: made.session_id, title: made.title, harness: harness.id, harness_name: harness.name }
      const open = c.rounds.find((r) => r.status === 'drawing')
      if (open) {
        open.status = 'stopped'
        open.after = c.scene
        c.scene = c.scene.map(({ state: _, ...b }) => b)
      }
      return {
        agent: c.agent,
        notes: w.deaf ? { reach_you: false, why_not: w.deaf } : { reach_you: true },
        ...(open ? { stopped: open.round } : {}),
      }
    },
    'canvas::agreed::read': () => {
      const lines = find(payload.canvas_id).agreed ?? []
      return { lines, text: lines.map((line) => `- ${line}`).join('\n') }
    },
    'canvas::pictures': () => {
      if (payload.install && w.browser.state === 'missing') w.browser = { state: 'installing', progress: 0 }
      return w.browser
    },
    'canvas::export': () => {
      const c = find(payload.canvas_id)
      const as = String(payload.as)
      if (as === 'zip') {
        const file = { fn: 'canvas::file', payload: { canvas_id: c.id, export: 'all.zip' }, key: `${c.id}-zip` }
        return { files: [{ name: `${c.id}.zip`, mime: 'application/zip', file }] }
      }
      const some = (payload.boards as string[]) ?? c.scene.map((b) => b.id)
      return {
        files: some.map((id) => {
          const b = c.scene.find((one) => one.id === id)
          if (!b?.img) throw new Refused('bad_request', `${id} isn't drawn yet`)
          const file = {
            fn: 'canvas::file',
            payload: { canvas_id: c.id, export: `${b.img}.${as}` },
            key: `${b.img}-${as}`,
          }
          return { board: id, name: `${id}.${as}`, mime: as === 'png' ? 'image/png' : 'text/html', file }
        }),
      }
    },
  }
  const run = functions[fn]
  if (!run) throw new Refused('function_not_found', `there is no ${fn}`)
  if (payload.request_id === undefined) return run()
  // Asked again: only answered.
  w.answered ??= new Map()
  const request = `${fn} ${payload.canvas_id} ${payload.request_id}`
  if (!w.answered.has(request)) w.answered.set(request, run())
  return w.answered.get(request)
}

/** A part of a file, as `canvas::file` gives it. */
export async function part(w: World, payload: Json): Promise<Json> {
  const made = typeof payload.export === 'string' ? payload.export : null
  const name = made ? made.replace(/\.\w+$/, '') : String(payload.version)
  const page = made ? made.endsWith('.html') : payload.width === undefined
  const bytes = await w.bytes(name, page)
  const offset = Number(payload.offset ?? 0)
  const some = bytes.subarray(offset, offset + Number(payload.length ?? bytes.length))
  let binary = ''
  for (let i = 0; i < some.length; i += 8192) binary += String.fromCharCode(...some.subarray(i, i + 8192))
  const mime = page ? 'text/html' : made?.endsWith('.png') ? 'image/png' : 'image/webp'
  return { data: btoa(binary), size: bytes.length, mime }
}

// ── The agent ───────────────────────────────────────────────────────────────

/** The agent reads the notes that wait, and begins. */
export function begins(w: World, id: string): void {
  const r = w.canvases.find((c) => c.id === id)?.rounds.find((one) => one.status === 'sent')
  if (!r) return
  r.status = 'drawing'
  r.notes = r.notes.map((n, i) => (i ? n : { ...n, state: 'doing' }))
}

/** It answers everything, and the screens in `drawn` have new pictures. */
export function ends(w: World, id: string, drawn: Record<string, string>, now = NOW): void {
  const c = w.canvases.find((one) => one.id === id)
  const r = c && openOf(c)
  if (!c || !r) return
  c.scene = c.scene.map((b) => {
    const { state: _, ...rest } = b
    return { ...rest, img: drawn[b.id] ?? b.img }
  })
  r.status = 'done'
  r.done_at = now
  r.after = c.scene
  r.notes = r.notes.map((n) => ({ ...n, state: 'done', answer: n.answer ?? 'Done, as you asked.' }))
  c.updated = now
}
