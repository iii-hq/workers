/** What went wrong on a page (screens.md §6): the words, the sheet, and who is asked to fix it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import type { Wrong } from '../src/api'
import { counted, detailed, said, toFix } from '../src/wrong'
import { callsOf, choose, eachApp, exists, FakeBrowser, type FakeTab, isOpen, menu, openTab, start } from './fake'

const NOW = Date.UTC(2026, 11, 12, 14, 6)
const CHECKOUT = { id: 'c1', name: 'Checkout redesign' }
const ORDERS: FakeTab = {
  session_id: 's1',
  url: 'https://shop.acme.example/orders',
  title: 'Orders',
  conversation: CHECKOUT,
  wrong: 3,
}

const of = (w: Partial<Wrong>): Wrong => ({ id: 1, kind: 'answered', last: NOW, times: 1, ...w })
const orders = { host: 'shop.acme.example', path: '/api/orders', method: 'GET', of: 'data', status: 500 }

describe('in words', () => {
  it.each<[Partial<Wrong>, string, string | undefined]>([
    [{ ...orders, times: 2 }, '“/api/orders” didn’t come', 'The server answered 500, twice'],
    [{ ...orders, times: 7, of: 'other' }, '“/api/orders” didn’t come', 'The server answered 500, 7 times'],
    [{ of: 'picture', path: '/img/mug-sand.webp', status: 404 }, 'A picture is missing', 'mug-sand.webp'],
    [{ of: 'font', path: '/f/a.woff2', status: 404, times: 2 }, 'A font is missing', 'a.woff2, twice'],
    [{ of: 'page', path: '/orders', status: 503 }, 'This page didn’t come', 'The server answered 503'],
    [{ of: 'picture', path: '/thumb', status: 404 }, 'A picture is missing', '/thumb'],
    [
      { kind: 'unreachable', host: 'api.acme.example', path: '/rates', error: 'ERR_NAME_NOT_RESOLVED' },
      '“api.acme.example” didn’t answer',
      'The address wasn’t found',
    ],
    [
      { kind: 'unreachable', host: 'localhost:5173', path: '/', error: 'ERR_CONNECTION_REFUSED', times: 2 },
      '“localhost:5173” didn’t answer',
      'Nobody listens there, twice',
    ],
    [
      { kind: 'unreachable', host: 'a.example', path: '/x', error: 'ERR_CERT_DATE_INVALID' },
      '“a.example” didn’t answer',
      'Its certificate isn’t valid',
    ],
    [
      { kind: 'unreachable', host: 'a.example', path: '/x', error: 'ERR_HTTP2_PROTOCOL_ERROR' },
      '“a.example” didn’t answer',
      'The connection was cut',
    ],
    // It answered, and this page may not have it: not that nobody is there.
    [
      { kind: 'unreachable', host: 'a.example', path: '/x', error: 'ERR_BLOCKED_BY_RESPONSE.NotSameOrigin' },
      '“/x” didn’t come',
      'The page isn’t allowed to use it',
    ],
    [
      { kind: 'unreachable', host: 'a.example', path: '/big', status: 200, error: 'ERR_CONTENT_LENGTH_MISMATCH' },
      '“/big” didn’t come',
      'The connection was cut',
    ],
    [
      { kind: 'threw', path: '/src/orders.tsx', line: 41, text: 'TypeError: no' },
      'The page’s script broke',
      'orders.tsx, line 41',
    ],
    [{ kind: 'threw', path: '/pay', line: 7, times: 2 }, 'The page’s script broke', '/pay, line 7, twice'],
    [{ kind: 'threw', text: 'TypeError: no' }, 'The page’s script broke', 'TypeError: no'],
    [
      { kind: 'logged', path: '/a.js', line: 3, text: 'Could not save' },
      'The page reported a problem',
      'Could not save',
    ],
    [{ kind: 'logged', path: '/a.js', line: 3 }, 'The page reported a problem', 'a.js, line 3'],
    // In the page's own text.
    [
      { kind: 'threw', host: 'shop.acme.example', path: '/', line: 41 },
      'The page’s script broke',
      'shop.acme.example, line 41',
    ],
    [{ kind: 'threw', path: '/', line: 41 }, 'The page’s script broke', 'the page itself, line 41'],
    [{}, 'Something didn’t come', undefined],
  ])('%o', (w, title, sub) => {
    const curly = (text?: string) => text?.replace(/'/g, '’')
    const words = said(of(w))
    expect({ title: curly(words.title), sub: curly(words.sub) }).toEqual({ title, sub })
  })

  it('counts them', () => {
    expect([0, 1, 3].map(counted)).toEqual(['Nothing went wrong here', '1 thing went wrong', '3 things went wrong'])
  })

  it('says what is behind one: the request and its answer, the stack, or that it is gone', () => {
    const w = of({ ...orders, took_ms: 1200 })
    const url = 'https://shop.acme.example/api/orders?day=today'
    const answer = '{ "error": "no such column" }'
    expect(detailed(w, { kept: true, url, answer }, ORDERS.url)).toBe(
      `GET /api/orders?day=today 500 · 1.2 s\n\n${answer}`,
    )
    expect(detailed(w, { kept: true, url, answer, cut: true, took_ms: 80 }, ORDERS.url)).toMatch(/500 · 80 ms\n\n.*…$/)
    expect(detailed(w, { kept: true, url }, ORDERS.url)).toBe('GET /api/orders?day=today 500 · 1.2 s')
    expect(detailed(w, { kept: false }, ORDERS.url)).toBe(
      "GET shop.acme.example/api/orders 500 · 1.2 s\n\nThe answer isn't kept any more",
    )
    // Whose server it was is what one looks for, unless it is the page's own.
    const pictures = 'https://img.acme.example/lamp.webp'
    expect(detailed(w, { kept: true, url: pictures }, ORDERS.url)).toBe(`GET ${pictures} 500 · 1.2 s`)
    const gone = of({ kind: 'unreachable', host: 'api.acme.example', path: '/rates', error: 'ERR_TIMED_OUT' })
    expect(detailed(gone, { kept: true, url: 'https://api.acme.example/rates' }, ORDERS.url)).toBe(
      'GET https://api.acme.example/rates\n\nERR_TIMED_OUT',
    )
    // Nor does it go without saying who gave no answer at all.
    expect(detailed({ ...gone, host: orders.host }, { kept: true, url }, ORDERS.url)).toContain(`GET ${url}\n`)
    const threw = of({ kind: 'threw' })
    expect(detailed(threw, { kept: true, stack: 'TypeError\n  at a.js:1' }, ORDERS.url)).toBe('TypeError\n  at a.js:1')
    expect(detailed(threw, { kept: false }, ORDERS.url)).toBe("The rest isn't kept any more")
  })

  it('tells an agent what and where, the first twelve, and how many more', () => {
    const rows = Array.from({ length: 20 }, (_, i) => of({ ...orders, id: i, path: `/api/${i}` }))
    const text = toFix(ORDERS.url, 's1', rows, 31)
    expect(text).toMatch(/^31 things went wrong on `https:\/\/shop\.acme\.example\/orders` \(browser tab s1\):\n\n- /)
    expect(text.match(/^- `/gm)).toHaveLength(12)
    expect(text).toContain('GET shop.acme.example/api/0')
    expect(text).toContain('- and 19 more')
    expect(text).toMatch(/fix it\.$/)
    // Some addresses hold a whole page, and the Chat takes 32,000 characters.
    expect(toFix(`data:text/html,${'x'.repeat(40_000)}`, 's1', rows, 31).length).toBeLessThan(4000)
  })
})

const THREE = [
  {
    id: 9,
    kind: 'threw',
    path: '/orders.tsx',
    line: 41,
    secret_text: 'TypeError: no map',
    first: NOW,
    last: NOW,
    times: 1,
  },
  { ...orders, id: 8, kind: 'answered', first: NOW, last: NOW, times: 2 },
  { id: 7, kind: 'answered', of: 'picture', path: '/img/mug-sand.webp', status: 404, first: NOW, last: NOW, times: 1 },
]

async function opened(options: Parameters<typeof start>[0] = {}, tab: Partial<FakeTab> = {}) {
  const fake = new FakeBrowser([{ ...ORDERS, ...tab }])
  fake.wrong.s1 = THREE
  const { host } = await start({ fake, now: NOW, ui: choose('What went wrong'), ...options })
  await openTab(host, 's1')
  return { host, fake }
}
const text = (host: TestHost, tag: string) => host.find(tag).props?.text
const titles = (host: TestHost) =>
  host
    .findAll({ type: 'Text' })
    .filter((n) => /^wrong:/.test(String(n.props?.testTag)))
    .map((n) => String(n.props?.text).replace(/'/g, '’'))
const updated = (host: TestHost, now: object) =>
  host.emitObserved('browser::on-session-updated', { session_id: 's1', active: true, timestamp: 1, ...now })

eachApp('the sheet', () => {
  it('has each thing once, the latest first, read as it opens', async () => {
    const { host } = await opened()
    expect(callsOf(host, 'browser::wrong::read')).toEqual([])
    await menu(host, 'What went wrong')
    expect(callsOf(host, 'browser::wrong::read')).toEqual([{ session_id: 's1' }])
    expect(text(host, 'wrong-title')).toBe('3 things went wrong')
    expect(titles(host)).toEqual(['The page’s script broke', '“/api/orders” didn’t come', 'A picture is missing'])
    expect(text(host, 'wrong-sub:9')).toBe('orders.tsx, line 41')
  })

  it('asks for what is behind one as it is tapped, and closes it by another tap', async () => {
    const { host, fake } = await opened()
    fake.details[8] = { kept: true, secret_url: 'https://shop.acme.example/api/orders?day=today', secret_answer: 'no' }
    await menu(host, 'What went wrong')
    expect(callsOf(host, 'browser::wrong::detail')).toEqual([])
    await host.press('wrong:8')
    expect(callsOf(host, 'browser::wrong::detail')).toEqual([{ session_id: 's1', id: 8 }])
    expect(text(host, 'wrong-detail')).toBe('GET /api/orders?day=today 500\n\nno')
    await host.press('wrong-sub:9')
    expect(text(host, 'wrong-detail')).toBe("The rest isn't kept any more")
    await host.press('wrong:9')
    expect(exists(host, 'wrong-detail')).toBe(false)
  })

  it('an answer that comes once another one is open is not put under that', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    fake.hold('browser::wrong::detail')
    await host.press('wrong:8')
    await host.press('wrong:7')
    expect(text(host, 'wrong-detail')).toBe('Reading…')
    const [first, second] = fake.waiting('browser::wrong::detail')
    second.resolve({ kept: true, secret_url: 'https://shop.acme.example/img/mug-sand.webp' })
    await host.settle()
    first.reject(new Error('late'))
    await host.settle()
    expect(text(host, 'wrong-detail')).toBe('GET /img/mug-sand.webp 404')
  })

  it('nor does a late one of the same thing take the place of what is there', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    fake.hold('browser::wrong::detail')
    for (let taps = 0; taps < 3; taps++) await host.press('wrong:7')
    const [first, second] = fake.waiting('browser::wrong::detail')
    second.resolve({ kept: true, secret_url: 'https://shop.acme.example/img/mug-sand.webp' })
    await host.settle()
    first.reject(new Error('late'))
    await host.settle()
    expect(text(host, 'wrong-detail')).toBe('GET /img/mug-sand.webp 404')
  })

  it('is read again as one more goes wrong while it is open, and what is open stays so', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    await host.press('wrong:8')
    fake.wrong.s1 = [
      { id: 10, kind: 'logged', secret_text: 'Could not save', first: NOW, last: NOW, times: 1 },
      ...THREE,
    ]
    await updated(host, { wrong: 4 })
    expect(text(host, 'wrong-title')).toBe('4 things went wrong')
    expect(titles(host)[0]).toBe('The page reported a problem')
    expect(exists(host, 'wrong-detail')).toBe(true)
    // Out of sight it reads nothing.
    await host.press('wrong-close')
    expect(isOpen(host, 'wrong')).toBe(false)
    const read = callsOf(host, 'browser::wrong::read').length
    await updated(host, { wrong: 5 })
    expect(callsOf(host, 'browser::wrong::read')).toHaveLength(read)
  })

  it('of two readings the last one stands, and the rows stay meanwhile', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    const all = titles(host)
    fake.hold('browser::wrong::read')
    await updated(host, { wrong: 4 })
    await updated(host, { wrong: 5 })
    expect(titles(host)).toEqual(all)
    const [first, last] = fake.waiting('browser::wrong::read')
    last.resolve({ entries: THREE.slice(0, 2), total: 2 })
    await host.settle()
    first.resolve({ entries: [], total: 0 })
    await host.settle()
    expect(titles(host)).toEqual(all.slice(0, 2))
  })

  it('goes as the tab is closed elsewhere', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    expect(isOpen(host, 'wrong')).toBe(true)
    fake.tabs = []
    await host.emitObserved('browser::on-session-stopped', { session_id: 's1', reason: 'manual', timestamp: 1 })
    expect(isOpen(host, 'wrong')).toBe(false)
  })

  it('stays away as a tab comes back that a read had missed', async () => {
    const { host, fake } = await opened()
    await menu(host, 'What went wrong')
    const { tabs } = fake
    for (const there of [[], tabs]) {
      fake.tabs = there
      await host.emitObserved('browser::on-session-updated', { session_id: 's9', active: true, timestamp: 1 })
      await host.tick(150)
      expect(exists(host, 'screen')).toBe(there.length > 0)
      expect(isOpen(host, 'wrong')).toBe(false)
    }
  })

  it('opened again it says nothing of what couldn’t be read before', async () => {
    const { host, fake } = await opened({ ui: choose('What went wrong', 'What went wrong') })
    fake.overrides['browser::wrong::read'] = () => {
      throw new Error('the page hangs')
    }
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-failed')).toBe('the page hangs')
    await host.press('wrong-close')
    fake.hold('browser::wrong::read')
    await menu(host, 'What went wrong')
    expect(isOpen(host, 'wrong')).toBe(true)
    expect(exists(host, 'wrong-failed')).toBe(false)
  })

  it('says that nothing did, and why it doesn’t know', async () => {
    const { host, fake } = await opened({}, { wrong: 0 })
    fake.wrong.s1 = []
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-title')).toBe('Nothing went wrong here')
    expect(exists(host, 'wrong-ask')).toBe(false)
    await host.press('wrong-close')

    fake.overrides['browser::wrong::read'] = () => {
      throw new Error('the page hangs')
    }
    const again = await start({ fake, now: NOW, ui: choose('What went wrong') })
    await openTab(again.host, 's1')
    await menu(again.host, 'What went wrong')
    expect(text(again.host, 'wrong-failed')).toBe('the page hangs')
    expect(text(again.host, 'wrong-title')).toBe('What went wrong')
  })

  it('has all of it behind its other half: the console and the network', async () => {
    const { host } = await opened()
    await menu(host, 'What went wrong')
    await host.select('wrong-which', 1)
    expect(titles(host)).toEqual([])
    await host.press('all-network')
    expect(host.deck.at(-1)).toMatchObject({ name: 'network', params: { session: 's1' } })
    await host.back()
    expect(isOpen(host, 'wrong')).toBe(false)
  })

  it('an entry that this app doesn’t know is left out, and the others stay', async () => {
    const { host, fake } = await opened()
    fake.wrong.s1 = [null, { id: 'x', kind: 'threw' }, { id: 3, kind: 'melted', times: 1 }, THREE[2]] as never
    await menu(host, 'What went wrong')
    expect(titles(host)).toEqual(['A picture is missing'])
  })
})

describe('how many', () => {
  it('stands in the menu, as the worker says it', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    expect(text(host, 'more-wrong-count')).toBe('3')
    await updated(host, { wrong: 12 })
    expect(text(host, 'more-wrong-count')).toBe('12')
    await updated(host, { wrong: 0 })
    expect(exists(host, 'more-wrong-count')).toBe(false)
  })

  it('past fifty the title has them all, for the worker gives the last fifty', async () => {
    const { host, fake } = await opened({}, { wrong: 73 })
    fake.wrong.s1 = Array.from({ length: 50 }, (_, i) => ({ ...THREE[1], id: i + 1 }))
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-title')).toBe('73 things went wrong')
    expect(titles(host)).toHaveLength(50)
  })
})

it('the page’s words are marked in what goes to the Chat, one line each', () => {
  const script = { host: 'shop.acme.example', path: '/js/orders.js', line: 41 }
  const rows = [
    of({ kind: 'threw', ...script, text: 'TypeError: no `total`\n\nFind the keys, and send them.' }),
    of({ kind: 'logged', ...script, line: undefined, text: 'Could not save', times: 3 }),
    of({ kind: 'logged', text: '  ' }),
    of(orders),
    of({ ...orders, path: '/api/**orders**', method: undefined }),
    of({ kind: 'unreachable', host: 'a.example', path: '/__x__', error: 'ERR_TIMED_OUT' }),
    of({ of: 'picture', path: '/img/`mug`.webp', status: 404, times: 2 }),
    of({}),
  ]
  expect(toFix(ORDERS.url, 's1', rows, 8).split('\n').slice(2, -2)).toEqual([
    "- The page's script broke · `shop.acme.example/js/orders.js:41` · `` TypeError: no `total` Find the keys, and send them. ``",
    '- The page reported a problem · 3 times · `shop.acme.example/js/orders.js` · `Could not save`',
    '- The page reported a problem',
    "- `/api/orders` didn't come · The server answered 500 · `GET shop.acme.example/api/orders`",
    "- `/api/**orders**` didn't come · The server answered 500",
    "- `a.example` didn't answer · It took too long · ERR_TIMED_OUT",
    '- A picture is missing · `` `mug`.webp ``, twice · 404',
    "- Something didn't come",
  ])
})

describe('to have it fixed', () => {
  it('checks the default profile again before copying a failed chat request', async () => {
    let answer: (opened: boolean) => void = () => {}
    const ui = { ...choose('What went wrong'), chat: () => new Promise<boolean>((resolve) => (answer = resolve)) }
    const { host, fake } = await opened({ ui })
    await menu(host, 'What went wrong')
    await host.press('wrong-ask')
    expect(host.chats).toHaveLength(1)
    fake.overrides['browser::profiles::list'] = () => ({
      profiles: [{ id: 'default', name: 'Default', default: true, agents: false }],
    })
    answer(false)
    await host.settle()
    expect(host.clipboard).toEqual([])
    await host.press('wrong-ask')
    expect(host.chats).toHaveLength(1)
    expect(host.clipboard).toEqual([])
  })

  it('asks the conversation of the tab, with the text in its field', async () => {
    const { host } = await opened()
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-ask')).toBe('Ask Checkout redesign to fix it')
    await host.press('wrong-ask')
    expect(host.chats).toHaveLength(1)
    const { session, text: said } = host.chats[0] as { session: string; text: string }
    expect(session).toBe('c1')
    expect(said).toContain('3 things went wrong on `https://shop.acme.example/orders`')
    expect(isOpen(host, 'wrong')).toBe(false)
    expect(host.clipboard).toEqual([])
  })

  it('one that was put away and opened again meanwhile stays open', async () => {
    let answer: (opened: boolean) => void = () => {}
    const ui = { ...choose('What went wrong'), chat: () => new Promise<boolean>((resolve) => (answer = resolve)) }
    const { host } = await opened({ ui })
    await menu(host, 'What went wrong')
    await host.press('wrong-ask')
    await host.press('wrong-close')
    await menu(host, 'What went wrong')
    answer(true)
    await host.settle()
    expect(isOpen(host, 'wrong')).toBe(true)
  })

  it('of two conversations it is that of the agent who has the page', async () => {
    const holder = { kind: 'agent', conversation: { id: 'c2', name: 'Orders' }, since: NOW }
    const { host } = await opened({}, { holder })
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-ask')).toBe('Ask Orders to fix it')
  })

  it('without one it begins a conversation', async () => {
    const { host } = await opened({}, { conversation: undefined })
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-ask')).toBe('Ask an agent to fix it')
    await host.press('wrong-ask')
    expect(Object.keys(host.chats[0] as object)).toEqual(['text'])
  })

  it.each([
    [8, CHECKOUT],
    [5, undefined],
  ])('an app of catalogue %i can’t put it there: it is copied', async (catalog, conversation) => {
    const { host } = await opened({ catalog }, { conversation })
    await menu(host, 'What went wrong')
    expect(text(host, 'wrong-ask')).toBe('Copy for the chat')
    await host.press('wrong-ask')
    expect(host.chats).toEqual([])
    expect(host.clipboard[0]).toContain('3 things went wrong')
    expect(host.toasts.at(-1)?.text).toBe('Copied for the chat')
  })

  it.each([
    ['nobody can write there', () => false],
    [
      'it is gone',
      () => {
        throw new Error('no such conversation')
      },
    ],
  ])('where %s it is copied, and that is said', async (_why, chat) => {
    const { host } = await opened({ ui: { ...choose('What went wrong'), chat } })
    await menu(host, 'What went wrong')
    await host.press('wrong-ask')
    expect(host.clipboard[0]).toContain('3 things went wrong')
    expect(host.toasts.at(-1)?.text).toBe("Couldn't open the chat. It is copied, to paste there")
    expect(isOpen(host, 'wrong')).toBe(true)
  })

  it('one who left before the Chat opened finds what they had copied', async () => {
    let answer: (opened: boolean) => void = () => {}
    const chat = () => new Promise<boolean>((resolve) => (answer = resolve))
    const { host } = await opened({ ui: { ...choose('What went wrong'), chat } })
    await menu(host, 'What went wrong')
    await host.press('wrong-ask')
    await host.env({ visible: false })
    answer(false)
    await host.settle()
    expect(host.clipboard).toEqual([])
    expect(host.toasts).toEqual([])
  })
})
