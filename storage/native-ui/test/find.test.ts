/** "Find a file": in every bucket or in one, and what it says of what it hasn't looked at. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { bucket, file, shop } from './shop'

const type = async (h: TestHost, text: string) => {
  await h.type('find-text', text)
  await h.tick(300)
}
const found = (h: TestHost) =>
  (h.items('found') as { bucket: string; key: string }[]).map((r) => `${r.bucket}/${r.key}`)
const says = (h: TestHost) => h.findAll({ testTag: 'find-sum' })[0]?.props?.text ?? null
const FILES = [
  file('acme-media', 'postcards/kyoto.png', 3),
  file('acme-media', 'kyoto/map.png', 2),
  file('reports', 'trips/Kyoto budget.csv', 1),
  file('reports', 'q4/summary.pdf', 4),
]

describe('Find a file', () => {
  it('reads nothing before there is a word, and says how it looks', async () => {
    const { h, s } = await shop({ files: FILES })
    await h.mount('root', {})
    await h.shortcut('/')
    expect(h.deck.at(-1)).toMatchObject({ name: 'find', params: {} })
    await h.tick(1000)
    expect(s.asked.filter((a) => a.fn === 'findObjects')).toEqual([])
    expect(h.prop('find-how', 'description')).toContain('What is inside a file isn’t looked at.')
  })

  it('looks in every bucket at once, once the typing rests', async () => {
    const { h, s } = await shop({ files: FILES })
    await h.mount('find', {})
    await h.type('find-text', 'ky')
    await h.tick(100)
    await type(h, 'kyoto')
    expect(s.asked.filter((a) => a.fn === 'findObjects').map((a) => a.ask)).toEqual([
      { bucket: 'acme-media', text: 'kyoto' },
      { bucket: 'reports', text: 'kyoto' },
    ])
    // The newest first, whichever bucket it is in.
    expect(found(h)).toEqual(['acme-media/kyoto/', 'reports/trips/Kyoto budget.csv', 'acme-media/postcards/kyoto.png'])
    expect(says(h)).toBe('Looked at all 4 files of acme-media and reports')
    await h.itemPress('found', 'acme-media/postcards/kyoto.png')
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { key: 'postcards/kyoto.png' } })
    await h.back()
    await h.itemPress('found', 'acme-media/kyoto/')
    expect(h.deck.at(-1)).toMatchObject({ name: 'folder', params: { bucket: 'acme-media', prefix: 'kyoto/' } })
  })

  it('stays in the bucket the person came from until they say everywhere', async () => {
    const { h } = await shop({ files: FILES })
    await h.mount('bucket', { bucket: 'reports' })
    await h.press('find')
    await type(h, 'kyoto')
    expect(found(h)).toEqual(['reports/trips/Kyoto budget.csv'])
    await h.select('find-where', 1)
    await h.settle()
    expect(found(h)).toHaveLength(3)
  })

  it('says nothing is there only of what it looked at to the end', async () => {
    const { h, s } = await shop({ files: FILES, lost: ['reports'] })
    await h.mount('find', {})
    await type(h, 'budget')
    expect(h.prop('find-none', 'title')).toBe('Nothing named “budget” so far')
    expect(says(h)).toBe('Looked at all 2 files of acme-media')
    expect(h.prop('stopped-reports', 'text')).toBe(
      'Couldn’t look in reports. The provider refused the bucket’s credentials.',
    )
    s.lost = []
    await h.press('stopped-reports-do')
    expect(found(h)).toEqual(['reports/trips/Kyoto budget.csv'])
    expect(says(h)).toBe('Looked at all 4 files of acme-media and reports')
  })

  it('goes through a large bucket a call after another, and asks before it goes far in a service’s', async () => {
    const many = Array.from({ length: 52_000 }, (_, i) => file('acme-media', `in/${i}.txt`, i))
    const { h, s } = await shop({
      buckets: [bucket('acme-media', { provider: 'r2' })],
      files: [...many, file('acme-media', 'last/zebra.txt', 1)],
    })
    await h.mount('find', {})
    // What was found by other words doesn't stay for these.
    await type(h, '7.txt')
    expect(found(h).length).toBeGreaterThan(0)
    s.asked.length = 0
    await type(h, 'zebra')
    expect(found(h)).toEqual([])
    expect(s.asked.filter((a) => a.fn === 'findObjects')).toHaveLength(50)
    expect(h.prop('stopped-acme-media', 'text')).toBe('acme-media has more than the 50,000 files looked at.')
    expect(h.prop('find-none', 'title')).toBe('Nothing named “zebra” so far')
    await h.press('stopped-acme-media-do')
    expect(found(h)).toEqual(['acme-media/last/zebra.txt'])
    expect(says(h)).toBe('Looked at all 52,001 files of acme-media')
  })

  it('goes to the end of a bucket on the engine’s disk, which costs nothing', async () => {
    const many = Array.from({ length: 52_000 }, (_, i) => file('acme-media', `in/${i}.txt`, i))
    const { h } = await shop({ buckets: [bucket('acme-media')], files: many })
    await h.mount('find', {})
    await type(h, 'zebra')
    expect(h.prop('find-none', 'title')).toBe('Nothing named “zebra”')
    expect(says(h)).toBe('Looked at all 52,000 files of acme-media')
  })

  it('says that folders deeper than the worker names are called so too', async () => {
    const deep = `${'a/'.repeat(64)}zebra/f.txt`
    const { h } = await shop({ buckets: [bucket('acme-media')], files: [file('acme-media', deep, 1)] })
    await h.mount('find', {})
    await type(h, 'zebra')
    expect(found(h)).toEqual([])
    expect(h.prop('deeper', 'text')).toBe('Folders more than 64 deep are named “zebra” too, and aren’t listed.')
    expect(h.prop('find-none', 'title')).toBe('Nothing named “zebra” to list')
    await type(h, 'f.txt')
    expect(found(h)).toEqual([`acme-media/${deep}`])
    expect(h.findAll({ testTag: 'deeper' })).toEqual([])
  })

  it('lists many a page at a time, and goes on where the person is', async () => {
    const many = Array.from({ length: 2500 }, (_, i) => file('acme-media', `in/${i}.txt`, i))
    const { h } = await shop({ buckets: [bucket('acme-media')], files: many })
    await h.mount('find', {})
    await type(h, 'txt')
    expect(found(h)).toHaveLength(1000)
    expect(says(h)).toBe('Looked at 1,000 files so far')
    await h.emit('found', 'endReached')
    expect(found(h)).toHaveLength(2000)
    await h.emit('found', 'endReached')
    expect(found(h)).toHaveLength(2500)
    expect(says(h)).toBe('Looked at all 2,500 files of acme-media')
  })

  it('puts the first answers in order together, and later ones under them', async () => {
    let answer: () => void = () => {}
    const { h, s } = await shop({ files: FILES })
    s.slow = { reports: new Promise<void>((r) => (answer = r)) }
    await h.mount('find', {})
    await type(h, 'kyoto')
    expect(found(h)).toEqual([])
    await h.tick(300)
    expect(found(h)[0]).toBe('acme-media/kyoto/')
    const shown = found(h)
    answer()
    await h.settle()
    expect(found(h).slice(0, shown.length)).toEqual(shown)
    expect(found(h).length).toBeGreaterThan(shown.length)
  })

  it('waits for the others from the first that found something, however late it is', async () => {
    let one: () => void = () => {}
    let other: () => void = () => {}
    const { h, s } = await shop({ files: FILES })
    s.slow = { 'acme-media': new Promise<void>((r) => (one = r)), reports: new Promise<void>((r) => (other = r)) }
    await h.mount('find', {})
    await type(h, 'kyoto')
    await h.tick(2000)
    one()
    await h.settle()
    await h.tick(100)
    expect(found(h)).toEqual([])
    other()
    await h.settle()
    expect(found(h)).toEqual(['acme-media/kyoto/', 'reports/trips/Kyoto budget.csv', 'acme-media/postcards/kyoto.png'])
  })

  it('lists a folder once, though each part of its bucket names it', async () => {
    const many = Array.from({ length: 2500 }, (_, i) => file('acme-media', `scans/${i}.txt`, i))
    const { h } = await shop({ buckets: [bucket('acme-media')], files: many })
    await h.mount('find', {})
    await type(h, 'scans')
    expect(found(h)).toEqual(['acme-media/scans/'])
  })

  it('leaves the answers of other words behind', async () => {
    let answer: () => void = () => {}
    const { h, s } = await shop({ files: FILES })
    await h.mount('find', {})
    await type(h, 'kyoto')
    s.after = new Promise<void>((r) => (answer = r))
    await type(h, 'budget')
    // What was found is on screen until something of the new words is.
    expect(found(h)).toHaveLength(3)
    await type(h, 'summary')
    s.after = undefined
    answer()
    await h.settle()
    expect(found(h)).toEqual(['reports/q4/summary.pdf'])
    await type(h, '')
    expect(found(h)).toEqual([])
    expect(h.findAll({ testTag: 'find-how' })).toHaveLength(1)
  })
})
