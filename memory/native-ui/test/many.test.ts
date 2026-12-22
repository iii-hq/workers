/** A bank of thousands: every page opens and answers within the host's 250 ms a turn, which a slower one ends. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { memoryOf, NOW, records, SHOP, YOU } from './data'
import { app, read, shown, type World, world } from './fake'

const NAMES = 'stock sync portal release photo invoice mailer billing staging checkout search page order label'.split(
  ' ',
)
const HOUR = 3_600_000

function many(n = 3000): World {
  const all = records()
  const name = (i: number, by: number) => NAMES[(i * by + (i >> 3)) % NAMES.length]
  for (let i = 0; i < n; i++) {
    const at = NOW - (i + 1) * HOUR
    const text = `The ${name(i, 3)} ${name(i, 5)} number ${i} goes with the ${name(i, 9)}, every ${i % 60} minutes.`
    all[i % 3 ? SHOP : YOU].push(
      memoryOf(`b${i}`, text, {
        entities: [name(i, 3), name(i, 5)],
        source: { session_id: `s${i % 300}` },
        corroboration: i % 5,
        created_at: at,
        updated_at: at,
        stated_at: at,
      }),
    )
  }
  return world({ records: all })
}

/** Three hundred that differ, as long as a memory can be, each of a ticket; and conversations and rules of 20 KB. */
function long(): World {
  const all = records()
  const filler = (i: number) => Array.from({ length: 230 }, (_, k) => `w${(i * 31 + k * 7) % 997}`).join(' ')
  for (let i = 0; i < 300; i++) {
    const at = NOW - i * 60_000
    const text = `ABC-${i} waits for ${NAMES[i % 14]} and ${NAMES[(i * 3) % 14]} ${i}. ${filler(i)}`.slice(0, 1990)
    all[SHOP].push(
      memoryOf(`l${i}`, text, {
        entities: [NAMES[i % 3]],
        source: { session_id: `s${i}` },
        corroboration: i % 3,
        created_at: at,
        updated_at: at,
        stated_at: at,
      }),
    )
  }
  const lines = Array.from({ length: 40 }, (_, i) => ({
    role: i % 2 ? 'assistant' : 'user',
    date: '2026-12-18 Friday',
    text: `${filler(i)} `.repeat(20).slice(0, 20_000),
  }))
  const rule = Array.from({ length: 400 }, (_, i) => `- Rule ${i}: never ${filler(i).slice(0, 30)}`).join('\n')
  return world({
    records: all,
    source: Object.fromEntries(all[SHOP].map((m) => [m.id, { title: 'A long one', lines }])),
    rules: { [SHOP]: [{ name: 'long.md', content: rule }] },
  })
}

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, wide = false, w = many()) {
  host = await app(w, {
    env: { windowClass: wide ? 'wide' : 'compact', width: wide ? 1440 : 390, height: 900 },
  } as never)
  await host.mount(name)
}

describe('thousands of memories', () => {
  it('the book, and what is worth a look', async () => {
    await page('root')
    expect(host.prop('memory', 'subtitle')).toBe('3,046 memories, 5 rules')
    await host.mount('week')
    await host.mount('tidy')
    expect(shown(host, 'question')).toBe(true)
  })

  it('a word finds it, and a new one is told what is known already', async () => {
    await page('find')
    await host.type('search', 'number 1234')
    expect(read(host, 'label')).toEqual(['1 FOUND'])
    await host.mount('new')
    await host.type('text', 'The stock sync has the number 12.')
    expect(shown(host, 'knows')).toBe(true)
  })

  it('says how many it did not read', async () => {
    await page('find', false, many(6000))
    // Two of three are of one place, which gives way: 5,000 are read of them all.
    expect(read(host, 'unread')).toEqual(['1,122 older ones are not read here.'])
    await host.mount('root')
    expect(host.prop('memory', 'subtitle')).toBe('6,046 memories, 5 rules')
  })

  it('the table holds what is reached of it', async () => {
    await page('root', true)
    expect(host.items('table')).toHaveLength(100)
    await host.select('view', 1)
    await host.select('span', 2)
    expect(read(host, 'span-rows').length).toBeGreaterThan(50)
  })

  it('a day that taught hundreds shows the first ones', async () => {
    const w = many(0)
    w.records[SHOP].push(
      ...Array.from({ length: 600 }, (_, i) =>
        memoryOf(`d${i}`, `The ${NAMES[i % 14]} number ${i} came at once.`, {
          created_at: NOW - i * 1000,
          updated_at: NOW - i * 1000,
          stated_at: NOW - i * 1000,
        }),
      ),
    )
    await page('week', false, w)
    expect(shown(host, 'more')).toBe(true)
    await page('root', true, w)
    await host.select('view', 1)
    expect(shown(host, 'more')).toBe(true)
  })
})

describe('hundreds as long as they can be', () => {
  it('the book, one of them, and its conversation', async () => {
    await page('root', false, long())
    await host.mount('memory', { bank: SHOP, id: 'l7' })
    await host.press('read-more')
    await host.press('change')
    await host.type('draft', 'ABC-7 is done, and nothing waits for the portal any more.')
  })

  it('what runs out, what is asked, what is found', async () => {
    await page('ending', false, long())
    expect(host.prop('lanes', 'tracks')).not.toHaveLength(0)
    await host.mount('tidy')
    await host.mount('find')
    await host.type('search', 'w12')
    await host.mount('ask', { question: 'What waits for the portal and the photo?', bank: SHOP })
    await host.mount('new')
    await host.type('text', 'The portal waits for the photo, and w12 for w19.')
  })

  it('the wide pages', async () => {
    await page('root', true, long())
    await host.select('view', 1)
    await host.select('span', 2)
    await host.select('view', 2)
    await host.type('question', 'What waits for the portal and the photo?')
    await host.tick(500)
  })
})
