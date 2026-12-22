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

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, wide = false, n = 3000) {
  host = await app(many(n), {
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
    await page('find', false, 5000)
    // Two of three are of one place, and 3,000 of a place are read.
    expect(read(host, 'unread')).toEqual(['355 older ones are not read here.'])
    await host.mount('root')
    expect(host.prop('memory', 'subtitle')).toBe('5,046 memories, 5 rules')
  })

  it('the table holds what is reached of it', async () => {
    await page('root', true)
    expect(host.items('table')).toHaveLength(200)
    await host.select('view', 1)
    await host.select('span', 2)
    expect(read(host, 'span-rows').length).toBeGreaterThan(50)
  })
})
