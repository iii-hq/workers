/** A bucket in columns, in the VM. */
import { describe, expect, it } from 'vitest'
import { wayTo } from '../src/kinds'
import { file, NARROW, shop } from './shop'

const files = () => [
  file('acme-media', 'cover.jpg', 1),
  file('acme-media', 'scans/page-2.jpg', 50),
  file('acme-media', 'scans/page-10.md', 5),
  file('acme-media', 'scans/old/a.txt', 90),
  file('acme-media', 'plants/fern.jpg', 9),
]
const COLUMNS = { storage: { folders: 'columns' } }
const open = async (prefix = '', given: Parameters<typeof shop>[0] = {}, options: Parameters<typeof shop>[1] = {}) => {
  const made = await shop({ files: files(), ...given }, { ...COLUMNS, ...options })
  await made.h.mount('folder', { bucket: 'acme-media', prefix })
  const { h } = made
  return {
    ...made,
    tags: () =>
      h
        .findAll({ type: 'List' })
        .map((l) => String(l.props?.testTag))
        .filter((t) => t.startsWith('column-')),
    rows: (at: string) =>
      (h.items(`column-${at}`) as { name: string; selected: boolean }[]).map((r) =>
        r.selected ? `[${r.name}]` : r.name,
      ),
  }
}

it('knows the folders on the way to one', () => {
  expect(wayTo('')).toEqual([''])
  expect(wayTo('a/b c/')).toEqual(['', 'a/', 'a/b c/'])
})

describe('columns', () => {
  it('open on the way to the folder asked for, each with the next one marked', async () => {
    const { tags, rows } = await open('scans/old/')
    expect(tags()).toEqual(['column-', 'column-scans/', 'column-scans/old/'])
    expect(rows('')).toEqual(['plants', '[scans]', 'cover.jpg'])
    expect(rows('scans/')).toEqual(['[old]', 'page-2.jpg', 'page-10.md'])
  })

  it('open a folder beside the one it is in, and read each once', async () => {
    const { h, s, tags, rows } = await open()
    await h.itemPress('column-', 'scans/')
    await h.itemPress('column-scans/', 'scans/old/')
    await h.itemPress('column-', 'plants/')
    expect(tags()).toEqual(['column-', 'column-plants/'])
    expect(rows('')).toEqual(['[plants]', 'scans', 'cover.jpg'])
    expect(s.asked.filter((a) => a.fn === 'listObjects').map((a) => a.ask.prefix)).toEqual([
      '',
      'scans/',
      'scans/old/',
      'plants/',
    ])
  })

  it('end with what is known of the file picked, and open it with a second press', async () => {
    const { h, rows } = await open('scans/')
    await h.itemPress('column-scans/', 'scans/page-2.jpg')
    expect(rows('scans/')).toContain('[page-2.jpg]')
    expect(h.find('beside')).toBeTruthy()
    expect(h.prop('columns', 'at')).toBe(2)
    await h.itemPress('column-scans/', 'scans/page-2.jpg')
    expect(h.deck.at(-1)).toMatchObject({ name: 'file', params: { key: 'scans/page-2.jpg' } })
  })

  it('let the file go when a folder before it is opened', async () => {
    const { h } = await open('scans/')
    await h.itemPress('column-scans/', 'scans/page-2.jpg')
    await h.itemPress('column-', 'plants/')
    expect(h.findAll({}).some((n) => n.props?.testTag === 'beside')).toBe(false)
  })

  it('make a folder in the deepest one', async () => {
    const { h, s } = await open('scans/', {}, { ui: { prompt: () => 'prints' } })
    await h.press('new-folder')
    expect(s.asked.find((a) => a.fn === 'putObject')?.ask.key).toBe('scans/prints/')
  })

  it('sort together', async () => {
    const { h, rows } = await open(
      'scans/',
      {},
      {
        ui: { actionMenu: (m: any) => m.actions.findIndex((a: any) => a.label === 'Date') },
      },
    )
    await h.press('sort')
    expect(rows('scans/')).toEqual(['old', 'page-10.md', 'page-2.jpg'])
  })

  it('say in the column why its folder can’t be read, and read it again', async () => {
    const { h, s, tags } = await open()
    s.fails = { listObjects: { code: 'PROVIDER_ERROR', message: 'gone' } }
    await h.itemPress('column-', 'scans/')
    expect(h.prop('problem', 'title')).toBe('Couldn’t read this folder')
    expect(tags()).toEqual(['column-'])
    s.fails = {}
    await h.press('do-again')
    expect(tags()).toEqual(['column-', 'column-scans/'])
  })

  it('become a list, and stay one the next time', async () => {
    const { h } = await open('scans/')
    await h.select('as', 1)
    expect(h.find('entries')).toBeTruthy()
    expect(h.prop('folder', 'listTitle')).toBe('scans')
    await h.mount('folder', { bucket: 'acme-media', prefix: '' })
    // The page under it is a list too.
    expect(h.findAll('entries')).toHaveLength(2)
  })

  it('are a list where there is no room', async () => {
    const { h } = await open('scans/', {}, { env: NARROW })
    expect(h.find('entries')).toBeTruthy()
  })
})

describe('a folder that takes long', () => {
  it('says what it waits for, and how far it is', async () => {
    let answer: () => void = () => {}
    const { h, s } = await shop({
      files: Array.from({ length: 2500 }, (_, i) => file('acme-media', `scans/${i}.jpg`, i)),
      after: new Promise<void>((r) => (answer = r)),
    })
    await h.mount('folder', { bucket: 'acme-media', prefix: 'scans/' })
    expect(h.findAll({}).some((n) => n.props?.testTag === 'loading-words')).toBe(false)
    await h.tick(600)
    expect(h.prop('loading-words', 'text')).toBe('Reading scans. A large folder takes a moment the first time.')
    let next: () => void = () => {}
    s.after = undefined
    s.later = (at) => (at ? new Promise<void>((r) => (next = r)) : undefined)
    answer()
    await h.settle()
    expect(h.items('entries')).toHaveLength(1000)
    expect(h.prop('so-far', 'text')).toBe('1,000 files so far, still reading')
    s.later = undefined
    next()
    await h.settle()
    expect(h.items('entries')).toHaveLength(2500)
    expect(h.findAll({}).some((n) => n.props?.testTag === 'so-far')).toBe(false)
  })
})
