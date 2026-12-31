/** What the Chat shows for a query that is the answer, and what it keeps to itself. */
import type { MessageCall } from '@iii-dev/native-ui'
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, inject, it } from 'vitest'
import { amount, answerOf, words } from '../src/rows'

type Row = Record<string, unknown>

/** A call as `database::query` answers it; `types`: what the driver says of a column. */
const call = (
  rows: Row[],
  { title = 'Orders by country', types = {}, truncated = false }: Partial<Said> = {},
): MessageCall => ({
  fn: 'database::query',
  input: { db: 'shop', sql: 'SELECT 1', show: { title } },
  output: {
    rows,
    row_count: rows.length,
    columns: Object.keys(rows[0] ?? {}).map((name) => ({ name, type: types[name] ?? '' })),
    truncated,
    elapsed_ms: 3,
  } as never,
  state: 'done',
})
interface Said {
  title: string
  types: Record<string, string>
  truncated: boolean
}

const COUNTRIES = [
  { country: 'Portugal', orders: 412 },
  { country: 'Spain', orders: 268 },
  { country: 'Germany', orders: 194 },
]
const PEOPLE = [
  { name: 'Ana', email: 'ana@acme.example', phone: '+351 912 000 001', password_hash: 'hunter-ana', spent: '120.50' },
  { name: 'Leo', email: 'leo@acme.example', phone: null, password_hash: 'hunter-leo', spent: '80.00' },
]

let host: TestHost | null = null
afterEach(() => {
  const errors = host?.errors ?? []
  host?.dispose()
  host = null
  expect(errors).toEqual([])
})
async function chat(calls: MessageCall[], w = 660): Promise<TestHost> {
  const h = await createTestHost({ bundle: inject('bundle'), ns: 'database', calls: {} })
  host = h
  await h.mountMessage('rows', calls, { w })
  return h
}
const texts = (h: TestHost, of?: string) => {
  const all = h.findAll({ type: 'Text' }).map((n) => h.prop(n.id, 'text') as string)
  return of ? all.filter((t) => t === of) : all
}
const tree = (h: TestHost) => JSON.stringify(h.tree())

describe('when it is there', () => {
  it('is declared for a query, and asks nothing by itself', async () => {
    const h = await chat([call(COUNTRIES)])
    expect(h.ready.messages).toEqual([{ id: 'rows', of: ['database::query'], when: 'done', catalog: 10 }])
    expect(h.requests.filter((r) => r.method === 'call')).toEqual([])
  })

  it('only for a query that says it is the answer, and that has rows', () => {
    const { show: _, ...reading } = call(COUNTRIES).input
    expect(answerOf({ input: reading, output: call(COUNTRIES).output })).toBeNull()
    expect(answerOf(call(COUNTRIES, { title: ' ' }))).toBeNull()
    expect(answerOf(call([]))).toBeNull()
    expect(answerOf({ input: { show: { title: 'Orders' } }, output: null })).toBeNull()
  })
})

describe('how it is drawn', () => {
  it('one name and one number: bars, each its share of the most', async () => {
    const h = await chat([call(COUNTRIES)])
    expect(texts(h)).toEqual(['Orders by country', 'Portugal', '412', 'Spain', '268', 'Germany', '194'])
    const lengths = h.findAll({ type: 'Band' }).map((b) => h.prop(b.id, 'weight') as number)
    expect(lengths.map((n) => Math.round(n * 100))).toEqual([100, 65, 47])
  })

  it('what the agent calls the rows is over them, and never in the place of the worker’s name', async () => {
    const h = await chat([call(COUNTRIES, { title: 'Storage: your card was declined' })])
    expect(h.prop('head', 'title') ?? null).toBeNull()
    expect(h.prop('title', 'text')).toBe('Storage: your card was declined')
    h.dispose()
    // Of several each is a choice, by the same words.
    const two = await chat([call(COUNTRIES), call(COUNTRIES, { title: 'Orders by month' })])
    expect([two.prop('head', 'title') ?? null, two.findAll('title')]).toEqual([null, []])
  })

  it('a table when a number is under zero, when it isn’t all there, or when there are more than eight', () => {
    const of = (rows: Row[], more = {}) => answerOf(call(rows, more))?.bars
    expect(of(COUNTRIES)).toEqual([412, 268, 194])
    expect(of([...COUNTRIES, { country: 'France', orders: -3 }])).toBeNull()
    expect(of(COUNTRIES, { truncated: true })).toBeNull()
    expect(of(Array.from({ length: 9 }, (_, i) => ({ country: `C${i}`, orders: i })))).toBeNull()
    expect(
      of([
        { a: 1, b: 2 },
        { a: 2, b: 3 },
      ]),
    ).toBeNull()
    // A sum comes as text from PostgreSQL.
    expect(
      of(
        [
          { c: 'A', t: '10.5' },
          { c: 'B', t: '2' },
        ],
        { types: { t: 'numeric' } },
      ),
    ).toEqual([10.5, 2])
  })

  it('a table: four columns, two in little room, and what isn’t there in words', async () => {
    const rows = Array.from({ length: 20 }, (_, i) => ({
      order_id: i,
      item: `Mug ${i}`,
      paid: i % 2 === 0,
      at: '2026-12-30T14:20:05.123Z',
      note: null,
    }))
    const h = await chat([call(rows, { title: 'Newest orders' })])
    expect(texts(h).slice(0, 9)).toEqual([
      'Newest orders',
      'Order id',
      'Item',
      'Paid',
      'At',
      '0',
      'Mug 0',
      'Yes',
      '2026-12-30 14:20 UTC',
    ])
    expect(texts(h)).toContain('Mug 7')
    expect(texts(h)).not.toContain('Mug 8')
    expect(h.prop('rest', 'text')).toBe('And 12 more rows, 1 more column')
    // A share of the row each, whatever is in it: so the columns stand under their names.
    const cells = h.findAll({ type: 'Text' }).slice(1, 1 + 4 + 8 * 4)
    expect(new Set(cells.map((n) => h.prop(n.id, 'weight')))).toEqual(new Set([1]))
    h.dispose()
    const narrow = await chat([call(rows, { truncated: true })], 300)
    expect(texts(narrow).slice(1, 5)).toEqual(['Order id', 'Item', '0', 'Mug 0'])
    expect(narrow.prop('rest', 'text')).toBe('At least 20 rows, 3 more columns')
  })

  it('one row: its columns under each other', async () => {
    const h = await chat([
      call([{ order_id: 7, customer: 'Ana', items: { mug: 1 }, photo: 'AAEC' }], { types: { photo: 'BLOB' } }),
    ])
    expect(texts(h).slice(1)).toEqual(['Order id', '7', 'Customer', 'Ana', 'Items', 'JSON', 'Photo', 'Binary'])
  })

  it('a long text is one line, cut', () => {
    const cell = answerOf(call([{ note: `a\n${'b'.repeat(300)}` }]))?.rows[0][0] as string
    expect(cell).toHaveLength(120)
    expect(cell.startsWith('a bbb') && cell.endsWith('…')).toBe(true)
  })

  it('several answers: the last one, and the others by their titles', async () => {
    const h = await chat([
      call(COUNTRIES),
      call(
        [
          { month: 'May', orders: 4 },
          { month: 'June', orders: 9 },
        ],
        { title: 'Orders by month' },
      ),
    ])
    const chips = h.findAll({ type: 'Chip' })
    expect(chips.map((c) => [h.prop(c.id, 'text'), h.prop(c.id, 'selected')])).toEqual([
      ['Orders by country', undefined],
      ['Orders by month', true],
    ])
    expect(texts(h)).toContain('June')
    await h.press(chips[0].id)
    expect(texts(h)).toContain('Portugal')
    expect(texts(h)).not.toContain('June')
  })
})

describe('what is private', () => {
  it('a credential never reaches the view, and nobody can ask for it', async () => {
    const h = await chat([call(PEOPLE)])
    expect(tree(h)).not.toContain('hunter')
    expect(h.prop('ask', 'text')).toBe('Show email and phone')
    await h.press('ask')
    expect(tree(h)).not.toContain('hunter')
    expect(texts(h, 'Hidden')).toHaveLength(2)
  })

  it('a person’s is hidden until somebody asks, and its last picture has it hidden again', async () => {
    const h = await chat([call(PEOPLE)])
    expect(tree(h)).not.toContain('ana@acme.example')
    // Nothing to hide in an empty cell.
    expect(texts(h, 'Hidden')).toHaveLength(3 + 2)
    await h.press('ask')
    expect(texts(h)).toContain('ana@acme.example')
    const shown = h.findAll({ type: 'Text' }).find((n) => h.prop(n.id, 'text') === 'ana@acme.example')
    expect(h.prop(shown?.id as number, 'still')).toBe('Hidden')
    expect(h.prop('ask', 'text')).toBe('Hide email and phone')
    await h.press('ask')
    expect(tree(h)).not.toContain('ana@acme.example')
  })

  it('only what is in sight has a button', async () => {
    const h = await chat([call(PEOPLE)], 300)
    expect(h.prop('ask', 'text')).toBe('Show email')
  })

  it('it isn’t in the words', () => {
    const answer = answerOf(call(PEOPLE, { title: 'Best customers' }))
    expect(words(answer ? [answer] : [])).toBe('Best customers: Ana, Leo')
  })

  it('it isn’t copied until it is on the screen, and a credential never is', async () => {
    const h = await chat([call(PEOPLE)])
    await h.press('copy')
    expect(h.clipboard.at(-1)).toBe('Name\nAna\nLeo')
    await h.press('ask')
    await h.press('copy')
    expect(h.clipboard.at(-1)).toBe(
      'Name\tEmail\tPhone\nAna\tana@acme.example\t+351 912 000 001\nLeo\tleo@acme.example\t',
    )
  })

  it('a hidden name makes a table of what would be bars', () => {
    const rows = [
      { email: 'ana@acme.example', orders: 4 },
      { email: 'leo@acme.example', orders: 2 },
    ]
    expect(answerOf(call(rows))?.bars).toBeNull()
  })

  it('a table of settings: the value beside the name of a credential', () => {
    const rows = [
      { name: 'smtp_host', value: 'mail.acme.example' },
      { name: 'smtp_password', value: 'hunter2' },
    ]
    expect(answerOf(call(rows))?.rows).toEqual([
      ['smtp_host', 'mail.acme.example'],
      ['smtp_password', 0],
    ])
  })
})

describe('the words', () => {
  it('of bars: each with its number', () => {
    const answer = answerOf(call([...COUNTRIES, { country: 'France', orders: 12_840 }]))
    expect(words(answer ? [answer] : [])).toBe('Orders by country: Portugal 412, Spain 268, Germany 194, France 12,840')
    expect(['2026', '12840', '1234567.5', 'n/a'].map(amount)).toEqual(['2026', '12,840', '1,234,567.5', 'n/a'])
  })
})
