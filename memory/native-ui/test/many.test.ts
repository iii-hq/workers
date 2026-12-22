/** A bank of thousands: every page opens and answers within the host's 250 ms a turn, which a slower one ends. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { readList } from '../src/model/api'
import { closest } from '../src/model/words'
import { memoryOf, NOW, records, SHOP, YOU } from './data'
import { app, read, shown, type World, world } from './fake'

const HOUR = 3_600_000
const SOUNDS = 'ba ce di fo gu ha je ki lo mu na pe ri so tu va we xi yo zu'.split(' ')
/** One of 160,000 words: no two memories say the same, as nothing a page keeps by its words may count on that. */
const word = (n: number): string => {
  const at = Math.imul(n, 2_654_435_761) >>> 0
  return [1, 20, 400, 8000].map((by) => SOUNDS[Math.floor(at / by) % 20]).join('')
}
const sentence = (from: number, words: number): string =>
  Array.from({ length: words }, (_, k) => word(from + k)).join(' ')

/** What they are about: 400 things, some of them much more often than others. */
const thing = (i: number): string => word(9_000_000 + Math.floor(((i * 7919) % 1000) ** 2 / 2500))

/** The same words in Cyrillic: letters whose accents are looked for, which costs many times more. */
const LETTERS = 'ба це ди фо гу ха же ки ло му на пе ри со ту ва вэ хи йо зу'.split(' ')
const cyrillic = (text: string): string =>
  text.replace(/\b(?:[a-z]{2}){4}\b/g, (w) => w.replace(/../g, (two) => LETTERS[SOUNDS.indexOf(two)] ?? two))

function many(n = 3000, words = 16, written = (text: string) => text): World {
  const all = records()
  for (let i = 0; i < n; i++) {
    const at = NOW - (i + 1) * HOUR
    const text = written(`The ${thing(i)} number ${i} goes with ${sentence(i * 100, words)}, every ${i % 60} minutes.`)
    all[i % 3 ? SHOP : YOU].push(
      memoryOf(`b${i}`, text, {
        entities: [thing(i), thing(i + 1)],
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
  const filler = (i: number) => sentence(i * 1000, 285)
  for (let i = 0; i < 300; i++) {
    const at = NOW - i * 60_000
    const text = `ABC-${i} waits for ${thing(i)} and ${thing(i * 3)} ${i}. ${filler(i)}`.slice(0, 1990)
    all[SHOP].push(
      memoryOf(`l${i}`, text, {
        entities: [thing(i)],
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
    await host.type('text', `The ${thing(12)} has the number 12.`)
    await host.tick(400)
    expect(shown(host, 'knows')).toBe(true)
  })

  it('a letter typed looks through none of them: what it knows is looked for when the typing rests, a part at a time', async () => {
    const known = readList({ memories: Object.values(many(5000, 70).records).flat() }, SHOP).memories
    const text = `The ${thing(12)} number 12 ${sentence(1200, 9)}`
    const parts = [...closest(text, known)].length
    expect(parts).toBeGreaterThan(2)

    await page('new', false, many(5000, 70))
    await host.tick(600)
    // Each turn the script gets, as the host gives them.
    let turns = 0
    const inner = host as unknown as { _budget: (ms: number, where: string, act: () => unknown) => unknown }
    const spend = inner._budget.bind(host)
    inner._budget = (...turn) => {
      turns++
      return spend(...turn)
    }
    await host.type('text', text)
    // Nothing is said of what it knows until it was looked for.
    expect(shown(host, 'knows')).toBe(false)
    const typed = turns
    await host.tick(1000)
    expect(read(host, 'knows')[1]).toContain(' number 12 ')
    expect(turns - typed).toBeGreaterThan(2)
    // Another letter: the card of before stays until there is another one.
    await host.type('text', `${text}.`)
    expect(shown(host, 'knows')).toBe(true)
  })

  it('the first letter reads the letters of all of them a part at a time, and nothing is said to be found before', async () => {
    await page('find', false, many(3000, 110, cyrillic))
    /** What the page says at the start of each turn. */
    const said: string[] = []
    const inner = host as unknown as { _budget: (ms: number, where: string, act: () => unknown) => unknown }
    const spend = inner._budget.bind(host)
    inner._budget = (...turn) => {
      said.push(read(host, 'label')[0])
      return spend(...turn)
    }
    await host.type('search', 'number 1234')
    await host.tick(2000)
    expect(said.length).toBeGreaterThan(5)
    expect(new Set([...said, '1 FOUND'])).toEqual(new Set(['3,046 MEMORIES', '1 FOUND']))
    expect(read(host, 'label')).toEqual(['1 FOUND'])
    // They are read once: another letter finds at once, and so does what somebody told it meanwhile.
    await host.type('search', 'number 123')
    expect(read(host, 'label')).toEqual(['11 FOUND'])
    await host.type('search', '')
    expect(read(host, 'label')).toEqual(['3,046 MEMORIES'])

    await page(
      'root',
      true,
      many(3000, 110, (text) => text.replace(',', ' —')),
    )
    await host.type('wide-find', 'number 1234')
    await host.tick(2000)
    expect(host.items('table')).toHaveLength(1)
  })

  it('what it keeps to compare them takes as many pieces of the heap, however long they are', async () => {
    const pieces = async (words: number) => {
      await page('tidy', false, many(4000, words))
      await host.tick(3000)
      expect(shown(host, 'question')).toBe(true)
      return (host as unknown as { memory: () => { malloc_count: number } }).memory().malloc_count
    }
    const short = await pieces(8)
    host.dispose()
    expect(await pieces(110)).toBeLessThan(short * 1.1)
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
        memoryOf(`d${i}`, `The ${thing(i)} number ${i} came at once.`, {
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
    await host.type('search', word(12_000))
    expect(read(host, 'label')[0]).toMatch(/^[1-9] FOUND$/)
    await host.mount('ask', { question: `What waits for ${thing(1)} and ${thing(2)}?`, bank: SHOP })
    await host.mount('new')
    await host.type('text', `${thing(1)} waits for ${thing(2)}, and ${word(12_000)} for ${word(12_001)}.`)
    await host.tick(1000)
    expect(shown(host, 'knows')).toBe(true)
  })

  it('the wide pages', async () => {
    await page('root', true, long())
    await host.select('view', 1)
    await host.select('span', 2)
    await host.select('view', 2)
    await host.type('question', `What waits for ${thing(1)} and ${thing(2)}?`)
    await host.tick(500)
  })
})
