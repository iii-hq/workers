/** Messages the queue knows nothing about, read side by side. */
import { describe, expect, it } from 'vitest'
import { type Letter, readLetters } from '../src/model/api'
import {
  expiredKind,
  fieldsOf,
  hintsFor,
  hueOf,
  isExpired,
  partsOf,
  readTogether,
  reasonKey,
  searchText,
  titleText,
  tooLong,
  underText,
  withData,
} from '../src/model/letters'
import { columnsOf, sorted, WHEN } from '../src/model/table'
import { changesIn, stepsOf } from '../src/model/tries'
import { CLOCK, LETTERS, NAMED, NOW, ODD, old, STOCK, TOPIC } from './data'
import { cellOf, headOf } from './widths'

const emails = readLetters(LETTERS, NAMED)
const stock = readLetters(STOCK, TOPIC)
const odd = emails.find((l) => l.id === ODD) as Letter
const plain = (data: unknown[]): Letter[] =>
  readLetters(
    data.map((payload, i) => ({ id: `m${i}`, payload, retries: 1 })),
    TOPIC,
  )

describe('a named queue’s message', () => {
  it('comes out of its envelope', () => {
    expect(emails[0].data).toMatchObject({ to: 'lia@moreira.example', template: 'receipt', order: 4776 })
    expect(emails[0].calls).toBe('mailer::send')
    expect(emails[0].traceId).toHaveLength(32)
    expect(stock[0].calls).toBeNull()
  })

  it('keeps data that only looks like an envelope', () => {
    const [l] = plain([{ data: 1, function_id: 'x::y' }])
    expect(l.data).toEqual({ data: 1, function_id: 'x::y' })
  })

  it('from before the tries were kept has no error and no time of failure', () => {
    const [l] = readLetters([old(LETTERS[0])], NAMED)
    expect(l.error).toBeNull()
    expect(l.failedAt).toBeNull()
    expect(l.sentAt).toBe(emails[0].sentAt)
    // Its envelope still says how far apart its tries were, at the least.
    expect(stepsOf(l)?.map((s) => s.title)).toEqual(['first', '+10 s', '+20 s', '+40 s', '+80 s'])
  })

  it('on RabbitMQ has a real error, and a moment in seconds', () => {
    const [topic, named] = readLetters(
      [
        { id: 'a', payload: 1, error: 'no reply', failed_at: 1_797_610_000, retries: 3 },
        { id: 'b', payload: 1, error: 'Function mailer::send exhausted retries', failed_at: 0, retries: 3 },
      ],
      TOPIC,
    )
    expect(topic).toMatchObject({ error: 'no reply', failedAt: 1_797_610_000_000 })
    expect(named).toMatchObject({ error: null, failedAt: null })
  })
})

describe('what a group has in common', () => {
  it('names each by the field that tells them apart, and groups them by the one that repeats', () => {
    const r = readTogether(emails)
    expect(r).toMatchObject({ title: 'to', kind: 'template', second: 'order', expires: 'expires_at' })
    expect(r.kinds).toEqual([
      { value: 'receipt', count: 25, hue: 'blue' },
      { value: 'shipped', count: 10, hue: 'teal' },
      { value: 'password-reset', count: 6, hue: 'amber' },
    ])
    expect(hueOf(emails[2], r)).toBe('teal')
    expect(titleText(emails[0], r)).toBe('lia@moreira.example')
    expect(underText(emails[0], r, CLOCK, NOW)).toBe('receipt · order 4776')
    expect(underText(emails[4], r, CLOCK, NOW)).toBe('password-reset · expired 13:44')
  })

  it('without a kind, says the first fields', () => {
    const r = readTogether(stock)
    expect([r.title, r.kind]).toEqual(['warehouse', null])
    expect(stock.map((l) => titleText(l, r))).toEqual(['guarulhos', 'campinas', 'recife'])
    expect(underText(stock[0], r, CLOCK, NOW)).toBe('since 11:15 · full no')
  })

  it('falls back to the id, never to a made up name', () => {
    const numbers = plain([1, 2, 3])
    expect(titleText(numbers[0], readTogether(numbers))).toBe('m0')
    const same = plain([{ ok: true }, { ok: true }])
    expect(titleText(same[0], readTogether(same))).toBe('m0')
    const text = plain(['hello'])
    expect(titleText(text[0], readTogether(text))).toBe('hello')
  })

  it('knows which have expired, and of which kind', () => {
    const r = readTogether(emails)
    expect(emails.filter((l) => isExpired(l, r, NOW))).toHaveLength(6)
    expect(expiredKind(emails, r, NOW)).toBe('password-reset')
    // One of them still good: the kind is not all of them.
    const before = NOW - 3_000_000
    expect(emails.filter((l) => isExpired(l, r, before)).length).toBeLessThan(6)
    expect(expiredKind(emails, r, before)).toBeNull()
  })

  it('a kind keeps its colour when the counts change', () => {
    const was = readTogether(emails).kinds
    const few = emails.filter((l, i) => i < 3 || fieldsOf(l.data)?.template === 'password-reset')
    const is = readTogether(
      few,
      was.map((k) => k.value),
    ).kinds
    expect(is[0].value).toBe('password-reset')
    for (const kind of is) expect(kind.hue).toBe(was.find((k) => k.value === kind.value)?.hue)
  })

  it('puts the same error together, whatever number or address is in it', () => {
    const say = (error: string) => ({ ...emails[0], error })
    expect(reasonKey(say('timeout after 3012 ms for lia@moreira.example'))).toBe(
      reasonKey(say('timeout after 2998 ms for otto@braga.example')),
    )
    expect(readTogether(emails).reasons.map((r) => r.count)).toEqual([40, 1])
    expect(reasonKey({ ...emails[0], error: null })).toBeNull()
  })

  it('finds a word anywhere inside', () => {
    expect(emails.filter((l) => searchText(l).includes('lum-31'))).toHaveLength(1)
  })
})

describe('one that is not like the others', () => {
  it('is the address without a dot, and stops being it when fixed', () => {
    const r = readTogether(emails)
    expect([...r.odd.keys()]).toEqual([ODD])
    expect(r.odd.get(ODD)).toEqual({
      field: 'to',
      says: 'has no dot after the @',
      others: 'All the others have one.',
      right: 'has a dot after the @',
    })
    const fixed = withData(emails, ODD, { ...(odd.data as object), to: 'compras@casa-lume.example' })
    expect(readTogether(fixed).odd.size).toBe(0)
  })

  it('needs enough others that agree', () => {
    const few = [...emails.slice(0, 6), odd]
    expect(readTogether(few).odd.size).toBe(0)
  })

  it.each([
    ['a field that is not there', { n: 1 }, 'to', 'is not there'],
    ['one of another type', { to: 7, n: 1 }, 'to', 'is a number'],
    ['an empty one', { to: '', n: 1 }, 'to', 'is empty'],
    ['one that is null', { to: null, n: 1 }, 'to', 'is empty'],
  ])('%s', (_, data, field, says) => {
    const all = plain([...Array.from({ length: 9 }, (_, i) => ({ to: `shop ${i}`, n: i })), data])
    expect([...readTogether(all).odd]).toEqual([['m9', expect.objectContaining({ field, says })]])
  })

  it('is nobody when two of them are', () => {
    const all = plain([...Array.from({ length: 9 }, (_, i) => ({ to: `shop ${i}` })), { to: '' }, { to: '' }])
    expect(readTogether(all).odd.size).toBe(0)
  })
})

/** `n` messages with nothing in common but their shape, as a busy service sends them. */
const apart = (n: number, more: (i: number) => Record<string, unknown> = () => ({})) =>
  plain(
    Array.from({ length: n }, (_, i) => ({
      to: `person${i}@acme.example`,
      event: ['order.paid', 'order.sent', 'order.back'][i % 3],
      url: `https://acme.example/hooks/${(i * 7919).toString(16)}`,
      ...more(i),
    })),
  )

describe('many that are all different', () => {
  it('still have the odd one among them', () => {
    const r = readTogether(apart(300, (i) => (i === 211 ? { to: 'person211@acme' } : {})))
    expect([...r.odd]).toEqual([['m211', expect.objectContaining({ field: 'to', says: 'has no dot after the @' })]])
  })

  it('and long still have the odd one, found in the short fields', () => {
    const html = 'thanks for your order '.repeat(1000)
    const r = readTogether(apart(41, (i) => ({ html: `${i} ${html}`, ...(i === 7 ? { to: '' } : {}) })))
    expect([...r.odd]).toEqual([['m7', expect.objectContaining({ field: 'to', says: 'is empty' })]])
  })

  it('past what is looked at show without the odd one, and never without the rest', () => {
    const fields = (i: number) =>
      Object.fromEntries(Array.from({ length: 30 }, (_, k) => [`cc${k}`, `${'x'.repeat(250)}${i}@${k}.example`]))
    const all = apart(300, (i) => ({ ...fields(i), ...(i === 9 ? { to: 'nobody' } : {}), zip: `${i}` }))
    // `to` comes first and is cheap; the thirty after it run out of what may be read.
    const r = readTogether(all)
    expect(r.odd.size).toBe(0)
    expect(r).toMatchObject({ title: 'to', kind: 'event', count: 300 })
    expect(r.kinds.map((k) => k.count)).toEqual([100, 100, 100])
  })

  it('put their errors together by how they begin, however long', () => {
    const long = (i: number) => ({ ...emails[0], error: `status 503 ${'ab12'.repeat(5000)} ${i}` })
    expect(reasonKey(long(1))).toBe(reasonKey(long(2)))
    expect((reasonKey(long(1)) ?? '').length).toBeLessThan(400)
  })
})

describe('what a message is', () => {
  const envelope = (LETTERS[0] as { payload: Record<string, unknown> }).payload
  const from = (payload: unknown, where: typeof TOPIC) => readLetters([{ id: 'a', payload, retries: 1 }], where)[0]

  it('is all of it on a topic, also when it looks like an envelope', () => {
    const l = from({ ...envelope, tenant: 'acme' }, TOPIC)
    expect(l.data).toMatchObject({ tenant: 'acme', function_id: 'mailer::send' })
    expect(l.calls).toBeNull()
  })

  it('is what is in the envelope on a named queue, and on one that is not set up now', () => {
    expect(from(envelope, NAMED).calls).toBe('mailer::send')
    const left = { rules: null, unheard: true }
    expect(from(envelope, left).calls).toBe('mailer::send')
    expect(from({ ...envelope, tenant: 'acme' }, left).calls).toBeNull()
  })
})

describe('a number this app cannot write to the last digit', () => {
  it('is found wherever it is, and only it', () => {
    const data = JSON.parse(
      '{"to":"a","account_id":1234567890123456789,"lines":[{"ref":9007199254740993}],"n":9007199254740991,"x":0.1}',
    )
    expect(tooLong(data)).toEqual(['account_id', 'lines'])
    expect(tooLong(12)).toEqual([])
  })
})

describe('the fields', () => {
  it('say what the others have in them', () => {
    const r = readTogether(emails)
    const notes = Object.fromEntries(hintsFor(odd.data, r).map((h) => [h.path[0], h.note]))
    expect(notes).toEqual({
      to: 'text',
      template: 'one of 3',
      order: 'number',
      total: 'average 245.12',
      locale: 'same in all 41',
      items: '2 items',
    })
    expect(hintsFor(odd.data, r)[1].options?.map((o) => (typeof o === 'object' ? o.value : o))).toEqual([
      'receipt',
      'shipped',
      'password-reset',
    ])
  })

  it('that is not like the others is in amber, and only there', () => {
    const r = readTogether(emails)
    const why = r.odd.get(ODD)
    expect(hintsFor(odd.data, r, why).flatMap((h) => (h.tone ? [[h.path[0], h.tone]] : []))).toEqual([
      ['to', 'attention'],
    ])
    expect(hintsFor(odd.data, r).some((h) => h.tone)).toBe(false)
    const columns = columnsOf(emails, r, null, CLOCK, NOW)
    const amber = emails.flatMap((l) => columns.filter((c) => c.tone?.(l)).map((c) => [l.id, c.id]))
    expect(amber).toEqual([[ODD, 'to']])
  })

  it('make a table, without the ones that say nothing', () => {
    const r = readTogether(emails)
    const columns = columnsOf(emails, r, 'shipped', CLOCK, NOW)
    expect(columns.map((c) => [c.title, c.summary?.text])).toEqual([
      ['sent', undefined],
      ['to', '41 different'],
      ['template', undefined],
      ['order', '4776 to 4856'],
      ['total', 'avg 245.12'],
      ['expires_at', '6, all past'],
      ['tries', 'all 5'],
    ])
    expect(columns[2].summary?.selected).toBe(1)
    const by = (id: string, dir: 'asc' | 'desc') => sorted(emails, columns, { id, dir })
    expect(by('total', 'desc')[0].id).toBe(ODD)
    // Without a value they stay last, either way.
    expect(fieldsOf(by('order', 'desc').at(-1)?.data)?.order).toBeNull()
    expect(fieldsOf(by('order', 'asc').at(-1)?.data)?.order).toBeNull()
  })

  it('of numbers have the room of their head and of each number, or a head that says less', () => {
    const columnOf = (numbers: number[]) => {
      const letters = plain(numbers.map((n) => ({ n })))
      const column = columnsOf(letters, readTogether(letters), null, CLOCK, NOW).find((c) => c.id === 'n')
      return column as NonNullable<typeof column>
    }
    for (const [numbers, head] of [
      [[1, 2], '1 to 2'],
      [[-40, 88], '-40 to 88'],
      [[104776, 104856], '104776 to 104856'],
      [[80808080, 90909090], '80808080 to 90909090'],
      [[1004776001, 1004856002, 1004856002], '2 different'],
      [[1766079688000, 1766079689000], '2 different'],
      // The longest as it is written is neither the least nor the greatest.
      [[0, 1234567890, 1e21], '0 to 1e+21'],
      [[-1e21, -1234567890, 7], '-1e+21 to 7'],
      [[1240, 64.5], 'avg 652.25'],
      [[-1240.4, -8840.88], 'avg -5040.64'],
      [[888888.88, 888888.8], 'avg 888888.84'],
      [[88888888.88, 88888888.8], 'avg 88888888.84'],
      [[1e15 + 0.5, 1e15 + 1.5], '2 different'],
    ] as [number[], string][]) {
      const column = columnOf(numbers)
      expect(column.summary?.text).toBe(head)
      const width = column.width ?? 0
      expect(width, head).toBeLessThanOrEqual(180)
      expect(width, `the head of ${head}`).toBeGreaterThanOrEqual(headOf(column))
      if (head.endsWith('different')) continue
      for (const n of numbers)
        expect(width, `${n}, ${head}`).toBeGreaterThanOrEqual(cellOf(column, n.toFixed(column.decimals ?? 0)))
    }
  })

  it('of numbers have the room of the words among them too', () => {
    const letters = plain([{ n: 1 }, { n: 2 }, { n: 'INV-2026-00451' }, { n: true }])
    const column = columnsOf(letters, readTogether(letters), null, CLOCK, NOW).find((c) => c.id === 'n')
    expect(column?.type).toBe('number')
    expect(column?.width).toBeGreaterThanOrEqual(cellOf(column as NonNullable<typeof column>, 'INV-2026-00451'))
  })

  it('of times have the room of a day before the time, once one is not of today', () => {
    const sent = (letters: Letter[]) => columnsOf(letters, readTogether(letters), null, CLOCK, NOW)[0]
    expect(sent(emails).width).toBeGreaterThanOrEqual(cellOf(sent(emails), '13:11'))
    const before = emails.map((l, i) => (i ? l : { ...l, sentAt: NOW - 24 * 3_600_000 }))
    expect(sent(before).width).toBeGreaterThanOrEqual(cellOf(sent(before), 'Dec 28, 20:48'))
  })

  it('without a time they were sent at tell when they gave up', () => {
    const named = emails.map((l) => ({ ...l, sentAt: null }))
    const columns = columnsOf(named, readTogether(named), null, CLOCK, NOW)
    expect(columns[0].title).toBe('gave up')
    expect(columns[0].value?.(named[3])).toBe(named[3].failedAt)
    expect(sorted(named, columns, { id: WHEN, dir: 'desc' })[0].failedAt).toBe(
      Math.max(...named.map((l) => l.failedAt ?? 0)),
    )
    const neither = named.map((l) => ({ ...l, failedAt: null }))
    expect(columnsOf(neither, readTogether(neither), null, CLOCK, NOW)[0].title).toBe('to')
  })

  it('that are cut say how much there is, not how much is here', () => {
    const items = Array.from({ length: 200 }, (_, i) => i)
    const said = (cut: { path: string[]; kept: number; of: number }[]) => {
      const [l] = readLetters([{ id: 'a', payload: { to: 'mira@acme.example', order: items }, cut, retries: 1 }], TOPIC)
      return underText(l, readTogether([l]), CLOCK, NOW)
    }
    expect(said([{ path: ['order'], kept: 200, of: 10_000 }])).toBe('order 10,000 items')
    expect(said([])).toBe('order 200 items')
  })

  it('that are cut have no note beside the part that is here: it is said under it', () => {
    const cut = [{ path: ['order'], kept: 200, of: 10_000 }]
    const data = { to: 'mira@acme.example', order: Array.from({ length: 200 }, (_, i) => i) }
    const [l] = readLetters([{ id: 'a', payload: data, cut, retries: 1 }], TOPIC)
    const { whole, parts } = partsOf(l)
    expect(hintsFor(whole ?? null, readTogether([l])).map((h) => h.path[0])).toEqual(['to'])
    expect(parts.map((p) => [p.field, p.said])).toEqual([['order', 'The first 200 of 10,000 items']])
  })

  it('with names of their own are not all read, and it is said', () => {
    const own = (n: number) => plain(Array.from({ length: 80 }, (_, i) => ({ to: `p${i}`, ...own1(i, n), order: i })))
    const own1 = (i: number, n: number) => Object.fromEntries(Array.from({ length: n }, (_, k) => [`f${i}_${k}`, k]))
    const few = readTogether(own(1))
    expect(few.uncompared).toBe(false)
    expect(few.fields.size).toBe(82)
    const many = readTogether(own(30))
    expect(many.uncompared).toBe(true)
    expect(many.fields.size).toBeLessThanOrEqual(210)
    // What all of them have is among the ones that were.
    expect(many.fields.get('order')?.count).toBe(80)
    expect(many.title).toBe('to')
  })

  it('that change are counted', () => {
    const a = { to: 'a', items: [{ n: 1 }, { n: 2 }], gone: 1 }
    expect(changesIn(a, a)).toBe(0)
    expect(changesIn(a, { to: 'b', items: [{ n: 1 }, { n: 3 }], new: 1 })).toBe(4)
    expect(changesIn(a, null)).toBe(1)
  })
})

describe('the tries', () => {
  it('are as far apart as they were', () => {
    expect(stepsOf(emails[0])?.map((s) => s.title)).toEqual(['first', '+10 s', '+20 s', '+40 s', '+80 s'])
  })

  it('of a topic that kept none say nothing', () => {
    expect(stepsOf(readLetters([old(STOCK[0])], TOPIC)[0])).toBeNull()
  })

  it('past the ones that are kept do not call the first kept one the first', () => {
    const [l] = readLetters([{ ...LETTERS[0], retries: 40 }], NAMED)
    expect(stepsOf(l)?.[0].title).toBe('before')
  })
})
